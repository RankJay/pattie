"""What is written after a cancelled AsyncMicrophone.write is new audio, from its first
byte: no part of a frame, or of a sample, left from before turns it into noise."""

import array
import asyncio
import gc
import weakref
from collections.abc import Callable, Coroutine

import pytest
from system_side import as_floats

from pattie import AudioFormat, Converter, _testing
from pattie.aio import AsyncMicrophone

PCM16 = AudioFormat(48_000, "pcm16")
FORMATS = [
    PCM16,
    AudioFormat(24_000, "pcm16"),
    AudioFormat(44_100, "pcm16", channels=2),
    AudioFormat(48_000, "f32"),
]


def reply(source: AudioFormat, seconds: float) -> bytes:
    """Samples of 1000, in either encoding."""
    count = round(source.rate * seconds) * source.channels
    if source.encoding == "f32":
        return array.array("f", [1_000 / 32_768] * count).tobytes()
    return array.array("h", [1_000] * count).tobytes()


async def play_until(
    backend: _testing.FakeBackend, mic: AsyncMicrophone, done: Callable[[], bool]
) -> None:
    """Plays the system's part until ``done()`` and nothing written is left."""
    async with asyncio.timeout(10):
        while not done() or mic.stats.buffered_frames:
            backend.system_read(mic.id, 960)
            await asyncio.sleep(0.001)


async def give_up(
    backend: _testing.FakeBackend, mic: AsyncMicrophone, *writes: asyncio.Task[int]
) -> None:
    """Cancels ``writes``, and plays what was still going in."""
    for write in writes:
        write.cancel()
    await asyncio.wait(writes)
    assert all(write.cancelled() for write in writes)
    await asyncio.sleep(0.15)  # past the end of a wait in its thread
    await play_until(backend, mic, lambda: True)


def run(
    backend: _testing.FakeBackend,
    source: AudioFormat,
    before: Callable[[AsyncMicrophone], Coroutine[None, None, None]],
    *,
    nowait: bool = False,
) -> None:
    """Checks that a new reply after ``before`` is heard as on a new microphone."""
    new = reply(source, 0.01)

    async def main() -> bytes:
        async with AsyncMicrophone("Agent Mic", format=source, _backend=backend) as mic:
            await before(mic)
            written = mic.write_nowait(new) if nowait else await mic.write(new)
            return backend.system_read(mic.id, written) or b""

    expected = Converter(source, AudioFormat.DEVICE).convert(new)
    assert as_floats(asyncio.run(main())) == as_floats(expected)


@pytest.mark.parametrize("nowait", [False, True])
@pytest.mark.parametrize("source", FORMATS, ids=repr)
@pytest.mark.parametrize(("first", "cut"), [(1, 0), (0, 1), (1, 2)])
def test_the_write_after_a_cancelled_one_starts_clean(
    backend: _testing.FakeBackend, source: AudioFormat, first: int, cut: int, nowait: bool
) -> None:
    """Wherever the frames were cut: before the cancelled write, in it, or both."""
    long = reply(source, 1)

    async def before(mic: AsyncMicrophone) -> None:
        await mic.write(long[:first])
        write = asyncio.create_task(mic.write(long[first : len(long) - cut]))
        await asyncio.sleep(0.02)
        await give_up(backend, mic, write)

    run(backend, source, before, nowait=nowait)


@pytest.mark.parametrize("nowait", [False, True])
def test_a_write_cancelled_once_all_of_it_is_in_counts_too(
    backend: _testing.FakeBackend, nowait: bool
) -> None:
    """It never had to wait, and was cancelled as it gave the other tasks their turn."""

    async def before(mic: AsyncMicrophone) -> None:
        write = asyncio.create_task(mic.write(reply(PCM16, 0.01)[:-1]))
        await asyncio.sleep(0)
        assert mic.stats.buffered_frames == 479
        await give_up(backend, mic, write)

    run(backend, PCM16, before, nowait=nowait)


@pytest.mark.parametrize("nowait", [False, True])
def test_a_write_cancelled_before_its_turn_counts_too(
    backend: _testing.FakeBackend, nowait: bool
) -> None:
    """The one before it ended mid-sample, and the rest of that sample never comes."""
    long = reply(PCM16, 0.5)

    async def before(mic: AsyncMicrophone) -> None:
        first = asyncio.create_task(mic.write(long[:-1]))
        second = asyncio.create_task(mic.write(long[-1:]))
        await asyncio.sleep(0.02)
        second.cancel()
        await play_until(backend, mic, first.done)
        assert await first == 23_999

    run(backend, PCM16, before, nowait=nowait)


def test_a_cancelled_write_changes_nothing_for_those_before_it(
    backend: _testing.FakeBackend,
) -> None:
    """A sample cut between two writes is still joined when a later write, or a wait
    for playout, is given up on meanwhile."""
    long = reply(PCM16, 0.5)
    heard: list[float] = []

    async def main() -> None:
        async with AsyncMicrophone("Agent Mic", format=PCM16, _backend=backend) as mic:
            first = asyncio.create_task(mic.write(long[:-961]))
            playout = asyncio.create_task(mic.wait_for_playout())
            second = asyncio.create_task(mic.write(long[-961:]))
            third = asyncio.create_task(mic.write(long))
            await asyncio.sleep(0.02)
            playout.cancel()
            third.cancel()
            async with asyncio.timeout(10):
                while not second.done() or mic.stats.buffered_frames:
                    heard.extend(as_floats(backend.system_read(mic.id, 960) or b""))
                    await asyncio.sleep(0.001)
            assert await first + await second == 24_000

    asyncio.run(main())

    assert [sample for sample in heard if sample] == [1_000 / 32_768] * 24_000


def test_writes_cancelled_at_once_start_clean_once(
    backend: _testing.FakeBackend, monkeypatch: pytest.MonkeyPatch
) -> None:
    """A task per chunk, all given up on when someone talks over the agent. Starting
    clean for each of them would hold up the event loop."""
    long = reply(PCM16, 1)
    made: list[AudioFormat] = []

    def counting(source: AudioFormat, target: AudioFormat) -> Converter:
        made.append(source)
        return Converter(source, target)

    monkeypatch.setattr("pattie.aio.microphone.Converter", counting)

    async def before(mic: AsyncMicrophone) -> None:
        chunks = [long[start : start + 19_199] for start in range(0, len(long), 19_199)]
        writes = [asyncio.create_task(mic.write(chunk)) for chunk in chunks]
        await asyncio.sleep(0.02)
        await give_up(backend, mic, *writes)

    run(backend, PCM16, before)
    assert len(made) == 2  # the microphone's first, and one after the cancels


def test_a_microphone_nobody_holds_is_gone_at_once(backend: _testing.FakeBackend) -> None:
    """Not whenever Python next looks for objects that hold each other."""
    gc.disable()
    try:
        gone = weakref.ref(AsyncMicrophone("Agent Mic", _backend=backend))
        assert gone() is None
    finally:
        gc.enable()
