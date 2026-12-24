"""A Speaker."""

from collections.abc import Iterator
from types import TracebackType
from typing import Self, final

from .clock_point import ClockPoint
from .format import AudioFormat
from .stats import Stats

@final
class Speaker:
    """A virtual speaker: audio other apps play to it is what the app reads.

    Other apps list it by `name` until it's closed. It runs at `rate` with
    `channels`, as a Microphone does. `format` is what read() returns (32-bit
    float at the speaker's rate and channels when left out)."""

    def __new__(
        cls,
        name: str,
        *,
        rate: int = 48_000,
        channels: int = 1,
        format: AudioFormat | None = None,  # noqa: A002
        _backend: object = None,
    ) -> Self: ...
    @property
    def id(self) -> int:
        """The driver's ID for this Device."""
    @property
    def rate(self) -> int:
        """The rate the speaker runs at."""
    @property
    def channels(self) -> int:
        """The speaker's channels."""
    @property
    def closed(self) -> bool:
        """Whether close() was called (or its `with` block left)."""
    def read(self, timeout: float | None = 0.0) -> bytes:
        """Returns what other apps played since the last read, in this speaker's
        format, up to 100 ms of it. With `timeout` (seconds) it waits that long for
        audio when there's none yet; None waits as long as it takes. An empty
        result means nothing was played (or the speaker was closed meanwhile)."""
    def read_timed(self, timeout: float | None = 0.0) -> tuple[bytes, float | None]:
        """As read(), with when the first frame returned was played, as a
        `time.perf_counter()` time: the reference an echo canceller aligns the
        microphone with. `(b"", None)` when nothing was played. Counting on from it
        is right up to the first Overflow within the audio returned: what follows one
        was played later than that, by as long as it lasted."""
    @property
    def clock(self) -> ClockPoint | None:
        """Where the playing app had got to at the system's latest pass (a ClockPoint),
        or None before it first played. Never waits for a read in progress."""
    def __iter__(self) -> Iterator[bytes]: ...
    def __next__(self) -> bytes: ...
    @property
    def stats(self) -> Stats:
        """What was lost so far, and what's waiting (a Stats). Never waits for a read
        in progress, so a meter can read it at any time."""
    def close(self) -> None:
        """Removes the speaker. A read in progress in another thread stops at once
        and returns nothing. Closing twice is fine."""
    def __enter__(self) -> Self: ...
    def __exit__(
        self,
        kind: type[BaseException] | None,
        value: BaseException | None,
        traceback: TracebackType | None,
    ) -> bool: ...
