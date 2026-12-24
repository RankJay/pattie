"""PattieRealtimeAudio with a real Pydantic AI RealtimeSession, against a local stand-in
OpenAI Realtime server: the model's voice on Agent Mic, the meeting through Agent
Speaker, and barge-in trimmed at what was heard."""

import array
import asyncio
import time

from conftest import SystemPlay, SystemPull, pcm16, realtime_model
from pattie import _testing
from pydantic_ai import Agent
from realtime_stub import RealtimeStub
from websockets.sync.server import ServerConnection

from pydantic_ai_pattie import PattieRealtimeAudio

MODEL_RATE = 24_000  # the OpenAI protocol's PCM rate, both ways
DEVICE_RATE = 48_000


def loud(samples: list[float]) -> int:
    return sum(1 for s in samples if s > 0.4)


async def test_the_models_voice_is_heard_on_agent_mic(backend: _testing.FakeBackend) -> None:
    def model(stub: RealtimeStub, ws: ServerConnection) -> None:
        time.sleep(0.3)
        stub.speak(ws, "resp_1", "item_1", pcm16(0.5, MODEL_RATE // 2))  # 0.5 s
        stub.finish(ws, "resp_1", "item_1")

    stub = RealtimeStub(model)
    audio = PattieRealtimeAudio(_backend=backend)
    recording = SystemPull(backend, audio.microphone.id)
    try:
        session_cm = Agent(instructions="test").realtime(realtime_model(stub.base_url))
        async with session_cm.session(handle_barge_in=True) as session:
            running = asyncio.create_task(audio.run(session))
            await asyncio.sleep(1.4)
            running.cancel()
    finally:
        heard = recording.stop()
        await audio.aclose()
        stub.close()

    # The 0.5 s played once, at the right speed: 24,000 frames at 48 kHz.
    assert abs(loud(heard) - 24_000) < 1_500, loud(heard)


async def test_barge_in_is_trimmed_at_what_the_meeting_heard(
    backend: _testing.FakeBackend,
) -> None:
    def model(stub: RealtimeStub, ws: ServerConnection) -> None:
        time.sleep(0.3)
        stub.speak(ws, "resp_1", "item_1", pcm16(0.5, MODEL_RATE * 3))  # a 3 s reply...
        time.sleep(0.8)
        stub.speech_started(ws, "item_user_1", at_ms=1_100)  # ...talked over 0.8 s in

    stub = RealtimeStub(model)
    audio = PattieRealtimeAudio(_backend=backend)
    recording = SystemPull(backend, audio.microphone.id)
    try:
        session_cm = Agent(instructions="test").realtime(realtime_model(stub.base_url))
        async with session_cm.session(handle_barge_in=True) as session:
            running = asyncio.create_task(audio.run(session))
            await asyncio.sleep(2.5)
            running.cancel()
    finally:
        heard = recording.stop()
        await audio.aclose()
        stub.close()

    heard_s = loud(heard) / DEVICE_RATE
    assert 0.4 < heard_s < 1.3, heard_s  # cut off, not the full 3 s
    assert stub.truncations, "no conversation.item.truncate was sent"
    truncate = stub.truncations[0]
    assert truncate["item_id"] == "item_1"
    # The provider is told what the meeting really heard (within a chunk and Pattie's lead).
    assert abs(truncate["audio_end_ms"] / 1000 - heard_s) < 0.2, (truncate, heard_s)


async def until_heard(stub: RealtimeStub, loud_samples: int) -> None:
    """Waits (10 s at most) for the sound to reach the server: on a busy machine a chunk
    can take longer than any fixed pause."""
    for _ in range(100):
        if sum(1 for s in array.array("h", stub.input_audio) if s > 15_000) >= loud_samples:
            return
        await asyncio.sleep(0.1)


def quiet_model(_stub: RealtimeStub, _ws: ServerConnection) -> None:
    """A model that only listens."""


async def listen(backend: _testing.FakeBackend, input_rate: int | None) -> tuple[bytes, float]:
    """Runs a session for 1.2 s or so while another app plays 0.5 s to Agent Speaker;
    returns what reached the server, and how long the session ran."""
    stub = RealtimeStub(quiet_model)
    audio = PattieRealtimeAudio(_backend=backend)
    try:
        session_cm = Agent(instructions="test").realtime(
            realtime_model(stub.base_url, input_rate=input_rate)
        )
        async with session_cm.session() as session:
            began = time.monotonic()
            running = asyncio.create_task(audio.run(session))
            app = SystemPlay(backend, audio.speaker.id, 0.5, seconds=0.5, delay=0.3)
            await asyncio.sleep(1.2)
            app.join()
            await until_heard(stub, round(0.47 * (input_rate or MODEL_RATE)))
            running.cancel()
            ran = time.monotonic() - began
        return stub.input_audio, ran
    finally:
        await audio.aclose()
        stub.close()


async def test_what_the_meeting_plays_reaches_the_model_with_silence_around_it(
    backend: _testing.FakeBackend,
) -> None:
    sent, ran = await listen(backend, input_rate=None)

    samples = array.array("h", sent).tolist()
    # The 0.5 s played, once, at the session's 24 kHz: 12,000 loud samples.
    assert abs(sum(1 for s in samples if s > 15_000) - 12_000) < 600
    # And silence kept flowing around it: about the whole run's worth of audio.
    assert ran - 0.4 < len(samples) / MODEL_RATE < ran + 0.1, (len(samples) / MODEL_RATE, ran)


async def test_a_16_khz_model_gets_16_khz(backend: _testing.FakeBackend) -> None:
    sent, _ran = await listen(backend, input_rate=16_000)

    samples = array.array("h", sent).tolist()
    assert abs(sum(1 for s in samples if s > 15_000) - 8_000) < 400


async def test_run_returns_once_the_session_closes(backend: _testing.FakeBackend) -> None:
    stub = RealtimeStub(quiet_model)
    audio = PattieRealtimeAudio(_backend=backend)
    try:
        session_cm = Agent(instructions="test").realtime(realtime_model(stub.base_url))
        async with session_cm.session() as session:
            running = asyncio.create_task(audio.run(session))
            await asyncio.sleep(0.5)
        # The session is closed: run() ends by itself, without being cancelled.
        await asyncio.wait_for(running, 3)
    finally:
        await audio.aclose()
        stub.close()
