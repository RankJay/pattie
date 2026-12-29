"""AsyncMicrophone: a Microphone whose writes and waits are awaitable."""

import asyncio
from collections.abc import Buffer
from types import TracebackType
from typing import Self

from pattie._native import (
    AlreadyTaken,
    AudioFormat,
    ClockPoint,
    Converter,
    LiveWriter,
    Microphone,
    Stats,
    _audio_bytes,
)
from pattie.aio.pieces import _PIECE_SECONDS, _Waits
from pattie.aio.playout import AsyncPlayout
from pattie.aio.turns import _Turns

# One float sample, in bytes: a frame of the Microphone below is one per channel.
_SAMPLE_BYTES = 4


class AsyncMicrophone:
    """A virtual microphone for asyncio code. See ``pattie.Microphone``."""

    def __init__(
        self,
        name: str,
        *,
        rate: int = 48_000,
        channels: int = 1,
        format: AudioFormat | None = None,  # noqa: A002
        strict: bool = False,
        _backend: object = None,
    ) -> None:
        # The microphone below takes the Device's own format; this class converts
        # first. Then a write cut short by its 100 ms wait says exactly which
        # bytes went in, and the next wait carries on from there.
        self._device_format = AudioFormat(rate, "f32", channels=channels)
        self._format = format or self._device_format
        self._input = Converter(self._format, self._device_format)
        self._frame_bytes = _SAMPLE_BYTES * channels
        # What is converted at once, and the most one wait is handed: twice what
        # it can play in its 100 ms. Converting all of a long reply first would
        # hold up the event loop (50 ms for a minute of it), and handing a wait
        # the whole remainder would copy all of it every time (quadratic).
        piece_frames = round(self._format.rate * 2 * _PIECE_SECONDS)
        self._piece_bytes = self._format.frame_bytes * piece_frames
        self._mic = Microphone(
            name, rate=rate, channels=channels, strict=strict, _backend=_backend
        )
        self._waits = _Waits()
        # One write at a time, in the order they were called: each goes in a piece at
        # a time, and two at once took turns, piece by piece.
        self._writing = _Turns(self._start_clean)

    @property
    def id(self) -> int:
        """See ``Microphone.id``."""
        return self._mic.id

    @property
    def format(self) -> AudioFormat:
        """What write() takes."""
        return self._format

    @property
    def rate(self) -> int:
        """See ``Microphone.rate``."""
        return self._mic.rate

    @property
    def channels(self) -> int:
        """See ``Microphone.channels``."""
        return self._mic.channels

    @property
    def closed(self) -> bool:
        """See ``Microphone.closed``."""
        return self._mic.closed

    @property
    def played_ms(self) -> int:
        """See ``Microphone.played_ms``. Never waits."""
        return self._mic.played_ms

    @property
    def stats(self) -> Stats:
        """See ``Microphone.stats``. Never waits."""
        return self._mic.stats

    async def write(self, data: Buffer) -> int:
        """Writes ``data`` at the pace listeners take it, without blocking the
        event loop. Returns how many of the microphone's frames went in. Writes at
        once (a task per chunk, say) go in one after the other, in order.

        A frame split between two writes is joined. After a cancelled write, the next
        one is new audio, from its first byte: the rest of a frame left from before
        would be heard as noise. The microphone can't see the cancel of a task that
        hasn't started, or one that ``write_nowait()`` follows without an ``await``:
        a frame split before those stays."""
        # The caller may change or free anything but bytes while this waits.
        audio = memoryview(data if isinstance(data, bytes) else _audio_bytes(data))
        total = 0
        waited = False
        async with self._writing:
            for start in range(0, len(audio), self._piece_bytes):
                samples = memoryview(self._input.convert(audio[start : start + self._piece_bytes]))
                # A write that has waited is ahead of its listeners: the rest waits too.
                written = 0 if waited else self._write_now(samples)
                while written * self._frame_bytes < len(samples):
                    rest = samples[written * self._frame_bytes :]
                    written += await self._waits.run(self._mic.write, rest, _PIECE_SECONDS)
                    waited = True
                total += written
            if total and not waited:
                # An app that writes in a loop, and is slower than its listeners, never
                # has to wait: without this its other tasks, and a cancel, never got a
                # turn. Still in this write's turn, so that a cancel here counts as one.
                await asyncio.sleep(0)
        return total

    def _write_now(self, samples: memoryview) -> int:
        """Writes what fits without waiting, which needs no thread: going to one and
        back takes over ten times as long as the write. Returns how many frames went in."""
        if not samples or self._waits.any_running:
            return 0
        return self._mic.write(samples, 0)

    def write_nowait(self, data: Buffer) -> int:
        """Writes what fits right now; the rest is dropped (and logged). Never waits."""
        self._writing.clean = False
        samples = self._input.convert(data)
        try:
            return self._mic.write_nowait(samples)
        except AlreadyTaken:
            self._start_clean()
            raise

    def _start_clean(self) -> None:
        """Forgets the audio converted so far: a part of a frame, and what resampling
        remembers. What is written next is heard as on a new microphone."""
        self._input = Converter(self._format, self._device_format)

    async def wait_for_playout(self) -> None:
        """Waits until listeners have taken everything written so far, a write()
        still in progress included."""
        # Takes no turn, so a later write needn't wait for silence.
        await self._writing.wait()
        while not await self._waits.run(self._mic.wait_for_playout, _PIECE_SECONDS):
            pass

    def playout(self, format: AudioFormat | None = None) -> AsyncPlayout:  # noqa: A002
        """The microphone as a voice agent's output. See ``Microphone.playout``."""
        return AsyncPlayout(self._mic.playout(format or self._format))

    def live_writer(self, format: AudioFormat | None = None) -> LiveWriter:  # noqa: A002
        """The microphone as a live source's input, drift-compensated. Its push()
        never waits, so the sync ``LiveWriter`` serves asyncio code as it is. See
        ``Microphone.live_writer``."""
        return self._mic.live_writer(format or self._format)

    @property
    def clock(self) -> ClockPoint | None:
        """See ``Microphone.clock``. Never waits."""
        return self._mic.clock

    @property
    def next_play_time(self) -> float | None:
        """See ``Microphone.next_play_time``. Never waits."""
        return self._mic.next_play_time

    async def aclose(self) -> None:
        """Removes the microphone. Waits for a write in progress to finish its piece."""
        await self._waits.run(self._mic.close)
        self._waits.shut_down()

    async def __aenter__(self) -> Self:
        return self

    async def __aexit__(
        self,
        kind: type[BaseException] | None,
        value: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        await self.aclose()
