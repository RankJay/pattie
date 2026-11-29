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
