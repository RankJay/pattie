"""Making and removing a Device can take a while (PipeWire takes up to 2 s when it's
busy). Meanwhile other Python threads, and an asyncio loop, go on."""

import asyncio
import sys
import threading
import time
from collections.abc import Callable, Iterator

import pytest

import pattie
from pattie import _testing
from pattie.aio import AsyncMicrophone, AsyncSpeaker

SLOW = 0.3
# Far below SLOW: whatever stood still this long waited for the Device.
MOST = 0.15


@pytest.fixture
def slow() -> _testing.FakeBackend:
    return _testing.FakeBackend(slow=SLOW)


def shortest(stall: Callable[[], float]) -> float:
    """The shortest of up to eight stalls, stopping at the first below MOST. A held
    GIL stalls every try; a machine with every core busy only some."""
    least = SLOW
    for _ in range(8):
        least = min(least, stall())
        if least < MOST:
            break
    return least


def others_stall(call: Callable[[], object], every: float = 0.005) -> float:
    """The longest that no other Python thread got to run during `call`, in seconds,
    seen by one that looks every `every` seconds (0: all the time)."""
    gaps: list[float] = []
    ticking, done = threading.Event(), threading.Event()

    def tick() -> None:
        last = time.monotonic()
        ticking.set()
        while not done.wait(every):
            now = time.monotonic()
            gaps.append(now - last)
            last = now
        gaps.append(time.monotonic() - last)

    thread = threading.Thread(target=tick)
    thread.start()
    ticking.wait()  # or it could miss the start of `call`
    try:
        call()
    finally:
        done.set()
        thread.join()
    return max(gaps)


async def longest_stall(task: asyncio.Task[object]) -> float:
    """The longest the event loop stood still until `task` was done, in seconds."""
    longest, last = 0.0, time.monotonic()
    while not task.done():
        await asyncio.sleep(0.005)
        now = time.monotonic()
        longest, last = max(longest, now - last), now
    await task
    return longest


@pytest.mark.parametrize("kind", [pattie.Microphone, pattie.Speaker])
def test_making_and_closing_a_device_lets_other_threads_run(
    slow: _testing.FakeBackend, kind: type[pattie.Microphone | pattie.Speaker]
) -> None:
    def making() -> float:
        made: list[pattie.Microphone | pattie.Speaker] = []
        stall = others_stall(lambda: made.append(kind("Agent", _backend=slow)))
        made[0].close()
        return stall

    def closing() -> float:
        return others_stall(kind("Agent", _backend=slow).close)

    assert shortest(making) < MOST
    assert shortest(closing) < MOST


@pytest.mark.parametrize("kind", [AsyncMicrophone, AsyncSpeaker])
def test_aclose_leaves_the_loop_free(
    slow: _testing.FakeBackend, kind: type[AsyncMicrophone | AsyncSpeaker]
) -> None:
    async def closing() -> float:
        device = kind("Agent", _backend=slow)
        return await longest_stall(asyncio.create_task(device.aclose()))

    assert shortest(lambda: asyncio.run(closing())) < MOST


@pytest.mark.parametrize("kind", [AsyncMicrophone, AsyncSpeaker])
def test_a_device_made_in_a_thread_leaves_the_loop_free(
    slow: _testing.FakeBackend, kind: type[AsyncMicrophone | AsyncSpeaker]
) -> None:
    async def making() -> float:
        task = asyncio.create_task(asyncio.to_thread(kind, "Agent", _backend=slow))
        longest = await longest_stall(task)
        await (await task).aclose()
        return longest

    assert shortest(lambda: asyncio.run(making())) < MOST


def test_close_returns_once_the_device_is_gone(slow: _testing.FakeBackend) -> None:
    """Also from a second thread that calls close() while the first still removes it:
    the name is free again when close() returns."""
    mic = pattie.Microphone("Agent Mic", _backend=slow)
    first = threading.Thread(target=mic.close)
    first.start()
    time.sleep(SLOW / 3)

    mic.close()

    pattie.Microphone("Agent Mic", _backend=slow).close()
    first.join()


@pytest.mark.parametrize("close", ["microphone", "playout then microphone"])
def test_closing_during_a_wait_idle_lets_other_threads_run(
    slow: _testing.FakeBackend, close: str
) -> None:
    """The waiting thread lets go of the Device before close() removes it: whoever
    lets go last removes it, and that thread holds the GIL."""

    def closing() -> float:
        mic = pattie.Microphone("Agent", _backend=slow)
        playout = mic.playout()
        playout.push(bytes(4 * 48_000))
        waiter = threading.Thread(target=playout.wait_idle)
        waiter.start()
        time.sleep(0.02)  # let it start waiting

        def both() -> None:
            if close != "microphone":
                playout.close()
            mic.close()
            waiter.join()

        return others_stall(both)

    assert shortest(closing) < MOST


@pytest.fixture
def quick_switches() -> Iterator[None]:
    """Threads that want the GIL get it within 0.1 ms, not 5 ms."""
    before = sys.getswitchinterval()
    sys.setswitchinterval(0.0001)
    yield
    sys.setswitchinterval(before)


@pytest.mark.usefixtures("quick_switches")
def test_an_interrupt_during_a_long_push_lets_other_threads_run(
    backend: _testing.FakeBackend,
) -> None:
    """It waits until the push has copied its audio (about 10 ms for ten minutes of it)."""
    model = pattie.AudioFormat(48_000, "pcm16")
    audio = bytes(2 * 48_000 * 600)

    with pattie.Microphone("Agent", _backend=backend) as mic, mic.playout(model) as playout:

        def stalled_part() -> float | None:
            """How much of the interrupt's wait it stopped the others for: 1 is all.
            None if it came before or after the copying, which says nothing."""
            push = threading.Thread(target=playout.push, args=(audio,))
            push.start()
            # The push takes its own copy with the GIL held. The next to run finds it
            # queueing that, without the GIL.
            time.sleep(0.001)
            waited = 0.0

            def interrupt() -> None:
                nonlocal waited
                started = time.monotonic()
                playout.interrupt()
                waited = time.monotonic() - started

            stall = others_stall(interrupt, every=0)
            push.join()
            return stall / waited if waited > 0.003 else None

        # A held GIL stalls every try, as in `shortest`.
        parts = [part for _ in range(30) if (part := stalled_part()) is not None]
        if not parts:
            pytest.skip("no interrupt came during the copying: this PC copies too fast")
        assert min(parts) < 0.5, parts
