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
from collections.abc import Callable
from typing import Self

from elevenlabs.client import AsyncElevenLabs, ElevenLabs
from elevenlabs.conversational_ai.conversation import (
    AsyncConversation,
    ClientTools,
    DisconnectionDetails,
)
from elevenlabs_pattie import AsyncPattieAudioInterface
from loguru import logger

from .config import Config

CONNECTED_WITHIN_S = 15.0  # how long ElevenLabs may take to start the conversation
GREETED_WITHIN_S = 10.0  # how long the greeting may take before the meeting rules go in
# A client tool the agent calls to hang up, added to it in the ElevenLabs dashboard. The
# model decides it was asked to leave; a keyword match hung up on "what should we leave
# out?". Not the end_call system tool: the SDK doesn't report it, and the socket closes
# the same way when a conversation reaches its maximum duration.
LEAVE_TOOL = "leave_meeting"

MEETING_CONTEXT = """\
You are in a live Microsoft Teams meeting, joined as a visible participant named \
"{name}". Several people are talking, mostly to each other. Answer only when someone \
says your name, "{wake}", or clearly continues a question they just asked you. For \
everything else, use the skip_turn tool and say nothing. Keep spoken answers to one to \
three short sentences. Only if someone asks you to leave the meeting, say goodbye in \
one sentence and then use the {leave_tool} tool."""

RESUMED = """\
[Meeting note, not said by a participant] The connection was renewed; you are still in \
the same meeting. Don't greet anyone again, and wait to be addressed."""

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
        self.interface = interface
        self._conversation: AsyncConversation | None = None
        self._loop: asyncio.AbstractEventLoop | None = None
        self._spoke = asyncio.Event()
        self.error: str | None = None
        # Set once the agent hangs up with LEAVE_TOOL, so the caller doesn't start a
        # new conversation the way it does after a time limit or a dropped connection.
        self.asked_to_leave = False

    @property
    def conversation_id(self) -> str | None:
        # The SDK keeps it but doesn't expose it until the session ends.
        return getattr(self._conversation, "_conversation_id", None)

    async def run(self, *, greet: bool) -> None:
        """Holds one conversation until it ends or `stop()` ends it.

        `greet` is for the first conversation in the meeting; a renewed one only gets
        the meeting rules again. Each conversation reopens the Devices under the same
        names: the SDK stops the audio interface, which closes them, when one ends.
        """
        self._loop = asyncio.get_running_loop()
        self._spoke.clear()
        # The SDK stops a ClientTools when its conversation ends, so each gets its own.
        tools = ClientTools()
        tools.register(LEAVE_TOOL, self._leave_tool)
        key = self._config.api_key
        self._conversation = AsyncConversation(
            ElevenLabs(api_key=key),
            self._config.agent_id,
            requires_auth=key is not None,  # a signed URL, so private agents work too
            audio_interface=self.interface,
            client_tools=tools,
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
        if greet:
            # The greeting before the meeting rules: with the rules in first, the agent
            # skip_turns its own greeting until someone says its name.
            await self._conversation.send_user_message(
                GREETING.format(name=self._name, wake=self._wake_word)
            )
            try:
                await asyncio.wait_for(self._spoke.wait(), GREETED_WITHIN_S)
            except TimeoutError:
                logger.warning("elevenlabs: no greeting; sending the meeting rules anyway")
        else:
            await self._conversation.send_contextual_update(RESUMED)
        await self._conversation.send_contextual_update(
            MEETING_CONTEXT.format(name=self._name, wake=self._wake_word, leave_tool=LEAVE_TOOL)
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

    def _leave_tool(self, _parameters: dict) -> str:
        """LEAVE_TOOL. The SDK runs client tools on its own thread, so the request goes
        back to the agent's loop; the caller hangs up once the goodbye has played."""
        logger.info("elevenlabs: the agent was asked to leave")
        self.asked_to_leave = True
        if self._loop is not None:
            self._loop.call_soon_threadsafe(self._on_leave_request)
        return "Leaving the meeting now."

    async def _heard(self, text: str) -> None:
        logger.info(f"heard: {text}")

    async def _said(self, text: str) -> None:
        logger.info(f"agent: {text}")
        self._spoke.set()

    async def _disconnected(self, details: DisconnectionDetails) -> None:
        if details.reason == "error":
            self.error = f"ElevenLabs: {details.message or details.close_reason}"
            logger.error(self.error)
        else:
            logger.info(f"elevenlabs: conversation closed ({details.reason})")
