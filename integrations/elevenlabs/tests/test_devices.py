"""The Devices: there as soon as the interface is, so a meeting app can be pointed
at them before the conversation starts; gone after it ends; back for the next."""

import time

import pattie
import pytest
from pattie import _testing

from elevenlabs_pattie import PattieAudioInterface


def test_creating_the_interface_makes_agent_mic_and_agent_speaker(
    backend: _testing.FakeBackend,
) -> None:
    interface = PattieAudioInterface(_backend=backend)

    assert interface.microphone is not None
    assert interface.speaker is not None
    assert not interface.microphone.closed
    assert not interface.speaker.closed
    # Their names are taken: another app asking for them is refused.
    with pytest.raises(pattie.DuplicateName):
        pattie.Microphone("Agent Mic", _backend=backend)
    with pytest.raises(pattie.DuplicateName):
        pattie.Speaker("Agent Speaker", _backend=backend)


def test_stop_ends_the_callbacks_and_closes_the_devices(
    backend: _testing.FakeBackend,
) -> None:
    interface = PattieAudioInterface(_backend=backend)
    calls: list[float] = []
    interface.start(lambda _audio: calls.append(time.monotonic()))
    time.sleep(0.3)

    interface.stop()
    stopped = time.monotonic()
    time.sleep(0.3)

    assert calls, "the agent heard nothing before stop()"
    # The SDK's rule: no input_callback once stop() has returned.
    assert all(t < stopped for t in calls)
    assert interface.microphone.closed
    assert interface.speaker.closed
    # The names are free again.
    pattie.Microphone("Agent Mic", _backend=backend).close()


def test_a_second_conversation_gets_the_devices_back(backend: _testing.FakeBackend) -> None:
    interface = PattieAudioInterface(_backend=backend)
    interface.start(lambda _audio: None)
    interface.stop()

    calls: list[bytes] = []
    interface.start(calls.append)
    try:
        time.sleep(0.3)
        assert not interface.microphone.closed
        assert not interface.speaker.closed
        assert calls
    finally:
        interface.stop()


def test_the_devices_can_have_other_names(backend: _testing.FakeBackend) -> None:
    interface = PattieAudioInterface(
        mic_name="Bot Mic", speaker_name="Bot Speaker", _backend=backend
    )

    assert not interface.microphone.closed
    with pytest.raises(pattie.DuplicateName):
        pattie.Microphone("Bot Mic", _backend=backend)
    with pytest.raises(pattie.DuplicateName):
        pattie.Speaker("Bot Speaker", _backend=backend)


def test_if_the_speakers_name_is_taken_the_microphones_stays_free(
    backend: _testing.FakeBackend,
) -> None:
    taken = pattie.Speaker("Agent Speaker", _backend=backend)
    # The error (kept here, as in an except block) holds on to the half-made object: its
    # microphone used to stay open, so a retry under another speaker name failed too.
    with pytest.raises(pattie.DuplicateName) as _refused:
        PattieAudioInterface(_backend=backend)
    interface = PattieAudioInterface(speaker_name="Agent Speaker 2", _backend=backend)
    assert not interface.microphone.closed
    taken.close()
