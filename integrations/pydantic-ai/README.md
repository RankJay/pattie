# pydantic-ai-pattie

[Pydantic AI](https://pydantic.dev/docs/ai/realtime/overview/) realtime sessions on the
agent's own microphone and speaker. Zoom, Teams, Meet, Discord and OBS list them as
ordinary devices, "Microphone (Agent Mic)" and "Speakers (Agent Speaker)", with no
virtual cable to install. One integration covers every realtime provider Pydantic AI
speaks: OpenAI (gpt-realtime, GPT-Live), Azure, Gemini Live, xAI Grok Voice and
ElevenLabs Agents.

```python
from pydantic_ai import Agent
from pydantic_ai_pattie import PattieRealtimeAudio

agent = Agent(instructions="You are a helpful voice agent in a call.")

async with PattieRealtimeAudio() as audio:
    async with agent.realtime("openai:gpt-realtime").session(handle_barge_in=True) as session:
        await audio.run(session)  # Agent Speaker in, Agent Mic out, until the session ends
```

## What it does for you

- **The devices are there before the session.** They appear when `PattieRealtimeAudio`
  is created, so a meeting app can be pointed at them first.
- **The agent hears the call.** What the meeting app plays to "Agent Speaker" goes to
  `send_audio()` at the session's own input rate (24 kHz for OpenAI, 16 kHz for Gemini),
  in 100 ms chunks, with silence while nobody talks.
- **Barge-in is trimmed at what was really heard.** The model's voice is written to
  "Agent Mic" one chunk at a time, each write returning as the listeners reach it. That
  is the device-paced playback `handle_barge_in=True` needs: when someone talks over the
  agent, Pydantic AI drops what wasn't heard and truncates the provider's transcript at
  the right point (to within a chunk and Pattie's few tens of milliseconds of lead).

`run()` returns when the session closes; cancel it to stop sooner.

## Parameters

| Parameter | Default | |
| --- | --- | --- |
| `mic_name` | `"Agent Mic"` | The microphone, as meeting apps list it |
| `speaker_name` | `"Agent Speaker"` | The speaker, as meeting apps list it |

### With an ElevenLabs agent

`ElevenLabsAgentsRealtimeModel(agent_id)` works, with two things Pydantic AI checks
before it connects:

- **Audio formats:** if the agent's output isn't `pcm_16000`, declare it, for example
  `profile=RealtimeModelProfile(audio_output_sample_rate=24_000)` for `pcm_24000`.
- **Client tools:** an agent with client tools the run doesn't define is refused. Define
  them, or pass `settings={"elevenlabs_agents_tool_sync": "off"}` to trust the agent's.

## Install

Python 3.14 or later, Linux or Windows: see [Pattie's install notes](../../README.md#install)
(Linux needs nothing else; Windows needs the Pattie driver). It's in this repository for
now. Add the extra for your provider, such as `pydantic-ai-slim[openai-realtime]`.

```bash
cd integrations/pydantic-ai
uv sync
REALTIME_MODEL=openai:gpt-realtime OPENAI_API_KEY=... uv run --no-sync examples/agent.py
```

Use it only in calls whose host has agreed to an AI agent being there.

## Development

```bash
uv run --no-sync pytest -q          # a real RealtimeSession against a local stand-in OpenAI Realtime server
PATTIE_PIPEWIRE=1 uv run --no-sync pytest -q tests/test_pipewire.py   # Linux, real PipeWire
uv run --no-sync ruff check . && uv run --no-sync ruff format --check . && uv run --no-sync ty check
```
