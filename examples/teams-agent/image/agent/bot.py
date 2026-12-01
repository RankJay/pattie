"""The voice pipeline: what the meeting plays to "Agent Speaker" becomes text, an answer,
and speech out through "Agent Mic".

    Agent Speaker -> speech-to-text -> only-when-addressed -> LLM -> TTS -> Agent Mic

In a group call the agent answers only when someone says its name, then keeps listening
for follow-ups for a short window. Talking over it still stops it mid-sentence: that's
Pipecat's interruption, carried out by the transport's Playout within about 60 ms.
"""

import re
import time
from collections.abc import Callable

from loguru import logger
from pipecat.adapters.llm.schemas.function_schema import FunctionSchema
from pipecat.adapters.llm.schemas.tools_schema import ToolsSchema
from pipecat.audio.vad.silero import SileroVADAnalyzer
from pipecat.frames.frames import (
    Frame,
    FunctionCallResultProperties,
    TranscriptionFrame,
    TTSSpeakFrame,
)
from pipecat.pipeline.pipeline import Pipeline
from pipecat.pipeline.worker import PipelineParams, PipelineWorker
from pipecat.processors.aggregators.llm_context import LLMContext
from pipecat.processors.aggregators.llm_response_universal import (
    LLMContextAggregatorPair,
    LLMUserAggregatorParams,
)
from pipecat.processors.frame_processor import FrameDirection, FrameProcessor
from pipecat.services.llm_service import FunctionCallParams
from pipecat.services.openai.llm import OpenAILLMService
from pipecat.services.openai.stt import OpenAISTTService
from pipecat.services.openai.tts import OpenAITTSService
from pipecat.services.stt_service import STTService
from pipecat.services.tts_service import TTSService
from pipecat.turns.empty_user_turn import EmptyUserTurnConfig
from pipecat_pattie import PattieTransport

from .config import Config
from .gateway import GATEWAY_URL, GatewaySTTService, GatewayTTSService

IN_RATE = 16_000  # what Whisper wants
OUT_RATE = 24_000  # what OpenAI's TTS sends; Pattie converts both to the Devices' 48 kHz
FOLLOW_UP_S = 20.0
GOODBYE = "Goodbye, everyone."

INSTRUCTIONS = """\
You are {name}, an AI agent sitting in a Microsoft Teams meeting as a visible participant.
People talk to you out loud and hear your answers as speech, so answer in one to three
short spoken sentences, with no lists, markdown or emoji. Several people are in the call;
answer the person who addressed you. If you don't know something, say so plainly. Call
leave_meeting only when someone asks you to leave the meeting; it says goodbye for you."""

# The model decides it was asked to leave; a keyword match hung up on "what should we
# leave out?". It only sees what OnlyWhenAddressed passes on, so only remarks to it.
LEAVE_MEETING = FunctionSchema(
    name="leave_meeting",
    description="Say goodbye and hang up. Only when someone asks you to leave the meeting.",
    properties={},
    required=[],
)


class OnlyWhenAddressed(FrameProcessor):
    """Passes a transcript on only if it names the agent, or follows one closely.

    A dropped transcript leaves an empty user turn, which the user aggregator is told
    not to answer, so the agent stays quiet while people talk among themselves.
    """

    def __init__(self, wake_word: str, follow_up_s: float = FOLLOW_UP_S) -> None:
        super().__init__()
        # Speech-to-text spells a name several ways: Pattie, Patty, Patti.
        stem = re.escape(wake_word.lower().rstrip("ieys"))
        self._wake = re.compile(rf"\b{stem}(?:ie|y|i|ee)?\b", re.IGNORECASE)
        self._follow_up_s = follow_up_s
        self._addressed_at = float("-inf")

    async def process_frame(self, frame: Frame, direction: FrameDirection) -> None:
        await super().process_frame(frame, direction)
        if isinstance(frame, TranscriptionFrame):
            now = time.monotonic()
            if self._wake.search(frame.text):
                self._addressed_at = now
            elif now - self._addressed_at > self._follow_up_s:
                logger.debug(f"not addressed, ignoring: {frame.text!r}")
                return
            self._addressed_at = now
        await self.push_frame(frame, direction)


def build(
    config: Config, transport: PattieTransport, on_leave_request: Callable[[], None]
) -> PipelineWorker:
    stt, llm, tts = services(config)

    async def leave_meeting(params: FunctionCallParams) -> None:
        # A fixed goodbye rather than another LLM turn, so it's always said, and said
        # well inside the time the caller waits before hanging up.
        await params.llm.push_frame(TTSSpeakFrame(GOODBYE))
        await params.result_callback(
            {"status": "leaving"}, properties=FunctionCallResultProperties(run_llm=False)
        )
        on_leave_request()

    llm.register_function(LEAVE_MEETING.name, leave_meeting)
    context = LLMContext(tools=ToolsSchema(standard_tools=[LEAVE_MEETING]))
    aggregators = LLMContextAggregatorPair(
        context,
        user_params=LLMUserAggregatorParams(
            vad_analyzer=SileroVADAnalyzer(),
            # Someone else talking while the agent speaks cuts it off, and the agent then
            # waits to be addressed again instead of asking them to repeat.
            empty_user_turn=EmptyUserTurnConfig(interrupted_prompt=None, idle_prompt=None),
        ),
    )

    pipeline = Pipeline(
        [
            transport.input(),
            stt,
            OnlyWhenAddressed(config.wake_word),
            aggregators.user(),
            llm,
            tts,
            transport.output(),
            aggregators.assistant(),
        ]
    )
    return PipelineWorker(
        pipeline,
        params=PipelineParams(audio_in_sample_rate=IN_RATE, audio_out_sample_rate=OUT_RATE),
        idle_timeout_secs=None,
    )


def services(
    config: Config,
) -> tuple[STTService, OpenAILLMService, TTSService]:
    """Speech-to-text, LLM and text-to-speech, from OpenAI or through the Vercel AI Gateway."""
    m = config.models
    assert m is not None, "the pipeline needs AI_GATEWAY_API_KEY or OPENAI_API_KEY"
    llm_settings = OpenAILLMService.Settings(
        system_instruction=INSTRUCTIONS.format(name=config.bot_name)
    )
    if m.llm:
        llm_settings.model = m.llm
    if m.provider == "gateway":
        # The Gateway speaks OpenAI's chat format, so only the URL changes for the LLM.
        llm = OpenAILLMService(
            api_key=m.api_key, base_url=f"{GATEWAY_URL}/v1", settings=llm_settings
        )
        stt = GatewaySTTService(api_key=m.api_key, model=assert_model(m.stt))
        tts = GatewayTTSService(
            api_key=m.api_key, model=assert_model(m.tts), voice=m.voice, sample_rate=OUT_RATE
        )
        return stt, llm, tts

    llm = OpenAILLMService(api_key=m.api_key, settings=llm_settings)
    stt_settings = OpenAISTTService.Settings(model=m.stt) if m.stt else None
    stt = OpenAISTTService(api_key=m.api_key, settings=stt_settings)
    tts_settings = OpenAITTSService.Settings(voice=m.voice)
    if m.tts:
        tts_settings.model = m.tts
    tts = OpenAITTSService(api_key=m.api_key, sample_rate=OUT_RATE, settings=tts_settings)
    return stt, llm, tts


def assert_model(model: str | None) -> str:
    if not model:
        raise SystemExit("a Gateway model name is missing")
    return model


def greeting(config: Config) -> TTSSpeakFrame:
    """Said once on joining, so the room hears what joined and how to use it."""
    return TTSSpeakFrame(
        f"Hi, I'm {re.split(r' [-(]', config.bot_name)[0]}, an AI agent. "
        f"Say my name if you want me to answer."
    )
