"""A real LiveKit AgentSession, standalone (no room, no job, no LiveKit server), on
DeviceIO. session.say() with ready-made audio needs no STT, LLM or TTS, so this checks
LiveKit's own use of the output: segments, playout and interruptions."""

import asyncio
from collections.abc import AsyncIterator

from conftest import SystemPull, frames
from livekit import rtc
from livekit.agents import Agent, AgentSession
from livekit.plugins import pattie as lk_pattie
from pattie import _testing


async def audio(seconds: float) -> AsyncIterator[rtc.AudioFrame]:
    for frame in frames(0.5, seconds):
        yield frame


def loud(samples: list[float]) -> int:
    return sum(1 for s in samples if s > 0.4)


async def test_what_the_session_says_is_heard_on_agent_mic(
    backend: _testing.FakeBackend,
) -> None:
    io = lk_pattie.DeviceIO(_backend=backend)
    session = AgentSession()
    io.attach(session)
    recording = SystemPull(backend, io.microphone.id)
    try:
        await session.start(Agent(instructions="test"))
        handle = session.say("Hello from Pattie.", audio=audio(0.5))
        await asyncio.wait_for(handle.wait_for_playout(), 5)
        await asyncio.sleep(0.2)
    finally:
        heard = recording.stop()
        await session.aclose()

    assert not handle.interrupted
    assert abs(loud(heard) - 24_000) < 1_500, loud(heard)
    # attach() closes the Devices with the session.
    assert io.microphone.closed
    assert io.speaker.closed


async def test_interrupting_the_session_cuts_the_agent_off(
    backend: _testing.FakeBackend,
) -> None:
    io = lk_pattie.DeviceIO(_backend=backend)
    session = AgentSession()
    io.attach(session)
    recording = SystemPull(backend, io.microphone.id)
    try:
        await session.start(Agent(instructions="test"))
        handle = session.say("A long story.", audio=audio(3.0))
        await asyncio.sleep(0.6)
        await session.interrupt()
        await asyncio.wait_for(handle.wait_for_playout(), 5)
        await asyncio.sleep(0.3)
    finally:
        heard = recording.stop()
        await session.aclose()

    assert handle.interrupted
    seconds = loud(heard) / 48_000
    assert 0.2 < seconds < 1.0, seconds
