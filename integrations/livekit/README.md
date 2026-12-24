# livekit-plugins-pattie

A [LiveKit Agents](https://docs.livekit.io/agents/) plugin that gives the agent its own
microphone and speaker. Zoom, Teams, Meet, Discord and OBS list them as ordinary devices,
"Microphone (Agent Mic)" and "Speakers (Agent Speaker)", with no virtual cable to install
and no LiveKit server or room needed.

```python
import asyncio

from livekit.agents import Agent, AgentSession
from livekit.agents.utils import http_context
from livekit.plugins import pattie

async with http_context.open(), pattie.DeviceIO() as io:
    session = AgentSession(vad=..., stt=..., llm=..., tts=...)  # any LiveKit plugins
    io.attach(session)  # the session's audio is now Agent Speaker in, Agent Mic out
    ended = asyncio.Event()
    session.on("close", lambda _: ended.set())
    await session.start(Agent(instructions="..."))
    await ended.wait()  # start() returns at once; leaving the block closes the devices
```

`http_context.open()` is LiveKit's own: outside a LiveKit job (no server, no room), model
plugins need it for their HTTP session. `DeviceIO` itself doesn't.

## What it does for you

- **The devices are there before the session.** They appear when `DeviceIO` is created,
  so a meeting app can be pointed at them first. They close with the session (after
  `attach()`), with `aclose()`, or at the end of `async with`.
- **The agent hears the call.** What the meeting app plays to "Agent Speaker" reaches the
  session as 10 ms frames at 48 kHz, with silence while nobody talks, which voice
  activity detection needs.
- **Interruptions are cut at once, and reported exactly.** `clear_buffer()` stops the
  voice within about 20 ms, and the segment reports how much of it was heard, which
  LiveKit uses to trim the chat history.
- **False interruptions don't lose the reply.** The output can pause: on a cough or an
  "mm-hmm", LiveKit pauses the agent, and if no words follow it resumes from the exact
  frame where it stopped (`resume_false_interruption`, on by default). In a group call
  with several open mics that happens a lot.

`io.input` and `io.output` (`PattieAudioInput`, `PattieAudioOutput`) can also be set by
hand on `session.input.audio` and `session.output.audio`.

## Parameters

| Parameter | Default | |
| --- | --- | --- |
| `mic_name` | `"Agent Mic"` | The microphone, as meeting apps list it |
| `speaker_name` | `"Agent Speaker"` | The speaker, as meeting apps list it |

The output asks LiveKit for 48 kHz, the devices' rate, so LiveKit resamples whatever the
TTS makes.

## Install

Python 3.14 or later, Linux or Windows: see [Pattie's install notes](../../README.md#install)
(Linux needs nothing else; Windows needs the Pattie driver). It's in this repository
for now. To try the example agent (Vercel AI Gateway for the LLM, ElevenLabs for speech,
Silero for turns):

```bash
cd integrations/livekit
uv sync --group examples
AI_GATEWAY_API_KEY=... ELEVENLABS_API_KEY=... uv run --no-sync examples/agent.py
```

Use it only in calls whose host has agreed to an AI agent being there.

## Development

```bash
uv run --no-sync pytest -q          # on Pattie's Fake backend, plus a real AgentSession, standalone
PATTIE_PIPEWIRE=1 uv run --no-sync pytest -q tests/test_pipewire.py   # Linux, real PipeWire
uv run --no-sync ruff check . && uv run --no-sync ruff format --check . && uv run --no-sync ty check
```

On Windows, `ty check` can't see `src/livekit/plugins`: the `livekit-local-inference`
wheel adds a `livekit/__init__.py` there, which ends the namespace. The tests work around
it in `conftest.py`; CI type-checks on Linux. An installed wheel isn't affected.
