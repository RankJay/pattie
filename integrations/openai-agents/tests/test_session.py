"""A real Agents SDK RealtimeSession against a local stand-in for the OpenAI Realtime
server, with the Devices on Pattie's test backend: the SDK's own events and its own
truncation logic, so a release that changes either fails here."""

import array
import asyncio
import threading
import time
from collections.abc import AsyncGenerator
from contextlib import asynccontextmanager

from agents.realtime import RealtimeAgent, RealtimeRunner, RealtimeSession
from agents.realtime.model_inputs import RealtimeModelSendInterrupt
from conftest import SystemPlay, SystemPull, pcm16
from pattie import _testing
from realtime_stub import RealtimeStub, Script
from websockets.sync.server import ServerConnection

from openai_agents_pattie import PattieRealtimeAudio


@asynccontextmanager
async def session_with(
    script: Script, audio: PattieRealtimeAudio
) -> AsyncGenerator[tuple[RealtimeSession, RealtimeStub]]:
    stub = RealtimeStub(script)
    runner = RealtimeRunner(RealtimeAgent(name="test", instructions="Be brief."))
    session = await runner.run(
        model_config={
            "url": f"ws://127.0.0.1:{stub.port}/v1/realtime",
            "api_key": "test",
            "playback_tracker": audio.playback_tracker,
        }
    )
    try:
        async with session:
            yield session, stub
    finally:
        stub.close()


def loud(samples: list[float]) -> int:
    return sum(1 for s in samples if s > 0.4)


async def test_the_models_voice_is_heard_on_the_mic_at_its_own_speed(
    backend: _testing.FakeBackend,
) -> None:
    audio = PattieRealtimeAudio(_backend=backend)
    recording = SystemPull(backend, audio.microphone.id)

    def model(stub: RealtimeStub, ws: ServerConnection) -> None:
        time.sleep(0.2)
        stub.speak(ws, "resp_1", "item_1", pcm16(0.5, 12_000))  # 0.5 s at 24 kHz
        stub.finish(ws, "resp_1", "item_1")

    async with session_with(model, audio) as (session, _stub):
        running = asyncio.create_task(audio.run(session))
        await asyncio.sleep(1.2)
        running.cancel()
    heard = recording.stop()
    await audio.aclose()

    # 0.5 s is 24,000 frames at 48 kHz: played at its own rate, not faster or slower.
    assert abs(loud(heard) - 24_000) < 1_500, loud(heard)


async def test_a_barge_in_truncates_the_reply_at_what_the_listeners_heard(
    backend: _testing.FakeBackend,
) -> None:
    audio = PattieRealtimeAudio(_backend=backend)
    recording = SystemPull(backend, audio.microphone.id)

    def model(stub: RealtimeStub, ws: ServerConnection) -> None:
        time.sleep(0.2)
        stub.speak(ws, "resp_1", "item_1", pcm16(0.5, 48_000))  # a 2 s reply, sent at once
        time.sleep(0.6)
        stub.speech_started(ws, "item_user", 600)  # someone talks over it

    async with session_with(model, audio) as (session, stub):
        running = asyncio.create_task(audio.run(session))
        await asyncio.sleep(2.0)
        running.cancel()
    heard_ms = loud(recording.stop()) / 48
    await audio.aclose()

    # The rest of the reply was dropped: about 0.6 s heard, not 2 s.
    assert 300 < heard_ms < 900, heard_ms
    # The SDK told the model what was heard, from our tracker: within a Device's lead.
    assert len(stub.truncations) == 1, stub.truncations
    truncation = stub.truncations[0]
    assert truncation["item_id"] == "item_1"
    assert abs(truncation["audio_end_ms"] - heard_ms) < 60, (truncation, heard_ms)


async def test_a_barge_in_after_a_guardrail_stopped_a_queued_reply_names_the_right_one(
    backend: _testing.FakeBackend,
) -> None:
    audio = PattieRealtimeAudio(_backend=backend)
    recording = SystemPull(backend, audio.microphone.id)
    next_reply = threading.Event()

    def model(stub: RealtimeStub, ws: ServerConnection) -> None:
        time.sleep(0.2)
        stub.speak(ws, "resp_1", "item_1", pcm16(0.5, 48_000))
        stub.finish(ws, "resp_1", "item_1")
        stub.speak(ws, "resp_2", "item_2", pcm16(0.5, 24_000))  # waits behind the first
        next_reply.wait(5)
        stub.finish(ws, "resp_2", "item_2")
        stub.speak(ws, "resp_3", "item_3", pcm16(0.5, 48_000))
        time.sleep(0.4)
        stub.speech_started(ws, "item_user", 1_000)

    async with session_with(model, audio) as (session, stub):
        running = asyncio.create_task(audio.run(session))
        await asyncio.sleep(0.6)
        # What the SDK sends when an output guardrail trips on the second reply.
        await session.model.send_event(RealtimeModelSendInterrupt(response_id="resp_2"))
        await asyncio.sleep(0.1)
        before = loud(list(recording.taken))
        next_reply.set()
        await asyncio.sleep(1.0)
        running.cancel()
    heard_ms = (loud(recording.stop()) - before) / 48
    await audio.aclose()

    # It used to say item_1, and count that item's time too.
    assert len(stub.truncations) == 1, stub.truncations
    truncation = stub.truncations[0]
    assert truncation["item_id"] == "item_3"
    assert abs(truncation["audio_end_ms"] - heard_ms) < 60, (truncation, heard_ms)


async def until_heard(stub: RealtimeStub, loud_samples: int) -> None:
    """Waits (10 s at most) for the sound to reach the server: on a busy machine a chunk
    can take longer than any fixed pause."""
    for _ in range(100):
        if sum(1 for s in array.array("h", stub.input_audio) if s > 15_000) >= loud_samples:
            return
        await asyncio.sleep(0.1)


def quiet(stub: RealtimeStub, ws: ServerConnection) -> None:
    pass


async def test_the_speaker_streams_to_the_model_at_24khz_with_silence_between(
    backend: _testing.FakeBackend,
) -> None:
    audio = PattieRealtimeAudio(_backend=backend)
    async with session_with(quiet, audio) as (session, stub):
        began = time.monotonic()
        running = asyncio.create_task(audio.run(session))
        await asyncio.to_thread(SystemPlay(backend, audio.speaker.id, 0.5, 0.4, delay=0.3).join)
        await asyncio.sleep(0.8)
        await until_heard(stub, 9_000)
        running.cancel()
        ran = time.monotonic() - began
    await audio.aclose()

    samples = array.array("h", stub.input_audio).tolist()
    # The meeting's 0.4 s: 9,600 samples at 24 kHz.
    assert abs(sum(1 for s in samples if s > 15_000) - 9_600) < 600
    # And silence around it, in real time (about 1.5 s in all), so the model's voice
    # activity detection hears the turn end.
    assert ran - 0.4 < len(samples) / 24_000 < ran + 0.1, (len(samples) / 24_000, ran)


async def test_run_ends_when_the_session_does(backend: _testing.FakeBackend) -> None:
    audio = PattieRealtimeAudio(_backend=backend)
    async with session_with(quiet, audio) as (session, _stub):
        running = asyncio.create_task(audio.run(session))
        await asyncio.sleep(0.3)
    await asyncio.wait_for(running, 2.0)
    await audio.aclose()


async def test_run_ends_when_the_server_hangs_up(backend: _testing.FakeBackend) -> None:
    def hang_up(stub: RealtimeStub, ws: ServerConnection) -> None:
        time.sleep(0.3)
        ws.close()

    audio = PattieRealtimeAudio(_backend=backend)
    async with session_with(hang_up, audio) as (session, _stub):
        await asyncio.wait_for(audio.run(session), 2.0)
    await audio.aclose()


async def test_run_ends_when_the_devices_close(backend: _testing.FakeBackend) -> None:
    audio = PattieRealtimeAudio(_backend=backend)
    async with session_with(quiet, audio) as (session, _stub):
        running = asyncio.create_task(audio.run(session))
        await asyncio.sleep(0.3)
        await audio.aclose()
        # It used to wait on, even after the session closed.
        await asyncio.wait_for(running, 2.0)
