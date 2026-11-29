"""Pattie Devices for LiveKit Agents: the agent hears its own Speaker and talks
through its own Microphone, which every other app lists as real devices."""

from livekit.plugins.pattie.io import DeviceIO, PattieAudioInput, PattieAudioOutput

__all__ = ["DeviceIO", "PattieAudioInput", "PattieAudioOutput"]
