"""PattieRealtimeAudio: an OpenAI Agents SDK RealtimeSession on Pattie Devices."""

import asyncio
import contextlib
import threading
import time
from collections.abc import Callable
from typing import Self

import pattie
from agents.realtime import RealtimeSession
from agents.realtime.model import (
    RealtimeModelListener,
    RealtimePlaybackState,
    RealtimePlaybackTracker,
)
from agents.realtime.model_events import RealtimeModelEvent
from websockets.exceptions import ConnectionClosed

# The Realtime API's default audio: 16-bit mono at 24 kHz.
_MODEL = pattie.AudioFormat(24_000, "pcm16")
# What the Speaker reads by default: float at 48 kHz.
_DEVICE = pattie.AudioFormat(48_000, "f32")
_CHUNK_SECONDS = 0.1  # per send_audio call
_READ_SECONDS = 0.01  # how long one wait for the Speaker lasts
_SILENCE_AFTER = 0.05  # longer than a system packet; see PattieRealtimeAudio._read


class _PlayoutTracker(RealtimePlaybackTracker):
    """How far the listeners are into the model's reply, read from the Playout when the
    SDK asks: at a barge-in it asks before anything is cut, and the answer becomes the
    truncation's audio_end_ms.

    Positions count Device frames since the Playout opened, minus what an interrupt
    dropped: taken = pushed - still queued. That includes the Device's lead (a packet or
    two the system holds but hasn't played), so it runs ahead by at most ~40 ms."""

    def __init__(self) -> None:
        super().__init__()
        self._playout: pattie.Playout | None = None
        self._rate = 48_000
        self._pushed = 0
        # (item_id, content_index, first frame, frame past the last), oldest first
        self._items: list[tuple[str, int, int, int]] = []

    def _attach(self, playout: pattie.Playout | None, rate: int) -> None:
        self._playout, self._rate = playout, rate
        self._pushed = 0
        self._items.clear()

    def _pushed_audio(self, item_id: str, content_index: int, frames: int) -> None:
        end = self._pushed + frames
        if self._items and self._items[-1][:2] == (item_id, content_index):
            self._items[-1] = (item_id, content_index, self._items[-1][2], end)
        else:
            self._items.append((item_id, content_index, self._pushed, end))
        self._pushed = end

    def _dropped(self, frames: int) -> None:
        self._pushed -= frames

    def on_interrupted(self) -> None:
        super().on_interrupted()
        self._items.clear()

    def get_state(self) -> RealtimePlaybackState:
        if self._playout is None or not self._items:
            return {
                "current_item_id": None,
                "current_item_content_index": None,
                "elapsed_ms": None,
            }
        taken = self._pushed - self._playout.queued_frames
        # The oldest item not all taken; once everything has played, the last one.
        item_id, index, first, end = next(
            (item for item in self._items if taken < item[3]), self._items[-1]
        )
        frames = max(0, min(taken, end) - first)
        return {
            "current_item_id": item_id,
            "current_item_content_index": index,
            "elapsed_ms": frames * 1_000 / self._rate,
        }


class _Listener(RealtimeModelListener):
    """The model's audio, as the SDK hands it to the session."""

    def __init__(self, playout: pattie.Playout, tracker: _PlayoutTracker) -> None:
        self._playout = playout
        self._tracker = tracker
        self.ended = asyncio.Event()

    async def on_event(self, event: RealtimeModelEvent) -> None:
        if event.type == "audio":
            frames = self._playout.push(event.data, reply=event.item_id)
            self._tracker._pushed_audio(event.item_id, event.content_index, frames)
        elif event.type == "audio_interrupted":
            # The SDK has read the tracker already; the voice stops within ~20 ms.
            self._tracker._dropped(self._playout.interrupt().discarded_frames)
        elif event.type == "end_of_stream" or (
            event.type == "connection_status" and event.status == "disconnected"
        ):
            self.ended.set()  # the server hung up


class PattieRealtimeAudio:
    """The agent's own microphone and speaker for an OpenAI Agents realtime session.

    Parameters:
        mic_name: The agent's microphone, as meeting apps list it.
        speaker_name: The agent's speaker, as meeting apps list it.
    """

    def __init__(
        self,
        *,
        mic_name: str = "Agent Mic",
        speaker_name: str = "Agent Speaker",
        _backend: object = None,
    ) -> None:
        self.microphone = pattie.Microphone(mic_name, _backend=_backend)
        self.speaker = pattie.Speaker(speaker_name, _backend=_backend)
        self._tracker = _PlayoutTracker()

    @property
    def playback_tracker(self) -> RealtimePlaybackTracker:
        """For the session's model_config, so a barge-in truncates the reply at what
        was heard on Agent Mic rather than at what arrived."""
        return self._tracker

    async def run(self, session: RealtimeSession) -> None:
        """Both directions, from inside ``async with session:``, until the session ends
        or this is cancelled. The session's own events stay the app's to iterate."""
        playout = self.microphone.playout(_MODEL)
        self._tracker._attach(playout, self.microphone.rate)
        listener = _Listener(playout, self._tracker)
        session.model.add_listener(listener)
        stop = threading.Event()
        try:
            listening = asyncio.ensure_future(self._listen(session, stop))
            ended = asyncio.ensure_future(listener.ended.wait())
            try:
                await asyncio.wait({listening, ended}, return_when=asyncio.FIRST_COMPLETED)
            finally:
                for task in (listening, ended):
                    task.cancel()
                await asyncio.gather(listening, ended, return_exceptions=True)
            if listening.done() and not listening.cancelled():
                listening.result()  # raises what went wrong, if anything did
        finally:
            stop.set()
            session.model.remove_listener(listener)
            self._tracker._attach(None, self.microphone.rate)
            playout.close()

    async def _listen(self, session: RealtimeSession, stop: threading.Event) -> None:
        """What Agent Speaker hears, sent in _CHUNK_SECONDS chunks, until a send finds the
        connection gone: the SDK says nothing when the app closes the session itself."""
        loop = asyncio.get_running_loop()
        chunks: asyncio.Queue[bytes] = asyncio.Queue()

        def hand_over(chunk: bytes) -> None:  # on the reading thread
            with contextlib.suppress(RuntimeError):  # the loop closed
                loop.call_soon_threadsafe(chunks.put_nowait, chunk)

        converter = pattie.Converter(_DEVICE, _MODEL)
        threading.Thread(
            target=self._read,
            args=(converter, hand_over, stop),
            name="pattie-speaker",
            daemon=True,
        ).start()
        while True:
            chunk = await chunks.get()
            try:
                await session.send_audio(chunk)
            except ConnectionClosed, AssertionError:  # AssertionError: "Not connected"
                return

    def _read(
        self,
        converter: pattie.Converter,
        hand_over: Callable[[bytes], None],
        stop: threading.Event,
    ) -> None:
        """On its own thread: what the Speaker plays, converted, or silence paced by the
        clock. Quiet counts as silence only after _SILENCE_AFTER (the system plays in
        packets, about 21 ms on PipeWire, and silence between them would cut holes in
        the sound); then the silence starts where the audio stopped, keeping real time."""
        chunk_bytes = round(_MODEL.rate * _CHUNK_SECONDS) * _MODEL.frame_bytes
        pending = b""
        last_audio = time.monotonic()
        silence_from = last_audio  # where silence starts, once it counts
        while not stop.is_set():
            try:
                played = self.speaker.read(timeout=_READ_SECONDS)
            except ValueError:  # closed meanwhile
                return
            now = time.monotonic()
            if played:
                pending += converter.convert(played)
                last_audio = silence_from = now
            elif now - last_audio >= _SILENCE_AFTER:
                frames = round((now - silence_from) * _MODEL.rate)
                pending += bytes(frames * _MODEL.frame_bytes)
                silence_from += frames / _MODEL.rate
            while len(pending) >= chunk_bytes:
                chunk, pending = pending[:chunk_bytes], pending[chunk_bytes:]
                hand_over(chunk)

    async def __aenter__(self) -> Self:
        return self

    async def __aexit__(self, *_exc: object) -> None:
        await self.aclose()

    async def aclose(self) -> None:
        self.microphone.close()
        self.speaker.close()
