"""PattieInputTransport: what the meeting plays to the Speaker, as frames."""

import asyncio
import contextlib
import threading
import time
from collections.abc import Callable

import pattie
from pipecat.frames.frames import (
    CancelFrame,
    EndFrame,
    InputAudioRawFrame,
    StartFrame,
)
from pipecat.processors.frame_processor import FrameProcessorSetup
from pipecat.transports.base_input import BaseInputTransport

from pipecat_pattie.devices import _Devices
from pipecat_pattie.params import PattieTransportParams

# The input side's frame length: 20 ms, as a microphone's packets are.
_FRAME_SECONDS = 0.02
# How long the Speaker stays quiet before that counts as silence: longer than a
# system packet (PipeWire's default quantum is about 21 ms, a frame and a bit).
_SILENCE_AFTER = 0.05
# Time missing just before sound counts as silence from here on: the process stood still
# (`docker pause`, a debugger, a sleeping Windows PC; Linux's clock stops in its sleep).
# Less is a reader that came late, and silence would cut holes in the sound.
_STOOD_STILL = 1.0
# How many frames of a backlog go before other tasks get a turn on the loop.
_TURN_EVERY = 16


class PattieInputTransport(BaseInputTransport):
    """What the meeting app plays to the bot's Speaker, into the pipeline."""

    _params: PattieTransportParams

    def __init__(self, devices: _Devices, params: PattieTransportParams) -> None:
        super().__init__(params)
        self._devices = devices
        self._converter: pattie.Converter | None = None
        self._reader: asyncio.Task[None] | None = None
        # The thread that reads the Speaker, and how it's told to stop.
        self._reading: threading.Thread | None = None
        self._stop_reading = threading.Event()
        # Set (on the loop) once that thread has ended.
        self._read_ended: asyncio.Event | None = None

    async def setup(self, setup: FrameProcessorSetup) -> None:
        await super().setup(setup)
        self._devices.open()
        speaker = self._devices.speaker
        assert speaker is not None
        # What read() returns: float at the Speaker's own rate and channels.
        played = pattie.AudioFormat(speaker.rate, "f32", channels=speaker.channels)
        self._converter = pattie.Converter(
            played,
            pattie.AudioFormat(self.sample_rate, "pcm16", channels=self._params.audio_in_channels),
        )

    async def start(self, frame: StartFrame) -> None:
        await super().start(frame)
        if self._reader is None:
            self._reader = self.create_task(self._read_speaker(), name="pattie-speaker")
        await self.set_transport_ready(frame)

    async def stop(self, frame: EndFrame) -> None:
        await super().stop(frame)
        await self._stop_reader()

    async def cancel(self, frame: CancelFrame) -> None:
        await super().cancel(frame)
        await self._stop_reader()

    async def cleanup(self) -> None:
        try:
            await super().cleanup()
            await self._stop_reader()
        finally:
            self._devices.close_speaker()

    async def _stop_reader(self) -> None:
        self._stop_reading.set()
        if self._reader is not None:
            await self.cancel_task(self._reader)
            self._reader = None
        # Its wait ends within one frame. Waited for on the loop, not through
        # the thread pool, which may be the app's and busy.
        ended, self._read_ended, self._reading = self._read_ended, None, None
        if ended is not None:
            await ended.wait()

    async def _read_speaker(self) -> None:
        """Pushes, in order, the 20 ms frames the reading thread hands over."""
        frames: asyncio.Queue[bytes] = asyncio.Queue()

        def arrived(audio: bytes, times: int) -> None:
            for _ in range(times):
                frames.put_nowait(audio)

        self._stop_reading.clear()
        self._read_ended = asyncio.Event()
        self._reading = threading.Thread(
            target=self._read_frames,
            args=(self.get_event_loop(), arrived, self._read_ended.set),
            name="pattie-speaker",
            daemon=True,
        )
        self._reading.start()
        while True:
            if frames.qsize() % _TURN_EVERY == _TURN_EVERY - 1:
                # Taking from a backlog never waits: the rest of the bot gets its turn here.
                await asyncio.sleep(0)
            audio = await frames.get()
            await self.push_audio_frame(
                InputAudioRawFrame(
                    audio=audio,
                    sample_rate=self.sample_rate,
                    num_channels=self._params.audio_in_channels,
                )
            )

    def _read_frames(
        self,
        loop: asyncio.AbstractEventLoop,
        hand_over: Callable[[bytes, int], None],
        ended: Callable[[], None],
    ) -> None:
        try:
            self._read_until_stopped(loop, hand_over)
        finally:
            with contextlib.suppress(RuntimeError):  # the loop closed
                loop.call_soon_threadsafe(ended)

    def _read_until_stopped(
        self, loop: asyncio.AbstractEventLoop, hand_over: Callable[[bytes, int], None]
    ) -> None:
        """On its own thread, for as long as the transport reads: waits for what
        the Speaker plays, converts it, and hands over 20 ms frames of it, or of
        silence while nothing plays. Its own thread, not one of the app's pool
        per packet: a pool the app keeps busy can't starve it (it did: 0 frames
        in 10 s), and its waits and conversion release the GIL. A wait ends as
        soon as the Speaker has audio (Pattie wakes on the system's pass);
        silence is paced by the clock, not by how long a wait took (Windows
        rounds short waits up to its 15.6 ms timer tick), so the pipeline always
        gets real time's worth.

        Quiet counts as silence only after _SILENCE_AFTER: the system plays in
        packets longer than a frame, and silence slipped in between them cut
        holes in the sound (a tone played through PipeWire came out at 73% of
        its RMS). Once it counts, the silence starts where the audio stopped,
        so the stream keeps real time."""
        speaker, converter = self._devices.speaker, self._converter
        assert speaker is not None
        assert converter is not None
        frame_bytes = round(self.sample_rate * _FRAME_SECONDS) * 2 * self._params.audio_in_channels
        silent_frame = bytes(frame_bytes)
        pending = b""  # always less than a frame when the Speaker is read
        last_audio = time.monotonic()
        silence_due = last_audio + _FRAME_SECONDS  # where silence starts, once it counts
        while not self._stop_reading.is_set() and not speaker.closed:
            try:
                played = speaker.read(_FRAME_SECONDS)
            except ValueError:  # closed meanwhile
                return
            now = time.monotonic()
            sound = converter.convert(played) if played else b""
            began = now - len(sound) / frame_bytes * _FRAME_SECONDS  # `sound`, if any
            quiet = not played and now - last_audio >= _SILENCE_AFTER
            ready: list[tuple[bytes, int]] = []  # frames, and how many times each comes
            if (quiet or began - silence_due >= _STOOD_STILL) and silence_due <= began:
                missed = int((began - silence_due) / _FRAME_SECONDS) + 1
                silence_due += missed * _FRAME_SECONDS
                # Silence fills out a frame the audio ended partway through: a Windows
                # packet is 10 ms, and an odd number once held back all silence after.
                if pending:
                    ready.append((pending + silent_frame[len(pending) :], 1))
                    pending = b""
                    missed -= 1
                # All at once: minutes of it frame by frame kept this thread away
                # from the Speaker for up to 0.8 s, and the Speaker keeps 85 ms.
                ready.append((silent_frame, missed))
            if played:
                pending += sound
                last_audio = now
                silence_due = now + _FRAME_SECONDS
            while len(pending) >= frame_bytes:
                audio, pending = pending[:frame_bytes], pending[frame_bytes:]
                ready.append((audio, 1))
            try:
                for audio, times in ready:
                    loop.call_soon_threadsafe(hand_over, audio, times)
            except RuntimeError:  # the loop closed
                return
