"""AsyncPattieAudioInterface: the same contract for AsyncConversation, with an
awaited input_callback. The edge cases are the sync interface's tests; these
check the asyncio wiring."""

import array
import asyncio

from conftest import SystemPlay, SystemPull, pcm16
from pattie import _testing

from elevenlabs_pattie import AsyncPattieAudioInterface


async def test_the_agent_hears_the_speaker_and_talks_through_the_mic(
    backend: _testing.FakeBackend,
) -> None:
    interface = AsyncPattieAudioInterface(_backend=backend)
    chunks: list[bytes] = []
    loop = asyncio.get_running_loop()
    on_loop: list[bool] = []

    async def input_callback(audio: bytes) -> None:
        on_loop.append(asyncio.get_running_loop() is loop)
        chunks.append(audio)

    await interface.start(input_callback)
    recording = SystemPull(backend, interface.microphone.id)
    try:
        app = SystemPlay(backend, interface.speaker.id, 0.5, seconds=0.3, delay=0.1)
        await interface.output(pcm16(0.5, 8_000))  # 0.5 s of the agent
        await asyncio.sleep(0.9)
        app.join()
    finally:
        heard = recording.stop()
        await interface.stop()

    assert chunks
    assert all(on_loop), "input_callback ran off the event loop"
    assert all(len(c) == 3_200 for c in chunks)
    loud_in = [s for s in array.array("h", b"".join(chunks)) if s > 15_000]
    assert abs(len(loud_in) - 4_800) < 400, len(loud_in)
    loud_out = sum(1 for s in heard if s > 0.4)
    assert abs(loud_out - 24_000) < 1_500, loud_out


async def test_interrupt_cuts_the_agent_and_stop_closes_the_devices(
    backend: _testing.FakeBackend,
) -> None:
    interface = AsyncPattieAudioInterface(_backend=backend)
    calls = 0

    async def input_callback(_audio: bytes) -> None:
        nonlocal calls
        calls += 1

    await interface.start(input_callback)
    recording = SystemPull(backend, interface.microphone.id)
    await interface.output(pcm16(0.5, 32_000))
    await asyncio.sleep(0.3)
    await interface.interrupt()
    cut = interface.last_interruption
    recording.stop()
    await interface.stop()
    after_stop = calls
    await asyncio.sleep(0.3)

    assert cut is not None
    assert 150 < cut.heard_ms < 600, cut.heard_ms
    assert calls == after_stop, "input_callback ran after stop()"
    assert interface.microphone.closed
    assert interface.speaker.closed


async def test_the_agent_hears_the_speaker_with_eager_tasks_too(
    backend: _testing.FakeBackend,
) -> None:
    """An eager task runs before create_task() returns: the sender must not take that for
    a stop."""
    asyncio.get_running_loop().set_task_factory(asyncio.eager_task_factory)
    interface = AsyncPattieAudioInterface(input_chunk_ms=20, _backend=backend)
    heard = asyncio.Event()

    async def input_callback(_audio: bytes) -> None:
        heard.set()

    await interface.start(input_callback)
    try:
        await asyncio.wait_for(heard.wait(), 5)
    finally:
        await interface.stop()
