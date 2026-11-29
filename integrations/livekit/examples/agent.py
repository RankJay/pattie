"""A LiveKit voice agent on its own microphone and speaker, with no LiveKit server or
room. Point a meeting app at them and the agent is in the call.

    uv sync --group examples
    AI_GATEWAY_API_KEY=... ELEVENLABS_API_KEY=... uv run --no-sync examples/agent.py

The LLM goes through the Vercel AI Gateway's OpenAI-compatible API (any model it lists,
`LLM_MODEL`); speech-to-text and text-to-speech are ElevenLabs'; Silero finds the turns.
Any other LiveKit plugins work the same way: only `io.attach(session)` is Pattie's.

Then, in Zoom (or Teams, Meet, Discord): pick "Microphone (Agent Mic)" as the microphone
and "Speakers (Agent Speaker)" as the speaker, and talk to it. Ctrl+C to stop. Use it
only in calls whose host has agreed.
"""

import asyncio
import os
import signal

from livekit.agents import Agent, AgentSession
from livekit.agents.utils import http_context
from livekit.plugins import elevenlabs, openai, pattie, silero

GATEWAY_URL = "https://ai-gateway.vercel.sh/v1"
INSTRUCTIONS = """\
You are a helpful voice agent in a call. People hear your answers as speech, so answer
in one to three short spoken sentences, with no lists, markdown or emoji."""


async def main() -> None:
    async with pattie.DeviceIO() as io:
        print("Agent Mic and Agent Speaker are up: pick them in the meeting app.")
        session = AgentSession(
            vad=silero.VAD.load(),
            stt=elevenlabs.STT(api_key=os.environ["ELEVENLABS_API_KEY"]),
            llm=openai.LLM(
                model=os.environ.get("LLM_MODEL", "openai/gpt-4.1-mini"),
                base_url=GATEWAY_URL,
                api_key=os.environ["AI_GATEWAY_API_KEY"],
            ),
            tts=elevenlabs.TTS(api_key=os.environ["ELEVENLABS_API_KEY"]),
        )
        io.attach(session)
        session.on(
            "user_input_transcribed", lambda ev: ev.is_final and print("Heard:", ev.transcript)
        )
        await session.start(Agent(instructions=INSTRUCTIONS))
        session.generate_reply(instructions="Greet the call in one short sentence.")

        stop = asyncio.Event()
        loop = asyncio.get_running_loop()
        # signal.signal, not add_signal_handler: Windows' event loop has no signal handlers.
        signal.signal(signal.SIGINT, lambda *_: loop.call_soon_threadsafe(stop.set))
        session.on("close", lambda _ev: stop.set())
        await stop.wait()
        await session.aclose()


async def run() -> None:
    # Outside a LiveKit job (no server, no room), the model plugins need this HTTP session.
    async with http_context.open():
        await main()


if __name__ == "__main__":
    asyncio.run(run())
