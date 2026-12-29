"""PattieRealtimeAudio: a Pydantic AI RealtimeSession on Pattie Devices."""

import asyncio
import contextlib
import threading
import time
from collections.abc import AsyncIterator, Callable
from concurrent.futures import ThreadPoolExecutor
from typing import Self

import pattie
from pydantic_ai.realtime import RealtimeSession

# The Devices' own format; each session's rates are converted to and from it.
_DEVICE = pattie.AudioFormat(48_000, "f32")
_CHUNK_SECONDS = 0.1  # per send_audio chunk, as Pydantic AI suggests
_READ_SECONDS = 0.01  # how long one wait for the Speaker lasts
_SILENCE_AFTER = 0.05  # longer than a system packet; see _read
# Time missing just before sound counts as silence from here on: the process stood still
# (`docker pause`, a debugger, a sleeping Windows PC; Linux's clock stops in its sleep).
# Less is a reader that came late, and silence would cut holes in the sound.
_STOOD_STILL = 1.0
_WRITE_SECONDS = 0.05  # how long one wait for the listeners lasts
_PIECE_SECONDS = 0.2  # how much of the model's voice is converted at a time


class PattieRealtimeAudio:
    """The agent's own microphone and speaker for a Pydantic AI realtime session. The
    Devices exist from construction, so a meeting app can be pointed at them first.

    ``await audio.run(session)`` streams what Agent Speaker hears into the session and
    plays the model's voice on Agent Mic, paced by the listeners, so a session opened
    with ``handle_barge_in=True`` trims an interruption at what was really heard.

    Parameters:
        mic_name: The agent's microphone, as meeting apps list it.
        speaker_name: The agent's speaker, as meeting apps list it.
    """

    def __init__(
        self,
        *,
        mic_name: str = "Agent Mic",
        speaker_name: str = "Agent Speaker",
        _backend: object = None,
    ) -> None:
        self.microphone = pattie.Microphone(mic_name, _backend=_backend)
        try:
            self.speaker = pattie.Speaker(speaker_name, _backend=_backend)
        except Exception:
            self.microphone.close()  # both or neither: a retry finds the name free
            raise

    async def run(self, session: RealtimeSession) -> None:
        """Both directions, until the session ends, the Devices close or this is cancelled."""
        stop = threading.Event()
        try:
            async with asyncio.TaskGroup() as tasks:
                playing = tasks.create_task(self._play(session))
                listening = tasks.create_task(session.send_audio(self._listen(session, stop)))
                # With the Devices closed there's nothing to wait for: the voice would
                # wait for the model's next words. Else it plays its last ones out.
                listening.add_done_callback(lambda _: self.speaker.closed and playing.cancel())
        finally:
            stop.set()

    async def _listen(
        self, session: RealtimeSession, stop: threading.Event
    ) -> AsyncIterator[bytes]:
        """What Agent Speaker hears, at the session's input rate, in _CHUNK_SECONDS chunks."""
        loop = asyncio.get_running_loop()
        chunks: asyncio.Queue[bytes | None] = asyncio.Queue()
        model = pattie.AudioFormat(session.audio_input_sample_rate, "pcm16")

        def hand_over(chunk: bytes | None) -> None:  # on the reading thread
            with contextlib.suppress(RuntimeError):  # the loop closed
                loop.call_soon_threadsafe(chunks.put_nowait, chunk)

        reading = threading.Thread(
            target=self._read,
            args=(pattie.Converter(_DEVICE, model), model, hand_over, stop),
            name="pattie-speaker",
            daemon=True,
        )
        reading.start()
        try:
            while (chunk := await chunks.get()) is not None:
                yield chunk
        finally:
            stop.set()

    def _read(
        self,
        converter: pattie.Converter,
        model: pattie.AudioFormat,
        hand_over: Callable[[bytes | None], None],
        stop: threading.Event,
    ) -> None:
        """On its own thread: what the Speaker plays, converted, or silence paced by the
        clock. Quiet counts as silence only after _SILENCE_AFTER (the system plays in
        packets, about 21 ms on PipeWire, and silence between them would cut holes in
        the sound); then the silence starts where the audio stopped, keeping real time."""
        chunk_bytes = round(model.rate * _CHUNK_SECONDS) * model.frame_bytes
        frame_bytes = model.frame_bytes
        silent_chunk = bytes(chunk_bytes)
        pending = b""  # always less than a chunk when the Speaker is read
        last_audio = time.monotonic()
        silence_from = last_audio  # where silence starts, once it counts
        while not stop.is_set():
            try:
                played = self.speaker.read(timeout=_READ_SECONDS)
            except ValueError:  # closed meanwhile
                hand_over(None)
                return
            now = time.monotonic()
            sound = converter.convert(played) if played else b""
            began = now - len(sound) / chunk_bytes * _CHUNK_SECONDS  # `sound`, if any
            quiet = not played and now - last_audio >= _SILENCE_AFTER
            if quiet or began - silence_from >= _STOOD_STILL:
                frames = round((began - silence_from) * model.rate)
                silence_from += frames / model.rate
                silence = frames * frame_bytes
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
                pending += sound
                last_audio = silence_from = now
            while len(pending) >= chunk_bytes:
                chunk, pending = pending[:chunk_bytes], pending[chunk_bytes:]
                hand_over(chunk)

    async def _play(self, session: RealtimeSession) -> None:
        """The model's voice, one chunk at a time: each write returns as the listeners
        reach it, and only then is the next chunk pulled, which is the playback position
        handle_barge_in counts."""
        model = pattie.AudioFormat(session.audio_output_sample_rate, "pcm16")
        converter = pattie.Converter(model, _DEVICE)
        piece_bytes = round(model.rate * _PIECE_SECONDS) * model.frame_bytes
        loop = asyncio.get_running_loop()
        stop = threading.Event()
        # A thread of its own: the app's default pool may be busy, and the voice would wait.
        writer = ThreadPoolExecutor(max_workers=1, thread_name_prefix="pattie-mic")
        try:
            async for chunk in session.stream_audio():
                await loop.run_in_executor(
                    writer, self._write, chunk, converter, piece_bytes, stop
                )
        finally:
            stop.set()  # cancelled inside a chunk: the rest isn't said
            writer.shutdown(wait=False)

    def _write(
        self, chunk: bytes, converter: pattie.Converter, piece_bytes: int, stop: threading.Event
    ) -> None:
        """On the writer thread: `chunk`, at the pace the listeners take it. A model may
        send a whole reply as one chunk, so it's converted a piece at a time: all at once
        would hold up the event loop."""
        voice = memoryview(chunk)
        for at in range(0, len(voice), piece_bytes):
            audio = memoryview(converter.convert(voice[at : at + piece_bytes]))
            while audio:
                if stop.is_set():
                    return
                try:
                    frames = self.microphone.write(audio, timeout=_WRITE_SECONDS)
                except ValueError:
                    if self.microphone.closed:  # meanwhile
                        return
                    raise
                audio = audio[frames * _DEVICE.frame_bytes :]

    async def __aenter__(self) -> Self:
        return self

    async def __aexit__(self, *_exc: object) -> None:
        await self.aclose()

    async def aclose(self) -> None:
        self.microphone.close()
        self.speaker.close()
