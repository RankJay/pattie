"""Shared setup: Pattie's test backend plays the system's side of each Device
(Windows' audio engine, or PipeWire), so the interface runs without a driver."""

import array
import threading
import time

import pytest
from pattie import _testing
from pydantic_ai.providers.openai import OpenAIProvider
from pydantic_ai.realtime import RealtimeModelProfile
from pydantic_ai.realtime.openai import OpenAIRealtimeModel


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


def realtime_model(base_url: str, input_rate: int | None = None) -> OpenAIRealtimeModel:
    """Pydantic AI's OpenAI realtime model, pointed at a local stand-in server.
    `input_rate` overrides the profile's input rate, as a Gemini-style 16 kHz model has."""
    profile = RealtimeModelProfile(audio_input_sample_rate=input_rate) if input_rate else None
    return OpenAIRealtimeModel(
        "gpt-realtime",
        provider=OpenAIProvider(base_url=base_url, api_key="test"),
        profile=profile,
    )
