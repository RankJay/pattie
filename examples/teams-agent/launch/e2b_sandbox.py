# /// script
# requires-python = ">=3.11"
# dependencies = ["e2b>=2.66"]
# ///
"""Sends the Teams agent into a meeting from an E2B sandbox.

    uv run e2b_sandbox.py build                 # once, and after changing ../image
    uv run e2b_sandbox.py join 'https://teams.microsoft.com/l/meetup-join/...'
    uv run e2b_sandbox.py stop <sandbox id>     # if it won't leave on its own

E2B builds a template from ../image/Dockerfile, so Docker isn't needed. A template's
start command runs once, at build time, before there is a meeting link, so the
Dockerfile's ENTRYPOINT is left out and `join` starts the agent in the new sandbox.
"""

import sys

from agent_env import CONTROL_PORT, IMAGE_DIR, agent_env, lifetime_s, print_controls
from e2b import Sandbox, Template, default_build_logger

TEMPLATE = "pattie-teams-agent"


def build() -> None:
    dockerfile = "\n".join(
        line
        for line in (IMAGE_DIR / "Dockerfile").read_text().splitlines()
        if not line.startswith("ENTRYPOINT")
    )
    template = Template(
        file_context_path=IMAGE_DIR,
        file_ignore_patterns=[".venv", ".ruff_cache", "**/__pycache__"],
    ).from_dockerfile(dockerfile)
    Template.build(
        template,
        TEMPLATE,
        cpu_count=2,
        memory_mb=4096,
        on_build_logs=default_build_logger(),
    )


def join(teams_url: str) -> None:
    env, token = agent_env(teams_url)
    sandbox = Sandbox.create(TEMPLATE, timeout=lifetime_s())  # reads E2B_API_KEY
    print(f"sandbox {sandbox.sandbox_id}, starting the agent")
    # As root: entrypoint.sh switches to the image's "agent" user itself.
    sandbox.commands.run(
        "/usr/bin/tini -- /app/entrypoint.sh",
        background=True,
        envs=env,
        user="root",
        timeout=0,
    )
    print_controls(f"https://{sandbox.get_host(CONTROL_PORT)}", token)


def stop(sandbox_id: str) -> None:
    Sandbox.connect(sandbox_id).kill()
    print(f"killed {sandbox_id}")


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["build"]:
            build()
        case ["join", url]:
            join(url)
        case ["stop", sandbox_id]:
            stop(sandbox_id)
        case _:
            sys.exit(__doc__)
