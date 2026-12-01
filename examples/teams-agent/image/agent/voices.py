"""The two ways the agent talks, behind one shape so `__main__` doesn't care which.

- `RealtimeVoice`: an ElevenLabs Agent (`ELEVENLABS_AGENT_ID`), through the SDK's
  `AsyncConversation` and `elevenlabs-pattie`'s audio interface.
- `PipelineVoice`: Pipecat with separate speech-to-text, LLM and text-to-speech, through
  the Vercel AI Gateway or OpenAI.

Each creates the two Pattie Devices in `__init__`, so they exist (and can be made the
defaults) before Chromium opens Teams.
"""

import asyncio
import contextlib
from collections.abc import Callable
from typing import Protocol, Self

from loguru import logger
from pipecat.pipeline.runner import WorkerRunner
from pipecat_pattie import PattieTransport, PattieTransportParams

from . import bot, gateway
from .config import Config
from .elevenlabs import ElevenLabsAgent

RENEW_HEALTHY_S = 60.0  # a conversation that lasted this long resets the failure count
RENEW_MAX_FAILURES = 5  # short conversations in a row before the agent stops renewing


class Voice(Protocol):
    async def start(self) -> None:
        """Called once the Devices are the defaults, before Teams opens."""

    def admitted(self) -> None:
        """Called once the organizer lets the agent in."""

    async def stop(self) -> None: ...

    def status(self) -> dict: ...


def _stats(device: object) -> dict[str, int] | None:
    if device is None or getattr(device, "closed", False):
        return None  # a closed Device has no stats to read
    stats = getattr(device, "stats", None)
    if stats is None:
        return None
    return {
        "gap_frames": stats.gap_frames,
        "overflow_frames": stats.overflow_frames,
        "buffered_frames": stats.buffered_frames,
    }


class PipelineVoice:
    def __init__(self, config: Config, on_leave_request: Callable[[], None]) -> None:
        self._config = config
        self._transport = PattieTransport(
            PattieTransportParams(
                audio_in_enabled=True,
                audio_out_enabled=True,
                audio_in_sample_rate=bot.IN_RATE,
                audio_out_sample_rate=bot.OUT_RATE,
                mic_name=config.mic_name,
                speaker_name=config.speaker_name,
            )
        )
        self._worker = bot.build(config, self._transport, on_leave_request=on_leave_request)
        self._runner = WorkerRunner(handle_sigint=False)
        self._task: asyncio.Task | None = None

    async def start(self) -> None:
        await self._runner.add_workers(self._worker)
        self._task = asyncio.create_task(self._runner.run())

    def admitted(self) -> None:
        asyncio.get_running_loop().create_task(
            self._worker.queue_frame(bot.greeting(self._config))
        )

    async def stop(self) -> None:
        await self._runner.cancel(reason="meeting over")
        if self._task:
            await asyncio.gather(self._task, return_exceptions=True)

    def status(self) -> dict:
        return {
            "voice": f"pipeline ({self._config.models.provider})" if self._config.models else "",
            "microphone": _stats(self._transport.microphone),
            "speaker": _stats(self._transport.speaker),
            "model_error": gateway.last_error,
        }


class RealtimeVoice:
    @classmethod
    async def create(cls, config: Config, on_leave_request: Callable[[], None]) -> Self:
        # The agent creates its Devices now, through elevenlabs-pattie's audio interface,
        # reading the agent's audio formats from its settings when there's an API key.
        return cls(await ElevenLabsAgent.create(config, on_leave_request))

    def __init__(self, agent: ElevenLabsAgent) -> None:
        self._agent = agent
        self._task: asyncio.Task | None = None
        self._error: str | None = None

    async def start(self) -> None:
        pass  # the conversation starts on admission: an ElevenLabs session costs per minute

    def admitted(self) -> None:
        self._task = asyncio.get_running_loop().create_task(self._converse())

    async def _converse(self) -> None:
        """Keeps a conversation going for the whole meeting.

        ElevenLabs ends each conversation at the agent's maximum duration (600 s unless
        raised in the dashboard), and a dropped connection ends it too. Either way the
        agent is still in the meeting, so it starts a new one, unless it was asked to
        leave.
        """
        loop = asyncio.get_running_loop()
        failures = 0
        first = True
        while True:
            started = loop.time()
            try:
                await self._agent.run(greet=first)
                logger.info("elevenlabs: conversation closed")
            except asyncio.CancelledError:
                raise
            except Exception as error:  # reported in /status
                self._error = f"ElevenLabs: {error}"
                logger.error(self._error)
            first = first and self._agent.conversation_id is None  # greet only once
            if self._agent.asked_to_leave:
                return
            # A conversation that lasted a while was healthy; only quick ones count.
            failures = 0 if loop.time() - started > RENEW_HEALTHY_S else failures + 1
            if failures >= RENEW_MAX_FAILURES:
                self._error = f"{self._error or 'ElevenLabs'}; gave up after {failures} tries"
                logger.error(self._error)
                return
            await asyncio.sleep(min(30.0, 2.0**failures))
            logger.info("elevenlabs: starting a new conversation")

    async def stop(self) -> None:
        # The renewal loop goes first, or ending the conversation would start a new one.
        if self._task:
            self._task.cancel()
            with contextlib.suppress(asyncio.CancelledError):
                await self._task
        # Ending the conversation stops the interface, which closes the Devices.
        await self._agent.stop()

    def status(self) -> dict:
        interface = self._agent.interface
        cut = interface.last_interruption
        return {
            "voice": "elevenlabs agent",
            "conversation_id": self._agent.conversation_id,
            "microphone": _stats(interface.microphone),
            "speaker": _stats(interface.speaker),
            "last_interruption_heard_ms": cut.heard_ms if cut else None,
            "model_error": self._error or self._agent.error,
        }
