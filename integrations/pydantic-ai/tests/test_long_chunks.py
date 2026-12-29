"""A model that sends much of its reply as one chunk: the player converts and writes it a
piece at a time, off the event loop, and the listeners hear the same samples."""

import asyncio
import random
import threading
import time
from collections.abc import AsyncIterator, Buffer
from typing import cast

import pattie
import pytest
from conftest import pcm16
from pattie import _testing
from pydantic_ai.realtime import RealtimeSession

from pydantic_ai_pattie import PattieRealtimeAudio

MODEL = pattie.AudioFormat(24_000, "pcm16")
DEVICE = pattie.AudioFormat(48_000, "f32")
TAKES = 2_400  # frames the listeners take in one 50 ms wait


class FakeMicrophone:
    """Agent Mic with listeners that take 50 ms of each write, at once or `slowly`."""

    closed = False

    def __init__(self, slowly: bool = False) -> None:
        self.heard = b""
        self.offered: list[int] = []
        self.threads: set[int] = set()
        self._slowly = slowly

    def write(self, data: bytes | memoryview, timeout: float) -> int:
        self.offered.append(len(data))
        self.threads.add(threading.get_ident())
        if self._slowly:
            time.sleep(timeout)
        taken = bytes(data[: TAKES * DEVICE.frame_bytes])
        self.heard += taken
        return len(taken) // DEVICE.frame_bytes


class WatchedConverter:
    """The model's voice for the Device; notes how much each call converts, and where."""

    def __init__(self) -> None:
        self._converter = pattie.Converter(MODEL, DEVICE)
        self.converted: list[int] = []
        self.threads: set[int] = set()

    def convert(self, data: Buffer) -> bytes:
        self.converted.append(memoryview(data).nbytes)
        self.threads.add(threading.get_ident())
        return self._converter.convert(data)


class ModelVoice:
    """The model's voice, in these chunks; notes what was heard when each was asked for."""

    audio_output_sample_rate = MODEL.rate

    def __init__(self, mic: FakeMicrophone, chunks: list[bytes]) -> None:
        self._mic = mic
        self._chunks = chunks
        self.heard_when_asked: list[int] = []

    async def stream_audio(self) -> AsyncIterator[bytes]:
        for chunk in self._chunks:
            self.heard_when_asked.append(len(self._mic.heard))
            yield chunk
        self.heard_when_asked.append(len(self._mic.heard))


def player(
    monkeypatch: pytest.MonkeyPatch, backend: _testing.FakeBackend, mic: FakeMicrophone
) -> PattieRealtimeAudio:
    audio = PattieRealtimeAudio(_backend=backend)
    monkeypatch.setattr(audio, "microphone", mic)
    return audio


async def test_a_long_chunk_is_converted_and_written_in_pieces_off_the_loop(
    monkeypatch: pytest.MonkeyPatch, backend: _testing.FakeBackend
) -> None:
    noise = random.Random(4).randbytes(20 * MODEL.rate * MODEL.frame_bytes)
    whole = pattie.Converter(MODEL, DEVICE).convert(noise)
    converter = WatchedConverter()
    monkeypatch.setattr(pattie, "Converter", lambda *_formats: converter)
    mic = FakeMicrophone()
    session = ModelVoice(mic, [noise])

    await player(monkeypatch, backend, mic)._play(cast("RealtimeSession", session))

    # The same samples as converting the 20 s at once...
    assert mic.heard == whole
    # ...but never more than 0.2 s on its way: each wait used to copy all that was left.
    assert max(mic.offered) <= DEVICE.rate // 5 * DEVICE.frame_bytes, max(mic.offered)
    assert max(converter.converted) <= MODEL.rate // 5 * MODEL.frame_bytes
    assert threading.get_ident() not in mic.threads | converter.threads


async def test_the_next_chunk_is_asked_for_once_all_of_the_last_is_written(
    monkeypatch: pytest.MonkeyPatch, backend: _testing.FakeBackend
) -> None:
    """Pydantic AI counts a chunk as played when the next one is asked for. Any size will
    do, one that ends mid-sample too."""
    sizes = [1, 0, 4_801, 9_600, 9_602, 48_001, 96_000, 3, 240_000]
    chunks = [random.Random(n).randbytes(n) for n in sizes]
    mic = FakeMicrophone()
    session = ModelVoice(mic, chunks)

    await player(monkeypatch, backend, mic)._play(cast("RealtimeSession", session))

    whole = pattie.Converter(MODEL, DEVICE)
    expected = [b""]
    for chunk in chunks:
        expected.append(expected[-1] + whole.convert(chunk))
    assert mic.heard == expected[-1]
    assert session.heard_when_asked == [len(heard) for heard in expected]


async def test_cancelling_inside_a_long_chunk_stops_at_the_next_wait(
    monkeypatch: pytest.MonkeyPatch, backend: _testing.FakeBackend
) -> None:
    mic = FakeMicrophone(slowly=True)
    session = ModelVoice(mic, [pcm16(0.5, 60 * MODEL.rate)])
    audio = player(monkeypatch, backend, mic)

    playing = asyncio.create_task(audio._play(cast("RealtimeSession", session)))
    async with asyncio.timeout(10):
        while len(mic.offered) < 6:  # noqa: ASYNC110 (a write has no event)
            await asyncio.sleep(0.01)
    playing.cancel()
    await asyncio.gather(playing, return_exceptions=True)
    at_cancel = len(mic.offered)
    await asyncio.sleep(0.4)

    assert len(mic.offered) <= at_cancel + 1, (at_cancel, len(mic.offered))
