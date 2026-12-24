"""When the connection goes, the SDK ends the session from wherever it noticed: often from
inside input_callback, as a send fails there, which is on the interface's own reading
thread (or its sending task). The Devices must close all the same."""

import asyncio
import json
import threading
import time
from concurrent.futures import ThreadPoolExecutor

import pytest
from elevenlabs.client import ElevenLabs
from elevenlabs.conversational_ai.conversation import Conversation
from pattie import _testing
from websockets.sync.server import ServerConnection, serve

from elevenlabs_pattie import AsyncPattieAudioInterface, PattieAudioInterface


def test_the_devices_close_when_a_send_is_what_finds_the_server_gone(
    backend: _testing.FakeBackend,
) -> None:
    def server(ws: ServerConnection) -> None:
        ws.recv()  # conversation_initiation_client_data
        time.sleep(0.3)
        words = {"agent_response": "Bye."}
        ws.send(json.dumps({"type": "agent_response", "agent_response_event": words}))
        ws.close()

    with serve(server, "127.0.0.1", 0) as stub:
        threading.Thread(target=stub.serve_forever, daemon=True).start()
        interface = PattieAudioInterface(_backend=backend)
        gone = threading.Event()
        conversation = Conversation(
            ElevenLabs(
                api_key="test", base_url=f"http://127.0.0.1:{stub.socket.getsockname()[1]}"
            ),
            "agent_test",
            requires_auth=False,
            audio_interface=interface,
            # The app is busy with the last words as the server hangs up, so the SDK's
            # receiving thread doesn't see it: the next chunk's send does.
            callback_agent_response=lambda _text: time.sleep(0.5),
            callback_disconnect=lambda _details: gone.set(),
        )
        conversation.start_session()
        assert gone.wait(5)
        conversation.wait_for_session_end()
        stub.shutdown()

    assert interface.microphone.closed
    assert interface.speaker.closed


def test_stop_from_inside_the_callback_is_its_last_call(backend: _testing.FakeBackend) -> None:
    # 10 ms chunks: several are ready at once, so one could still follow the stop.
    interface = PattieAudioInterface(input_chunk_ms=10, _backend=backend)
    calls = 0

    def input_callback(_audio: bytes) -> None:
        nonlocal calls
        calls += 1
        interface.stop()

    interface.start(input_callback)
    time.sleep(0.3)

    assert calls == 1
    assert interface.microphone.closed
    assert interface.speaker.closed
    # And the next conversation works as ever.
    chunks: list[bytes] = []
    interface.start(chunks.append)
    time.sleep(0.3)
    interface.stop()
    assert chunks


async def test_async_stop_from_inside_the_callback_ends_the_sending_too(
    backend: _testing.FakeBackend,
) -> None:
    interface = AsyncPattieAudioInterface(input_chunk_ms=10, _backend=backend)
    calls = 0

    async def input_callback(_audio: bytes) -> None:
        nonlocal calls
        calls += 1
        await interface.stop()

    await interface.start(input_callback)
    await asyncio.sleep(0.3)

    assert calls == 1
    assert interface.microphone.closed
    assert interface.speaker.closed
    assert "pattie-speaker" not in {task.get_name() for task in asyncio.all_tasks()}


async def test_async_stop_closes_the_devices_even_if_the_callback_had_failed(
    backend: _testing.FakeBackend,
) -> None:
    interface = AsyncPattieAudioInterface(_backend=backend)

    async def input_callback(_audio: bytes) -> None:
        raise OSError("the send failed")

    await interface.start(input_callback)
    await asyncio.sleep(0.3)
    with pytest.raises(OSError, match="the send failed"):
        await interface.stop()

    assert interface.microphone.closed
    assert interface.speaker.closed


async def test_a_busy_thread_pool_doesnt_keep_the_devices_open(
    backend: _testing.FakeBackend,
) -> None:
    """The app's own blocking work fills its default thread pool; stop() still closes."""
    loop = asyncio.get_running_loop()
    pool = ThreadPoolExecutor(max_workers=2)
    loop.set_default_executor(pool)
    release = threading.Event()
    blockers = [loop.run_in_executor(None, release.wait) for _ in range(4)]
    interface = AsyncPattieAudioInterface(_backend=backend)

    async def input_callback(_audio: bytes) -> None:
        pass

    try:
        await interface.start(input_callback)
        await asyncio.wait_for(interface.stop(), 2)
    finally:
        release.set()
        await asyncio.gather(*blockers)
        pool.shutdown()

    assert interface.microphone.closed
    assert interface.speaker.closed
