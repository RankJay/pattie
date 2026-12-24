"""_PlayoutTracker: how far the listeners are into the model's reply."""

import pattie
from agents.realtime.model import RealtimePlaybackState, RealtimePlaybackTracker


class _PlayoutTracker(RealtimePlaybackTracker):
    """How far the listeners are into the model's reply, read from the Playout when the
    SDK asks: at a barge-in it asks before anything is cut, and the answer becomes the
    truncation's audio_end_ms.

    Positions count Device frames since the Playout opened, minus what an interrupt
    dropped: taken = pushed - still queued. That includes the Device's lead (a packet or
    two the system holds but hasn't played), so it runs ahead by at most ~40 ms."""

    def __init__(self) -> None:
        super().__init__()
        self._playout: pattie.Playout | None = None
        self._rate = 48_000
        self._pushed = 0
        # (item_id, content_index, first frame, frame past the last), oldest first
        self._items: list[tuple[str, int, int, int]] = []

    def _attach(self, playout: pattie.Playout | None, rate: int) -> None:
        self._playout, self._rate = playout, rate
        self._pushed = 0
        self._items.clear()

    def _pushed_audio(self, item_id: str, content_index: int, frames: int) -> None:
        end = self._pushed + frames
        if self._items and self._items[-1][:2] == (item_id, content_index):
            self._items[-1] = (item_id, content_index, self._items[-1][2], end)
        else:
            self._items.append((item_id, content_index, self._pushed, end))
        self._pushed = end

    def _dropped(self, frames: int) -> None:
        """An interrupt dropped the newest `frames`: the items end where the audio does.
        The SDK doesn't always call on_interrupted() after one (a guardrail that stops a
        reply still queued, say), and an item left at its old length would then be taken
        for the one playing, in place of the next reply."""
        self._pushed -= frames
        cut = [(i, index, at, min(end, self._pushed)) for i, index, at, end in self._items]
        # Those that never began go, but for the first where nothing else is left.
        self._items = [item for item in cut if item[2] < self._pushed] or cut[:1]

    def on_interrupted(self) -> None:
        super().on_interrupted()
        self._items.clear()

    def get_state(self) -> RealtimePlaybackState:
        if self._playout is None or not self._items:
            return {
                "current_item_id": None,
                "current_item_content_index": None,
                "elapsed_ms": None,
            }
        taken = self._pushed - self._playout.queued_frames
        # The oldest item not all taken; once everything has played, the last one.
        item_id, index, first, end = next(
            (item for item in self._items if taken < item[3]), self._items[-1]
        )
        frames = max(0, min(taken, end) - first)
        return {
            "current_item_id": item_id,
            "current_item_content_index": index,
            "elapsed_ms": frames * 1_000 / self._rate,
        }
