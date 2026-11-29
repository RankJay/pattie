"""PattieRealtimeAudio against a real PipeWire (Linux), with a real Pydantic AI session
and a local stand-in model: a recording of Agent Mic hears the model, and what another
app plays to Agent Speaker reaches the model.
Opt-in, as the SDK's own PipeWire tests are:
`PATTIE_PIPEWIRE=1 pytest tests/test_pipewire.py`."""

import array
import asyncio
import itertools
import math
import os
import sys
import tempfile
import time
import wave
from pathlib import Path

import pattie
import pytest
from pydantic_ai import Agent
from pydantic_ai.providers.openai import OpenAIProvider
from pydantic_ai.realtime.openai import OpenAIRealtimeModel
from realtime_stub import RealtimeStub
from websockets.sync.server import ServerConnection

from pydantic_ai_pattie import PattieRealtimeAudio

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


def model_at(stub: RealtimeStub) -> OpenAIRealtimeModel:
    return OpenAIRealtimeModel(
        "gpt-realtime", provider=OpenAIProvider(base_url=stub.base_url, api_key="test")
    )


async def test_a_recording_of_agent_mic_hears_the_model() -> None:
    name = f"PydanticAI Test Mic {os.getpid()}"

    def speaks(stub: RealtimeStub, ws: ServerConnection) -> None:
        time.sleep(0.8)  # the recorder links up
        stub.speak(ws, "resp_1", "item_1", tone(1.5, 24_000))
        stub.finish(ws, "resp_1", "item_1")

    stub = RealtimeStub(speaks)
    node = "pattie." + pattie.stable_id("microphone", name)
    async with PattieRealtimeAudio(mic_name=name, speaker_name=f"{name} Speaker") as audio:
        with tempfile.TemporaryDirectory() as folder:
            wav = Path(folder) / "heard.wav"
            recorder = await asyncio.create_subprocess_exec(
                *["pw-record", "--target", node, "--rate", "48000", "--channels", "1"],
                *["--format", "f32", str(wav)],
            )
            try:
                async with (
                    Agent(instructions="test").realtime(model_at(stub)).session() as session
                ):
                    running = asyncio.create_task(audio.run(session))
                    await asyncio.sleep(3.0)
                    running.cancel()
            finally:
                recorder.terminate()
                await asyncio.wait_for(recorder.wait(), 5)
                stub.close()
            rms, frequency = rms_and_frequency(wav_samples(wav), 48_000)

    assert abs(rms - 0.354) < 0.03, rms
    assert abs(frequency - 440) < 10, frequency


async def test_what_another_app_plays_to_agent_speaker_reaches_the_model() -> None:
    name = f"PydanticAI Test Speaker {os.getpid()}"
    stub = RealtimeStub(lambda _stub, _ws: None)
    node = "pattie." + pattie.stable_id("speaker", name)
    async with PattieRealtimeAudio(mic_name=f"{name} Mic", speaker_name=name) as audio:
        with tempfile.TemporaryDirectory() as folder:
            played = Path(folder) / "played.wav"
            with wave.open(str(played), "wb") as out:
                out.setnchannels(1)
                out.setsampwidth(2)
                out.setframerate(48_000)
                out.writeframes(tone(1.5, 48_000))
            async with Agent(instructions="test").realtime(model_at(stub)).session() as session:
                running = asyncio.create_task(audio.run(session))
                await asyncio.sleep(0.3)
                player = await asyncio.create_subprocess_exec(
                    "pw-play", "--target", node, str(played)
                )
                await asyncio.wait_for(player.wait(), 10)
                await asyncio.sleep(0.5)
                running.cancel()
        stub.close()

    heard = [s / 32_768 for s in array.array("h", stub.input_audio)]
    rms, frequency = rms_and_frequency(heard, 24_000)
    assert abs(rms - 0.354) < 0.03, rms
    assert abs(frequency - 440) < 10, frequency
