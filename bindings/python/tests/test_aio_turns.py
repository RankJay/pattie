"""Async writes and reads that never have to wait still take turns with the app's other
tasks: an app slower than its audio can be cancelled, and nothing is lost by it."""

import asyncio
from collections.abc import Awaitable, Callable

import pytest
from system_side import as_floats, floats

from pattie import _testing
from pattie.aio import AsyncMicrophone, AsyncSpeaker

CHUNK = floats([0.25] * 480)  # 10 ms
# How often the busy loops below go round before they give up on another task's turn.
MANY = 2_000


async def busy_writer(backend: _testing.FakeBackend, rounds: list[bytes]) -> None:
    """Always room: the listeners take each chunk before the next is written."""
    async with AsyncMicrophone("Agent Mic", _backend=backend) as mic:
        while len(rounds) < MANY:
            await mic.write(CHUNK)
            rounds.append(backend.system_read(mic.id, 480) or b"")


async def busy_reader(backend: _testing.FakeBackend, rounds: list[bytes]) -> None:
    """Always a backlog: more is played before each chunk is dealt with."""
    async with AsyncSpeaker("Agent Speaker", _backend=backend) as speaker:
        backend.system_write(speaker.id, CHUNK)
        async for chunk in speaker:
            rounds.append(chunk)
            if len(rounds) == MANY:
                break
            backend.system_write(speaker.id, CHUNK)


Busy = Callable[[_testing.FakeBackend, list[bytes]], Awaitable[None]]


@pytest.mark.parametrize("eager", [False, True])
@pytest.mark.parametrize("busy", [busy_writer, busy_reader])
def test_a_loop_that_never_waits_leaves_other_tasks_their_turn(
    backend: _testing.FakeBackend, busy: Busy, eager: bool
) -> None:
    async def main() -> int:
        if eager:
            asyncio.get_running_loop().set_task_factory(asyncio.eager_task_factory)
        turns = 0

        async def other() -> None:
            nonlocal turns
            while True:
                await asyncio.sleep(0)
                turns += 1

        task = asyncio.create_task(other())
        rounds: list[bytes] = []
        await busy(backend, rounds)
        assert rounds == [CHUNK] * MANY
        task.cancel()
        return turns

    assert asyncio.run(main()) >= MANY - 1


@pytest.mark.parametrize("busy", [busy_writer, busy_reader])
def test_a_loop_that_never_waits_can_be_cancelled(
    backend: _testing.FakeBackend, busy: Busy
) -> None:
    async def main() -> int:
        rounds: list[bytes] = []
        with pytest.raises(TimeoutError):
            async with asyncio.timeout(0):
                await busy(backend, rounds)
        return len(rounds)

    assert asyncio.run(main()) < 5


@pytest.mark.parametrize("timed", [False, True])
def test_a_cancelled_read_that_never_waited_loses_nothing(
    backend: _testing.FakeBackend, timed: bool
) -> None:
    async def read(speaker: AsyncSpeaker) -> bytes:
        return (await speaker.read_timed())[0] if timed else await speaker.read()

    async def main() -> bytes:
        async with AsyncSpeaker("Agent Speaker", _backend=backend) as speaker:
            backend.system_write(speaker.id, floats([0.25] * 480))
            cancelled = asyncio.create_task(read(speaker))
            await asyncio.sleep(0)  # it takes the audio, and gives the others their turn
            assert speaker.stats.buffered_frames == 0
            cancelled.cancel()
            with pytest.raises(asyncio.CancelledError):
                await cancelled
            backend.system_write(speaker.id, floats([0.75] * 480))
            async with asyncio.timeout(5):
                return await read(speaker) + await read(speaker)

    assert as_floats(asyncio.run(main())) == [0.25] * 480 + [0.75] * 480


def test_a_cancelled_write_that_never_waited_is_heard_once(backend: _testing.FakeBackend) -> None:
    async def main() -> bytes:
        async with AsyncMicrophone("Agent Mic", _backend=backend) as mic:
            cancelled = asyncio.create_task(mic.write(floats([0.25] * 480)))
            await asyncio.sleep(0)  # all of it goes in, and the others get their turn
            assert mic.stats.buffered_frames == 480
            cancelled.cancel()
            with pytest.raises(asyncio.CancelledError):
                await cancelled
            async with asyncio.timeout(5):
                assert await mic.write(floats([0.75] * 480)) == 480
            return backend.system_read(mic.id, 960) or b""

    assert as_floats(asyncio.run(main())) == [0.25] * 480 + [0.75] * 480


@pytest.mark.parametrize("eager", [False, True])
def test_writes_at_once_go_in_in_order_whether_they_wait_or_not(
    backend: _testing.FakeBackend, eager: bool
) -> None:
    """The first has room for all of it, the second for a part, and the rest wait."""
    lengths = [480, 24_000, 480, 1, 4_800]
    heard: list[float] = []

    async def main() -> None:
        if eager:
            asyncio.get_running_loop().set_task_factory(asyncio.eager_task_factory)
        async with AsyncMicrophone("Agent Mic", _backend=backend) as mic:
            writes = [
                asyncio.create_task(mic.write(floats([(i + 1) / 8] * length)))
                for i, length in enumerate(lengths)
            ]
            while not all(write.done() for write in writes) or mic.stats.buffered_frames:
                heard.extend(as_floats(backend.system_read(mic.id, 480) or b""))
                await asyncio.sleep(0.001)
            assert [await write for write in writes] == lengths

    asyncio.run(main())

    expected = [(i + 1) / 8 for i, length in enumerate(lengths) for _ in range(length)]
    assert [sample for sample in heard if sample] == expected
