"""PattieRealtimeAudio: an OpenAI Agents SDK RealtimeSession on Pattie Devices."""

import asyncio
import contextlib
import threading
import time
from collections.abc import Callable
from typing import Self

import pattie
from agents.realtime import RealtimeSession
from agents.realtime.model import RealtimeModelListener, RealtimePlaybackTracker
from agents.realtime.model_events import RealtimeModelEvent
from websockets.exceptions import ConnectionClosed

from openai_agents_pattie.tracker import _PlayoutTracker

# The Realtime API's default audio: 16-bit mono at 24 kHz.
_MODEL = pattie.AudioFormat(24_000, "pcm16")
# What the Speaker reads by default: float at 48 kHz.
_DEVICE = pattie.AudioFormat(48_000, "f32")
_CHUNK_SECONDS = 0.1  # per send_audio call
_READ_SECONDS = 0.01  # how long one wait for the Speaker lasts
_SILENCE_AFTER = 0.05  # longer than a system packet; see PattieRealtimeAudio._read
# Time missing just before sound counts as silence from here on: the process stood still
# (`docker pause`, a debugger, a sleeping Windows PC; Linux's clock stops in its sleep).
# Less is a reader that came late, and silence would cut holes in the sound.
_STOOD_STILL = 1.0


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
        try:
            self.speaker = pattie.Speaker(speaker_name, _backend=_backend)
        except Exception:
            self.microphone.close()  # both or neither: a retry finds the name free
            raise
        self._tracker = _PlayoutTracker()

    @property
    def playback_tracker(self) -> RealtimePlaybackTracker:
        """For the session's model_config, so a barge-in truncates the reply at what
        was heard on Agent Mic rather than at what arrived."""
        return self._tracker

    async def run(self, session: RealtimeSession) -> None:
        """Both directions, from inside ``async with session:``, until the session ends,
        the Devices close or this is cancelled. The session's own events stay the app's
        to iterate."""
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
        connection gone (the SDK says nothing when the app closes the session itself) or
        the Speaker closes."""
        loop = asyncio.get_running_loop()
        chunks: asyncio.Queue[bytes | None] = asyncio.Queue()

        def hand_over(chunk: bytes | None) -> None:  # on the reading thread
            with contextlib.suppress(RuntimeError):  # the loop closed
                loop.call_soon_threadsafe(chunks.put_nowait, chunk)

        converter = pattie.Converter(_DEVICE, _MODEL)
        threading.Thread(
            target=self._read,
            args=(converter, hand_over, stop),
            name="pattie-speaker",
            daemon=True,
        ).start()
        while (chunk := await chunks.get()) is not None:
            try:
                await session.send_audio(chunk)
            except ConnectionClosed, AssertionError:  # AssertionError: "Not connected"
                return

    def _read(
        self,
        converter: pattie.Converter,
        hand_over: Callable[[bytes | None], None],
        stop: threading.Event,
    ) -> None:
        """On its own thread: what the Speaker plays, converted, or silence paced by the
        clock. Quiet counts as silence only after _SILENCE_AFTER (the system plays in
        packets, about 21 ms on PipeWire, and silence between them would cut holes in
        the sound); then the silence starts where the audio stopped, keeping real time."""
        chunk_bytes = round(_MODEL.rate * _CHUNK_SECONDS) * _MODEL.frame_bytes
        silent_chunk = bytes(chunk_bytes)
        pending = b""  # always less than a chunk when the Speaker is read
        last_audio = time.monotonic()
        silence_from = last_audio  # where silence starts, once it counts
        while not stop.is_set():
            try:
                played = self.speaker.read(timeout=_READ_SECONDS)
            except ValueError:  # closed meanwhile
                hand_over(None)
                return
            now = time.monotonic()
            sound = converter.convert(played) if played else b""
            began = now - len(sound) / chunk_bytes * _CHUNK_SECONDS  # `sound`, if any
            quiet = not played and now - last_audio >= _SILENCE_AFTER
            if quiet or began - silence_from >= _STOOD_STILL:
                frames = round((began - silence_from) * _MODEL.rate)
                silence_from += frames / _MODEL.rate
                silence = frames * _MODEL.frame_bytes
                # Each chunk goes as it's made: a process that stood still for minutes has
                # thousands due, and once kept them all in `pending`, copied for every chunk.
                while len(pending) + silence >= chunk_bytes:
                    if stop.is_set():
                        return
                    silence -= chunk_bytes - len(pending)
                    chunk, pending = pending + silent_chunk[len(pending) :], b""
                    hand_over(chunk)
                pending += bytes(silence)
            if played:
                pending += sound
                last_audio = silence_from = now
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
