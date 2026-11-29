"""Shared setup: Pattie's test backend plays the system's side of each Device
(Windows' audio engine, or PipeWire), so DeviceIO runs without a driver."""

import array
import threading
import time
from pathlib import Path

import livekit
import pytest
from livekit import rtc
from pattie import _testing

# On Windows the livekit-local-inference wheel adds a livekit/__init__.py (a delvewheel
# DLL patch), so livekit is a regular package and an editable install from src/ can't
# add livekit.plugins to it. An installed wheel merges into the folder, as users get it;
# for these tests, src/livekit joins the package's path.
_SRC = str(Path(__file__).parent.parent / "src" / "livekit")
if _SRC not in livekit.__path__:
    livekit.__path__.append(_SRC)


@pytest.fixture
def backend() -> _testing.FakeBackend:
    """A fresh backend: as far as names and IDs go, a new app."""
    return _testing.FakeBackend()


def pcm16(value: float, frames: int) -> bytes:
    """`frames` mono 16-bit samples of a constant `value` (-1.0 to 1.0)."""
    return array.array("h", [round(value * 32_767)] * frames).tobytes()


def f32(values: list[float]) -> bytes:
    return array.array("f", values).tobytes()


class SystemPull:
    """The system recording a microphone at 48 kHz in real time, as a sound
    card does: on its own thread, it takes whatever 10 ms packets the wall
    clock says are due."""

    def __init__(self, backend: _testing.FakeBackend, device_id: int) -> None:
        self.taken: list[float] = []
        self._stop = threading.Event()

        def run() -> None:
            started, pulled = time.monotonic(), 0
            while not self._stop.is_set():
                due = int((time.monotonic() - started) * 100)  # packets so far
                while pulled < due:
                    got = backend.system_read(device_id, 480)
                    if got is not None:
                        self.taken.extend(array.array("f", got).tolist())
                    pulled += 1
                time.sleep(0.002)

        self._thread = threading.Thread(target=run, daemon=True)
        self._thread.start()

    def stop(self) -> list[float]:
        self._stop.set()
        self._thread.join()
        return self.taken


class SystemPlay:
    """Another app playing to a speaker in real time: 10 ms packets of `value`
    for `seconds`, on its own thread, after `delay`."""

    def __init__(
        self,
        backend: _testing.FakeBackend,
        device_id: int,
        value: float,
        seconds: float,
        delay: float = 0.0,
    ) -> None:
        def run() -> None:
            time.sleep(delay)
            started = time.monotonic()
            for n in range(round(seconds * 100)):
                backend.system_write(device_id, f32([value] * 480))
                time.sleep(max(0.0, started + (n + 1) * 0.01 - time.monotonic()))

        self._thread = threading.Thread(target=run, daemon=True)
        self._thread.start()

    def join(self) -> None:
        self._thread.join()


def frames(
    value: float, seconds: float, rate: int = 48_000, frame_ms: int = 10
) -> list[rtc.AudioFrame]:
    """`seconds` of a constant `value` as LiveKit AudioFrames: 16-bit mono, as a TTS sends."""
    per_frame = rate * frame_ms // 1000
    return [
        rtc.AudioFrame(pcm16(value, per_frame), rate, 1, per_frame)
        for _ in range(round(seconds * 1000 / frame_ms))
    ]
