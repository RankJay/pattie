# openai-agents-pattie

[OpenAI Agents SDK](https://openai.github.io/openai-agents-python/realtime/guide/)
realtime sessions on the agent's own microphone and speaker. Zoom, Teams, Meet, Discord
and OBS list them as ordinary devices, "Microphone (Agent Mic)" and "Speakers (Agent
Speaker)", with no virtual cable to install. Tools, handoffs and guardrails work as
usual: this only moves the audio.

```python
from agents.realtime import RealtimeAgent, RealtimeRunner
from openai_agents_pattie import PattieRealtimeAudio

agent = RealtimeAgent(name="Assistant", instructions="You are a helpful voice agent in a call.")

async with PattieRealtimeAudio() as audio:
    session = await RealtimeRunner(agent).run(
        model_config={"playback_tracker": audio.playback_tracker}
    )
    async with session:
        await audio.run(session)  # Agent Speaker in, Agent Mic out, until the session ends
```

## What it does for you

- **The devices are there before the session.** They appear when `PattieRealtimeAudio`
  is created, so a meeting app can be pointed at them first.
- **The agent hears the call.** What the meeting app plays to "Agent Speaker" goes to
  `session.send_audio()` as 24 kHz PCM in 100 ms chunks, with silence while nobody
  talks, so the model's voice activity detection hears each turn end.
- **The agent talks at the listeners' pace.** The model sends its voice faster than real
  time; Pattie queues it and plays it on "Agent Mic" as the meeting app takes it.
- **Barge-in is truncated at what was really heard.** Pass `audio.playback_tracker` in
  `model_config`. When someone talks over the agent, the SDK asks it how far the meeting
  got, and the model's transcript is truncated there (within Pattie's few tens of
  milliseconds of lead), not at however much audio had arrived. The rest of the reply
  stops within about 20 ms.
- **The session's events stay yours.** `run()` listens to the model alongside the
  session, so `async for event in session` still sees every event.

`run()` returns when the session closes, from either side; cancel it to stop sooner.

## Parameters

| Parameter | Default | |
| --- | --- | --- |
| `mic_name` | `"Agent Mic"` | The microphone, as meeting apps list it |
| `speaker_name` | `"Agent Speaker"` | The speaker, as meeting apps list it |

The session's audio must stay at the SDK's default, 16-bit PCM at 24 kHz, both ways.

## Install

Python 3.14 or later, Linux or Windows: see [Pattie's install notes](../../README.md#install)
(Linux needs nothing else; Windows needs the Pattie driver). It's in this repository for
now.

```bash
cd integrations/openai-agents
uv sync
OPENAI_API_KEY=... uv run --no-sync examples/agent.py
```

Use it only in calls whose host has agreed to an AI agent being there.

## Development

```bash
uv run --no-sync pytest -q          # a real RealtimeSession against a local stand-in OpenAI Realtime server
PATTIE_PIPEWIRE=1 uv run --no-sync pytest -q tests/test_pipewire.py   # Linux, real PipeWire
uv run --no-sync ruff check . && uv run --no-sync ruff format --check . && uv run --no-sync ty check
```
