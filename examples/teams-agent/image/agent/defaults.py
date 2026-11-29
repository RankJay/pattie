"""Make the agent's Devices the default microphone and speaker.

Pattie never makes a Device the default by itself (ADR 0018: `priority.session` 0), which
is right on a desktop. Here the whole machine belongs to the agent, and Chromium records
from the default source and plays to the default sink, so we choose them explicitly.
"""

import asyncio
import json

from loguru import logger

SOURCE = "Audio/Source"
SINK = "Audio/Sink"


async def make_default(name: str, media_class: str, timeout_s: float = 5.0) -> None:
    """Point PipeWire's default `media_class` node at the Device named `name`."""
    deadline = asyncio.get_running_loop().time() + timeout_s
    while True:
        node_id = await _find_node(name, media_class)
        if node_id is not None:
            try:
                # PipeWire lists the node before WirePlumber knows it ("Node not found"),
                # most of all right after start-up, so this is retried too.
                await _run("wpctl", "set-default", str(node_id))
                logger.info(f"default {media_class} is now {name!r} (node {node_id})")
                return
            except RuntimeError as error:
                last = error
        else:
            last = RuntimeError(f"no PipeWire {media_class} node named {name!r}")
        if asyncio.get_running_loop().time() > deadline:
            raise last
        await asyncio.sleep(0.2)


async def _find_node(name: str, media_class: str) -> int | None:
    objects = json.loads(await _run("pw-dump"))
    for obj in objects:
        # The Device's PipeWire client carries the same props as its node: take the node.
        if obj.get("type") != "PipeWire:Interface:Node":
            continue
        props = (obj.get("info") or {}).get("props") or {}
        if props.get("media.class") == media_class and props.get("node.description") == name:
            return int(obj["id"])
    return None


async def _run(*argv: str) -> str:
    proc = await asyncio.create_subprocess_exec(
        *argv, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE
    )
    out, err = await proc.communicate()
    if proc.returncode != 0:
        raise RuntimeError(f"{argv[0]} failed ({proc.returncode}): {err.decode().strip()}")
    return out.decode()
