"""One reading of the Device clock."""

from typing import final

@final
class ClockPoint:
    """Where the system's side of a Device had got to, and when: its count had
    reached `frames` (at the Device's rate) at `at`, a `time.perf_counter()` time."""

    @property
    def frames(self) -> int:
        """Frames the system's side had taken (or played, for a speaker) in all."""
    @property
    def at(self) -> float:
        """When that was, as a `time.perf_counter()` time."""
