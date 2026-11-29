"""The interface against a real PipeWire (Linux): a recording of Agent Mic hears
what the agent says, and what another app plays to Agent Speaker reaches the
agent. Opt-in, as the SDK's own PipeWire tests are:
`PATTIE_PIPEWIRE=1 pytest tests/test_pipewire.py`."""

import array
import itertools
import math
import os
import subprocess
import sys
import tempfile
import threading
import time
import wave
from pathlib import Path

import pattie
import pytest

from elevenlabs_pattie import PattieAudioInterface

pytestmark = pytest.mark.skipif(
    sys.platform != "linux" or os.environ.get("PATTIE_PIPEWIRE") != "1",
    reason="needs a running PipeWire with pw-record and pw-play; set PATTIE_PIPEWIRE=1",
)


def tone(seconds: float, rate: int) -> bytes:
    """A 440 Hz tone at amplitude 0.5, 16-bit mono."""
    n = round(seconds * rate)
    return array.array(
        "h", (round(16_383 * math.sin(2 * math.pi * 440 * i / rate)) for i in range(n))
    ).tobytes()


def wav_samples(path: Path) -> list[float]:
    """The float samples of pw-record's WAV file (its `data` chunk)."""
    data = path.read_bytes()
    at = 12
    while at + 8 <= len(data):
        size = int.from_bytes(data[at + 4 : at + 8], "little")
        if data[at : at + 4] == b"data":
            return array.array("f", data[at + 8 : at + 8 + size - size % 4]).tolist()
        at += 8 + size + (size & 1)
    return []


def rms_and_frequency(samples: list[float], rate: int) -> tuple[float, float]:
    """Over the tone's stretch, from its first loud sample to its last, less a
    tenth of a second each end."""
    loud = [i for i, s in enumerate(samples) if abs(s) > 0.05]
    assert loud, f"{len(samples)} samples, none loud"
    steady = samples[loud[0] + rate // 10 : loud[-1] - rate // 10]
    assert len(steady) > rate // 2, f"{len(steady)} samples of steady tone"
    rms = math.sqrt(sum(s * s for s in steady) / len(steady))
    rising = sum(1 for a, b in itertools.pairwise(steady) if a < 0 <= b)
    return rms, rising / (len(steady) / rate)


def test_a_recording_of_agent_mic_hears_what_the_agent_says() -> None:
    name = f"ElevenLabs Test Mic {os.getpid()}"
    interface = PattieAudioInterface(mic_name=name, speaker_name=f"{name} Speaker")
    node = "pattie." + pattie.stable_id("microphone", name)
    with tempfile.TemporaryDirectory() as folder:
        wav = Path(folder) / "heard.wav"
        recorder = subprocess.Popen(
            [
                *["pw-record", "--target", node, "--rate", "48000", "--channels", "1"],
                *["--format", "f32", str(wav)],
            ]
        )
        interface.start(lambda _audio: None)
        try:
            time.sleep(0.5)  # the recorder links up
            interface.output(tone(1.5, 16_000))  # what ElevenLabs sends: pcm_16000
            time.sleep(2.0)
        finally:
            interface.stop()
            recorder.terminate()
            recorder.wait(timeout=5)
        rms, frequency = rms_and_frequency(wav_samples(wav), 48_000)

    assert abs(rms - 0.354) < 0.03, rms
    assert abs(frequency - 440) < 10, frequency


def test_what_another_app_plays_to_agent_speaker_reaches_the_agent() -> None:
    name = f"ElevenLabs Test Speaker {os.getpid()}"
    interface = PattieAudioInterface(mic_name=f"{name} Mic", speaker_name=name)
    node = "pattie." + pattie.stable_id("speaker", name)
    chunks: list[bytes] = []
    lock = threading.Lock()

    def input_callback(audio: bytes) -> None:
        with lock:
            chunks.append(audio)

    with tempfile.TemporaryDirectory() as folder:
        played = Path(folder) / "played.wav"
        with wave.open(str(played), "wb") as out:
            out.setnchannels(1)
            out.setsampwidth(2)
            out.setframerate(48_000)
            out.writeframes(tone(1.5, 48_000))
        interface.start(input_callback)
        try:
            subprocess.run(["pw-play", "--target", node, str(played)], check=True, timeout=10)
            time.sleep(0.5)
        finally:
            interface.stop()

    with lock:
        heard = [s / 32_768 for s in array.array("h", b"".join(chunks))]
    rms, frequency = rms_and_frequency(heard, 16_000)
    assert abs(rms - 0.354) < 0.03, rms
    assert abs(frequency - 440) < 10, frequency
