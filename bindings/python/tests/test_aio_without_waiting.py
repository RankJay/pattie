"""Async writes and reads that needn't wait run on the event loop, without a thread,
and still never hold the loop up."""

import asyncio
import logging
import threading
from collections.abc import Awaitable, Callable
from typing import Any

import pytest
from system_side import as_floats, floats

from pattie import _testing
from pattie.aio import AsyncMicrophone, AsyncSpeaker

CHUNK = floats([0.25] * 480)  # 10 ms


def aio_threads() -> set[threading.Thread]:
    return {thread for thread in threading.enumerate() if thread.name.startswith("pattie-aio")}


class Watched:
    """A native Microphone or Speaker that notes each call made on the event loop
    while another call was still in its thread: that one could hold the loop up."""

    def __init__(self, native: object) -> None:
        self._native = native
        self._inside = 0
        self.held_up: list[str] = []

    def __getattr__(self, name: str) -> Any:
        value = getattr(self._native, name)
        if name not in {"write", "read_timed", "wait_for_playout", "close"}:
            return value

        def call(*args: object) -> object:
            if self._inside and threading.current_thread() is threading.main_thread():
                self.held_up.append(name)
            self._inside += 1
            try:
                return value(*args)
            finally:
                self._inside -= 1

        return call


def test_a_write_or_read_that_neednt_wait_uses_no_thread(backend: _testing.FakeBackend) -> None:
    before = aio_threads()

    async def main() -> set[threading.Thread]:
        async with (
            AsyncMicrophone("Agent Mic", _backend=backend) as mic,
            AsyncSpeaker("Agent Speaker", _backend=backend) as speaker,
        ):
            for _ in range(5):
                assert await mic.write(CHUNK) == 480
                assert as_floats(backend.system_read(mic.id, 480) or b"") == [0.25] * 480
                backend.system_write(speaker.id, CHUNK)
                assert await speaker.read() == CHUNK
            return aio_threads()

    assert asyncio.run(main()) <= before


async def cancelled_write(mic: AsyncMicrophone) -> None:
    write = asyncio.create_task(mic.write(floats([0.5] * 48_000)))  # nobody records
    await asyncio.sleep(0.02)
    write.cancel()


async def cancelled_wait(mic: AsyncMicrophone) -> None:
    mic.write_nowait(CHUNK)
    wait = asyncio.create_task(mic.wait_for_playout())
    await asyncio.sleep(0.02)
    wait.cancel()


async def close_in_progress(mic: AsyncMicrophone) -> None:
    asyncio.get_running_loop().call_soon(asyncio.ensure_future, mic.aclose())
    await asyncio.sleep(0.02)


@pytest.mark.parametrize("earlier", [cancelled_write, cancelled_wait, close_in_progress])
def test_a_write_never_holds_the_loop_up_behind_an_earlier_call(
    earlier: Callable[[AsyncMicrophone], Awaitable[None]],
) -> None:
    backend = _testing.FakeBackend(slow=0.2)  # so that the close takes a while

    async def main() -> list[str]:
        async with AsyncMicrophone("Agent Mic", _backend=backend) as mic:
            watched: Any = Watched(mic._mic)
            mic._mic = watched
            await earlier(mic)
            write = asyncio.create_task(mic.write(CHUNK))
            async with asyncio.timeout(5):
                while not write.done():
                    await asyncio.sleep(0.05)
                    backend.system_read(mic.id, 4_096)
            if earlier is close_in_progress:
                assert "closed" in str(write.exception())
            else:
                assert write.result() == 480
            return watched.held_up

    assert asyncio.run(main()) == []


def test_a_read_never_holds_the_loop_up_behind_a_close() -> None:
    backend = _testing.FakeBackend(slow=0.2)

    async def main() -> list[str]:
        speaker = AsyncSpeaker("Agent Speaker", _backend=backend)
        watched: Any = Watched(speaker._speaker)
        speaker._speaker = watched
        close = asyncio.create_task(speaker.aclose())
        await asyncio.sleep(0.02)
        with pytest.raises(ValueError, match="closed"):
            await speaker.read()
        await close
        return watched.held_up

    assert asyncio.run(main()) == []


@pytest.mark.parametrize("empty", [b"", CHUNK[:2]])  # and less than a frame
def test_a_closed_device_says_so_and_an_empty_write_does_nothing(
    backend: _testing.FakeBackend, empty: bytes
) -> None:
    async def main() -> None:
        mic = AsyncMicrophone("Agent Mic", _backend=backend)
        speaker = AsyncSpeaker("Agent Speaker", _backend=backend)
        assert await mic.write(empty) == 0
        mic.playout().close()  # the empty write left the microphone's one writer free
        await mic.aclose()
        await speaker.aclose()
        assert await mic.write(b"") == 0
        with pytest.raises(ValueError, match="closed"):
            await mic.write(CHUNK)
        with pytest.raises(ValueError, match="closed"):
            await speaker.read()
        assert [chunk async for chunk in speaker] == []

    asyncio.run(main())


@pytest.mark.parametrize("strict", [False, True])
def test_a_write_into_a_full_microphone_loses_and_reports_nothing(
    backend: _testing.FakeBackend, caplog: pytest.LogCaptureFixture, strict: bool
) -> None:
    async def main() -> None:
        async with AsyncMicrophone("Agent Mic", strict=strict, _backend=backend) as mic:
            for _ in range(3):
                with pytest.raises(TimeoutError):  # nobody records
                    async with asyncio.timeout(0.02):
                        await mic.write(CHUNK * 10)
            assert mic.stats.overflow_frames == 0

    with caplog.at_level(logging.DEBUG, "pattie"):
        asyncio.run(main())

    assert caplog.records == []
