"""A Device's Stats."""

from typing import ClassVar, final

@final
class Stats:
    """Audio a Device lost so far, and how much is waiting now, in frames at the
    Device's rate."""

    __hash__: ClassVar[None]
    @property
    def gap_frames(self) -> int:
        """Frames listeners heard as silence because the app fell behind."""
    @property
    def overflow_frames(self) -> int:
        """Frames dropped because there was no room for them."""
    @property
    def buffered_frames(self) -> int:
        """Frames waiting between the app and the system right now."""
