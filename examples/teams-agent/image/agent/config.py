"""Settings, all from the environment, so Docker and a Durable Object pass them the same way."""

import os
from dataclasses import dataclass
from urllib.parse import urlparse

TEAMS_HOSTS = ("teams.microsoft.com", "teams.live.com", "teams.cloud.microsoft")


@dataclass(frozen=True)
class Models:
    """Which service does each step, and with which models.

    `AI_GATEWAY_API_KEY` sends all three through the Vercel AI Gateway; otherwise
    `OPENAI_API_KEY` sends them to OpenAI. Model names on the Gateway are
    `provider/model`, so any model it lists can be swapped in; `None` means the
    Pipecat service's own default.
    """

    provider: str  # "gateway" or "openai"
    api_key: str
    llm: str | None
    stt: str | None
    tts: str | None
    voice: str

    @staticmethod
    def from_env() -> Models:
        gateway_key = os.environ.get("AI_GATEWAY_API_KEY", "").strip()
        if gateway_key:
            return Models(
                provider="gateway",
                api_key=gateway_key,
                llm=os.environ.get("LLM_MODEL", "openai/gpt-4.1"),
                stt=os.environ.get("STT_MODEL", "openai/gpt-transcribe"),
                tts=os.environ.get("TTS_MODEL", "openai/tts-1"),
                voice=os.environ.get("TTS_VOICE", "alloy"),
            )
        openai_key = os.environ.get("OPENAI_API_KEY", "").strip()
        if not openai_key:
            raise SystemExit("set AI_GATEWAY_API_KEY (Vercel AI Gateway) or OPENAI_API_KEY")
        return Models(
            provider="openai",
            api_key=openai_key,
            llm=os.environ.get("LLM_MODEL"),
            stt=os.environ.get("STT_MODEL"),
            tts=os.environ.get("TTS_MODEL"),
            voice=os.environ.get("TTS_VOICE", "alloy"),
        )


@dataclass(frozen=True)
class ElevenLabsConfig:
    """A realtime ElevenLabs Agent instead of the Pipecat pipeline.

    The agent's prompt, voice and LLM are set in the ElevenLabs dashboard. The API key is
    optional for a public agent, and needed for one that requires authentication.
    """

    agent_id: str
    api_key: str | None
    # The agent's output format, as its settings name it. The SDK doesn't pass it on, so
    # it's set here: a wrong rate plays too slow or too fast.
    output_format: str

    @staticmethod
    def from_env() -> ElevenLabsConfig | None:
        agent_id = os.environ.get("ELEVENLABS_AGENT_ID", "").strip()
        if not agent_id:
            return None
        return ElevenLabsConfig(
            agent_id=agent_id,
            api_key=os.environ.get("ELEVENLABS_API_KEY", "").strip() or None,
            output_format=os.environ.get("ELEVENLABS_OUTPUT_FORMAT", "").strip() or "pcm_16000",
        )


@dataclass(frozen=True)
class Config:
    teams_url: str
    # Exactly one is set: an ElevenLabs Agent if ELEVENLABS_AGENT_ID is, else the pipeline.
    elevenlabs: ElevenLabsConfig | None
    models: Models | None
    bot_name: str
    wake_word: str
    lobby_timeout_s: float
    max_meeting_s: float
    control_port: int
    # Required on the control routes when set; see control.py.
    control_token: str | None
    mic_name: str
    speaker_name: str

    @staticmethod
    def from_env() -> Config:
        url = _required("TEAMS_URL")
        host = urlparse(url).hostname or ""
        if not url.startswith("https://") or not any(
            host == h or host.endswith("." + h) for h in TEAMS_HOSTS
        ):
            raise SystemExit(f"TEAMS_URL must be an https Teams meeting link, not {url!r}")
        return Config(
            teams_url=url,
            elevenlabs=(elevenlabs := ElevenLabsConfig.from_env()),
            models=None if elevenlabs else Models.from_env(),
            # The name says what it is: everyone in the call can see an agent joined.
            # Teams allows only letters, digits, spaces and - ' . _ @ in a guest name.
            bot_name=os.environ.get("BOT_NAME", "Pattie - AI agent"),
            wake_word=os.environ.get("WAKE_WORD", "pattie"),
            lobby_timeout_s=float(os.environ.get("LOBBY_TIMEOUT_S", "600")),
            max_meeting_s=float(os.environ.get("MAX_MEETING_S", "7200")),
            control_port=int(os.environ.get("CONTROL_PORT", "8080")),
            control_token=os.environ.get("CONTROL_TOKEN", "").strip() or None,
            mic_name=os.environ.get("MIC_NAME", "Agent Mic"),
            speaker_name=os.environ.get("SPEAKER_NAME", "Agent Speaker"),
        )


def _required(name: str) -> str:
    value = os.environ.get(name, "").strip()
    if not value:
        raise SystemExit(f"{name} is not set")
    return value
