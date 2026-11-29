"""Speech-to-text and text-to-speech through the Vercel AI Gateway.

The Gateway serves chat in OpenAI's format (`/v1/chat/completions`), so the LLM only
needs a different base URL. Audio is different: it has no `/v1/audio/*` routes (they
return 404). Transcription and speech go through its own endpoints instead, each a JSON
POST with the model in an `ai-model-id` header and the audio base64-encoded:

    POST /v4/ai/transcription-model   {"audio", "mediaType"}       -> {"text", ...}
    POST /v4/ai/speech-model          {"text", "voice", ...}       -> {"audio", "warnings"}

https://vercel.com/docs/ai-gateway/modalities/speech-to-text
https://vercel.com/docs/ai-gateway/modalities/text-to-speech
"""

import array
import base64
import io
import wave
from collections.abc import AsyncGenerator

import aiohttp
from loguru import logger
from pipecat.audio.utils import create_file_resampler
from pipecat.frames.frames import ErrorFrame, Frame, TranscriptionFrame, TTSAudioRawFrame
from pipecat.services.settings import STTSettings, TTSSettings
from pipecat.services.stt_service import SegmentedSTTService
from pipecat.services.tts_service import TTSService
from pipecat.utils.time import time_now_iso8601

GATEWAY_URL = "https://ai-gateway.vercel.sh"
TIMEOUT = aiohttp.ClientTimeout(total=30)


def _headers(api_key: str, kind: str, model: str) -> dict[str, str]:
    return {
        "Authorization": f"Bearer {api_key}",
        "Content-Type": "application/json",
        "ai-gateway-protocol-version": "0.0.1",
        f"ai-{kind}-model-specification-version": "4",
        "ai-model-id": model,
    }


# The last failure talking to the Gateway, or None once a request succeeds again.
# /status shows it, so a rate limit doesn't look like the agent ignoring people.
last_error: str | None = None


async def _post(
    session: aiohttp.ClientSession, path: str, headers: dict[str, str], body: dict
) -> dict:
    global last_error  # noqa: PLW0603 - one process, one meeting
    model = headers["ai-model-id"]
    async with session.post(f"{GATEWAY_URL}{path}", headers=headers, json=body) as response:
        if response.status == 429:
            wait = response.headers.get("retry-after", "?")
            last_error = (
                f"{model} is rate-limited by the AI Gateway (retry after {wait}s). On the "
                "free tier each model takes only a few requests a minute; AI Gateway credits "
                "remove that limit."
            )
            raise RuntimeError(last_error)
        if response.status != 200:
            detail = (await response.text())[:300]
            last_error = f"{model}: AI Gateway returned {response.status}: {detail}"
            raise RuntimeError(last_error)
        last_error = None
        return await response.json()


class GatewaySTTService(SegmentedSTTService):
    """Transcribes each stretch of speech (one VAD segment, as WAV) in a single request."""

    def __init__(self, *, api_key: str, model: str, **kwargs) -> None:
        # One round trip per segment, as with OpenAI's Whisper API, so a similar latency.
        kwargs.setdefault("ttfs_p99_latency", 1.5)
        super().__init__(settings=STTSettings(model=model, language=None), **kwargs)
        self._api_key = api_key
        self._model = model
        self._session: aiohttp.ClientSession | None = None

    async def run_stt(self, audio: bytes) -> AsyncGenerator[Frame]:
        self._session = self._session or aiohttp.ClientSession(timeout=TIMEOUT)
        try:
            await self.start_processing_metrics()
            result = await _post(
                self._session,
                "/v4/ai/transcription-model",
                _headers(self._api_key, "transcription", self._model),
                {"audio": base64.b64encode(audio).decode(), "mediaType": "audio/wav"},
            )
            await self.stop_processing_metrics()
        except (aiohttp.ClientError, TimeoutError, RuntimeError) as error:
            yield ErrorFrame(error=f"transcription failed: {error}")
            return
        text = (result.get("text") or "").strip()
        if text:
            logger.debug(f"Transcription: [{text}]")
            yield TranscriptionFrame(text, self._user_id, time_now_iso8601(), result=result)

    async def cleanup(self) -> None:
        await super().cleanup()
        if self._session:
            await self._session.close()


class GatewayTTSService(TTSService):
    """Synthesizes each sentence in one request.

    The Gateway returns a sentence's audio whole, not streamed (only its ElevenLabs
    voices stream), so speech starts once the first sentence is ready rather than
    mid-sentence. Pipecat already hands TTS one sentence at a time, which keeps that
    wait short.
    """

    def __init__(self, *, api_key: str, model: str, voice: str, **kwargs) -> None:
        super().__init__(
            push_start_frame=True,
            push_stop_frames=True,
            settings=TTSSettings(model=model, voice=voice, language=None),
            **kwargs,
        )
        self._api_key = api_key
        self._model = model
        self._voice = voice
        self._session: aiohttp.ClientSession | None = None
        self._resampler = create_file_resampler()

    def can_generate_metrics(self) -> bool:
        return True

    async def run_tts(self, text: str, context_id: str) -> AsyncGenerator[Frame]:
        self._session = self._session or aiohttp.ClientSession(timeout=TIMEOUT)
        try:
            result = await _post(
                self._session,
                "/v4/ai/speech-model",
                _headers(self._api_key, "speech", self._model),
                {"text": text, "voice": self._voice, "outputFormat": "wav"},
            )
        except (aiohttp.ClientError, TimeoutError, RuntimeError) as error:
            yield ErrorFrame(error=f"speech failed: {error}")
            return
        for warning in result.get("warnings") or []:
            logger.warning(f"AI Gateway speech: {warning}")

        await self.start_tts_usage_metrics(text)
        await self.stop_ttfb_metrics()
        pcm = await self._to_pcm(base64.b64decode(result["audio"]))
        for start in range(0, len(pcm), self.chunk_size):
            yield TTSAudioRawFrame(
                pcm[start : start + self.chunk_size], self.sample_rate, 1, context_id=context_id
            )

    async def _to_pcm(self, wav_bytes: bytes) -> bytes:
        """16-bit mono PCM at the pipeline's rate, from whatever WAV the model sent."""
        with wave.open(io.BytesIO(wav_bytes)) as wav:
            if wav.getsampwidth() != 2:  # 16-bit samples
                raise RuntimeError(f"expected 16-bit WAV, got {8 * wav.getsampwidth()}-bit")
            rate, channels = wav.getframerate(), wav.getnchannels()
            pcm = wav.readframes(wav.getnframes())
        if channels != 1:
            # Keep the first channel: speech models send the same voice on each.
            frame = 2 * channels
            pcm = b"".join(pcm[i : i + 2] for i in range(0, len(pcm), frame))
        if rate != self.sample_rate:
            pcm = await self._resampler.resample(pcm, rate, self.sample_rate)
        return level(pcm)

    async def cleanup(self) -> None:
        await super().cleanup()
        if self._session:
            await self._session.close()


PEAK_TARGET = 0.7  # about -3 dBFS: loud and clear, with room before clipping
MAX_GAIN = 4.0  # never lift by more than 12 dB, so near-silence stays near-silent


def level(pcm: bytes) -> bytes:
    """Brings one sentence's peak up to `PEAK_TARGET`. It only raises, never lowers."""
    samples = array.array("h", pcm)
    peak = max((abs(s) for s in samples), default=0)
    if peak == 0:
        return pcm
    gain = min(MAX_GAIN, PEAK_TARGET * 32767 / peak)
    if gain <= 1.0:
        return pcm
    return array.array("h", (int(s * gain) for s in samples)).tobytes()
