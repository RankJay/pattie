"""DeviceIO: an AgentSession's audio input and output on Pattie Devices."""

import asyncio
import contextlib
import threading
import time
from collections.abc import Callable
from typing import Self

from livekit import rtc
from livekit.agents import AgentSession
from livekit.agents.voice.io import AudioInput, AudioOutput, AudioOutputCapabilities

import pattie

# The Devices' format, and the one LiveKit is asked to hand the output: it resamples
# whatever the TTS makes, so the Playout converts nothing.
DEVICE_RATE = 48_000
_PCM = pattie.AudioFormat(DEVICE_RATE, "pcm16")


class PattieAudioOutput(AudioOutput):
    """What the agent says, played on its Microphone at the listeners' pace."""

    def __init__(self, microphone: pattie.Microphone) -> None:
        super().__init__(
            label="Pattie",
            # Pause is built here, on top of the Playout's interrupt: LiveKit pauses on
            # a cough or an "mm-hmm" and resumes if no words follow, where a sink that
            # can't pause loses the rest of the reply.
            capabilities=AudioOutputCapabilities(pause=True),
            sample_rate=DEVICE_RATE,
        )
        self._microphone = microphone
        self._playout = microphone.playout(_PCM)
        self._finishing: set[asyncio.Task[None]] = set()
        self._new_segment()

    def _new_segment(self) -> None:
        # The segment's audio is kept, so a resume can push again what wasn't heard.
        self._audio = bytearray()
        self._heard_before = 0  # frames played before the Playout's current content
        self._pushed = 0  # frames pushed into the Playout's current content
        self._started = False
        self._flushed = False
        self._paused = False

    async def capture_frame(self, frame: rtc.AudioFrame) -> None:
        await super().capture_frame(frame)
        if not self._started:
            self._started = True
            self.on_playback_started(created_at=time.time())
        data = bytes(frame.data)
        self._audio += data
        if not self._paused:
            self._pushed += self._playout.push(data)

    def flush(self) -> None:
        super().flush()
        if self._pending_playback_count == 0:
            return  # already reported: a clear_buffer() came first
        self._flushed = True
        if not self._paused:  # a paused segment finishes once resumed
            self._schedule_finish()

    def _schedule_finish(self) -> None:
        frames = len(self._audio) // _PCM.frame_bytes
        task = asyncio.get_running_loop().create_task(self._finish(frames))
        self._finishing.add(task)
        task.add_done_callback(self._finishing.discard)

    async def _finish(self, frames: int) -> None:
        """Once the segment has been heard: how long it was."""
        # Short waits, so a closed Playout never leaves a thread behind.
        while not await asyncio.to_thread(self._playout.wait_idle, 0.1):
            pass
        self.on_playback_finished(playback_position=frames / DEVICE_RATE, interrupted=False)
        self._new_segment()

    def _cancel_finish(self) -> None:
        for task in self._finishing:
            task.cancel()

    def pause(self) -> None:
        """Stops the voice within about 20 ms, remembering how far it got."""
        if self._paused or not self._started:
            return
        self._paused = True
        self._cancel_finish()
        # Not just heard_frames: what was already in the Device (its lead) still plays,
        # so only the discarded frames are pushed again on resume.
        cut = self._playout.interrupt()
        self._heard_before += self._pushed - cut.discarded_frames
        self._pushed = 0

    def resume(self) -> None:
        """Carries on from the frame where pause() stopped."""
        if not self._paused:
            return
        self._paused = False
        self._pushed = self._playout.push(
            bytes(self._audio[self._heard_before * _PCM.frame_bytes :])
        )
        if self._flushed:
            self._schedule_finish()

    def clear_buffer(self) -> None:
        """Stops the voice within about 20 ms; the segment reports what was heard."""
        cut = self._playout.interrupt()
        heard = self._heard_before + (0 if self._paused else cut.heard_frames)
        self._cancel_finish()  # a flushed segment is reported here instead
        # The segment ends here even if it was never flushed, so the next frame opens
        # a new one in the base class's count.
        AudioOutput.flush(self)
        self._new_segment()
        if self._pending_playback_count > 0:
            self.on_playback_finished(playback_position=heard / DEVICE_RATE, interrupted=True)

    def close(self) -> None:
        self._playout.close()


_FRAME_SECONDS = 0.01  # 10 ms frames, as WebRTC and LiveKit's room input make
_FRAME_BYTES = round(DEVICE_RATE * _FRAME_SECONDS) * _PCM.frame_bytes
_SILENCE_AFTER = 0.05  # longer than a system packet; see PattieAudioInput._read


class PattieAudioInput(AudioInput):
    """What other apps play to the agent's Speaker, as 10 ms frames at 48 kHz, with
    silence while nothing plays (voice activity detection needs the quiet after a turn)."""

    def __init__(self, speaker: pattie.Speaker) -> None:
        super().__init__(label="Pattie")
        self._speaker = speaker
        self._frames: asyncio.Queue[bytes] | None = None
        self._reading: threading.Thread | None = None
        self._stop = threading.Event()

    async def __anext__(self) -> rtc.AudioFrame:
        if self._frames is None:
            self._start(asyncio.get_running_loop())
        assert self._frames is not None
        data = await self._frames.get()
        return rtc.AudioFrame(data, DEVICE_RATE, 1, len(data) // _PCM.frame_bytes)

    def _start(self, loop: asyncio.AbstractEventLoop) -> None:
        frames: asyncio.Queue[bytes] = asyncio.Queue()
        self._frames = frames

        def hand_over(data: bytes) -> None:
            with contextlib.suppress(RuntimeError):  # the loop closed
                loop.call_soon_threadsafe(frames.put_nowait, data)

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
            self._reading = None


class DeviceIO:
    """The agent's own microphone and speaker, as an AgentSession's audio output and
    input. The Devices exist from construction, so a meeting app can be pointed at them
    before the session starts.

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
        # read() hands back the frames' format: 16-bit mono at 48 kHz.
        self.speaker = pattie.Speaker(speaker_name, format=_PCM, _backend=_backend)
        self.output = PattieAudioOutput(self.microphone)
        self.input = PattieAudioInput(self.speaker)

    async def __aenter__(self) -> Self:
        return self

    async def __aexit__(self, *_exc: object) -> None:
        await self.aclose()

    def attach(self, session: AgentSession) -> None:
        """Makes these the session's audio input and output (before ``session.start()``),
        and closes the Devices when the session closes."""
        session.input.audio = self.input
        session.output.audio = self.output
        session.on("close", lambda _event: self._close())

    async def aclose(self) -> None:
        await asyncio.to_thread(self._close)  # up to one frame for the reader

    def _close(self) -> None:
        self.input.close()
        self.output.close()
        self.microphone.close()
        self.speaker.close()
