"""ElevenLabs Agents on Pattie Devices: the agent hears its own Speaker and talks
through its own Microphone, which every other app lists as real devices."""

from elevenlabs_pattie.aio import AsyncPattieAudioInterface
from elevenlabs_pattie.interface import PattieAudioInterface

__all__ = ["AsyncPattieAudioInterface", "PattieAudioInterface"]
