# A voice agent in a Teams meeting

A voice agent joins a Microsoft Teams meeting as a guest and talks in it. It runs on
Linux in a container, either on your machine with Docker or on Cloudflare Containers. The
agent hears the call through a Pattie Speaker and talks through a Pattie Microphone.
Chromium uses them like any other devices, so the same agent code would run on a laptop
with the meeting app open.

It talks one of two ways:

```
Realtime (ELEVENLABS_AGENT_ID): the ElevenLabs SDK on elevenlabs-pattie
  Teams ──plays──▶ "Agent Speaker" ──16 kHz PCM──▶ ElevenLabs Agent
  Teams ◀─records─ "Agent Mic" ◀── Playout (cut on interruption) ◀──┘

Pipeline (AI_GATEWAY_API_KEY or OPENAI_API_KEY): Pipecat, three separate steps
  Teams ──plays──▶ "Agent Speaker" ──▶ speech-to-text ─▶ only when addressed ─▶ LLM
  Teams ◀─records─ "Agent Mic"     ◀── text-to-speech ◀─────────────────────────┘
```

The realtime agent is the better one in a meeting. ElevenLabs decides when someone has
finished and streams its voice back as it speaks. The SDK's `AsyncConversation` holds the
connection and [elevenlabs-pattie](../../integrations/elevenlabs/README.md) moves the
audio, stopping the agent's voice within about 20 ms when ElevenLabs reports an
interruption.

**Status:**
- The pipeline joined a real Teams meeting, heard people and answered. The Gateway
  free tier's rate limit then cut it off.
- The realtime agent, on elevenlabs-pattie, joined a real Teams meeting (2026-11-29):
  it heard the call through "Agent Speaker", stayed quiet until named, and answered
  through "Agent Mic". Talking over it in a meeting is still to be tried.
- Cloudflare is untried. What's still unproven, and why Teams rather than Zoom or Meet:
  [.ai/research/cloud-meeting-agent.md](../../.ai/research/cloud-meeting-agent.md).

## What it does in a meeting

- It joins as a guest named "Pattie - AI agent". Teams usually lists it in the lobby
  under Suspected threats, and the organizer admits it.
- Once in, it says hello out loud, and posts a notice in the meeting chat if guests can
  post there.
- Say "Pattie" to get an answer; follow-ups work for 20 seconds after that. Talking over
  it stops it.
- "Pattie, leave" makes it hang up. So do removing it, the meeting ending, or two hours
  passing.
- Nothing is recorded here. Audio goes to the model provider: ElevenLabs for the
  realtime agent (which keeps conversations per its own settings), or the Vercel AI
  Gateway or OpenAI for the pipeline.

## Rules it keeps

Use it only in meetings you host, or where the host has agreed. It doesn't get around
anything: a lobby nobody opens, a sign-in or email check, or a tenant that blocks detected
bots (`BlockDetectedBots`) all end the run.

## Run it locally

You need Docker, a Teams meeting you host (its link must allow anonymous join, the
default), and either an ElevenLabs Agent or a model key.

```bash
cd examples/teams-agent/image
docker build --platform linux/amd64 -t pattie-teams-agent .
docker run --rm -p 8080:8080 \
  -e TEAMS_URL='https://teams.microsoft.com/l/meetup-join/...' \
  -e ELEVENLABS_AGENT_ID=agent_... -e ELEVENLABS_API_KEY=... \
  pattie-teams-agent
```

Admit "Pattie - AI agent" from the lobby, then say "Pattie, what's this meeting about?".
While it runs:

```bash
curl localhost:8080/status            # state, and the Devices' gap and overflow counts
curl localhost:8080/screenshot > s.png  # what the agent's browser shows
curl -X POST localhost:8080/leave
```

| Variable | Default | |
| --- | --- | --- |
| `TEAMS_URL` | required | The meeting link |
| `ELEVENLABS_AGENT_ID` | one of these | The realtime ElevenLabs Agent. Its prompt, voice and LLM come from the ElevenLabs dashboard |
| `ELEVENLABS_API_KEY` | | With the agent ID: gets a signed URL, so private agents work too |
| `ELEVENLABS_OUTPUT_FORMAT` | `pcm_16000` | Only without an API key (a public agent): the agent's output format, as its settings name it. With a key, it's read from the agent's settings |
| `AI_GATEWAY_API_KEY` | | The pipeline, through the [Vercel AI Gateway](https://vercel.com/docs/ai-gateway) |
| `OPENAI_API_KEY` | | The pipeline, through OpenAI (used only without a Gateway key) |
| `LLM_MODEL` | `openai/gpt-4.1` | On the Gateway, any `provider/model` it lists, such as `anthropic/claude-sonnet-5` |
| `STT_MODEL` | `openai/gpt-transcribe` | Speech-to-text |
| `TTS_MODEL`, `TTS_VOICE` | `openai/tts-1`, `alloy` | Text-to-speech; voices depend on the model |
| `BOT_NAME` | `Pattie - AI agent` | Keep "agent" in it. Teams allows letters, digits, spaces and `- ' . _ @` |
| `WAKE_WORD` | `pattie` | What it answers to |
| `LOBBY_TIMEOUT_S` | `600` | Gives up if nobody admits it |
| `MAX_MEETING_S` | `7200` | Leaves after this long |

### With an ElevenLabs Agent

Set up the agent in the ElevenLabs dashboard. The code doesn't change its settings, so
in the dashboard:

- **Audio formats:** keep input at `pcm_16000` (the default). Output can be any `pcm_*`
  rate or `ulaw_8000`. With `ELEVENLABS_API_KEY` set, the agent reads its formats from these
  settings; without one, set `ELEVENLABS_OUTPUT_FORMAT` to match, or the voice plays too slow
  or too fast.
- **`skip_turn`:** turn on this system tool. When the conversation starts, the agent is
  asked to greet the call, then told it's in a meeting, to answer only when someone says
  its name, and to use `skip_turn` to stay quiet otherwise. That goes in as a
  `contextual_update`, which works even when overrides are off. Without the tool, it may
  answer everyone.
- **Its prompt:** that's where its personality comes from. If it's generic, the meeting
  rules above do most of the work.

The conversation starts when the agent is admitted, not while it waits in the lobby,
because ElevenLabs bills by the minute.

### With the Vercel AI Gateway

The LLM goes through the Gateway's OpenAI-compatible `/v1` API. Speech doesn't: the
Gateway has no `/v1/audio/*` routes, so `agent/gateway.py` calls its own
`/v4/ai/transcription-model` and `/v4/ai/speech-model` endpoints. Two things differ from
going to OpenAI directly:

- The Gateway returns each sentence's audio whole rather than streamed, so the agent
  starts speaking a moment later. Pipecat hands over one sentence at a time, which keeps
  the wait to about the time it takes to make one sentence of speech.
- Model names are `provider/model`. Without a Gateway key, the `*_MODEL` variables take
  OpenAI's own names instead, such as `gpt-4.1`.
- **The free tier isn't enough for a meeting.** It allows each model only a few requests a
  minute (5, in testing). The agent sends one transcription for every remark anyone makes
  and one speech request per sentence it says, so it stops hearing or speaking within a
  minute. `/status` then shows the limit under `model_error`. Buying AI Gateway credits
  moves the team to the paid tier, which removes that limit.

## Run it on Cloudflare Containers

You need a Workers Paid plan. `wrangler deploy` builds the image from `../image` with
your local Docker.

```bash
cd examples/teams-agent/worker
npm install
npx wrangler secret put ELEVENLABS_AGENT_ID  # and ELEVENLABS_API_KEY; or AI_GATEWAY_API_KEY
npx wrangler secret put JOIN_TOKEN       # any long random string
npx wrangler deploy
```

```bash
curl -X POST https://pattie-teams-agent.<you>.workers.dev/meetings \
  -H "Authorization: Bearer $JOIN_TOKEN" \
  -d '{"url": "https://teams.microsoft.com/l/meetup-join/..."}'
# {"id": "…"}  then GET /meetings/<id>, GET /meetings/<id>/screenshot, DELETE /meetings/<id>
```

Each meeting gets its own Durable Object and container: 2 vCPU, 6 GiB, at most about
$0.20 an hour. The container stops when the agent leaves.

To check how media leaves the container, open the screenshot during a call, or add a
`getStats()` dump. Cloudflare doesn't document outbound UDP, and Teams falls back to TCP
on port 443 without it.

## How it's put together

| File | What |
| --- | --- |
| `image/Dockerfile` | Python 3.14, PipeWire with WirePlumber and `pipewire-pulse` (no PulseAudio), Xvfb, Playwright's Chromium |
| `image/entrypoint.sh` | No systemd, so it starts Xvfb, a session bus and PipeWire by hand, then the agent |
| `image/agent/defaults.py` | Makes the Devices the default source and sink. Pattie never does this itself |
| `image/agent/voices.py` | The two ways of talking behind one shape; `__main__.py` picks one |
| `image/agent/elevenlabs.py` | The realtime ElevenLabs Agent: the SDK's `AsyncConversation` on `elevenlabs-pattie`'s audio interface, the greeting and meeting rules, leave requests |
| `image/agent/bot.py` | The Pipecat pipeline on `pipecat-pattie`, with the only-when-addressed filter; picks the Gateway or OpenAI |
| `image/agent/gateway.py` | Speech-to-text and text-to-speech through the Gateway's own audio endpoints |
| `image/agent/teams.py` | Guest join, the lobby, the chat notice and leaving, with Playwright |
| `image/agent/control.py` | `/health`, `/status`, `/screenshot`, `/leave` |
| `worker/src/index.ts` | The Worker and the `MeetingAgent` Durable Object that starts one container per meeting |

Teams' web UI changes over time. If a join stalls, `/screenshot` shows where, and the
selectors at the top of `teams.py` are the place to fix it.

## Development

```bash
cd image && uv sync && uv run ruff check . && uv run ty check agent
cd ../worker && npm install && npm run check
```
