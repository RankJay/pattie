"""AsyncPattieAudioInterface: an ElevenLabs Agents ``AsyncConversation`` on Pattie
Devices."""

import asyncio
import contextlib
from collections.abc import Awaitable, Callable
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

        async def send() -> None:
            while True:
                await input_callback(await chunks.get())

        self._sender = asyncio.create_task(send(), name="pattie-speaker")
        self._core.start(hand_over)

    async def stop(self) -> None:
        # The sender goes first: no input_callback once stop() is called.
        if self._sender is not None:
            self._sender.cancel()
            with contextlib.suppress(asyncio.CancelledError):
                await self._sender
            self._sender = None
        # Waits up to one chunk for the reading thread; off the loop.
        await asyncio.to_thread(self._core.stop)

    async def output(self, audio: bytes) -> None:
        self._core.output(audio)

    async def interrupt(self) -> None:
        self._core.interrupt()
