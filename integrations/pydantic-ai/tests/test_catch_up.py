"""The Speaker's reader after the process stood still (the PC slept, `docker pause`, a
debugger): what it missed is filled in as silence, quickly."""

import threading
import time

import pattie
import pytest
from pattie import _testing

from pydantic_ai_pattie import PattieRealtimeAudio
from pydantic_ai_pattie import audio as audio_module

CHUNK = 4_800  # 100 ms of 16-bit mono at 24 kHz
SOUND = b"\x01\x20" * 600  # a quarter of a chunk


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
    monkeypatch: pytest.MonkeyPatch, script: Script, stop_after: int | None = None
) -> list[bytes]:
    """What the reader hands over; told to stop at the `stop_after`th chunk, if given."""
    audio = PattieRealtimeAudio(_backend=_testing.FakeBackend())
    monkeypatch.setattr(audio, "speaker", script)
    monkeypatch.setattr(audio_module, "time", script)
    model = pattie.AudioFormat(24_000, "pcm16")
    converter = pattie.Converter(model, model)
    got: list[bytes] = []
    stop = threading.Event()

    def hand_over(chunk: bytes | None) -> None:
        if chunk is None:  # the Speaker closed
            return
        got.append(chunk)
        if len(got) == stop_after:
            stop.set()

    audio._read(converter, model, hand_over, stop)
    audio.microphone.close()
    return got


def test_ten_missed_minutes_are_filled_in_at_once(monkeypatch: pytest.MonkeyPatch) -> None:
    began = time.perf_counter()
    got = read(monkeypatch, Script((600.0, b"")))
    took = time.perf_counter() - began

    # Every silent chunk still comes. They were cut one by one off a single `bytes`
    # holding all the rest, which took 23 s.
    assert abs(len(got) - 6_000) <= 1, len(got)
    assert set(got) == {bytes(CHUNK)}
    assert took < 5.0, took


def test_ordinary_quiet_keeps_real_time(monkeypatch: pytest.MonkeyPatch) -> None:
    got = read(monkeypatch, Script((0.06, b""), *[(0.013, b"")] * 100))

    assert got == [bytes(CHUNK)] * 13  # 1.36 s, a few milliseconds at a time


def test_silence_starts_inside_the_chunk_the_sound_ended_in(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    got = read(monkeypatch, Script((0.01, SOUND), (600.0, b"")))

    assert got[0] == SOUND + bytes(CHUNK - len(SOUND))
    assert abs(len(got) - 6_000) <= 1, len(got)
    assert set(got[1:]) == {bytes(CHUNK)}


def test_what_was_missed_goes_before_sound_waiting_as_it_wakes(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    heard = b"".join(read(monkeypatch, Script((600.0, SOUND), (0.3, b""))))

    # The service tells the time by the audio it got: LiveKit answered in the middle of
    # a sentence when this silence was left out.
    before, after = heard.split(SOUND)
    second = 2 * 24_000
    assert abs(len(before) + len(SOUND) - 600 * second) <= 4, len(before)
    assert 0.1 * second <= len(after) <= 0.3 * second
    assert not any(before)
    assert not any(after)


def test_a_short_stall_in_sound_isnt_filled_in(monkeypatch: pytest.MonkeyPatch) -> None:
    heard = b"".join(read(monkeypatch, Script((0.01, SOUND), (0.5, SOUND), (0.3, b""))))

    assert heard.startswith(2 * SOUND)


def test_stopping_doesnt_wait_for_the_missed_silence(monkeypatch: pytest.MonkeyPatch) -> None:
    got = read(monkeypatch, Script((600.0, b"")), stop_after=3)

    assert len(got) == 3
