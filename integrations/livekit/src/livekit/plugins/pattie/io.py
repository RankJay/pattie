"""DeviceIO: an AgentSession's audio input and output on Pattie Devices."""

import asyncio
from concurrent.futures import ThreadPoolExecutor
from typing import Self

from livekit.agents import AgentSession
from livekit.plugins.pattie.input import PattieAudioInput
from livekit.plugins.pattie.output import _PCM, PattieAudioOutput

import pattie


class DeviceIO:
    """The agent's own microphone and speaker, as an AgentSession's audio output and
    input. The Devices exist from construction, so a meeting app can be pointed at them
    before the session starts.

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
            # read() hands back the frames' format: 16-bit mono at 48 kHz.
            self.speaker = pattie.Speaker(speaker_name, format=_PCM, _backend=_backend)
        except Exception:
            self.microphone.close()  # both or neither: a retry finds the name free
            raise
        self.output = PattieAudioOutput(self.microphone)
        self.input = PattieAudioInput(self.speaker)

    async def __aenter__(self) -> Self:
        return self

    async def __aexit__(self, *_exc: object) -> None:
        await self.aclose()

    def attach(self, session: AgentSession) -> None:
        """Makes these the session's audio input and output (before ``session.start()``),
        and closes the Devices when the session closes."""
        session.input.audio = self.input
        session.output.audio = self.output
        session.on("close", lambda _event: self._close())

    async def aclose(self) -> None:
        self.output.close()  # it may report a segment, so on the loop
        # Up to one frame for the reader; on a thread of its own, as the app's default
        # pool may be busy, and closing would wait for it.
        pool = ThreadPoolExecutor(max_workers=1, thread_name_prefix="pattie-close")
        try:
            await asyncio.get_running_loop().run_in_executor(pool, self._close_devices)
        finally:
            pool.shutdown(wait=False)

    def _close(self) -> None:
        self.output.close()
        self._close_devices()

    def _close_devices(self) -> None:
        self.input.close()
        self.microphone.close()
        self.speaker.close()
