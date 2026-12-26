"""Whose turn it is to write, and what a write that was cut short leaves behind."""

import asyncio
from collections.abc import Callable
from types import TracebackType
from weakref import WeakMethod

from pattie._native import AlreadyTaken

# How a write ends that leaves converted audio which never went in.
_CUT_SHORT = (asyncio.CancelledError, AlreadyTaken)


class _Turns:
    """An ``async with`` lock that lets writes in one at a time, in the order they
    were called. Calls ``start_clean`` where a cancelled one's audio
    is missing: after the writes called before it, and before the ones called after it."""

    def __init__(self, start_clean: Callable[[], None]) -> None:
        # Weak: the AsyncMicrophone holds this object. If this held the microphone too,
        # one nobody uses would stay until Python's garbage collector ran.
        self._start_clean = WeakMethod(start_clean)
        self._lock = asyncio.Lock()
        self._called = 0
        # The number of the write whose turn it is, or that is next.
        self._current = 1
        # Writes cancelled while they waited for their turn, which hasn't come yet.
        self._cancelled: set[int] = set()
        # Whether nothing was written since the last clean start. That can take 0.4 ms of
        # the event loop, so a hundred writes cancelled at once do it once.
        self.clean = True

    async def __aenter__(self) -> None:
        self._called += 1
        number = self._called
        try:
            await self._lock.acquire()
        except asyncio.CancelledError:
            if number >= self._current:  # else a later write has overtaken it
                self._cancelled.add(number)
            if not self._lock.locked():
                self._skip_cancelled()
            raise
        if number != self._current:
            # Those in between were cancelled, but their tasks haven't run to say so.
            self._cancelled = {later for later in self._cancelled if later > number}
            self._current = number
            self._start_clean_once()
        self.clean = False

    async def __aexit__(
        self,
        kind: type[BaseException] | None,
        value: BaseException | None,
        traceback: TracebackType | None,
    ) -> None:
        if kind is not None and issubclass(kind, _CUT_SHORT):
            self._start_clean_once()
        self._current += 1
        self._skip_cancelled()
        self._lock.release()

    async def wait(self) -> None:
        """Waits for the writes called so far, without taking a turn."""
        async with self._lock:
            pass

    def _skip_cancelled(self) -> None:
        """Moves on to the next write that wasn't cancelled."""
        while self._current in self._cancelled:
            self._cancelled.remove(self._current)
            self._current += 1
            self._start_clean_once()

    def _start_clean_once(self) -> None:
        """Starts clean, unless nothing was written since the last time."""
        start_clean = self._start_clean()
        if start_clean is not None and not self.clean:
            start_clean()
            self.clean = True
