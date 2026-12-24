"""The app: creates a microphone and speaks into it. This is all the Pattie code there is."""

import sys
import wave

import pattie

with wave.open(sys.argv[1]) as clip:
    speech = clip.readframes(clip.getnframes())
    speech_format = pattie.AudioFormat(clip.getframerate(), "pcm16", clip.getnchannels())

with pattie.Microphone("Agent Mic", format=speech_format) as mic:
    mic.write(speech)
    mic.wait_for_playout()
