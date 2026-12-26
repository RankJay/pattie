"""What is written after a write that was cut short is new audio, from its first byte.
Where a write wasn't cut short, a frame split between two writes is joined."""

import _thread
import array
import asyncio
import threading
from collections.abc import Callable

import pytest
from system_side import as_floats

from pattie import AlreadyTaken, AudioFormat, AudioLost, Converter, Microphone, _testing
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


def play_all(backend: _testing.FakeBackend, mic: Microphone) -> list[float]:
    """Plays the system's part until nothing written is left."""
    heard: list[float] = []
    while waiting := mic.stats.buffered_frames:
        heard += as_floats(backend.system_read(mic.id, waiting) or b"")
    return heard


def times_out(mic: Microphone, audio: bytes) -> None:
    mic.write(audio, timeout=0.02)


def is_interrupted(mic: Microphone, audio: bytes) -> None:
    """Ctrl+C, while nobody records."""
    ctrl_c = threading.Timer(0.05, _thread.interrupt_main)
    ctrl_c.start()
    with pytest.raises(KeyboardInterrupt):
        mic.write(audio, timeout=5)


@pytest.mark.parametrize("source", FORMATS, ids=repr)
@pytest.mark.parametrize("cut_short", [times_out, is_interrupted])
def test_the_write_after_one_cut_short_starts_clean(
    backend: _testing.FakeBackend,
    cut_short: Callable[[Microphone, bytes], None],
    source: AudioFormat,
) -> None:
    new = reply(source, 0.01)

    with Microphone("Agent Mic", format=source, _backend=backend) as mic:
        cut_short(mic, reply(source, 1)[:-1])
        play_all(backend, mic)
        mic.write(new)
        heard = play_all(backend, mic)

    assert heard == as_floats(Converter(source, AudioFormat.DEVICE).convert(new))


def test_what_a_timed_out_write_left_can_be_sent_again(backend: _testing.FakeBackend) -> None:
    """From the first frame that didn't go in, over and over."""
    audio = reply(PCM16, 0.2)[:-1]
    heard: list[float] = []

    with Microphone("Agent Mic", format=PCM16, _backend=backend) as mic:
        written = 0
        while written < len(audio) // 2:
            written += mic.write(audio[written * 2 :], timeout=0.01)
            heard += play_all(backend, mic)

    assert heard == [1_000 / 32_768] * 9_599


def test_a_write_that_went_in_whole_is_joined_to_the_next(backend: _testing.FakeBackend) -> None:
    """With a timeout too, even one that has run out."""
    audio = reply(PCM16, 0.01)

    with Microphone("Agent Mic", format=PCM16, _backend=backend) as mic:
        assert mic.write(audio[:101], timeout=0) == 50
        assert mic.write(audio[101:]) == 430
        assert play_all(backend, mic) == [1_000 / 32_768] * 480


@pytest.mark.parametrize("strict", [False, True])
def test_a_relay_that_overflows_goes_on_with_its_next_byte(
    backend: _testing.FakeBackend, strict: bool
) -> None:
    """write_nowait() drops frames, but its stream goes on: a split one is joined."""
    audio = reply(PCM16, 1)

    with Microphone("Agent Mic", format=PCM16, strict=strict, _backend=backend) as mic:
        try:
            mic.write_nowait(audio[:-1])
        except AudioLost:
            assert strict
        play_all(backend, mic)
        mic.write(audio[-1:] + audio[:960])
        assert play_all(backend, mic) == [1_000 / 32_768] * 481


@pytest.mark.parametrize("call", ["write", "write_nowait"])
def test_a_refused_write_leaves_nothing(backend: _testing.FakeBackend, call: str) -> None:
    audio = reply(PCM16, 0.01)

    with Microphone("Agent Mic", format=PCM16, _backend=backend) as mic:
        with mic.playout(), pytest.raises(AlreadyTaken):
            getattr(mic, call)(audio[:1])
        play_all(backend, mic)  # the playout's silence
        mic.write(audio)
        assert play_all(backend, mic) == [1_000 / 32_768] * 480


def test_a_write_of_no_audio_leaves_the_writer_free(backend: _testing.FakeBackend) -> None:
    with Microphone("Agent Mic", format=PCM16, _backend=backend) as mic:
        with pytest.raises(TypeError):
            mic.write("hello")  # ty: ignore[invalid-argument-type]
        mic.playout().close()


@pytest.mark.parametrize("nowait", [False, True])
def test_a_refused_async_write_leaves_nothing(backend: _testing.FakeBackend, nowait: bool) -> None:
    audio = reply(PCM16, 0.01)

    async def main() -> list[float]:
        async with (
            asyncio.timeout(10),
            AsyncMicrophone("Agent Mic", format=PCM16, _backend=backend) as mic,
        ):
            playout = mic.playout()
            if nowait:
                with pytest.raises(AlreadyTaken):
                    mic.write_nowait(audio[:3])
            else:
                with pytest.raises(AlreadyTaken):
                    await mic.write(audio[:3])
            playout.close()
            backend.system_read(mic.id, mic.stats.buffered_frames)  # its silence
            await mic.write(audio)
            return as_floats(backend.system_read(mic.id, 480) or b"")

    assert asyncio.run(main()) == [1_000 / 32_768] * 480
