"""An OpenAI Agents SDK realtime agent on its own microphone and speaker. Point a meeting
app at them and the agent is in the call.

    OPENAI_API_KEY=... uv run --no-sync examples/agent.py

Then, in Zoom (or Teams, Meet, Discord): pick "Microphone (Agent Mic)" as the microphone
and "Speakers (Agent Speaker)" as the speaker, and talk to it. Ctrl+C to stop. Use it
only in calls whose host has agreed.
"""

import asyncio
import os

from agents.realtime import RealtimeAgent, RealtimeRunner

from openai_agents_pattie import PattieRealtimeAudio

agent = RealtimeAgent(
    name="Assistant",
    instructions="You are a helpful voice agent in a call. Answer in one to three short "
    "spoken sentences, with no lists or markdown.",
)


async def main() -> None:
    model = os.environ.get("REALTIME_MODEL", "gpt-realtime")
    runner = RealtimeRunner(agent, config={"model_settings": {"model_name": model}})
    async with PattieRealtimeAudio() as audio:
        print("Agent Mic and Agent Speaker are up: pick them in the meeting app.")
        # The tracker: talked over, the agent stops, and the model's transcript is
        # truncated at what the meeting heard rather than at what had arrived.
        session = await runner.run(model_config={"playback_tracker": audio.playback_tracker})
        async with session:
            running = asyncio.create_task(audio.run(session))
            await session.send_message("Greet the call in one short sentence.")
            # The session's events stay yours: transcripts, tool calls, handoffs.
            async for event in session:
                if event.type == "error":
                    print(f"error: {event.error}")
                elif event.type == "agent_end":
                    print(f"{event.agent.name} finished a turn")
            await running


if __name__ == "__main__":
    asyncio.run(main())
