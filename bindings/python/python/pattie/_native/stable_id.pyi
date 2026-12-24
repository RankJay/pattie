"""The stable_id function."""

from typing import Literal

def stable_id(
    kind: Literal["microphone", "speaker"], name: str, rate: int = 48_000, channels: int = 1
) -> str:
    """The stable ID behind a Device's endpoint: the same kind, name and format
    (rate and channels, as given to Microphone or Speaker) always give the same
    one, which is how apps remember a chosen device."""
