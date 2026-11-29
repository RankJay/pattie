"""A realtime ElevenLabs Agent in the meeting: no speech-to-text, LLM or text-to-speech
of our own.

    Agent Speaker --16 kHz PCM--> ElevenLabs Agent --PCM--> Agent Mic

ElevenLabs listens, decides when someone has finished, thinks and speaks. The SDK's
`AsyncConversation` holds the WebSocket; `elevenlabs-pattie`'s audio interface moves the
audio, and stops the agent's voice within about 20 ms when ElevenLabs says it was
interrupted.

The agent's prompt, voice and LLM are set in the ElevenLabs dashboard. Meeting manners
(answer only when named, stay quiet otherwise with the `skip_turn` tool) go in as a
contextual update, which every agent accepts, even with overrides off.
"""

import asyncio
import re
from collections.abc import Callable
from typing import Self

from elevenlabs.client import AsyncElevenLabs, ElevenLabs
from elevenlabs.conversational_ai.conversation import AsyncConversation, DisconnectionDetails
from elevenlabs_pattie import AsyncPattieAudioInterface
from loguru import logger

from .config import Config

CONNECTED_WITHIN_S = 15.0  # how long ElevenLabs may take to start the conversation
GREETED_WITHIN_S = 10.0  # how long the greeting may take before the meeting rules go in

MEETING_CONTEXT = """\
You are in a live Microsoft Teams meeting, joined as a visible participant named \
"{name}". Several people are talking, mostly to each other. Answer only when someone \
says your name, "{wake}", or clearly continues a question they just asked you. For \
everything else, use the skip_turn tool and say nothing. Keep spoken answers to one to \
three short sentences. If someone asks you to leave, say goodbye in one sentence."""

GREETING = """\
[Meeting note, not said by a participant] You were just admitted to the meeting. In one \
short sentence, say you are {name}, an AI agent, and that people can say "{wake}" to ask \
you something."""


class ElevenLabsAgent:
    """One conversation with an ElevenLabs Agent, through the agent's own Devices.

    The Devices are created here, so they exist (and can be made the defaults) before
    Chromium opens Teams. The conversation itself starts only on admission.
    """

    @classmethod
    async def create(cls, config: Config, on_leave_request: Callable[[], None]) -> Self:
        """With an API key, the agent's audio formats come from its own settings, so its
        voice plays at the right speed whatever it's set to; without one (a public
        agent), from ELEVENLABS_OUTPUT_FORMAT."""
        assert config.elevenlabs is not None
        mic, speaker = config.mic_name, config.speaker_name
        key = config.elevenlabs.api_key
        if key is not None:
            interface = await AsyncPattieAudioInterface.for_agent(
                AsyncElevenLabs(api_key=key),
                config.elevenlabs.agent_id,
                mic_name=mic,
                speaker_name=speaker,
            )
        else:
            interface = AsyncPattieAudioInterface(
                mic_name=mic,
                speaker_name=speaker,
                agent_output_format=config.elevenlabs.output_format,
            )
        return cls(config, interface, on_leave_request)

    def __init__(
        self,
        config: Config,
        interface: AsyncPattieAudioInterface,
        on_leave_request: Callable[[], None],
    ) -> None:
        assert config.elevenlabs is not None
        self._config = config.elevenlabs
        self._name = config.bot_name
        self._wake_word = config.wake_word
        self._on_leave_request = on_leave_request
        stem = re.escape(config.wake_word.lower().rstrip("ieys"))
        self._wake = re.compile(rf"\b{stem}(?:ie|y|i|ee)?\b", re.IGNORECASE)
        self._leave = re.compile(r"\b(leave|drop off|hang up|go away|get out)\b", re.IGNORECASE)
        self.interface = interface
        self._conversation: AsyncConversation | None = None
        self._spoke = asyncio.Event()
        self.error: str | None = None

    @property
    def conversation_id(self) -> str | None:
        # The SDK keeps it but doesn't expose it until the session ends.
        return getattr(self._conversation, "_conversation_id", None)

    async def run(self) -> None:
        """Holds one conversation until it ends or `stop()` ends it."""
        key = self._config.api_key
        self._conversation = AsyncConversation(
            ElevenLabs(api_key=key),
            self._config.agent_id,
            requires_auth=key is not None,  # a signed URL, so private agents work too
            audio_interface=self.interface,
            callback_user_transcript=self._heard,
            callback_agent_response=self._said,
            callback_disconnect=self._disconnected,
        )
        await self._conversation.start_session()
        # start_session() returns before the connection is up, and a message sent then
        # is refused. The conversation ID arrives with the server's first message.
        loop = asyncio.get_running_loop()
        deadline = loop.time() + CONNECTED_WITHIN_S
        while self.conversation_id is None:
            if loop.time() > deadline:
                raise RuntimeError(f"no conversation after {CONNECTED_WITHIN_S:.0f} s")
            await asyncio.sleep(0.05)
        # The greeting before the meeting rules: with the rules in first, the agent
        # skip_turns its own greeting until someone says its name.
        await self._conversation.send_user_message(
            GREETING.format(name=self._name, wake=self._wake_word)
        )
        try:
            await asyncio.wait_for(self._spoke.wait(), GREETED_WITHIN_S)
        except TimeoutError:
            logger.warning("elevenlabs: no greeting; sending the meeting rules anyway")
        await self._conversation.send_contextual_update(
            MEETING_CONTEXT.format(name=self._name, wake=self._wake_word)
        )
        logger.info(f"elevenlabs: conversation {self.conversation_id}")
        await self._conversation.wait_for_session_end()

    async def stop(self) -> None:
        """Ends the conversation, which closes the Devices; or just closes them."""
        if self._conversation is not None:
            await self._conversation.end_session()
            await self._conversation.wait_for_session_end()
        else:
            await self.interface.stop()

    async def _heard(self, text: str) -> None:
        logger.info(f"heard: {text}")
        if self._wake.search(text) and self._leave.search(text):
            self._on_leave_request()

    async def _said(self, text: str) -> None:
        logger.info(f"agent: {text}")
        self._spoke.set()

    async def _disconnected(self, details: DisconnectionDetails) -> None:
        if details.reason == "error":
            self.error = f"ElevenLabs: {details.message or details.close_reason}"
            logger.error(self.error)
        else:
            logger.info(f"elevenlabs: conversation closed ({details.reason})")
