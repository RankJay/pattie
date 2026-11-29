"""A Pydantic AI realtime agent on its own microphone and speaker. Point a meeting app at
them and the agent is in the call.

    REALTIME_MODEL=openai:gpt-realtime OPENAI_API_KEY=... uv run --no-sync examples/agent.py

Any realtime model Pydantic AI supports works the same way (`google-gla:...` for Gemini
Live, `xai:...`, `azure:...`); the audio side doesn't change, since PattieRealtimeAudio
reads the session's own rates.

Then, in Zoom (or Teams, Meet, Discord): pick "Microphone (Agent Mic)" as the microphone
and "Speakers (Agent Speaker)" as the speaker, and talk to it. Ctrl+C to stop. Use it
only in calls whose host has agreed.
"""

import asyncio
import os

from pydantic_ai import Agent

from pydantic_ai_pattie import PattieRealtimeAudio

agent = Agent(
    instructions="You are a helpful voice agent in a call. Answer in one to three short "
    "spoken sentences, with no lists or markdown."
)


async def main() -> None:
    model = os.environ.get("REALTIME_MODEL", "openai:gpt-realtime")
    async with PattieRealtimeAudio() as audio:
        print("Agent Mic and Agent Speaker are up: pick them in the meeting app.")
        # handle_barge_in: talked over, the agent stops, and the provider's transcript is
        # trimmed to what the meeting heard, which PattieRealtimeAudio's pacing makes exact.
        async with agent.realtime(model).session(handle_barge_in=True) as session:
            # run() first: stream_audio() keeps only what arrives after it's called.
            running = asyncio.create_task(audio.run(session))
            await session.send("Greet the call in one short sentence.")
            await running


if __name__ == "__main__":
    asyncio.run(main())
