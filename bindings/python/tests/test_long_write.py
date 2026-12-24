"""A long write() converts its audio without stopping the app's other threads."""

import threading
import time

import pattie
from pattie import _testing


def test_a_long_write_converts_without_stopping_other_threads(
    backend: _testing.FakeBackend,
) -> None:
    minute = bytes(24_000 * 2 * 60)

    def share_held(mic: pattie.Microphone) -> float:
        """How much of a write (all of it converting) no other thread ran for."""
        longest, done = 0.0, False

        def spin() -> None:
            nonlocal longest
            last = time.perf_counter()
            while not done:
                now = time.perf_counter()
                longest, last = max(longest, now - last), now

        thread = threading.Thread(target=spin)
        thread.start()
        started = time.perf_counter()
        mic.write(minute, timeout=0)
        took = time.perf_counter() - started
        done = True
        thread.join()
        return longest / took

    with pattie.Microphone(
        "Agent Mic", format=pattie.AudioFormat(24_000, "pcm16"), _backend=backend
    ) as mic:
        # The best of five: on a loaded machine the other thread waits for a CPU too.
        assert min(share_held(mic) for _ in range(5)) < 0.5
