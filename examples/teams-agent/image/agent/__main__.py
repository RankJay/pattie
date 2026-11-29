"""Runs one agent in one meeting, then exits.

Order matters: the Devices exist and are the defaults before Chromium starts, so Teams
records from "Agent Mic" and plays the call into "Agent Speaker" from its first moment.
"""

import asyncio
import signal
import sys

from loguru import logger

from . import control, defaults
from .config import Config
from .teams import State, TeamsGuest
from .voices import PipelineVoice, RealtimeVoice, Voice

GOODBYE_S = 5.0  # time for the spoken goodbye to play before hanging up


async def main() -> int:
    config = Config.from_env()
    detail = ""
    pending: set[asyncio.Task[None]] = set()
    teams: TeamsGuest | None = None

    async def leave_after_goodbye() -> None:
        await asyncio.sleep(GOODBYE_S)
        if teams:
            await teams.leave("asked to leave in the meeting")

    def on_leave_request() -> None:
        task = asyncio.get_running_loop().create_task(leave_after_goodbye())
        pending.add(task)  # keep a reference until it's done
        task.add_done_callback(pending.discard)

    voice: Voice = (
        await RealtimeVoice.create(config, on_leave_request)
        if config.elevenlabs
        else PipelineVoice(config, on_leave_request)
    )
    await defaults.make_default(config.mic_name, defaults.SOURCE)
    await defaults.make_default(config.speaker_name, defaults.SINK)

    admitted = False

    def on_state(state: State, why: str) -> None:
        nonlocal detail, admitted
        detail = why
        if state == State.IN_MEETING and not admitted:
            admitted = True
            voice.admitted()

    teams = TeamsGuest(config, on_state)

    async def status() -> tuple[int, str, bytes]:
        return control.as_json({"state": teams.state, "detail": detail, **voice.status()})

    async def screenshot() -> tuple[int, str, bytes]:
        png = await teams.screenshot()
        return (200, "image/png", png) if png else (404, "text/plain", b"no page yet\n")

    async def leave() -> tuple[int, str, bytes]:
        await teams.leave("asked over HTTP")
        return control.as_json({"state": teams.state})

    async def health() -> tuple[int, str, bytes]:
        return 200, "text/plain", b"ok\n"

    server = await control.serve(
        config.control_port,
        {
            ("GET", "/health"): health,
            ("GET", "/status"): status,
            ("GET", "/screenshot"): screenshot,
            ("POST", "/leave"): leave,
        },
        config.control_token,
    )

    # SIGTERM comes from a Cloudflare rollout or host stop, or `docker stop`: hang up first.
    loop = asyncio.get_running_loop()
    for sig in (signal.SIGTERM, signal.SIGINT):
        why = f"stopped ({sig.name})"
        loop.add_signal_handler(sig, lambda why=why: loop.create_task(teams.leave(why)))

    await voice.start()
    try:
        await teams.run()
    finally:
        await voice.stop()
        server.close()
    logger.info(f"done: {teams.state} {detail}")
    return 1 if teams.state == State.FAILED else 0


if __name__ == "__main__":
    sys.exit(asyncio.run(main()))
