"""AudioFormat and its encodings."""

from typing import ClassVar, Literal, Self, final

# Only for type checkers: the module has no such name.
type _Encoding = Literal["f32", "pcm16", "ulaw"]

@final
class AudioFormat:
    """A stream's sample rate, encoding and channel count.

    `encoding` is "f32" (32-bit float), "pcm16" (16-bit signed PCM) or "ulaw"
    (8-bit G.711 μ-law). Samples are little-endian; stereo is interleaved."""

    DEVICE: ClassVar[AudioFormat]
    __hash__: ClassVar[None]
    def __new__(cls, rate: int, encoding: _Encoding = "f32", channels: int = 1) -> Self: ...
    @property
    def rate(self) -> int:
        """Samples a second, per channel."""
    @property
    def encoding(self) -> _Encoding:
        """How a sample is stored: "f32", "pcm16" or "ulaw"."""
    @property
    def channels(self) -> int:
        """Samples in a frame: 1 for mono, 2 for stereo, up to 8."""
    @property
    def frame_bytes(self) -> int:
        """Bytes one frame takes (one sample per channel)."""
