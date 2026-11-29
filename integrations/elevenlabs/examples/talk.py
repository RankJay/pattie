"""An ElevenLabs Agent on its own microphone and speaker. Point a meeting app at
them and the agent is in the call.

    ELEVENLABS_AGENT_ID=agent_... uv run examples/talk.py

Add ELEVENLABS_API_KEY for a private agent. If the agent's output format isn't
the default pcm_16000 (its Advanced settings in the ElevenLabs dashboard), set
ELEVENLABS_OUTPUT_FORMAT to the same, such as pcm_24000.

Then, in Zoom (or Teams, Meet, Discord): pick "Microphone (Agent Mic)" as the
microphone and "Speakers (Agent Speaker)" as the speaker, join a test call, and
talk to it. Ctrl+C to stop. Use it only in calls whose host has agreed.
"""

import logging
import os
import signal

from elevenlabs.client import ElevenLabs
from elevenlabs.conversational_ai.conversation import Conversation

from elevenlabs_pattie import PattieAudioInterface


def main() -> None:
    logging.basicConfig(level=logging.INFO)
    api_key = os.environ.get("ELEVENLABS_API_KEY")
    interface = PattieAudioInterface(
        agent_output_format=os.environ.get("ELEVENLABS_OUTPUT_FORMAT", "pcm_16000")
    )
    print("Agent Mic and Agent Speaker are up: pick them in the meeting app.")
    conversation = Conversation(
        ElevenLabs(api_key=api_key),
        os.environ["ELEVENLABS_AGENT_ID"],
        requires_auth=api_key is not None,
        audio_interface=interface,
        callback_agent_response=lambda text: print(f"Agent: {text}"),
        callback_user_transcript=lambda text: print(f"Heard: {text}"),
    )
    conversation.start_session()
    signal.signal(signal.SIGINT, lambda _sig, _frame: conversation.end_session())
    print(f"Conversation {conversation.wait_for_session_end()} ended.")


if __name__ == "__main__":
    main()
