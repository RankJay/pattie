"""Async calls on one Device that overlap, or that are given up on: no audio is
mixed up or lost."""

import asyncio

import pytest
from system_side import as_floats, floats

from pattie import _testing
from pattie.aio import AsyncMicrophone, AsyncSpeaker


def test_two_writes_at_once_play_one_after_the_other(backend: _testing.FakeBackend) -> None:
    """A task per chunk is an easy way to write what a model sends."""
    heard: list[float] = []

    async def main() -> None:
        async with AsyncMicrophone("Agent Mic", _backend=backend) as mic:
            first = asyncio.create_task(mic.write(floats([0.25] * 24_000)))  # 0.5 s each
            second = asyncio.create_task(mic.write(floats([0.75] * 24_000)))
            while not (first.done() and second.done()) or mic.stats.buffered_frames:
                heard.extend(as_floats(backend.system_read(mic.id, 960) or b""))
                await asyncio.sleep(0.001)
            assert (await first, await second) == (24_000, 24_000)

    asyncio.run(main())

    assert [sample for sample in heard if sample] == [0.25] * 24_000 + [0.75] * 24_000


def test_waiting_for_playout_waits_for_a_write_in_progress(backend: _testing.FakeBackend) -> None:
    async def main() -> None:
        async with AsyncMicrophone("Agent Mic", _backend=backend) as mic:
            write = asyncio.create_task(mic.write(floats([0.5] * 48_000)))
            await asyncio.sleep(0)
            playout = asyncio.create_task(mic.wait_for_playout())
            while not playout.done():
                backend.system_read(mic.id, 960)
                await asyncio.sleep(0.001)
            assert write.done()

    asyncio.run(main())


def test_a_cancelled_write_lets_the_next_one_go(backend: _testing.FakeBackend) -> None:
    async def main() -> None:
        async with AsyncMicrophone("Agent Mic", _backend=backend) as mic:
            stuck = asyncio.create_task(mic.write(floats([0.5] * 480_000)))  # nobody records
            waiting = asyncio.create_task(mic.write(floats([0.5] * 480)))
            await asyncio.sleep(0.05)
            stuck.cancel()
            async with asyncio.timeout(10):
                while not waiting.done():
                    backend.system_read(mic.id, 960)
                    await asyncio.sleep(0.001)
            assert await waiting == 480

    asyncio.run(main())


@pytest.mark.parametrize("timed", [False, True])
def test_a_read_given_up_on_loses_nothing(backend: _testing.FakeBackend, timed: bool) -> None:
    """Its wait goes on in its thread for up to 100 ms, and what it takes there is the
    next read's."""

    async def read(speaker: AsyncSpeaker) -> bytes:
        return (await speaker.read_timed())[0] if timed else await speaker.read()

    async def main() -> bytes:
        async with AsyncSpeaker("Agent Speaker", _backend=backend) as speaker:
            with pytest.raises(TimeoutError):
                async with asyncio.timeout(0.02):
                    await read(speaker)
            backend.system_write(speaker.id, floats([0.25] * 480))
            await asyncio.sleep(0.15)  # past the end of that wait
            backend.system_write(speaker.id, floats([0.75] * 480))
            heard = b""
            async with asyncio.timeout(5):
                while len(heard) < 960 * 4:
                    heard += await read(speaker)
            return heard

    assert as_floats(asyncio.run(main())) == [0.25] * 480 + [0.75] * 480


def test_two_reads_at_once_each_get_their_own_audio(backend: _testing.FakeBackend) -> None:
    async def main() -> list[bytes]:
        async with AsyncSpeaker("Agent Speaker", _backend=backend) as speaker:
            reads = [asyncio.create_task(speaker.read()) for _ in range(2)]
            await asyncio.sleep(0.02)
            backend.system_write(speaker.id, floats([0.25] * 480))
            await asyncio.wait(reads, return_when=asyncio.FIRST_COMPLETED)
            backend.system_write(speaker.id, floats([0.75] * 480))
            async with asyncio.timeout(5):
                return await asyncio.gather(*reads)

    assert [as_floats(data) for data in asyncio.run(main())] == [[0.25] * 480, [0.75] * 480]
