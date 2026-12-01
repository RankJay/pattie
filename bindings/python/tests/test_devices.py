"""Creating and closing Devices, and how SDK errors reach Python."""

import sys

import pytest

import pattie
from pattie import _testing


def test_a_microphone_gets_an_id_and_with_closes_it(backend: _testing.FakeBackend) -> None:
    with pattie.Microphone("Agent Mic", _backend=backend) as mic:
        first_id = mic.id
        assert not mic.closed

    assert mic.closed
    # The name is free again once the first one is closed.
    with pattie.Microphone("Agent Mic", _backend=backend) as again:
        assert again.id != first_id


def test_a_duplicate_name_raises_duplicate_name(backend: _testing.FakeBackend) -> None:
    with (
        pattie.Microphone("Agent Mic", _backend=backend),
        pytest.raises(pattie.DuplicateName),
    ):
        pattie.Microphone("Agent Mic", _backend=backend)


def test_a_thirty_third_microphone_raises_too_many_devices_and_says_the_limit(
    backend: _testing.FakeBackend,
) -> None:
    # 32 is the limit ADR 0030 sets, written out so a wrong limit fails here.
    mics = [pattie.Microphone(f"Mic {n}", _backend=backend) for n in range(1, 33)]
    try:
        with pytest.raises(pattie.TooManyDevices, match="at most 32 at a time"):
            pattie.Microphone("Mic 33", _backend=backend)
    finally:
        for mic in mics:
            mic.close()


def test_every_sdk_error_is_a_pattie_error(backend: _testing.FakeBackend) -> None:
    with pytest.raises(pattie.Error) as raised:
        pattie.Microphone("", _backend=backend)

    assert isinstance(raised.value, pattie.BadName)


def test_a_speaker_and_a_microphone_may_share_a_name(backend: _testing.FakeBackend) -> None:
    with (
        pattie.Microphone("Agent", _backend=backend) as mic,
        pattie.Speaker("Agent", _backend=backend) as speaker,
    ):
        assert mic.id != speaker.id


def test_using_a_closed_device_raises_value_error(backend: _testing.FakeBackend) -> None:
    mic = pattie.Microphone("Agent Mic", _backend=backend)
    mic.close()
    mic.close()  # closing twice is fine

    with pytest.raises(ValueError, match="closed"):
        mic.write(b"\x00" * 4)


@pytest.mark.skipif(sys.platform != "win32", reason="needs Windows without the driver")
def test_without_the_driver_the_error_says_how_to_install_it() -> None:
    with pytest.raises(pattie.DriverNotInstalled, match="pattie-cli install"):
        pattie.Microphone("Agent Mic")
