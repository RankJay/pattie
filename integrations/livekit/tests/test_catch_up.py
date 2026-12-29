"""The Speaker's reader after the process stood still (the PC slept, `docker pause`, a
debugger): what it missed is filled in as silence, quickly."""

import asyncio
import time
from typing import cast

import pattie
import pytest
from livekit.plugins.pattie import input as input_module
from livekit.plugins.pattie.input import PattieAudioInput

FRAME = 960  # 10 ms of 16-bit mono at 48 kHz
SOUND = b"\x01\x20" * 120  # a quarter of a frame


class Script:
    """The Speaker and the clock the reader sees: each read takes so many seconds and
    returns these bytes. After the last one the Speaker is closed, which ends the reader."""

    closed = False

    def __init__(self, *reads: tuple[float, bytes]) -> None:
        self._reads = iter(reads)
        self._now = 1_000.0

    def monotonic(self) -> float:
        return self._now

    def read(self, timeout: float) -> bytes:
        seconds, played = next(self._reads, (0.0, None))
        if played is None:
            raise ValueError("closed")
        self._now += seconds
        return played


def read(
    monkeypatch: pytest.MonkeyPatch, script: Script, handed_over: list[int] | None = None
) -> list[bytes]:
    """The frames the reader hands over; `handed_over` gets how many came each time."""
    source = PattieAudioInput(cast("pattie.Speaker", script))
    monkeypatch.setattr(input_module, "time", script)
    got: list[bytes] = []

    def hand_over(audio: bytes, times: int) -> None:
        got.extend([audio] * times)
        if handed_over is not None:
            handed_over.append(times)

    source._read(hand_over)
    return got


def test_ten_missed_minutes_are_filled_in_at_once(monkeypatch: pytest.MonkeyPatch) -> None:
    began = time.perf_counter()
    got = read(monkeypatch, Script((600.0, b"")))
    took = time.perf_counter() - began

    # Every silent frame still comes. They were cut one by one off a single `bytes`
    # holding all the rest, which took over 25 s.
    assert abs(len(got) - 60_000) <= 1, len(got)
    assert set(got) == {bytes(FRAME)}
    assert took < 5.0, took


def test_silence_starts_inside_the_frame_the_sound_ended_in(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    got = read(monkeypatch, Script((0.01, SOUND), (600.0, b"")))

    assert got[0] == SOUND + bytes(FRAME - len(SOUND))
    assert abs(len(got) - 60_000) <= 1, len(got)
    assert set(got[1:]) == {bytes(FRAME)}


def test_what_was_missed_goes_before_sound_waiting_as_it_wakes(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    sound = SOUND * 20  # five frames
    heard = b"".join(read(monkeypatch, Script((600.0, sound), (0.3, b""))))

    # The service tells the time by the audio it got: LiveKit answered in the middle of
    # a sentence when this silence was left out.
    before, after = heard.split(sound)
    second = 2 * 48_000
    assert abs(len(before) + len(sound) - 600 * second) <= FRAME, len(before)
    assert 0.1 * second <= len(after) <= 0.3 * second
    assert not any(before)
    assert not any(after)


def test_a_short_stall_in_sound_isnt_filled_in(monkeypatch: pytest.MonkeyPatch) -> None:
    heard = b"".join(read(monkeypatch, Script((0.01, SOUND), (0.5, SOUND), (0.3, b""))))

    assert heard.startswith(2 * SOUND)


def test_the_reader_is_back_at_the_speaker_at_once(monkeypatch: pytest.MonkeyPatch) -> None:
    handed_over: list[int] = []
    read(monkeypatch, Script((0.01, SOUND), (600.0, b"")), handed_over)

    # Frame by frame kept it away for 0.3 to 3 s; the Speaker keeps 85 ms of sound.
    assert len(handed_over) == 2, handed_over


async def test_the_rest_of_the_agent_gets_its_turn_meanwhile(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    script = Script((60.0, b""))
    source = PattieAudioInput(cast("pattie.Speaker", script))
    monkeypatch.setattr(input_module, "time", script)
    in_a_row = longest = 0

    async def others() -> None:
        nonlocal in_a_row
        while True:
            in_a_row = 0
            await asyncio.sleep(0)

    task = asyncio.create_task(others())
    try:
        async with asyncio.timeout(10):
            for _ in range(5_999):
                await anext(source)
                assert source._reading is not None
                source._reading.join(5)  # the rest is waiting by now, all of it
                in_a_row += 1
                longest = max(longest, in_a_row)
    finally:
        task.cancel()
        source.close()

    # Without a turn in between, 34,000 frames held up the event loop for 0.8 s.
    assert longest <= 16, longest
