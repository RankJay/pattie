# A voice agent that joins a Microsoft Teams meeting as a guest, through Chromium,
# speaking and listening through two Pattie Devices on PipeWire.
#
#   docker build -t pattie-teams-agent .
#   docker run --rm -p 8080:8080 -e TEAMS_URL=... -e OPENAI_API_KEY=... pattie-teams-agent
#
# Cloudflare Containers run linux/amd64 images; build with --platform linux/amd64 on Arm.

FROM python:3.14-slim-bookworm

# PipeWire is the sound server Pattie's Linux backend needs (ADR 0018). No `pulseaudio`:
# Pattie refuses to create Devices while a PulseAudio daemon runs, and Chromium reaches
# PipeWire through pipewire-pulse. Xvfb gives Chromium a screen; dbus for WirePlumber;
# libatomic1 for the Node that Playwright bundles.
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        pipewire pipewire-pulse wireplumber pipewire-bin \
        dbus dbus-user-session xvfb tini ca-certificates git libatomic1 \
    && rm -rf /var/lib/apt/lists/*

# uv from PyPI, not `COPY --from` its image: Modal's and E2B's builders don't take
# multi-stage copies, and the same Dockerfile serves every host.
RUN pip install --no-cache-dir uv==0.12.5

# One unprivileged user runs everything: PipeWire, Chromium and the agent.
RUN useradd --create-home --uid 1000 agent
WORKDIR /app

COPY pyproject.toml uv.lock ./
RUN uv sync --locked --no-dev --no-install-project \
    && PLAYWRIGHT_BROWSERS_PATH=/opt/playwright .venv/bin/playwright install --with-deps chromium \
    && rm -rf /var/lib/apt/lists/*

COPY agent ./agent
COPY entrypoint.sh ./
RUN chmod +x entrypoint.sh && chown -R agent:agent /app

ENV PLAYWRIGHT_BROWSERS_PATH=/opt/playwright \
    PATH=/app/.venv/bin:$PATH \
    PYTHONUNBUFFERED=1 \
    CONTROL_PORT=8080

USER agent
EXPOSE 8080
# tini forwards SIGTERM (a Cloudflare rollout or host stop) so the agent can leave cleanly.
ENTRYPOINT ["/usr/bin/tini", "--", "/app/entrypoint.sh"]
