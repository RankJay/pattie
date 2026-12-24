"""PattieAudioInput: what other apps play to the agent's Speaker, as frames."""

import asyncio
import contextlib
import threading
import time
from collections.abc import Callable

from livekit import rtc
from livekit.agents.voice.io import AudioInput
from livekit.plugins.pattie.output import _PCM, DEVICE_RATE

import pattie

_FRAME_SECONDS = 0.01  # 10 ms frames, as WebRTC and LiveKit's room input make
_FRAME_BYTES = round(DEVICE_RATE * _FRAME_SECONDS) * _PCM.frame_bytes
_SILENCE_AFTER = 0.05  # longer than a system packet; see PattieAudioInput._read


class PattieAudioInput(AudioInput):
    """What other apps play to the agent's Speaker, as 10 ms frames at 48 kHz, with
    silence while nothing plays (voice activity detection needs the quiet after a turn)."""

    def __init__(self, speaker: pattie.Speaker) -> None:
        super().__init__(label="Pattie")
        self._speaker = speaker
        self._frames: asyncio.Queue[bytes] = asyncio.Queue()
        self._attached = True
        self._reading: threading.Thread | None = None
        self._stop = threading.Event()

    def on_attached(self) -> None:
        super().on_attached()
        self._attached = True

    def on_detached(self) -> None:
        """LiveKit stops listening: ``session.input.set_audio_enabled(False)`` (a mute, or
        push-to-talk), or another input took its place. What is played meanwhile is
        dropped, as LiveKit's own inputs do, not kept for when it listens again."""
        super().on_detached()
        self._attached = False
        while not self._frames.empty():
            self._frames.get_nowait()

    async def __anext__(self) -> rtc.AudioFrame:
        if self._reading is None:
            self._start(asyncio.get_running_loop())
        data = await self._frames.get()
        return rtc.AudioFrame(data, DEVICE_RATE, 1, len(data) // _PCM.frame_bytes)

    def _start(self, loop: asyncio.AbstractEventLoop) -> None:
        def arrived(data: bytes) -> None:
            if self._attached:
                self._frames.put_nowait(data)

        def hand_over(data: bytes) -> None:
            with contextlib.suppress(RuntimeError):  # the loop closed
                loop.call_soon_threadsafe(arrived, data)

        self._reading = threading.Thread(
            target=self._read, args=(hand_over,), name="pattie-speaker", daemon=True
        )
        self._reading.start()

    def _read(self, hand_over: Callable[[bytes], None]) -> None:
        """On its own thread: what the Speaker plays, or silence paced by the clock,
        not by how long a wait took (Windows rounds short waits up to its tick).

        Quiet counts as silence only after _SILENCE_AFTER: the system plays in packets
        longer than a frame (PipeWire's default is about 21 ms), and silence between
        them would cut holes in the sound. Once it counts, the silence starts where the
        audio stopped, so the stream keeps real time."""
        pending = b""
        last_audio = time.monotonic()
        silence_due = last_audio + _FRAME_SECONDS
        while not self._stop.is_set():
            try:
                played = self._speaker.read(timeout=_FRAME_SECONDS)
            except ValueError:  # closed meanwhile
                return
            now = time.monotonic()
            if played:
                pending += played
                last_audio = now
                silence_due = now + _FRAME_SECONDS
            elif now - last_audio >= _SILENCE_AFTER:
                while silence_due <= now:
                    pending += bytes(_FRAME_BYTES - len(pending) % _FRAME_BYTES)
                    silence_due += _FRAME_SECONDS
            while len(pending) >= _FRAME_BYTES:
                frame, pending = pending[:_FRAME_BYTES], pending[_FRAME_BYTES:]
                hand_over(frame)

    def close(self) -> None:
        self._stop.set()
        if self._reading is not None:
            self._reading.join()
