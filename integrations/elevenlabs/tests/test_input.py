"""The input side: what the meeting app plays to Agent Speaker reaches the agent
as 100 ms chunks of 16 kHz 16-bit mono, with silence while nothing plays."""

import array
import threading
import time

from conftest import SystemPlay, f32
from pattie import _testing

from elevenlabs_pattie import PattieAudioInterface

CHUNK_BYTES = 3_200  # 100 ms of 16-bit mono at 16 kHz


class Collected:
    """input_callback: keeps every chunk, from whichever thread calls it."""

    def __init__(self) -> None:
        self.chunks: list[bytes] = []
        self._lock = threading.Lock()

    def __call__(self, audio: bytes) -> None:
        with self._lock:
            self.chunks.append(audio)

    def samples(self) -> list[int]:
        with self._lock:
            return array.array("h", b"".join(self.chunks)).tolist()


def test_audio_played_to_the_speaker_reaches_the_agent_in_100_ms_chunks(
    backend: _testing.FakeBackend,
) -> None:
    interface = PattieAudioInterface(_backend=backend)
    got = Collected()
    interface.start(got)
    try:
        app = SystemPlay(backend, interface.speaker.id, 0.5, seconds=0.5, delay=0.2)
        app.join()
        time.sleep(0.4)
    finally:
        interface.stop()

    assert got.chunks, "nothing reached the agent"
    assert all(len(c) == CHUNK_BYTES for c in got.chunks), {len(c) for c in got.chunks}
    # The 0.5 s played, once: 8,000 samples at 16 kHz, give or take the edges.
    loud = [s for s in got.samples() if s > 15_000]
    assert abs(len(loud) - 8_000) < 400, len(loud)


def test_the_chunks_can_be_the_sdks_recommended_250_ms(backend: _testing.FakeBackend) -> None:
    interface = PattieAudioInterface(input_chunk_ms=250, _backend=backend)
    got = Collected()
    interface.start(got)
    try:
        time.sleep(0.8)
    finally:
        interface.stop()

    assert got.chunks
    assert all(len(c) == 8_000 for c in got.chunks), {len(c) for c in got.chunks}


def test_while_nothing_plays_the_agent_hears_silence(backend: _testing.FakeBackend) -> None:
    interface = PattieAudioInterface(_backend=backend)
    got = Collected()
    interface.start(got)
    try:
        time.sleep(1.0)
    finally:
        interface.stop()

    # A real microphone keeps sending: ElevenLabs needs the quiet after a turn
    # to know it ended. About 1 s of 100 ms chunks, all silent.
    seconds = len(got.chunks) * 0.1
    assert 0.7 < seconds < 1.2, seconds
    assert all(len(c) == CHUNK_BYTES for c in got.chunks)
    assert not any(got.samples())


def test_short_chunks_dont_cut_silence_into_the_sound(backend: _testing.FakeBackend) -> None:
    interface = PattieAudioInterface(input_chunk_ms=20, _backend=backend)
    got = Collected()
    interface.start(got)
    try:
        time.sleep(0.1)
        # As PipeWire plays: packets of 1,024 frames, about 21 ms, longer than a chunk.
        started = time.monotonic()
        for n in range(20):
            backend.system_write(interface.speaker.id, f32([0.5] * 1_024))
            time.sleep(max(0.0, started + (n + 1) * 1_024 / 48_000 - time.monotonic()))
        time.sleep(0.2)
    finally:
        interface.stop()

    # Quiet once counted as silence after one chunk: 57 ms of holes in these 427 ms.
    samples = got.samples()
    loud = [n for n, s in enumerate(samples) if s > 15_000]
    holes = sum(1 for s in samples[loud[0] : loud[-1]] if s == 0)
    assert holes == 0, f"{holes / 16:.0f} ms of silence inside the sound"


def test_the_stream_keeps_real_time_through_pauses(backend: _testing.FakeBackend) -> None:
    interface = PattieAudioInterface(_backend=backend)
    got = Collected()
    began = time.monotonic()
    interface.start(got)
    try:
        for _ in range(6):  # 30 ms of sound, a third of a chunk, then quiet
            app = SystemPlay(backend, interface.speaker.id, 0.5, seconds=0.03)
            app.join()
            time.sleep(0.25)
    finally:
        ran = time.monotonic() - began
        interface.stop()

    # A pause used to start a whole chunk after the sound, and lose the rest of the chunk
    # each time (0.5 s of these 1.7 s): the agent heard turns end that much later.
    sent = len(got.samples()) / 16_000
    assert ran - 0.25 < sent < ran + 0.05, (sent, ran)
