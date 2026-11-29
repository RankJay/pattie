"""for_agent(): the agent's own audio formats, read from its ElevenLabs settings, so its
voice plays at the right speed without being told."""

import asyncio
import json
import threading
import time
from collections.abc import Iterator
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import pytest
from conftest import SystemPull, pcm16
from elevenlabs.client import AsyncElevenLabs, ElevenLabs
from pattie import _testing

from elevenlabs_pattie import AsyncPattieAudioInterface, PattieAudioInterface


class AgentSettings:
    """A local stand-in for GET /v1/convai/agents/{id}, answering with given formats."""

    def __init__(self, output_format: str, input_format: str = "pcm_16000") -> None:
        body = json.dumps(
            {
                "agent_id": "agent_test",
                "name": "Test agent",
                "metadata": {"created_at_unix_secs": 0, "updated_at_unix_secs": 0},
                "conversation_config": {
                    "tts": {"agent_output_audio_format": output_format},
                    "asr": {"user_input_audio_format": input_format},
                },
            }
        ).encode()
        self.paths: list[str] = []
        paths = self.paths

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self) -> None:
                paths.append(self.path)
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, format: str, *args: object) -> None:  # noqa: A002
                pass

        self._server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self._server.server_address[1]}"
        threading.Thread(target=self._server.serve_forever, daemon=True).start()

    def close(self) -> None:
        self._server.shutdown()


@pytest.fixture
def agent_24k() -> Iterator[AgentSettings]:
    settings = AgentSettings("pcm_24000")
    yield settings
    settings.close()


def loud(samples: list[float]) -> int:
    return sum(1 for s in samples if s > 0.4)


def test_for_agent_plays_a_24_khz_agent_at_the_right_speed(
    backend: _testing.FakeBackend, agent_24k: AgentSettings
) -> None:
    client = ElevenLabs(api_key="test", base_url=agent_24k.url)
    interface = PattieAudioInterface.for_agent(client, "agent_test", _backend=backend)
    interface.start(lambda _audio: None)
    recording = SystemPull(backend, interface.microphone.id)
    try:
        interface.output(pcm16(0.5, 12_000))  # 0.5 s at 24 kHz, as the agent sends it
        time.sleep(0.9)
    finally:
        heard = recording.stop()
        interface.stop()

    assert agent_24k.paths == ["/v1/convai/agents/agent_test"]
    # Played as 16 kHz it would last 0.75 s (36,000 frames) and sound low.
    assert abs(loud(heard) - 24_000) < 1_500, loud(heard)


def test_for_agent_refuses_an_agent_that_listens_at_another_rate(
    backend: _testing.FakeBackend,
) -> None:
    settings = AgentSettings("pcm_16000", input_format="pcm_8000")
    try:
        client = ElevenLabs(api_key="test", base_url=settings.url)
        with pytest.raises(ValueError, match="pcm_16000"):
            PattieAudioInterface.for_agent(client, "agent_test", _backend=backend)
    finally:
        settings.close()


async def test_the_async_interface_reads_the_format_too(
    backend: _testing.FakeBackend, agent_24k: AgentSettings
) -> None:
    client = AsyncElevenLabs(api_key="test", base_url=agent_24k.url)
    interface = await AsyncPattieAudioInterface.for_agent(client, "agent_test", _backend=backend)

    async def ignore(_audio: bytes) -> None:
        pass

    await interface.start(ignore)
    recording = SystemPull(backend, interface.microphone.id)
    try:
        await interface.output(pcm16(0.5, 12_000))
        await asyncio.sleep(0.9)
    finally:
        heard = recording.stop()
        await interface.stop()

    assert abs(loud(heard) - 24_000) < 1_500, loud(heard)
