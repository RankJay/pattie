"""The transport against a real PipeWire (Linux): what a pipeline says is what a
recording of the bot's microphone hears, and what another app plays to the bot's
Speaker reaches the pipeline. Opt-in, as the SDK's own PipeWire tests are:
`PATTIE_PIPEWIRE=1 pytest tests/test_pipewire.py`."""

import array
import asyncio
import itertools
import math
import os
import sys
import tempfile
import wave
from pathlib import Path

import pattie
import pytest
from pipecat.frames.frames import InputAudioRawFrame, OutputAudioRawFrame
from pipecat.tests.utils import SleepFrame, run_test

from pipecat_pattie import PattieTransport, PattieTransportParams

pytestmark = pytest.mark.skipif(
    sys.platform != "linux" or os.environ.get("PATTIE_PIPEWIRE") != "1",
    reason="needs a running PipeWire with pw-record and pw-play; set PATTIE_PIPEWIRE=1",
)


def tone(seconds: float, rate: int = 24_000) -> bytes:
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


async def test_a_recording_of_the_bots_microphone_hears_what_the_pipeline_says() -> None:
    name = f"Pipecat Test Mic {os.getpid()}"
    transport = PattieTransport(
        PattieTransportParams(
            audio_out_enabled=True,
            audio_out_sample_rate=24_000,
            audio_out_end_silence_secs=0,
            mic_name=name,
        )
    )
    node = "pattie." + pattie.stable_id("microphone", name)
    with tempfile.TemporaryDirectory() as folder:
        wav = Path(folder) / "heard.wav"
        recorder = await asyncio.create_subprocess_exec(
            *["pw-record", "--target", node, "--rate", "48000", "--channels", "1"],
            *["--format", "f32", str(wav)],
        )
        try:
            await asyncio.sleep(0.5)  # the recorder links up
            speech = OutputAudioRawFrame(audio=tone(2.0), sample_rate=24_000, num_channels=1)
            await run_test(transport.output(), frames_to_send=[speech, SleepFrame(sleep=0.3)])
        finally:
            recorder.terminate()
            await asyncio.wait_for(recorder.wait(), timeout=5)
        heard = wav_samples(wav)

    # The tone's stretch, from its first loud sample to its last: dropping the
    # quiet samples one by one would drop those near every zero crossing too,
    # and the measured frequency would come out about 6% high.
    loud = [i for i, s in enumerate(heard) if abs(s) > 0.05]
    assert loud, f"heard {len(heard)} samples, none loud"
    tone_part = heard[loud[0] : loud[-1] + 1]
    assert len(tone_part) > 48_000, f"heard {len(heard)} samples, {len(tone_part)} of tone"
    steady = tone_part[4_800:-4_800]
    rms = math.sqrt(sum(s * s for s in steady) / len(steady))
    rising = sum(1 for a, b in itertools.pairwise(steady) if a < 0 <= b)
    frequency = rising / (len(steady) / 48_000)
    assert abs(rms - 0.354) < 0.03, rms
    assert abs(frequency - 440) < 10, frequency


async def test_what_another_app_plays_to_the_bots_speaker_reaches_the_pipeline() -> None:
    name = f"Pipecat Test Speaker {os.getpid()}"
    transport = PattieTransport(
        PattieTransportParams(
            audio_in_enabled=True,
            audio_in_sample_rate=48_000,
            speaker_name=name,
        )
    )
    node = "pattie." + pattie.stable_id("speaker", name)

    async def another_app_plays() -> None:
        with tempfile.TemporaryDirectory() as folder:
            played = Path(folder) / "played.wav"
            with wave.open(str(played), "wb") as out:
                out.setnchannels(1)
                out.setsampwidth(2)
                out.setframerate(48_000)
                out.writeframes(tone(1.5, 48_000))
            await asyncio.sleep(0.5)  # the transport is reading
            player = await asyncio.create_subprocess_exec("pw-play", "--target", node, str(played))
            await asyncio.wait_for(player.wait(), 10)

    playing = asyncio.create_task(another_app_plays())
    down, _ = await run_test(transport.input(), frames_to_send=[SleepFrame(sleep=3.0)])
    await playing
    got = [f for f in down if isinstance(f, InputAudioRawFrame)]
    heard = [s / 32_768 for s in array.array("h", b"".join(f.audio for f in got))]

    # Over the tone's stretch less a tenth of a second each end. PipeWire plays
    # in quanta of about 21 ms; silence slipped in between them would cut holes
    # in the tone, and its RMS would come out low.
    loud = [i for i, s in enumerate(heard) if abs(s) > 0.05]
    assert loud, f"heard {len(heard)} samples, none loud"
    steady = heard[loud[0] + 4_800 : loud[-1] - 4_800]
    assert len(steady) > 24_000, f"{len(steady)} samples of steady tone"
    rms = math.sqrt(sum(s * s for s in steady) / len(steady))
    rising = sum(1 for a, b in itertools.pairwise(steady) if a < 0 <= b)
    frequency = rising / (len(steady) / 48_000)
    assert abs(rms - 0.354) < 0.03, rms
    assert abs(frequency - 440) < 10, frequency
