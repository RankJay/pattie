"""What every sandbox launcher passes the agent: the meeting, a control token, and the
settings from your own environment, under the names the image reads (image/agent/config.py).
"""

import os
import secrets
import sys
from pathlib import Path

IMAGE_DIR = Path(__file__).resolve().parent.parent / "image"
CONTROL_PORT = 8080

# Copied from your shell when set. The first model key set picks how the agent talks,
# as in the image's README.
FORWARDED = (
    "ELEVENLABS_AGENT_ID",
    "ELEVENLABS_API_KEY",
    "ELEVENLABS_OUTPUT_FORMAT",
    "AI_GATEWAY_API_KEY",
    "OPENAI_API_KEY",
    "LLM_MODEL",
    "STT_MODEL",
    "TTS_MODEL",
    "TTS_VOICE",
    "BOT_NAME",
    "WAKE_WORD",
    "LOBBY_TIMEOUT_S",
    "MAX_MEETING_S",
)
MODEL_KEYS = ("ELEVENLABS_AGENT_ID", "AI_GATEWAY_API_KEY", "OPENAI_API_KEY")


def agent_env(teams_url: str) -> tuple[dict[str, str], str]:
    """The environment for one agent, and the token its control routes will require."""
    if not teams_url.startswith("https://"):
        sys.exit(f"expected a Teams meeting link, not {teams_url!r}")
    if not any(os.environ.get(key) for key in MODEL_KEYS):
        sys.exit(f"set one of {', '.join(MODEL_KEYS)} in your shell first")
    token = secrets.token_urlsafe(32)
    env = {key: os.environ[key] for key in FORWARDED if os.environ.get(key)}
    env |= {"TEAMS_URL": teams_url, "CONTROL_TOKEN": token, "CONTROL_PORT": str(CONTROL_PORT)}
    return env, token


def lifetime_s() -> int:
    """How long the host may keep the sandbox: the lobby wait, the meeting, then a margin."""
    lobby = float(os.environ.get("LOBBY_TIMEOUT_S", "600"))
    meeting = float(os.environ.get("MAX_MEETING_S", "7200"))
    return int(lobby + meeting + 300)


def print_controls(base_url: str, token: str) -> None:
    base_url = base_url.rstrip("/")
    auth = f'-H "Authorization: Bearer {token}"'
    print(
        "\nAdmit the agent from the Teams lobby. While it runs:\n"
        f"  curl {auth} {base_url}/status\n"
        f"  curl {auth} {base_url}/screenshot > s.png\n"
        f"  curl {auth} -X POST {base_url}/leave\n"
        "The sandbox ends when the agent leaves."
    )
