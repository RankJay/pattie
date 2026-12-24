"""The Devices: there as soon as PattieRealtimeAudio is, so a meeting app can be pointed
at them before the session starts; gone when it's closed."""

import pattie
import pytest
from pattie import _testing

from openai_agents_pattie import PattieRealtimeAudio


async def test_it_makes_agent_mic_and_agent_speaker(backend: _testing.FakeBackend) -> None:
    audio = PattieRealtimeAudio(_backend=backend)
    try:
        with pytest.raises(pattie.DuplicateName):
            pattie.Microphone("Agent Mic", _backend=backend)
        with pytest.raises(pattie.DuplicateName):
            pattie.Speaker("Agent Speaker", _backend=backend)
    finally:
        await audio.aclose()

    assert audio.microphone.closed
    assert audio.speaker.closed
    pattie.Microphone("Agent Mic", _backend=backend).close()  # the name is free again


async def test_as_a_context_manager_it_closes_on_exit_and_takes_other_names(
    backend: _testing.FakeBackend,
) -> None:
    async with PattieRealtimeAudio(
        mic_name="Bot Mic", speaker_name="Bot Speaker", _backend=backend
    ) as audio:
        with pytest.raises(pattie.DuplicateName):
            pattie.Microphone("Bot Mic", _backend=backend)
        with pytest.raises(pattie.DuplicateName):
            pattie.Speaker("Bot Speaker", _backend=backend)

    assert audio.microphone.closed
    assert audio.speaker.closed


async def test_if_the_speakers_name_is_taken_the_microphones_stays_free(
    backend: _testing.FakeBackend,
) -> None:
    taken = pattie.Speaker("Agent Speaker", _backend=backend)
    # The error (kept here, as in an except block) holds on to the half-made object: its
    # microphone used to stay open, so a retry under another speaker name failed too.
    with pytest.raises(pattie.DuplicateName) as _refused:
        PattieRealtimeAudio(_backend=backend)
    async with PattieRealtimeAudio(speaker_name="Agent Speaker 2", _backend=backend) as audio:
        assert not audio.microphone.closed
    taken.close()
