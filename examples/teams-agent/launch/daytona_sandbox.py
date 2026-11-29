# /// script
# requires-python = ">=3.11"
# dependencies = ["daytona>=2.3"]
# ///
"""Sends the Teams agent into a meeting from a Daytona sandbox.

    uv run daytona_sandbox.py join 'https://teams.microsoft.com/l/meetup-join/...'
    uv run daytona_sandbox.py stop <sandbox id>   # if it won't leave on its own

Daytona starts the sandbox from an image in a registry: build ../image and push it
first, then name it in AGENT_IMAGE (see the README). Daytona's own Dockerfile builds
can't carry the local files the Dockerfile copies in.
"""

import os
import sys

from agent_env import CONTROL_PORT, agent_env, lifetime_s, print_controls
from daytona import Daytona
from daytona.v2 import DISABLED, Resources


def join(teams_url: str) -> None:
    image = os.environ.get("AGENT_IMAGE") or sys.exit(
        "set AGENT_IMAGE to the pushed image, such as ghcr.io/<you>/pattie-teams-agent:latest"
    )
    env, token = agent_env(teams_url)
    daytona = Daytona()  # reads DAYTONA_API_KEY
    sandbox = daytona.v2.create(
        image,
        env=env,
        resources=Resources(cpu=2, memory=4),
        persistent=False,
        # Gone after the meeting's longest run; never stopped for looking idle, since
        # an agent listening in a call makes no API calls.
        lifecycle_policy={
            "timeout_seconds": lifetime_s(),
            "on_timeout": "delete",
            "idle_expiry_seconds": DISABLED,
        },
    )
    print(f"sandbox {sandbox.id}, starting the agent")
    sandbox.process.start(argv=["/usr/bin/tini", "--", "/app/entrypoint.sh"], name="agent")
    # Public, because the agent checks its own token; a private Daytona URL would need
    # a second one in another header.
    endpoint = sandbox.ports.expose(CONTROL_PORT, public=True)
    print_controls(endpoint.url, token)


def stop(sandbox_id: str) -> None:
    Daytona().v2.get(sandbox_id).delete()
    print(f"deleted {sandbox_id}")


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["join", url]:
            join(url)
        case ["stop", sandbox_id]:
            stop(sandbox_id)
        case _:
            sys.exit(__doc__)
