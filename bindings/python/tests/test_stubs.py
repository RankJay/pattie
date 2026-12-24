"""The hand-written type stubs say what the compiled module has: the same names,
signatures, properties and docstrings. A change to a Rust class that forgets its
.pyi fails here, and so does the other way round."""

import inspect
import sys
from importlib.machinery import FileFinder, SourceFileLoader
from importlib.util import module_from_spec, spec_from_loader
from pathlib import Path
from types import ModuleType

import pytest

import pattie
from pattie import _native

# In the project's own test builds only, so no app sees their stubs.
TEST_ONLY = {"FakeBackend", "sdk_error"}


def load_stubs() -> ModuleType:
    """The stubs, imported: they are Python, with ``...`` for the code."""
    folder = Path(pattie.__file__).parent / "_native"
    finder = FileFinder(str(folder), (SourceFileLoader, [".pyi"]))
    sys.path_importer_cache[str(folder)] = finder
    loader = SourceFileLoader("stubs", str(folder / "__init__.pyi"))
    spec = spec_from_loader("stubs", loader, is_package=True)
    assert spec is not None
    stubs = sys.modules["stubs"] = module_from_spec(spec)
    writes, sys.dont_write_bytecode = sys.dont_write_bytecode, True
    try:
        loader.exec_module(stubs)
    finally:
        sys.dont_write_bytecode = writes
    return stubs


def own_names(module: ModuleType, prefix: str) -> dict[str, object]:
    """What `module` defines itself, not the modules and typing names in it."""
    return {
        name: value
        for name, value in vars(module).items()
        if not name.startswith("_") and str(getattr(value, "__module__", "")).startswith(prefix)
    }


STUBS = own_names(load_stubs(), "stubs.")


def parameters(function: object) -> list[tuple[str, object, object]]:
    """Each one's name, how it's passed and its default; `self` left out."""
    assert callable(function)
    found = inspect.signature(function).parameters.values()
    return [(p.name, p.kind, p.default) for p in found if p.name != "self"]


def members(cls: type) -> dict[str, object]:
    # AudioFormat.DEVICE is only an annotation in the stub.
    names = [*vars(cls), *getattr(cls, "__annotations__", {})]
    return {name: vars(cls).get(name) for name in names if not name.startswith("_")}


def test_the_stubs_have_every_name_the_module_has_and_no_other() -> None:
    # A name for type checkers alone starts with an underscore: no app imports it.
    assert STUBS.keys() == {name for name in vars(_native) if not name.startswith("_")}
    assert STUBS.keys() - TEST_ONLY == set(pattie.__all__)


@pytest.mark.parametrize("name", sorted(STUBS.keys() - TEST_ONLY))
def test_a_stub_says_what_the_compiled_module_has(name: str) -> None:
    stub, native = STUBS[name], getattr(_native, name)

    # An editor shows the stub's docs, help() the module's.
    assert inspect.getdoc(stub) == inspect.getdoc(native)
    if not isinstance(stub, type):
        assert parameters(stub) == parameters(native)
        return
    assert [base.__name__ for base in stub.__bases__] == [b.__name__ for b in native.__bases__]
    if issubclass(native, Exception):
        return
    if "__new__" in vars(stub):
        assert parameters(stub) == parameters(native)
    # Equality without a hash makes a class unhashable, and the stub has to say so.
    assert ("__hash__" in getattr(stub, "__annotations__", {})) == (native.__hash__ is None)
    assert members(stub).keys() == members(native).keys()
    for member, value in members(stub).items():
        compiled = getattr(native, member)
        if value is None:
            continue
        assert isinstance(value, property) == inspect.isgetsetdescriptor(compiled), member
        assert inspect.getdoc(value) == inspect.getdoc(compiled), member
        assert inspect.getdoc(value), f"{member} has no docstring"
        if not isinstance(value, property):
            assert parameters(value) == parameters(compiled), member


def test_the_stubs_dunder_methods_exist() -> None:
    for name, stub in STUBS.items():
        for member in vars(stub).keys() & {"__enter__", "__exit__", "__iter__", "__next__"}:
            assert hasattr(getattr(_native, name), member), f"{name}.{member}"
