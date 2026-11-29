"""The output side: what the agent says is what a recording of Agent Mic hears,
and an interruption cuts it."""

import time

import pytest
from conftest import SystemPull, pcm16
from pattie import _testing

from elevenlabs_pattie import PattieAudioInterface

# 48 kHz device frames per second of agent audio.
DEVICE_RATE = 48_000


def loud(samples: list[float]) -> int:
    return sum(1 for s in samples if s > 0.4)


def test_what_the_agent_says_is_heard_on_the_microphone(
    backend: _testing.FakeBackend,
) -> None:
    interface = PattieAudioInterface(_backend=backend)
    interface.start(lambda _audio: None)
    recording = SystemPull(backend, interface.microphone.id)
    try:
        # ElevenLabs' default: 16-bit mono at 16 kHz. 0.5 s, in two deltas.
        began = time.monotonic()
        interface.output(pcm16(0.5, 4_000))
        interface.output(pcm16(0.5, 4_000))
        took = time.monotonic() - began
        time.sleep(0.9)
    finally:
        heard = recording.stop()
        interface.stop()

    # output() must return at once: it runs on the SDK's receiving thread.
    assert took < 0.05, took
    # The 0.5 s played once, at the right speed: 24,000 frames at 48 kHz.
    assert abs(loud(heard) - 24_000) < 1_500, loud(heard)


def test_an_agent_set_to_24_khz_plays_at_the_right_speed(
    backend: _testing.FakeBackend,
) -> None:
    interface = PattieAudioInterface(agent_output_format="pcm_24000", _backend=backend)
    interface.start(lambda _audio: None)
    recording = SystemPull(backend, interface.microphone.id)
    try:
        interface.output(pcm16(0.5, 12_000))  # 0.5 s at 24 kHz
        time.sleep(0.9)
    finally:
        heard = recording.stop()
        interface.stop()

    # Played as 16 kHz it would last 0.75 s (36,000 frames) and sound low.
    assert abs(loud(heard) - 24_000) < 1_500, loud(heard)


def test_a_format_it_cant_play_is_refused_with_the_fix() -> None:
    with pytest.raises(ValueError, match="pcm_16000"):
        PattieAudioInterface(agent_output_format="mp3_44100_128")


def test_an_interruption_stops_the_agent_and_says_how_much_was_heard(
    backend: _testing.FakeBackend,
) -> None:
    interface = PattieAudioInterface(_backend=backend)
    interface.start(lambda _audio: None)
    assert interface.last_interruption is None
    recording = SystemPull(backend, interface.microphone.id)
    try:
        interface.output(pcm16(0.5, 32_000))  # a 2 s reply
        time.sleep(0.3)
        began = time.monotonic()
        interface.interrupt()  # someone talked over it
        took = time.monotonic() - began
        time.sleep(0.5)
    finally:
        heard = recording.stop()
        interface.stop()

    assert took < 0.05, took
    # About the 0.3 s before the interruption, not the 2 s sent.
    seconds = loud(heard) / DEVICE_RATE
    assert 0.15 < seconds < 0.6, seconds
    cut = interface.last_interruption
    assert cut is not None
    assert 150 < cut.heard_ms < 600, cut.heard_ms


def test_after_an_interruption_the_next_reply_plays(backend: _testing.FakeBackend) -> None:
    interface = PattieAudioInterface(_backend=backend)
    interface.start(lambda _audio: None)
    recording = SystemPull(backend, interface.microphone.id)
    try:
        interface.output(pcm16(0.5, 32_000))
        time.sleep(0.2)
        interface.interrupt()
        before = loud(list(recording.taken))
        interface.output(pcm16(0.5, 8_000))  # the next reply: 0.5 s
        time.sleep(0.9)
    finally:
        heard = recording.stop()
        interface.stop()

    after = loud(heard) - before
    assert abs(after - 24_000) < 2_400, after
