"""A Playout, and what an interrupt reports."""

from collections.abc import Buffer
from types import TracebackType
from typing import ClassVar, Self, final

@final
class Interrupted:
    """What interrupt() cut: the reply listeners were hearing and how much of it they
    heard, and how much was dropped before it reached them."""

    __hash__: ClassVar[None]
    @property
    def reply(self) -> str | None:
        """The reply's name as given to push(reply=...); None if it was pushed
        without one, or nothing was pushed."""
    @property
    def heard_frames(self) -> int:
        """Frames of the reply that listeners took, at the microphone's rate."""
    @property
    def discarded_frames(self) -> int:
        """Frames dropped from the queue."""
    @property
    def heard_ms(self) -> int:
        """`heard_frames` in whole milliseconds: what OpenAI Realtime's
        `conversation.item.truncate` takes as `audio_end_ms`."""

@final
class Playout:
    """A voice agent's output (Microphone.playout()): audio pushed at any speed is
    played at the listeners' pace; interrupt() stops it at once."""

    def push(self, data: Buffer, reply: str | None = None) -> int:
        """Queues audio (in the playout's format) after what's already queued, and
        returns at once. Returns how many of the microphone's frames were queued.
        `reply` names the reply it belongs to (OpenAI's item id): the same name
        goes on with that reply even after the audio stalled, and another starts
        a new one. Without it, a reply ends once all of it has played.

        Each reply starts on a whole frame: part of one left at the end of the last
        reply is dropped. So push audio that runs on without a break under one name,
        or none: a new name partway through a frame turns the rest to noise."""
    def interrupt(self) -> Interrupted:
        """Stops the current reply: whatever is still queued is dropped, and the
        result says which reply listeners were hearing and how much of it."""
    def wait_idle(self, timeout: float | None = None) -> bool:
        """Waits until everything pushed has been heard: True then, False if
        `timeout` (seconds) ran out first, or the Playout or its microphone was
        closed (from another thread, say: the wait then ends within about 10 ms)."""
    @property
    def queued_frames(self) -> int:
        """Frames waiting to be played."""
    def close(self) -> None:
        """Stops playing and gives the microphone's writer back. Closing twice is fine."""
    def __enter__(self) -> Self: ...
    def __exit__(
        self,
        kind: type[BaseException] | None,
        value: BaseException | None,
        traceback: TracebackType | None,
    ) -> bool: ...
