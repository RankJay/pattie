"""A local stand-in for an OpenAI Realtime server (the GA protocol), enough for a real
Pydantic AI RealtimeSession: the handshake, the agent's audio as a response, and the
user's speech starting. It keeps what the client sends: the audio it streams in, and
any truncation or cancel."""

import base64
import json
import threading
from collections.abc import Callable
from typing import Any

from websockets.sync.server import ServerConnection, serve

type Script = Callable[["RealtimeStub", ServerConnection], None]


class RealtimeStub:
    def __init__(self, script: Script) -> None:
        self.input_audio = b""
        self.truncations: list[dict[str, Any]] = []
        self.cancels = 0
        self._lock = threading.Lock()
        self._events = 0

        def handler(ws: ServerConnection) -> None:
            self.send(ws, "session.created", session=_session())
            threading.Thread(target=script, args=(self, ws), daemon=True).start()
            try:
                for raw in ws:
                    self._received(ws, json.loads(raw))
            except Exception:  # the client hung up
                return

        self._server = serve(handler, "127.0.0.1", 0)
        self.port = self._server.socket.getsockname()[1]
        threading.Thread(target=self._server.serve_forever, daemon=True).start()

    @property
    def base_url(self) -> str:
        return f"http://127.0.0.1:{self.port}/v1"

    def _received(self, ws: ServerConnection, event: dict[str, Any]) -> None:
        kind = event.get("type")
        with self._lock:
            if kind == "input_audio_buffer.append":
                self.input_audio += base64.b64decode(event["audio"])
            elif kind == "conversation.item.truncate":
                self.truncations.append(event)
            elif kind == "response.cancel":
                self.cancels += 1
        if kind == "session.update":
            self.send(ws, "session.updated", session=_session())

    def send(self, ws: ServerConnection, kind: str, **fields: Any) -> None:
        with self._lock:
            self._events += 1
            event_id = f"event_{self._events}"
        ws.send(json.dumps({"type": kind, "event_id": event_id, **fields}))

    def speak(self, ws: ServerConnection, response: str, item: str, pcm: bytes) -> None:
        """A response whose audio is `pcm` (16-bit mono at 24 kHz), in 100 ms deltas."""
        self.send(
            ws,
            "response.created",
            response={"id": response, "object": "realtime.response", "status": "in_progress"},
        )
        self.send(
            ws,
            "response.output_item.added",
            response_id=response,
            output_index=0,
            item={"id": item, "type": "message", "role": "assistant", "content": []},
        )
        self.send(
            ws,
            "response.content_part.added",
            response_id=response,
            item_id=item,
            output_index=0,
            content_index=0,
            part={"type": "audio"},
        )
        for at in range(0, len(pcm), 4_800):
            self.send(
                ws,
                "response.output_audio.delta",
                response_id=response,
                item_id=item,
                output_index=0,
                content_index=0,
                delta=base64.b64encode(pcm[at : at + 4_800]).decode(),
            )

    def finish(self, ws: ServerConnection, response: str, item: str) -> None:
        self.send(
            ws,
            "response.output_audio.done",
            response_id=response,
            item_id=item,
            output_index=0,
            content_index=0,
        )
        self.send(
            ws,
            "response.done",
            response={"id": response, "object": "realtime.response", "status": "completed"},
        )

    def speech_started(self, ws: ServerConnection, item: str, at_ms: int) -> None:
        self.send(ws, "input_audio_buffer.speech_started", item_id=item, audio_start_ms=at_ms)

    def close(self) -> None:
        self._server.shutdown()


def _session() -> dict[str, Any]:
    return {"id": "sess_test", "object": "realtime.session", "model": "gpt-realtime"}
