"""The Devices: there as soon as DeviceIO is, so a meeting app can be pointed at them
before the session starts; gone when it's closed."""

import pattie
import pytest
from livekit.plugins import pattie as lk_pattie
from pattie import _testing


async def test_device_io_makes_agent_mic_and_agent_speaker(
    backend: _testing.FakeBackend,
) -> None:
    io = lk_pattie.DeviceIO(_backend=backend)
    try:
        with pytest.raises(pattie.DuplicateName):
            pattie.Microphone("Agent Mic", _backend=backend)
        with pytest.raises(pattie.DuplicateName):
            pattie.Speaker("Agent Speaker", _backend=backend)
    finally:
        await io.aclose()

    assert io.microphone.closed
    assert io.speaker.closed
    pattie.Microphone("Agent Mic", _backend=backend).close()  # the name is free again


async def test_as_a_context_manager_it_closes_on_exit_and_takes_other_names(
    backend: _testing.FakeBackend,
) -> None:
    async with lk_pattie.DeviceIO(
        mic_name="Bot Mic", speaker_name="Bot Speaker", _backend=backend
    ) as io:
        with pytest.raises(pattie.DuplicateName):
            pattie.Microphone("Bot Mic", _backend=backend)
        with pytest.raises(pattie.DuplicateName):
            pattie.Speaker("Bot Speaker", _backend=backend)

    assert io.microphone.closed
    assert io.speaker.closed


async def test_if_the_speakers_name_is_taken_the_microphones_stays_free(
    backend: _testing.FakeBackend,
) -> None:
    taken = pattie.Speaker("Agent Speaker", _backend=backend)
    # The error (kept here, as in an except block) holds on to the half-made object: its
    # microphone used to stay open, so a retry under another speaker name failed too.
    with pytest.raises(pattie.DuplicateName) as _refused:
        lk_pattie.DeviceIO(_backend=backend)
    async with lk_pattie.DeviceIO(speaker_name="Agent Speaker 2", _backend=backend) as io:
        assert not io.microphone.closed
    taken.close()


async def test_closing_after_the_microphone_was_closed_still_closes_the_rest(
    backend: _testing.FakeBackend,
) -> None:
    io = lk_pattie.DeviceIO(_backend=backend)
    io.microphone.close()
    await io.aclose()
    assert io.speaker.closed
