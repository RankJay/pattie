"""PattieAudioOutput: what the agent says, out through its Microphone."""

import asyncio
import time
from concurrent.futures import ThreadPoolExecutor

from livekit import rtc
from livekit.agents.voice.io import AudioOutput, AudioOutputCapabilities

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
        self._closed = False
        self._finishing: set[asyncio.Task[None]] = set()
        # Its own threads for the waits, not the app's default pool: one the app keeps
        # busy never let a segment finish. Two, as a cancelled wait may still hold one.
        self._waits = ThreadPoolExecutor(max_workers=2, thread_name_prefix="pattie-playout")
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
        if self._closed:  # before it counts as a segment nobody would ever report
            raise ValueError("the agent's microphone is closed")
        await super().capture_frame(frame)
        data = bytes(frame.data)
        self._audio += data
        if not self._paused:
            self._play(data)

    def _play(self, data: bytes) -> None:
        if not self._started:
            self._started = True
            self.on_playback_started(created_at=time.time())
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
        loop = asyncio.get_running_loop()
        # Short waits, so a closed Playout never leaves a thread behind.
        while not await loop.run_in_executor(self._waits, self._playout.wait_idle, 0.1):
            pass
        self.on_playback_finished(playback_position=frames / DEVICE_RATE, interrupted=False)
        self._new_segment()

    def _cancel_finish(self) -> None:
        for task in self._finishing:
            task.cancel()

    def _cut(self) -> int:
        """Stops the voice; returns how many of the segment's frames were heard.

        Not from heard_frames: what was already in the Device (its lead) still plays, and
        the Playout takes a stall in the TTS for the end of a reply, so it would count
        only from the last stall."""
        try:
            cut = self._playout.interrupt()
        except ValueError:  # the app closed the microphone first: nobody can say
            return self._heard_before
        return self._heard_before + self._pushed - cut.discarded_frames

    def pause(self) -> None:
        """Stops the voice within about 20 ms, remembering how far it got. LiveKit also
        pauses before a segment's first frame, when someone is already talking: that
        segment then waits for the resume."""
        if self._paused or self._closed:
            return
        self._paused = True
        self._cancel_finish()
        self._heard_before = self._cut()
        self._pushed = 0

    def resume(self) -> None:
        """Carries on from the frame where pause() stopped."""
        if not self._paused or self._closed:
            return
        self._paused = False
        if rest := bytes(self._audio[self._heard_before * _PCM.frame_bytes :]):
            self._play(rest)
        if self._flushed:
            self._schedule_finish()

    def clear_buffer(self) -> None:
        """Stops the voice within about 20 ms; the segment reports what was heard."""
        if self._closed:
            return
        heard = self._cut()
        self._cancel_finish()  # a flushed segment is reported here instead
        # The segment ends here even if it was never flushed, so the next frame opens
        # a new one in the base class's count.
        AudioOutput.flush(self)
        self._new_segment()
        if self._pending_playback_count > 0:
            self.on_playback_finished(playback_position=heard / DEVICE_RATE, interrupted=True)

    def close(self) -> None:
        """Ends the voice, on the event loop. A segment still playing is reported as
        interrupted, so nobody waits for it forever; a session closed after its Devices
        may still clear or pause, which then does nothing."""
        self.clear_buffer()
        self._closed = True
        self._playout.close()
        self._waits.shutdown(wait=False)
