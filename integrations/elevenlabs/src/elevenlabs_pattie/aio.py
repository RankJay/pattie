"""AsyncPattieAudioInterface: an ElevenLabs Agents ``AsyncConversation`` on Pattie
Devices."""

import asyncio
import contextlib
from collections.abc import Awaitable, Callable
from concurrent.futures import ThreadPoolExecutor
from typing import Any, Self

import pattie
from elevenlabs.client import AsyncElevenLabs
from elevenlabs.conversational_ai.conversation import AsyncAudioInterface

from elevenlabs_pattie.core import DEFAULT_CHUNK_MS, _Core, output_format_of


class AsyncPattieAudioInterface(AsyncAudioInterface):
    """``PattieAudioInterface`` for ``AsyncConversation``: the same Devices and
    behavior, with the SDK's ``input_callback`` awaited on the event loop, one
    chunk at a time and in order. Parameters are the same."""

    def __init__(
        self,
        *,
        mic_name: str = "Agent Mic",
        speaker_name: str = "Agent Speaker",
        agent_output_format: str = "pcm_16000",
        input_chunk_ms: int = DEFAULT_CHUNK_MS,
        _backend: object = None,
    ) -> None:
        self._core = _Core(mic_name, speaker_name, agent_output_format, input_chunk_ms, _backend)
        self._sender: asyncio.Task[None] | None = None
        self._stopped = asyncio.Event()  # one per start()

    @classmethod
    async def for_agent(cls, client: AsyncElevenLabs, agent_id: str, **kwargs: Any) -> Self:
        """``PattieAudioInterface.for_agent``, with the async client."""
        agent = await client.conversational_ai.agents.get(agent_id)
        return cls(agent_output_format=output_format_of(agent), **kwargs)

    @property
    def microphone(self) -> pattie.Microphone:
        """The agent's microphone: what it says."""
        return self._core.microphone

    @property
    def speaker(self) -> pattie.Speaker:
        """The agent's speaker: what it hears."""
        return self._core.speaker

    @property
    def last_interruption(self) -> pattie.Interrupted | None:
        """What the last interruption cut, and how much of the reply was heard."""
        return self._core.last_interruption

    async def start(self, input_callback: Callable[[bytes], Awaitable[None]]) -> None:
        loop = asyncio.get_running_loop()
        chunks: asyncio.Queue[bytes] = asyncio.Queue()

        def hand_over(chunk: bytes) -> None:  # on the reading thread
            with contextlib.suppress(RuntimeError):  # the loop closed
                loop.call_soon_threadsafe(chunks.put_nowait, chunk)

        stopped = self._stopped = asyncio.Event()

        async def send() -> None:
            # Until stop(), which the SDK also calls from inside input_callback, when a
            # send finds the connection gone: this task then ends by itself.
            while not stopped.is_set():
                await input_callback(await chunks.get())

        self._core.start(hand_over)
        self._sender = asyncio.create_task(send(), name="pattie-speaker")

    async def stop(self) -> None:
        # The sender goes first: no input_callback once stop() is called.
        self._stopped.set()
        sender, self._sender = self._sender, None
        try:
            if sender is not None and sender is not asyncio.current_task():
                sender.cancel()
                with contextlib.suppress(asyncio.CancelledError):
                    await sender  # raises what input_callback raised, if it did
        finally:
            # Waits up to a read for the reading thread, so off the loop; on a thread of
            # its own, as the app's default pool may be busy, and stopping would wait.
            pool = ThreadPoolExecutor(max_workers=1, thread_name_prefix="pattie-close")
            try:
                await asyncio.get_running_loop().run_in_executor(pool, self._core.stop)
            finally:
                pool.shutdown(wait=False)

    async def output(self, audio: bytes) -> None:
        self._core.output(audio)

    async def interrupt(self) -> None:
        self._core.interrupt()
