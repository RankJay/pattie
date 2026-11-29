"""A small HTTP server the Durable Object (or you, locally) talks to.

    GET  /health      200 once the agent is up (the Durable Object's readiness probe)
    GET  /status      JSON: state, detail, the Devices' stats
    GET  /screenshot  PNG of the Teams page, for when a join doesn't go as expected
    POST /leave       hang up and exit

With a token set (CONTROL_TOKEN), every route but /health needs
`Authorization: Bearer <token>`. A sandbox host gives the port a public URL, and the
screenshot shows the meeting. Behind a Durable Object nothing outside reaches the
port, so the Worker leaves it unset.

Plain asyncio, no web framework: four routes don't need one.
"""

import asyncio
import hmac
import json
from collections.abc import Awaitable, Callable

from loguru import logger

Handler = Callable[[], Awaitable[tuple[int, str, bytes]]]

OPEN_PATHS = frozenset({"/health"})  # a host's readiness probe carries no token


async def serve(
    port: int, routes: dict[tuple[str, str], Handler], token: str | None = None
) -> asyncio.Server:
    expected = f"Bearer {token}".encode() if token else None

    async def handle(reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        try:
            request_line = (await reader.readline()).decode("latin-1").split()
            authorization = b""
            while (line := await reader.readline()) not in (b"\r\n", b"\n", b""):
                name, _, value = line.partition(b":")
                if name.strip().lower() == b"authorization":
                    authorization = value.strip()
            method, path = [*request_line, "", ""][:2]
            path = path.split("?")[0]
            handler = routes.get((method, path))
            if (
                expected
                and path not in OPEN_PATHS
                and not hmac.compare_digest(authorization, expected)
            ):
                status, content_type, body = 401, "text/plain", b"unauthorized\n"
            elif handler:
                status, content_type, body = await handler()
            else:
                status, content_type, body = 404, "text/plain", b"not found\n"
            writer.write(
                f"HTTP/1.1 {status} {'OK' if status < 400 else 'Error'}\r\n"
                f"Content-Type: {content_type}\r\nContent-Length: {len(body)}\r\n"
                "Connection: close\r\n\r\n".encode()
                + body
            )
            await writer.drain()
        except Exception as error:  # one bad request mustn't stop the agent
            logger.warning(f"control: {error!r}")
        finally:
            writer.close()

    server = await asyncio.start_server(handle, "0.0.0.0", port)
    logger.info(f"control server on :{port}")
    return server


def as_json(value: object) -> tuple[int, str, bytes]:
    return 200, "application/json", json.dumps(value).encode()
