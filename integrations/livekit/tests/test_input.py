"""The input side: what the meeting app plays to Agent Speaker reaches the session as
10 ms frames at 48 kHz, with silence while nothing plays."""

import array
import asyncio
import time
from collections.abc import AsyncIterable

from conftest import SystemPlay
from livekit import rtc
from livekit.agents import AgentSession
from livekit.plugins import pattie as lk_pattie
from pattie import _testing


async def collect(source: AsyncIterable[rtc.AudioFrame], seconds: float) -> list[rtc.AudioFrame]:
    got: list[rtc.AudioFrame] = []

    async def read() -> None:
        async for frame in source:
            got.append(frame)

    task = asyncio.create_task(read())
    await asyncio.sleep(seconds)
    task.cancel()
    return got


def samples(frames: list[rtc.AudioFrame]) -> list[int]:
    return array.array("h", b"".join(bytes(f.data) for f in frames)).tolist()


async def test_audio_played_to_the_speaker_reaches_the_session_in_10_ms_frames(
    backend: _testing.FakeBackend,
) -> None:
    io = lk_pattie.DeviceIO(_backend=backend)
    try:
        app = SystemPlay(backend, io.speaker.id, 0.5, seconds=0.5, delay=0.2)
        got = await collect(io.input, 1.0)
        app.join()
    finally:
        await io.aclose()

    assert got, "nothing reached the session"
    shapes = {(f.sample_rate, f.num_channels, f.samples_per_channel) for f in got}
    assert shapes == {(48_000, 1, 480)}, shapes
    loud = [s for s in samples(got) if s > 15_000]
    assert abs(len(loud) - 24_000) < 1_000, len(loud)


async def test_while_nothing_plays_the_session_hears_silence(
    backend: _testing.FakeBackend,
) -> None:
    io = lk_pattie.DeviceIO(_backend=backend)
    try:
        got = await collect(io.input, 1.0)
    finally:
        await io.aclose()

    # Voice activity detection needs the quiet after a turn to know it ended.
    seconds = len(got) * 0.01
    assert 0.7 < seconds < 1.2, seconds
    assert not any(samples(got))


async def test_muting_the_session_drops_what_the_meeting_plays_meanwhile(
    backend: _testing.FakeBackend,
) -> None:
    io = lk_pattie.DeviceIO(_backend=backend)
    session = AgentSession()
    io.attach(session)
    try:
        await collect(io.input, 0.1)  # the session was listening
        session.input.set_audio_enabled(False)
        app = SystemPlay(backend, io.speaker.id, 0.5, seconds=0.3)
        muted = await collect(io.input, 0.5)
        app.join()
        session.input.set_audio_enabled(True)
        began = time.monotonic()
        after = await collect(io.input, 0.3)
        took = time.monotonic() - began
    finally:
        await io.aclose()

    assert not muted, f"{len(muted)} frames reached a muted session"
    # And no backlog of what was said meanwhile once it listens again: live, and quiet.
    assert 0.1 < len(after) * 0.01 < took + 0.05, len(after)
    assert not any(samples(after))
