"""A LiveWriter and its stats."""

from collections.abc import Buffer
from types import TracebackType
from typing import Self, final

@final
class LiveStats:
    """How a LiveWriter is doing."""

    @property
    def queued_frames(self) -> int:
        """Frames waiting in its buffer: the latency it holds (about 40 ms)."""
    @property
    def correction_ppm(self) -> float:
        """The drift correction in use, in ppm: positive when the source runs fast."""
    @property
    def starved_frames(self) -> int:
        """Frames played as silence because the source fell behind: from then until
        the buffer has filled to its target again."""
    @property
    def dropped_frames(self) -> int:
        """Frames dropped because more than a second had piled up."""

@final
class LiveWriter:
    """A microphone's input for a live source (Microphone.live_writer()): audio
    relayed in real time from something with its own clock, held at about 40 ms
    and kept there for hours by drift compensation."""

    def push(self, data: Buffer) -> int:
        """Queues audio (in the writer's format) as it arrives from the source, and
        returns at once. Returns how many of the microphone's frames were queued."""
    @property
    def stats(self) -> LiveStats:
        """The latency it holds, the correction in use and what was lost (a LiveStats)."""
    def close(self) -> None:
        """Stops playing and gives the microphone's writer back. Closing twice is fine."""
    def __enter__(self) -> Self: ...
    def __exit__(
        self,
        kind: type[BaseException] | None,
        value: BaseException | None,
        traceback: TracebackType | None,
    ) -> bool: ...
