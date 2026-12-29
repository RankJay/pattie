"""_Core: the Devices, the agent's Playout and the thread that reads the Speaker,
shared by the sync and async interfaces so they behave the same."""

import logging
import threading
import time
from collections.abc import Callable

import pattie

_log = logging.getLogger("pattie.elevenlabs")

# What an ElevenLabs Agent takes by default (its `pcm_16000` input), and how
# much of it each input_callback call carries unless told otherwise.
AGENT_INPUT = pattie.AudioFormat(16_000, "pcm16")
DEFAULT_CHUNK_MS = 100

_READ_SECONDS = 0.01  # how long one wait for the Speaker lasts
_SILENCE_AFTER = 0.05  # longer than a system packet; see _Core._read_speaker
# Time missing just before sound counts as silence from here on: the process stood still
# (`docker pause`, a debugger, a sleeping Windows PC; Linux's clock stops in its sleep).
# Less is a reader that came late, and silence would cut holes in the sound.
_STOOD_STILL = 1.0


def parse_output_format(name: str) -> pattie.AudioFormat:
    """An agent's output format, in the words of its ElevenLabs settings."""
    match name.split("_"):
        case ["pcm", rate] if rate.isdigit():
            return pattie.AudioFormat(int(rate), "pcm16")
        case ["ulaw", "8000"]:
            return pattie.AudioFormat(8_000, "ulaw")
    raise ValueError(
        f"agent_output_format={name!r} can't be played as it streams: set the agent's "
        "output format to a pcm_* rate such as pcm_16000 (or ulaw_8000) in its "
        "ElevenLabs settings, and pass the same here"
    )


def output_format_of(agent: object) -> str:
    """The agent's output format, from its settings (``agents.get()``), after checking it
    listens at the rate this interface sends."""
    config = getattr(agent, "conversation_config", None)
    asr = getattr(config, "asr", None)
    listens = getattr(asr, "user_input_audio_format", None) or "pcm_16000"
    if listens != "pcm_16000":
        raise ValueError(
            f"the agent expects {listens} input; set its input audio format to pcm_16000 "
            "in its ElevenLabs settings (Advanced), which is what the interface sends"
        )
    tts = getattr(config, "tts", None)
    return getattr(tts, "agent_output_audio_format", None) or "pcm_16000"


class _Core:
    """The Devices are created with it, so they can be picked in a meeting app
    before the conversation starts; closed by stop(); created again (same names,
    so the same endpoints) by a later start()."""

    def __init__(
        self,
        mic_name: str,
        speaker_name: str,
        agent_output_format: str,
        input_chunk_ms: int,
        backend: object,
    ) -> None:
        self._agent_output = parse_output_format(agent_output_format)
        self._input_chunk_ms = input_chunk_ms
        self._mic_name = mic_name
        self._speaker_name = speaker_name
        self._backend = backend
        self.microphone: pattie.Microphone
        self.speaker: pattie.Speaker
        self._open()
        self._reading: threading.Thread | None = None
        self._stop_reading = threading.Event()  # one per start()
        self._playout: pattie.Playout | None = None
        self.last_interruption: pattie.Interrupted | None = None

    def _open(self) -> None:
        self.microphone = pattie.Microphone(self._mic_name, _backend=self._backend)
        try:
            # read() hands back what ElevenLabs takes: 16-bit mono at 16 kHz.
            self.speaker = pattie.Speaker(
                self._speaker_name, format=AGENT_INPUT, _backend=self._backend
            )
        except Exception:
            self.microphone.close()  # both or neither: a retry finds the name free
            raise

    def start(self, hand_over: Callable[[bytes], None]) -> None:
        """Opens the agent's voice and starts reading the Speaker, handing each
        chunk to `hand_over` on the reading thread."""
        if self.microphone.closed or self.speaker.closed:
            self.microphone.close()
            self.speaker.close()
            self._open()
        self._playout = self.microphone.playout(self._agent_output)
        self._stop_reading = threading.Event()
        self._reading = threading.Thread(
            target=self._read_speaker,
            args=(self.speaker, hand_over, self._stop_reading),
            name="pattie-speaker",
            daemon=True,
        )
        self._reading.start()

    def stop(self) -> None:
        """Ends the reading first, so `hand_over` is never called once this has
        returned; then the voice and the Devices. The SDK also calls this from inside
        `hand_over`, when a send finds the connection gone: on the reading thread, which
        can't wait for itself but stops as soon as this returns to it."""
        self._stop_reading.set()
        reading, self._reading = self._reading, None
        if reading is not None and reading is not threading.current_thread():
            reading.join()
        if self._playout is not None:
            self._playout.close()
            self._playout = None
        self.microphone.close()
        self.speaker.close()

    def output(self, audio: bytes) -> None:
        """Queues the agent's audio; returns at once."""
        if self._playout is not None:
            self._playout.push(audio)

    def interrupt(self) -> None:
        """Drops what hasn't been heard yet, within about 20 ms."""
        if self._playout is None:
            return
        cut = self._playout.interrupt()
        self.last_interruption = cut
        _log.info("interrupted: %d ms of the reply was heard", cut.heard_ms)

    def _read_speaker(
        self,
        speaker: pattie.Speaker,
        hand_over: Callable[[bytes], None],
        stop: threading.Event,
    ) -> None:
        """On its own thread until stop(): hands over what the Speaker plays, in
        chunks of input_chunk_ms, or silence while nothing plays, as a real
        microphone keeps sending (ElevenLabs needs the quiet after a turn to
        know it ended). A wait ends as soon as the Speaker has audio; silence is
        paced by the clock, not by how long a wait took, since Windows rounds
        short waits up to its timer tick.

        Quiet counts as silence only after _SILENCE_AFTER, whatever the chunk: the
        system plays in packets (about 21 ms on PipeWire), and silence between them
        would cut holes in the sound. Once it counts, it starts where the audio
        stopped, so the agent hears a turn end as soon as it did."""
        seconds = self._input_chunk_ms / 1000
        chunk_bytes = round(AGENT_INPUT.rate * seconds) * AGENT_INPUT.frame_bytes
        silent_chunk = bytes(chunk_bytes)
        pending = b""  # always less than a chunk when the Speaker is read
        last_audio = time.monotonic()
        silence_from = last_audio  # where silence starts, once it counts
        while not stop.is_set():
            try:
                played = speaker.read(timeout=_READ_SECONDS)
            except ValueError:  # closed meanwhile
                return
            now = time.monotonic()
            began = now - len(played) / chunk_bytes * seconds  # `played`, if any
            quiet = not played and now - last_audio >= _SILENCE_AFTER
            if quiet or began - silence_from >= _STOOD_STILL:
                frames = round((began - silence_from) * AGENT_INPUT.rate)
                silence_from += frames / AGENT_INPUT.rate
                silence = frames * AGENT_INPUT.frame_bytes
                # Each chunk goes as it's made: a process that stood still for minutes has
                # thousands due, and once kept them all in `pending`, copied for every chunk.
                while len(pending) + silence >= chunk_bytes:
                    if stop.is_set():
                        return
                    silence -= chunk_bytes - len(pending)
                    chunk, pending = pending + silent_chunk[len(pending) :], b""
                    hand_over(chunk)
                pending += bytes(silence)
            if played:
                pending += played
                last_audio = silence_from = now
            while len(pending) >= chunk_bytes and not stop.is_set():
                chunk, pending = pending[:chunk_bytes], pending[chunk_bytes:]
                hand_over(chunk)
