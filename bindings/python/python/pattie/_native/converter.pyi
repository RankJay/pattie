"""The Converter."""

from collections.abc import Buffer
from typing import Self, final

from .format import AudioFormat

@final
class Converter:
    """Converts audio between two Formats, keeping its state from one call to the
    next, so a stream converted in pieces of any size comes out the same as one
    converted at once."""

    def __new__(cls, source: AudioFormat, target: AudioFormat) -> Self: ...
    def convert(self, data: Buffer) -> bytes:
        """Converts `data` (in the source format) and returns it in the target one.
        A piece that ends mid-sample is fine: the rest is kept for the next call."""
