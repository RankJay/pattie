"""The real ElevenLabs SDK, end to end: a ``Conversation`` using the interface
against a local stand-in for the ElevenLabs server. It checks that the SDK
calls the interface the way its docstrings say, so a 2.x release that changes
that fails here."""

import array
import base64
import json
import threading
import time
from collections.abc import Callable, Iterator

import pytest
from conftest import SystemPlay, SystemPull, pcm16
from elevenlabs.client import ElevenLabs
from elevenlabs.conversational_ai.conversation import Conversation
from pattie import _testing
from websockets.sync.server import ServerConnection, serve

from elevenlabs_pattie import PattieAudioInterface

type Script = Callable[[ServerConnection], None]
type Start = Callable[[Script, PattieAudioInterface], tuple[Conversation, FakeElevenLabs]]


class FakeElevenLabs:
    """A local server speaking the ElevenLabs Agents WebSocket protocol: it
    answers the SDK's opening message, runs `script` to send the agent's side,
    and keeps every user_audio_chunk the SDK sends."""

    def __init__(self, script: Script) -> None:
        self.user_audio = b""
        self._lock = threading.Lock()

        def handler(ws: ServerConnection) -> None:
            json.loads(ws.recv())  # conversation_initiation_client_data
            ws.send(
                json.dumps(
                    {
                        "type": "conversation_initiation_metadata",
                        "conversation_initiation_metadata_event": {
                            "conversation_id": "conv_test",
                            "agent_output_audio_format": "pcm_16000",
                            "user_input_audio_format": "pcm_16000",
                        },
                    }
                )
            )
            threading.Thread(target=script, args=(ws,), daemon=True).start()
            try:
                for raw in ws:
                    message = json.loads(raw)
                    if "user_audio_chunk" in message:
                        with self._lock:
                            self.user_audio += base64.b64decode(message["user_audio_chunk"])
            except Exception:  # the SDK hung up
                return

        self._server = serve(handler, "127.0.0.1", 0)
        self.port = self._server.socket.getsockname()[1]
        threading.Thread(target=self._server.serve_forever, daemon=True).start()

    def user_samples(self) -> list[int]:
        with self._lock:
            return array.array("h", self.user_audio).tolist()

    def close(self) -> None:
        self._server.shutdown()


def audio_event(event_id: int, audio: bytes) -> str:
    return json.dumps(
        {
            "type": "audio",
            "audio_event": {
                "event_id": event_id,
                "audio_base_64": base64.b64encode(audio).decode(),
            },
        }
    )


def interruption(event_id: int) -> str:
    return json.dumps({"type": "interruption", "interruption_event": {"event_id": event_id}})


@pytest.fixture
def conversation_with() -> Iterator[Start]:
    started: list[tuple[Conversation, FakeElevenLabs]] = []

    def start(
        script: Script, interface: PattieAudioInterface
    ) -> tuple[Conversation, FakeElevenLabs]:
        server = FakeElevenLabs(script)
        conversation = Conversation(
            ElevenLabs(api_key="test", base_url=f"http://127.0.0.1:{server.port}"),
            "agent_test",
            requires_auth=False,
            audio_interface=interface,
        )
        conversation.start_session()
        started.append((conversation, server))
        return conversation, server

    yield start
    for conversation, server in started:
        conversation.end_session()
        conversation.wait_for_session_end()
        server.close()


def loud(samples: list[float]) -> int:
    return sum(1 for s in samples if s > 0.4)


def test_a_conversation_hears_the_speaker_and_talks_through_the_mic(
    backend: _testing.FakeBackend,
    conversation_with: Start,
) -> None:
    interface = PattieAudioInterface(_backend=backend)
    recording = SystemPull(backend, interface.microphone.id)

    def agent(ws: ServerConnection) -> None:
        time.sleep(0.2)
        ws.send(audio_event(1, pcm16(0.5, 8_000)))  # the agent says 0.5 s

    conversation, server = conversation_with(agent, interface)
    SystemPlay(backend, interface.speaker.id, 0.5, seconds=0.4, delay=0.3).join()
    time.sleep(0.8)
    heard = recording.stop()
    conversation.end_session()
    conversation.wait_for_session_end()

    # The meeting's 0.4 s reached ElevenLabs: 6,400 samples at 16 kHz.
    user_loud = [s for s in server.user_samples() if s > 15_000]
    assert abs(len(user_loud) - 6_400) < 400, len(user_loud)
    # The agent's 0.5 s was heard on Agent Mic: 24,000 frames at 48 kHz.
    assert abs(loud(heard) - 24_000) < 1_500, loud(heard)
    # Ending the session stopped the interface, which closed the Devices.
    assert interface.microphone.closed
    assert interface.speaker.closed


def test_an_interruption_from_elevenlabs_cuts_the_agent(
    backend: _testing.FakeBackend,
    conversation_with: Start,
) -> None:
    interface = PattieAudioInterface(_backend=backend)
    recording = SystemPull(backend, interface.microphone.id)

    def agent(ws: ServerConnection) -> None:
        time.sleep(0.2)
        ws.send(audio_event(1, pcm16(0.5, 32_000)))  # a 2 s reply...
        time.sleep(0.3)
        ws.send(interruption(1))  # ...cut 0.3 s in
        ws.send(audio_event(1, pcm16(0.5, 8_000)))  # late audio of that reply: dropped
        ws.send(audio_event(2, pcm16(0.5, 4_800)))  # the next reply: 0.3 s

    conversation_with(agent, interface)
    # Long enough for both replies even when the SDK connects late (a slow Windows runner
    # once cut the second reply off at 1.5 s); nothing else plays, so the bound below holds.
    time.sleep(3.0)
    heard = recording.stop()

    cut = interface.last_interruption
    assert cut is not None
    assert 150 < cut.heard_ms < 600, cut.heard_ms
    # About 0.3 s of the first reply and all 0.3 s of the second: not 2.8 s.
    seconds = loud(heard) / 48_000
    assert 0.45 < seconds < 0.9, seconds
