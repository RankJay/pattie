# elevenlabs-pattie

An [ElevenLabs Agents](https://elevenlabs.io/docs/eleven-agents/libraries/python) audio
interface that gives the agent its own microphone and speaker. Zoom, Teams, Meet,
Discord and OBS list them as ordinary devices, "Microphone (Agent Mic)" and
"Speakers (Agent Speaker)", with no virtual cable to install.

```python
from elevenlabs.client import ElevenLabs
from elevenlabs.conversational_ai.conversation import Conversation
from elevenlabs_pattie import PattieAudioInterface

conversation = Conversation(
    ElevenLabs(api_key=api_key),
    agent_id,
    requires_auth=True,
    audio_interface=PattieAudioInterface(),  # instead of DefaultAudioInterface()
)
conversation.start_session()
```

For `AsyncConversation`, use `AsyncPattieAudioInterface` with the same parameters.

With an API key, `PattieAudioInterface.for_agent(client, agent_id)` reads the agent's audio
formats from its ElevenLabs settings, so its voice plays at the right speed whatever the
agent is set to (`await AsyncPattieAudioInterface.for_agent(async_client, agent_id)` for the
async one). The key needs read access to Agents.

## What it does for you

- **The devices are there before the call.** They appear when the interface is created,
  so a meeting app can be pointed at them first. Ending the session removes them, and
  the next session brings them back under the same names, which apps remember.
- **The agent hears the call.** Whatever the meeting app plays to "Agent Speaker" goes
  to ElevenLabs in 100 ms chunks, with silence while nobody talks, so ElevenLabs can
  tell when a turn has ended.
- **Interruptions are cut at once.** When ElevenLabs says the agent was talked over,
  what hasn't been heard is dropped within about 20 ms. `last_interruption.heard_ms`
  says how much of the reply got out.
- **`output()` never blocks** the SDK's receiving thread: the agent's audio is queued
  and played at the listeners' pace.

## Parameters

| Parameter | Default | |
| --- | --- | --- |
| `mic_name` | `"Agent Mic"` | The microphone, as meeting apps list it |
| `speaker_name` | `"Agent Speaker"` | The speaker, as meeting apps list it |
| `agent_output_format` | `"pcm_16000"` | The agent's output format, as its ElevenLabs settings name it (`pcm_24000`, `ulaw_8000`...). The SDK doesn't pass it on, so set it to match, or use `for_agent()`: a wrong rate plays too slow or too fast |
| `input_chunk_ms` | `100` | How much audio each send to ElevenLabs carries. The SDK suggests 250; 100 answers sooner |

The agent's input stays at ElevenLabs' default, `pcm_16000`.

## Install

Python 3.14 or later, Linux or Windows: see [Pattie's install notes](../../README.md#install)
(Linux needs nothing else; Windows needs the Pattie driver). It's in this repository
for now:

```bash
cd integrations/elevenlabs
uv sync
ELEVENLABS_AGENT_ID=agent_... uv run examples/talk.py
```

Use it only in calls whose host has agreed to an AI agent being there.

## Development

```bash
uv run --no-sync pytest -q          # on Pattie's Fake backend, plus the real SDK against a local stub
PATTIE_PIPEWIRE=1 uv run --no-sync pytest -q tests/test_pipewire.py   # Linux, real PipeWire
uv run --no-sync ruff check . && uv run --no-sync ruff format --check . && uv run --no-sync ty check
```
