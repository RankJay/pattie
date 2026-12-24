"""What can end PattieRealtimeAudio.run(), or get in its way."""

import asyncio
import base64
import threading
import time
from concurrent.futures import ThreadPoolExecutor

from conftest import SystemPull, pcm16, realtime_model
from pattie import _testing
from pydantic_ai import Agent
from realtime_stub import RealtimeStub
from websockets.sync.server import ServerConnection

from pydantic_ai_pattie import PattieRealtimeAudio

MODEL_RATE = 24_000


def loud(samples: list[float]) -> int:
    return sum(1 for s in samples if s > 0.4)


def one_long_delta(stub: RealtimeStub, ws: ServerConnection) -> None:
    """A 2 s reply that comes in one piece."""
    time.sleep(0.3)
    stub.speak(ws, "resp_1", "item_1", b"")
    stub.send(
        ws,
        "response.output_audio.delta",
        response_id="resp_1",
        item_id="item_1",
        output_index=0,
        content_index=0,
        delta=base64.b64encode(pcm16(0.5, 2 * MODEL_RATE)).decode(),
    )


def quiet(_stub: RealtimeStub, _ws: ServerConnection) -> None:
    """A model that only listens."""


async def test_a_busy_thread_pool_doesnt_silence_the_voice(backend: _testing.FakeBackend) -> None:
    """The app's own blocking work fills its default thread pool; the voice still plays."""
    stub = RealtimeStub(one_long_delta)
    audio = PattieRealtimeAudio(_backend=backend)
    recording = SystemPull(backend, audio.microphone.id)
    loop = asyncio.get_running_loop()
    pool = ThreadPoolExecutor(max_workers=2)
    release = threading.Event()
    blockers: list[asyncio.Future[bool]] = []
    try:
        session_cm = Agent(instructions="test").realtime(realtime_model(stub.base_url))
        async with session_cm.session() as session:
            loop.set_default_executor(pool)
            blockers = [loop.run_in_executor(None, release.wait) for _ in range(4)]
            running = asyncio.create_task(audio.run(session))
            await asyncio.sleep(1.5)
            heard = loud(recording.taken)
            release.set()
            running.cancel()
    finally:
        release.set()
        await asyncio.gather(*blockers)
        recording.stop()
        await audio.aclose()
        stub.close()
        pool.shutdown()

    assert heard > 9_600, heard  # it used to be 0: the write waited for a thread


async def test_cancelling_run_stops_the_voice_inside_a_chunk(
    backend: _testing.FakeBackend,
) -> None:
    stub = RealtimeStub(one_long_delta)
    audio = PattieRealtimeAudio(_backend=backend)
    recording = SystemPull(backend, audio.microphone.id)
    try:
        session_cm = Agent(instructions="test").realtime(realtime_model(stub.base_url))
        async with session_cm.session() as session:
            running = asyncio.create_task(audio.run(session))
            async with asyncio.timeout(10):
                while loud(recording.taken) < 9_600:  # noqa: ASYNC110 (the recording has no event)
                    await asyncio.sleep(0.01)
            running.cancel()
            await asyncio.gather(running, return_exceptions=True)
            at_cancel = loud(recording.taken)
            await asyncio.sleep(2)
    finally:
        heard = loud(recording.stop())
        await audio.aclose()
        stub.close()

    # At most one wait (50 ms) and the Device's lead: it used to say the other 1.8 s too.
    assert heard - at_cancel < 0.5 * 48_000, (at_cancel, heard)


async def test_run_ends_when_the_devices_close(backend: _testing.FakeBackend) -> None:
    for model in (quiet, one_long_delta):
        stub = RealtimeStub(model)
        audio = PattieRealtimeAudio(_backend=backend)
        recording = SystemPull(backend, audio.microphone.id)
        try:
            session_cm = Agent(instructions="test").realtime(realtime_model(stub.base_url))
            async with session_cm.session() as session:
                running = asyncio.create_task(audio.run(session))
                await asyncio.sleep(0.8)
                await audio.aclose()
                # It used to wait for the model's next words, or raise from the write.
                await asyncio.wait_for(running, 3)
        finally:
            recording.stop()
            stub.close()
