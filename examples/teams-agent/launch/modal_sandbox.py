# /// script
# requires-python = ">=3.11"
# dependencies = ["modal>=1.6"]
# ///
"""Sends the Teams agent into a meeting from a Modal VM Sandbox.

    uv run modal_sandbox.py join 'https://teams.microsoft.com/l/meetup-join/...'
    uv run modal_sandbox.py stop sb-...      # if it won't leave on its own

Modal builds ../image/Dockerfile itself, so Docker isn't needed. The VM runtime gives
the sandbox its own Linux kernel; PipeWire and Chromium run there as they do in Docker.
"""

import sys

import modal
from agent_env import CONTROL_PORT, IMAGE_DIR, agent_env, lifetime_s, print_controls

APP_NAME = "pattie-teams-agent"


def join(teams_url: str) -> None:
    env, token = agent_env(teams_url)
    app = modal.App.lookup(APP_NAME, create_if_missing=True)
    image = modal.Image.from_dockerfile(
        IMAGE_DIR / "Dockerfile",
        context_dir=IMAGE_DIR,
        ignore=[".venv", ".ruff_cache", "**/__pycache__"],
    ).entrypoint([])  # the command below runs tini itself
    with modal.enable_output():
        sandbox = modal.Sandbox.create(
            "/usr/bin/tini",
            "--",
            "/app/entrypoint.sh",
            app=app,
            image=image,
            secrets=[modal.Secret.from_dict(env)],
            runtime="vm",
            cpu=2,
            memory=6144,
            timeout=lifetime_s(),
            encrypted_ports=[CONTROL_PORT],
            readiness_probe=modal.Probe.with_tcp(CONTROL_PORT),
        )
    print(f"sandbox {sandbox.object_id}, waiting for the agent to start")
    sandbox.wait_until_ready()
    print_controls(sandbox.tunnels()[CONTROL_PORT].url, token)
    print(f"Logs: modal app logs {APP_NAME}")


def stop(sandbox_id: str) -> None:
    modal.Sandbox.from_id(sandbox_id).terminate()
    print(f"terminated {sandbox_id}")


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["join", url]:
            join(url)
        case ["stop", sandbox_id]:
            stop(sandbox_id)
        case _:
            sys.exit(__doc__)
