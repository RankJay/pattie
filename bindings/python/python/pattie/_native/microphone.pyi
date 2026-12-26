"""A Microphone."""

from collections.abc import Buffer
from types import TracebackType
from typing import Self, final

from .clock_point import ClockPoint
from .format import AudioFormat
from .live import LiveWriter
from .playout import Playout
from .stats import Stats

@final
class Microphone:
    """A virtual microphone: audio the app writes is what other apps record.

    Other apps list it by `name` until it's closed. It runs at `rate` (44,100,
    48,000 or 96,000) with `channels` (1 to 8: mono, stereo, quad, 5.1 or 7.1
    layouts), fixed while it lives. `format` is what write() takes (32-bit float
    at the microphone's rate and channels when left out). With `strict=True`,
    lost audio raises AudioLost instead of logging a warning."""

    def __new__(
        cls,
        name: str,
        *,
        rate: int = 48_000,
        channels: int = 1,
        format: AudioFormat | None = None,  # noqa: A002
        strict: bool = False,
        _backend: object = None,
    ) -> Self: ...
    @property
    def id(self) -> int:
        """The driver's ID for this Device."""
    @property
    def format(self) -> AudioFormat:
        """What write() takes."""
    @property
    def rate(self) -> int:
        """The rate the microphone runs at."""
    @property
    def channels(self) -> int:
        """The microphone's channels."""
    @property
    def closed(self) -> bool:
        """Whether close() was called (or its `with` block left)."""
    def write(self, data: Buffer, timeout: float | None = None) -> int:
        """Writes `data` (in this microphone's format) at the pace listeners take it,
        blocking until all of it is in, so nothing is dropped. Returns how many of
        the microphone's frames went in: all of them, unless `timeout` (seconds)
        ran out or the microphone was closed from another thread meanwhile.

        A frame split between two writes is joined. After a write that `timeout` (or
        Ctrl+C) cut short, the next one is new audio, from its first byte. To write the
        rest again, start at the first frame that didn't go in; the count says which
        only if `format` has the microphone's own rate."""
    def write_nowait(self, data: Buffer) -> int:
        """Writes what fits right now without waiting; the rest is dropped and
        counted as Overflow (and logged, or raised with strict=True). Returns how
        many of the microphone's frames went in."""
    def wait_for_playout(self, timeout: float | None = None) -> bool:
        """Waits until listeners have taken everything written so far: True then,
        False if `timeout` (seconds) ran out first, or the microphone was closed."""
    @property
    def played_frames(self) -> int:
        """Frames listeners have taken so far. Never waits for a write in
        progress: it's the count in the Device's clock (the same read counter)."""
    @property
    def played_ms(self) -> int:
        """`played_frames` in whole milliseconds."""
    @property
    def stats(self) -> Stats:
        """What was lost so far, and what's waiting (a Stats). Never waits for a write
        in progress, so a meter can read it at any time."""
    def playout(self, format: AudioFormat | None = None) -> Playout:  # noqa: A002
        """The microphone as a voice agent's output: push() audio as fast as a model
        sends it, interrupt() it the moment someone talks over it.
        It takes the microphone's one writer, so it can't be mixed with write().
        Closing the microphone closes it too."""
    def live_writer(self, format: AudioFormat | None = None) -> LiveWriter:  # noqa: A002
        """The microphone as the input of a live source: audio relayed in real time
        from something with its own clock (a network call, a capture card), pushed
        as it arrives in `format` (the microphone's own when left out). It's held
        at about 40 ms and kept there for hours by resampling a few ppm to the
        device's real rate (drift compensation). For a voice agent's replies, use
        playout(). It takes the microphone's one writer; closing the microphone
        closes it too."""
    @property
    def clock(self) -> ClockPoint | None:
        """Where listeners had got to at the system's latest pass (a ClockPoint), or None
        before it first ran. Never waits for a write in progress."""
    @property
    def next_play_time(self) -> float | None:
        """When the next frame written will be taken, as a `time.perf_counter()`
        time: for keeping audio in step with video. None before the system first
        ran. Never in the past: while nobody records it's now. Never waits for a
        write in progress."""
    def close(self) -> None:
        """Removes the microphone, and ends its Playout or LiveWriter if one is open.
        A write or wait in progress in another thread stops at once and returns
        what it managed. Closing twice is fine."""
    def __enter__(self) -> Self: ...
    def __exit__(
        self,
        kind: type[BaseException] | None,
        value: BaseException | None,
        traceback: TracebackType | None,
    ) -> bool: ...
