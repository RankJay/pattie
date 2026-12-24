"""Interruptions that don't come at a convenient moment: after the TTS stalled, before
the reply's first frame, while the app is busy, or as the Devices close."""

import asyncio
import threading
from concurrent.futures import ThreadPoolExecutor

import pytest
from conftest import SystemPull, frames
from livekit.plugins import pattie as lk_pattie
from pattie import _testing


def loud(samples: list[float]) -> int:
    return sum(1 for s in samples if s > 0.4)


async def test_a_clear_after_the_tts_stalled_reports_the_whole_segment(
    backend: _testing.FakeBackend,
) -> None:
    io = lk_pattie.DeviceIO(_backend=backend)
    out = io.output
    recording = SystemPull(backend, io.microphone.id)
    try:
        for frame in frames(0.5, 0.3):
            await out.capture_frame(frame)
        await asyncio.sleep(0.6)  # all of it played, and the TTS sends nothing
        for frame in frames(0.5, 0.5):  # the same segment goes on
            await out.capture_frame(frame)
        await asyncio.sleep(0.2)
        out.clear_buffer()
        finished = await asyncio.wait_for(out.wait_for_playout(), 3)
        await asyncio.sleep(0.2)
    finally:
        heard = loud(recording.stop()) / 48_000
        await io.aclose()

    # It used to report only what followed the stall: 0.2 s of the 0.5 s heard.
    assert heard > 0.4, heard
    assert abs(finished.playback_position - heard) < 0.03, (finished, heard)


async def test_a_pause_before_the_first_frame_holds_the_reply(
    backend: _testing.FakeBackend,
) -> None:
    io = lk_pattie.DeviceIO(_backend=backend)
    out = io.output
    recording = SystemPull(backend, io.microphone.id)
    started: list[object] = []
    out.on("playback_started", started.append)
    try:
        out.pause()  # someone is talking already, so LiveKit pauses first
        for frame in frames(0.5, 0.5):
            await out.capture_frame(frame)
        out.flush()
        await asyncio.sleep(0.4)
        while_paused = (loud(list(recording.taken)), len(started))
        out.resume()  # they stopped
        finished = await asyncio.wait_for(out.wait_for_playout(), 3)
        await asyncio.sleep(0.1)
    finally:
        heard = loud(recording.stop())
        await io.aclose()

    assert while_paused == (0, 0), "the agent talked over someone"
    assert len(started) == 1
    assert not finished.interrupted
    assert abs(finished.playback_position - 0.5) < 0.01, finished.playback_position
    assert abs(heard - 24_000) < 500, heard


async def test_a_reply_held_from_the_start_and_then_cleared_was_never_heard(
    backend: _testing.FakeBackend,
) -> None:
    io = lk_pattie.DeviceIO(_backend=backend)
    out = io.output
    started: list[object] = []
    out.on("playback_started", started.append)
    try:
        out.pause()
        for frame in frames(0.5, 0.5):
            await out.capture_frame(frame)
        out.clear_buffer()
        finished = await asyncio.wait_for(out.wait_for_playout(), 3)
    finally:
        await io.aclose()

    # LiveKit then leaves the reply out of the chat history: nobody heard it.
    assert finished.interrupted
    assert finished.playback_position == 0
    assert not started


async def test_a_busy_thread_pool_doesnt_keep_a_segment_or_the_devices_open(
    backend: _testing.FakeBackend,
) -> None:
    """The app's own blocking work fills its default thread pool: the segment still
    finishes (LiveKit waits for that before the next reply), and aclose() closes."""
    loop = asyncio.get_running_loop()
    pool = ThreadPoolExecutor(max_workers=2)
    loop.set_default_executor(pool)
    release = threading.Event()
    blockers = [loop.run_in_executor(None, release.wait) for _ in range(4)]
    io = lk_pattie.DeviceIO(_backend=backend)
    recording = SystemPull(backend, io.microphone.id)
    try:
        for frame in frames(0.5, 0.2):
            await io.output.capture_frame(frame)
        io.output.flush()
        finished = await asyncio.wait_for(io.output.wait_for_playout(), 2)
        await asyncio.wait_for(io.aclose(), 2)
    finally:
        release.set()
        await asyncio.gather(*blockers)
        recording.stop()
        pool.shutdown()

    assert not finished.interrupted
    assert io.microphone.closed
    assert io.speaker.closed


async def test_closing_while_the_agent_talks_reports_the_segment_as_interrupted(
    backend: _testing.FakeBackend,
) -> None:
    io = lk_pattie.DeviceIO(_backend=backend)
    out = io.output
    recording = SystemPull(backend, io.microphone.id)
    try:
        for frame in frames(0.5, 1.0):
            await out.capture_frame(frame)
        out.flush()
        waiting = asyncio.create_task(out.wait_for_playout())
        await asyncio.sleep(0.3)
        await io.aclose()
        finished = await asyncio.wait_for(waiting, 2)  # it used to wait forever
    finally:
        recording.stop()

    assert finished.interrupted
    assert 0.15 < finished.playback_position < 0.6, finished.playback_position
    # A session closed after its Devices still clears, pauses and resumes: harmless.
    out.clear_buffer()
    out.pause()
    out.resume()
    out.flush()
    with pytest.raises(ValueError, match="closed"):
        await out.capture_frame(frames(0.5, 0.01)[0])
    assert out._pending_playback_count == 0  # nothing left for anyone to wait for
    await io.aclose()  # closing twice is fine
