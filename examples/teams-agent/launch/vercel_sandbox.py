# /// script
# requires-python = ">=3.11"
# dependencies = ["vercel>=0.13"]
# ///
"""Sends the Teams agent into a meeting from a Vercel Sandbox.

    uv run vercel_sandbox.py join 'https://teams.microsoft.com/l/meetup-join/...'
    uv run vercel_sandbox.py stop <sandbox name>   # if it won't leave on its own

Vercel Sandbox boots custom images from Vercel Container Registry, and doesn't run an
image's ENTRYPOINT, so push ../image there first (see the README) and `join` starts the
agent itself. Credentials come from a linked project: VERCEL_OIDC_TOKEN, or
VERCEL_TOKEN with VERCEL_TEAM_ID and VERCEL_PROJECT_ID.
"""

import os
import sys

from agent_env import CONTROL_PORT, agent_env, lifetime_s, print_controls
from vercel.sandbox import SandboxResources
from vercel.sandbox.sync import create_sandbox, get_sandbox

IMAGE = os.environ.get("VERCEL_IMAGE", "pattie-teams-agent:latest")


def join(teams_url: str) -> None:
    env, token = agent_env(teams_url)
    sandbox = create_sandbox(
        image=IMAGE,
        ports=[CONTROL_PORT],
        execution_time_limit=lifetime_s(),
        resources=SandboxResources(vcpus=2),  # 2 GB of memory per vCPU
        persistent=False,  # nothing to keep: each meeting starts fresh
        env=env,
        destroy=False,  # outlive this script: the agent runs until it leaves
    )
    print(f"sandbox {sandbox.name}, starting the agent")
    # As root: entrypoint.sh switches to the image's "agent" user itself.
    sandbox.create_command("/app/entrypoint.sh", env=env, sudo=True)
    url = next(route.url for route in sandbox.routes if route.port == CONTROL_PORT)
    print_controls(url, token)


def stop(name: str) -> None:
    get_sandbox(name=name).stop()
    print(f"stopped {name}")


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["join", url]:
            join(url)
        case ["stop", name]:
            stop(name)
        case _:
            sys.exit(__doc__)
