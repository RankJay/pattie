"""A long AsyncMicrophone.write is converted a piece at a time."""

import array
import asyncio
import ctypes
from typing import cast

import pytest

from pattie import AudioFormat, Converter, _testing
from pattie.aio import AsyncMicrophone


class _RecordingConverter:
    """The native Converter, with the length of everything it is handed."""

    def __init__(self, converter: Converter) -> None:
        self._converter = converter
        self.lengths: list[int] = []

    def convert(self, data: memoryview) -> bytes:
        self.lengths.append(len(data))
        return self._converter.convert(data)


def test_a_long_async_write_converts_a_piece_at_a_time_and_sounds_the_same(
    backend: _testing.FakeBackend,
) -> None:
    """Converting all of a long reply before the first wait would hold up the
    event loop; in pieces it doesn't, and gives the same samples."""
    model = AudioFormat(24_000, "pcm16")
    reply = array.array("h", [(i * 37) % 20_000 - 10_000 for i in range(24_000)])  # 1 s
    expected = Converter(model, AudioFormat.DEVICE).convert(reply)
    heard = bytearray()

    async def main() -> list[int]:
        async with AsyncMicrophone("Agent Mic", format=model, _backend=backend) as mic:
            recording = _RecordingConverter(mic._input)
            mic._input = cast("Converter", recording)
            write = asyncio.create_task(mic.write(reply))
            await asyncio.sleep(0)
            reply[:] = array.array("h")  # the caller's own again as soon as it waits
            while not write.done() or mic.stats.buffered_frames:
                heard.extend(backend.system_read(mic.id, 960) or b"")
                await asyncio.sleep(0.001)
            assert await write == len(expected) // 4
            return recording.lengths

    lengths = asyncio.run(main())

    assert max(lengths) <= 4_800 * 2  # 200 ms of 24 kHz PCM16
    # The system took silence before the first frame went in, and in between
    # when the loop was late; what's left is the reply, in order.
    assert _without_zeros(heard) == _without_zeros(expected)


@pytest.mark.parametrize("step", [1, 2])
def test_an_async_write_refuses_what_a_write_refuses(
    backend: _testing.FakeBackend, step: int
) -> None:
    """It copies the audio first, and a plain copy no longer says it's big-endian."""
    samples = (ctypes.c_float.__ctype_be__ * 200)(*[0.25] * 200)

    async def main() -> None:
        async with AsyncMicrophone("Agent Mic", _backend=backend) as mic:
            with pytest.raises(ValueError, match="big-endian"):
                await mic.write(memoryview(samples)[::step])
            with pytest.raises(TypeError, match="not str"):
                await mic.write("hello")  # ty: ignore[invalid-argument-type]
            assert mic.stats.buffered_frames == 0

    asyncio.run(main())


def _without_zeros(samples: bytes | bytearray) -> list[float]:
    return [sample for sample in array.array("f", bytes(samples)) if sample]
