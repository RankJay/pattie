#!/usr/bin/env bash
# Runs the Teams agent on a Fly.io Sprite: a persistent Linux computer, not an image.
#
#   ./sprite.sh setup <sprite>              # once: installs the agent into the Sprite
#   ./sprite.sh join <sprite> '<teams link>'
#
# A Sprite boots a fixed Ubuntu and keeps its disk, so `setup` installs what the
# Dockerfile would (PipeWire, Xvfb, Chromium, the agent) into /app, and every later
# `join` reuses it. `join` runs the agent through `sprite exec`, which keeps the Sprite
# awake for as long as the meeting lasts. Needs the `sprite` CLI, signed in.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
image="$here/../image"

setup() {
    local sprite="$1" bundle
    bundle="$(mktemp -t pattie-agent.XXXXXX.tgz)"
    tar -C "$image" -czf "$bundle" pyproject.toml uv.lock entrypoint.sh agent
    sprite exec -s "$sprite" --no-stdin --file "$bundle:/tmp/agent.tgz" -- bash -euo pipefail -c '
        sudo apt-get update
        sudo apt-get install -y --no-install-recommends \
            pipewire pipewire-pulse wireplumber pipewire-bin \
            dbus dbus-user-session xvfb tini ca-certificates git libatomic1 curl
        command -v uv >/dev/null || curl -LsSf https://astral.sh/uv/0.12.5/install.sh | sh
        export PATH="$HOME/.local/bin:$PATH"
        sudo mkdir -p /app /opt/playwright
        sudo chown "$(id -u):$(id -g)" /app /opt/playwright
        tar -C /app -xzf /tmp/agent.tgz
        cd /app
        uv sync --locked --no-dev --no-install-project
        sudo env PLAYWRIGHT_BROWSERS_PATH=/opt/playwright .venv/bin/playwright install --with-deps chromium
        sudo chown -R "$(id -u):$(id -g)" /opt/playwright
        chmod +x entrypoint.sh
    '
    rm -f "$bundle"
    echo "Installed in $sprite. Next: ./sprite.sh join $sprite '<teams link>'"
}

join() {
    local sprite="$1" url="$2" token env key
    token="$(head -c 32 /dev/urandom | base64 | tr -d '/+=\n')"
    env="TEAMS_URL=$url,CONTROL_TOKEN=$token,CONTROL_PORT=8080"
    env+=",PLAYWRIGHT_BROWSERS_PATH=/opt/playwright,PATH=/app/.venv/bin:/usr/bin:/bin,PYTHONUNBUFFERED=1"
    for key in ELEVENLABS_AGENT_ID ELEVENLABS_API_KEY ELEVENLABS_OUTPUT_FORMAT \
        AI_GATEWAY_API_KEY OPENAI_API_KEY LLM_MODEL STT_MODEL TTS_MODEL TTS_VOICE \
        BOT_NAME WAKE_WORD LOBBY_TIMEOUT_S MAX_MEETING_S; do
        if [ -n "${!key:-}" ]; then env+=",$key=${!key}"; fi
    done
    case "$env" in *ELEVENLABS_AGENT_ID=* | *AI_GATEWAY_API_KEY=* | *OPENAI_API_KEY=*) ;;
        *) echo "set ELEVENLABS_AGENT_ID, AI_GATEWAY_API_KEY or OPENAI_API_KEY first" >&2; exit 1 ;;
    esac
    # The Sprite's URL goes to port 8080, behind the Sprite's own sign-in (the default).
    echo "Control URL: $(sprite url -s "$sprite")"
    echo "Each request needs: -H \"Authorization: Bearer $token\" (/status, /screenshot, POST /leave)"
    echo "Admit the agent from the Teams lobby. Its log follows; it exits when it leaves."
    exec sprite exec -s "$sprite" --no-stdin --no-port-forward --dir /app --env "$env" -- /app/entrypoint.sh
}

case "${1:-}" in
    setup) [ $# -eq 2 ] && setup "$2" ;;
    join) [ $# -eq 3 ] && join "$2" "$3" ;;
    *) false ;;
esac || { sed -n '2,10p' "$0"; exit 1; }
