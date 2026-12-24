"""When the bot's Devices exist, which ones, and what goes wrong out loud."""

import asyncio
import threading
from concurrent.futures import ThreadPoolExecutor
from typing import Any

import pattie
import pytest
from conftest import SystemPull, pcm16
from pattie import _testing
from pipecat.frames.frames import OutputAudioRawFrame
from pipecat.pipeline.pipeline import Pipeline
from pipecat.tests.utils import SleepFrame, run_test

from pipecat_pattie import PattieTransport, PattieTransportParams


def both(backend: _testing.FakeBackend, **params: Any) -> PattieTransport:
    return PattieTransport(
        PattieTransportParams(
            audio_in_enabled=True,
            audio_out_enabled=True,
            audio_out_sample_rate=24_000,
            audio_out_end_silence_secs=0,
            **params,
        ),
        _backend=backend,
    )


async def run_briefly(transport: PattieTransport) -> None:
    pipeline = Pipeline([transport.input(), transport.output()])
    await run_test(pipeline, frames_to_send=[SleepFrame(sleep=0.2)])


async def test_the_devices_exist_before_the_bot_runs_and_go_when_it_ends(
    backend: _testing.FakeBackend,
) -> None:
    transport = both(backend)
    assert transport.microphone is not None
    assert transport.speaker is not None
    mic_id, speaker_id = transport.microphone.id, transport.speaker.id
    # Listed already, so a meeting app can be pointed at them first.
    assert backend.system_read(mic_id, 1) is not None

    system = SystemPull(backend, mic_id)
    await run_briefly(transport)
    system.stop()

    assert transport.microphone.closed
    assert transport.speaker.closed
    assert backend.system_read(mic_id, 1) is None
    assert backend.system_write(speaker_id, b"\0\0\0\0") is False


async def test_running_again_creates_the_devices_again_under_the_same_names(
    backend: _testing.FakeBackend,
) -> None:
    transport = both(backend)
    assert transport.microphone is not None
    first = transport.microphone

    await run_briefly(transport)
    # The second run speaks: the new microphone carries it.
    again = None

    async def speak_again() -> list[float]:
        nonlocal again
        pipeline = Pipeline([transport.input(), transport.output()])
        speech = OutputAudioRawFrame(audio=pcm16(0.25, 4_800), sample_rate=24_000, num_channels=1)
        system: SystemPull | None = None

        # The Device is created when the run sets up; pull from it once it exists.
        async def pull_when_ready() -> None:
            nonlocal system
            while transport.microphone is first:  # noqa: ASYNC110 (the transport has no event for it)
                await asyncio.sleep(0.01)
            assert transport.microphone is not None
            system = SystemPull(backend, transport.microphone.id)

        await asyncio.gather(
            run_test(
                pipeline, frames_to_send=[SleepFrame(sleep=0.1), speech, SleepFrame(sleep=0.4)]
            ),
            pull_when_ready(),
        )
        again = transport.microphone
        assert system is not None
        return system.stop()

    taken = await speak_again()

    assert again is not None
    assert again is not first, "a new Device for the new run"
    assert again.closed, "and closed when that run ended"
    assert sum(1 for s in taken if abs(s) > 0.2) > 4_000, "the second run was heard"
    # Same name and format, so the system gives back the same endpoint (ADR 0015).
    assert (again.rate, again.channels) == (first.rate, first.channels)


def test_only_the_enabled_sides_get_a_device(backend: _testing.FakeBackend) -> None:
    speaking = PattieTransport(PattieTransportParams(audio_out_enabled=True), _backend=backend)
    listening = PattieTransport(PattieTransportParams(audio_in_enabled=True), _backend=backend)

    assert speaking.microphone is not None
    assert speaking.speaker is None
    assert listening.speaker is not None
    assert listening.microphone is None


def test_by_default_the_bot_has_both_at_48_khz_mono(backend: _testing.FakeBackend) -> None:
    transport = PattieTransport(_backend=backend)

    assert transport.microphone is not None
    assert transport.speaker is not None
    assert (transport.microphone.rate, transport.microphone.channels) == (48_000, 1)


def test_the_devices_format_is_a_parameter(backend: _testing.FakeBackend) -> None:
    transport = both(backend, device_rate=44_100, device_channels=2)

    assert transport.speaker is not None
    assert (transport.speaker.rate, transport.speaker.channels) == (44_100, 2)


def test_a_name_already_in_use_raises_patties_own_error(backend: _testing.FakeBackend) -> None:
    first = both(backend)

    with pytest.raises(pattie.DuplicateName, match="pick another name"):
        both(backend)
    assert first.microphone is not None
    assert not first.microphone.closed


def test_if_the_speakers_name_is_taken_the_microphones_stays_free(
    backend: _testing.FakeBackend,
) -> None:
    taken = pattie.Speaker("Taken", _backend=backend)
    # The error (kept here, as in an except block) holds on to the half-made transport:
    # its microphone used to stay open, so a retry under another name failed too.
    with pytest.raises(pattie.DuplicateName) as _refused:
        both(backend, speaker_name="Taken")
    assert both(backend, speaker_name="Free").microphone is not None
    taken.close()


async def test_a_busy_thread_pool_doesnt_keep_the_run_from_ending(
    backend: _testing.FakeBackend,
) -> None:
    """The app's own blocking work fills its default thread pool; the Devices still close."""
    transport = both(backend)
    loop = asyncio.get_running_loop()
    pool = ThreadPoolExecutor(max_workers=2)
    loop.set_default_executor(pool)
    release = threading.Event()
    blockers = [loop.run_in_executor(None, release.wait) for _ in range(4)]
    running = asyncio.ensure_future(run_briefly(transport))
    # Not wait_for(): that would wait for the run to end, too.
    ended, _ = await asyncio.wait({running}, timeout=10)
    release.set()
    await asyncio.gather(running, *blockers)
    pool.shutdown()

    assert ended, "the run waited for the app's own work"
    assert transport.microphone is not None
    assert transport.microphone.closed
