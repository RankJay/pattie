"""PattieAudioInterface: an ElevenLabs Agents ``Conversation`` on Pattie Devices."""

from collections.abc import Callable

import pattie
from elevenlabs.conversational_ai.conversation import AudioInterface

from elevenlabs_pattie.core import DEFAULT_CHUNK_MS, _Core


class PattieAudioInterface(AudioInterface):
    """The agent hears what other apps play to its Speaker and talks through its
    Microphone. Pass it to ``Conversation(audio_interface=...)``.

    The Devices exist from construction, so a meeting app can be pointed at
    them before the conversation starts. ``stop()`` closes them; a later
    ``start()`` creates them again under the same names.

    Parameters:
        mic_name: The agent's microphone, as meeting apps list it.
        speaker_name: The agent's speaker, as meeting apps list it.
        agent_output_format: The agent's output format, as its ElevenLabs
            settings name it (``pcm_16000``, ``pcm_24000``, ``ulaw_8000``...).
            The SDK doesn't pass it on, and a wrong rate plays too slow or fast.
        input_chunk_ms: How much of what the Speaker hears each call to the
            SDK's ``input_callback`` carries. 100 ms keeps latency low; the SDK
            suggests 250.
    """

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

    def start(self, input_callback: Callable[[bytes], None]) -> None:
        self._core.start(input_callback)

    def stop(self) -> None:
        self._core.stop()

    def output(self, audio: bytes) -> None:
        self._core.output(audio)

    def interrupt(self) -> None:
        self._core.interrupt()
