"""AsyncSpeaker: a Speaker whose reads are awaitable."""

import asyncio
from collections.abc import AsyncIterator
from concurrent.futures import Future
from types import TracebackType
from typing import Self

from pattie._native import (
    AudioFormat,
    ClockPoint,
    Speaker,
    Stats,
)
from pattie.aio.pieces import _PIECE_SECONDS, _Waits


class AsyncSpeaker:
    """A virtual speaker for asyncio code. See ``pattie.Speaker``.

    ``async for chunk in speaker`` yields audio as other apps play it."""

    def __init__(
        self,
        name: str,
        *,
        rate: int = 48_000,
        channels: int = 1,
        format: AudioFormat | None = None,  # noqa: A002
        _backend: object = None,
    ) -> None:
        self._speaker = Speaker(
            name, rate=rate, channels=channels, format=format, _backend=_backend
        )
        self._waits = _Waits()
        # One read at a time, and the wait it's on. A read that's cancelled leaves its
        # wait going in its thread, and the audio that one takes is the next read's.
        self._reading = asyncio.Lock()
        self._wait: Future[tuple[bytes, float | None]] | None = None

    @property
    def id(self) -> int:
        """See ``Speaker.id``."""
        return self._speaker.id

    @property
    def rate(self) -> int:
        """See ``Speaker.rate``."""
        return self._speaker.rate

    @property
    def channels(self) -> int:
        """See ``Speaker.channels``."""
        return self._speaker.channels

    @property
    def closed(self) -> bool:
        """See ``Speaker.closed``."""
        return self._speaker.closed

    @property
    def stats(self) -> Stats:
        """See ``Speaker.stats``. Never waits."""
        return self._speaker.stats

    async def read(self) -> bytes:
        """Waits for other apps to play something, and returns it."""
        return (await self.read_timed())[0]

    async def read_timed(self) -> tuple[bytes, float | None]:
        """Waits for other apps to play something, and returns it with when its
        first frame was played (a ``time.perf_counter()`` time)."""
        while True:
            data, first_at = await self._read_piece()
            if data:
                return data, first_at

    async def _read_piece(self) -> tuple[bytes, float | None]:
        """What was played, waiting up to 100 ms for some."""
        async with self._reading:
            if self._wait is None:
                self._wait = self._waits.start(self._speaker.read_timed, _PIECE_SECONDS)
            # wait() leaves what it waits on alone when it's cancelled.
            await asyncio.wait([asyncio.wrap_future(self._wait)])
            wait, self._wait = self._wait, None
            return wait.result()

    @property
    def clock(self) -> ClockPoint | None:
        """See ``Speaker.clock``."""
        return self._speaker.clock

    async def __aiter__(self) -> AsyncIterator[bytes]:
        # Short waits, so the loop notices aclose() and cancellation soon.
        while not self._speaker.closed:
            chunk, _ = await self._read_piece()
            if chunk:
                yield chunk

    async def aclose(self) -> None:
        """Removes the speaker."""
        await self._waits.run(self._speaker.close)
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
