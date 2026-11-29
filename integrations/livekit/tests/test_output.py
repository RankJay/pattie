"""The output side, driven as LiveKit drives an AudioOutput: what the agent says is
what a recording of Agent Mic hears, and each segment reports how much was heard."""

import asyncio
import time

from conftest import SystemPull, frames
from livekit.plugins import pattie as lk_pattie
from pattie import _testing

DEVICE_RATE = 48_000


def loud(samples: list[float]) -> int:
    return sum(1 for s in samples if s > 0.4)


async def test_a_segment_is_heard_on_the_microphone_and_reports_its_length(
    backend: _testing.FakeBackend,
) -> None:
    io = lk_pattie.DeviceIO(_backend=backend)
    out = io.output
    recording = SystemPull(backend, io.microphone.id)
    try:
        began = time.monotonic()
        for frame in frames(0.5, 0.5):  # LiveKit pushes faster than real time
            await out.capture_frame(frame)
        out.flush()
        took = time.monotonic() - began
        finished = await asyncio.wait_for(out.wait_for_playout(), 3)
        await asyncio.sleep(0.2)
    finally:
        heard = recording.stop()
        await io.aclose()

    assert took < 0.1, took
    assert not finished.interrupted
    assert abs(finished.playback_position - 0.5) < 0.05, finished.playback_position
    assert abs(loud(heard) - 24_000) < 1_500, loud(heard)


async def test_clear_buffer_stops_the_agent_and_reports_how_much_was_heard(
    backend: _testing.FakeBackend,
) -> None:
    io = lk_pattie.DeviceIO(_backend=backend)
    out = io.output
    recording = SystemPull(backend, io.microphone.id)
    try:
        for frame in frames(0.5, 2.0):  # a 2 s reply...
            await out.capture_frame(frame)
        await asyncio.sleep(0.3)
        began = time.monotonic()
        out.clear_buffer()  # ...talked over 0.3 s in
        took = time.monotonic() - began
        finished = await asyncio.wait_for(out.wait_for_playout(), 3)
        await asyncio.sleep(0.4)
    finally:
        heard = recording.stop()
        await io.aclose()

    assert took < 0.05, took
    assert finished.interrupted
    assert 0.15 < finished.playback_position < 0.6, finished.playback_position
    seconds = loud(heard) / DEVICE_RATE
    assert 0.15 < seconds < 0.6, seconds


async def test_after_a_clear_the_next_segment_plays_in_full(backend: _testing.FakeBackend) -> None:
    io = lk_pattie.DeviceIO(_backend=backend)
    out = io.output
    recording = SystemPull(backend, io.microphone.id)
    try:
        for frame in frames(0.5, 2.0):
            await out.capture_frame(frame)
        await asyncio.sleep(0.2)
        out.clear_buffer()
        await asyncio.wait_for(out.wait_for_playout(), 3)
        before = loud(list(recording.taken))
        for frame in frames(0.5, 0.5):
            await out.capture_frame(frame)
        out.flush()
        finished = await asyncio.wait_for(out.wait_for_playout(), 3)
        await asyncio.sleep(0.2)
    finally:
        heard = recording.stop()
        await io.aclose()

    assert not finished.interrupted
    assert abs(finished.playback_position - 0.5) < 0.05, finished.playback_position
    assert abs(loud(heard) - before - 24_000) < 2_400, loud(heard) - before


async def test_pause_stops_the_voice_and_resume_continues_where_it_stopped(
    backend: _testing.FakeBackend,
) -> None:
    io = lk_pattie.DeviceIO(_backend=backend)
    out = io.output
    assert out.can_pause
    recording = SystemPull(backend, io.microphone.id)
    try:
        for frame in frames(0.5, 1.0):  # a 1 s reply
            await out.capture_frame(frame)
        out.flush()
        await asyncio.sleep(0.3)
        out.pause()  # someone coughed...
        await asyncio.sleep(0.1)
        at_pause = loud(list(recording.taken))
        await asyncio.sleep(0.5)
        during_pause = loud(list(recording.taken)) - at_pause
        out.resume()  # ...and said nothing: carry on
        finished = await asyncio.wait_for(out.wait_for_playout(), 3)
        await asyncio.sleep(0.2)
    finally:
        heard = recording.stop()
        await io.aclose()

    # Silent while paused (a 10 ms packet of slack).
    assert during_pause < 500, during_pause
    # The whole second was heard once: none lost at the cut, none repeated. Tighter than
    # the Device's lead (960 frames here, 2,048 on Linux), which once played twice.
    assert abs(loud(heard) - 48_000) < 500, loud(heard)
    assert not finished.interrupted
    assert abs(finished.playback_position - 1.0) < 0.05, finished.playback_position


async def test_while_paused_new_audio_waits_and_a_flush_stays_open_until_resumed(
    backend: _testing.FakeBackend,
) -> None:
    io = lk_pattie.DeviceIO(_backend=backend)
    out = io.output
    recording = SystemPull(backend, io.microphone.id)
    try:
        for frame in frames(0.5, 0.5):
            await out.capture_frame(frame)
        await asyncio.sleep(0.2)
        out.pause()
        for frame in frames(0.5, 0.5):  # the TTS keeps going meanwhile
            await out.capture_frame(frame)
        out.flush()
        await asyncio.sleep(0.4)
        quiet = not any(s > 0.4 for s in recording.taken[-4_800:])  # the last 0.1 s
        not_finished_yet = out._pending_playback_count == 1
        out.resume()
        finished = await asyncio.wait_for(out.wait_for_playout(), 3)
        await asyncio.sleep(0.2)
    finally:
        heard = recording.stop()
        await io.aclose()

    assert quiet, "audio captured while paused was played"
    assert not_finished_yet, "a paused segment finished before it was resumed"
    assert not finished.interrupted
    assert abs(finished.playback_position - 1.0) < 0.05, finished.playback_position
    assert abs(loud(heard) - 48_000) < 500, loud(heard)  # none of the lead played twice


async def test_a_clear_while_paused_reports_what_was_heard_before_the_pause(
    backend: _testing.FakeBackend,
) -> None:
    io = lk_pattie.DeviceIO(_backend=backend)
    out = io.output
    recording = SystemPull(backend, io.microphone.id)
    try:
        for frame in frames(0.5, 2.0):
            await out.capture_frame(frame)
        out.flush()
        await asyncio.sleep(0.3)
        out.pause()
        await asyncio.sleep(0.3)
        out.clear_buffer()  # it was a real interruption after all
        finished = await asyncio.wait_for(out.wait_for_playout(), 3)
        out.resume()  # LiveKit won't, but a stray resume must not replay anything
        await asyncio.sleep(0.4)
    finally:
        heard = recording.stop()
        await io.aclose()

    assert finished.interrupted
    assert 0.15 < finished.playback_position < 0.5, finished.playback_position
    seconds = loud(heard) / DEVICE_RATE
    assert abs(seconds - finished.playback_position) < 0.05, (seconds, finished)
