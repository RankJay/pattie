#!/bin/sh
# Starts what a desktop session would: a screen, a session bus and PipeWire, then the agent.
# No systemd in a container, so the user services are started by hand.
set -eu

# PipeWire's socket and Pattie's name claims live here; it must be this user's and 0700.
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/tmp/runtime-$(id -u)}"
mkdir -p "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"

export DISPLAY=:99
Xvfb :99 -screen 0 1280x720x24 -nolisten tcp >/tmp/xvfb.log 2>&1 &

# Everything below shares one session bus. With no sound card, PipeWire's graph runs
# on its built-in Dummy-Driver, as in the repo's headless WSL tests.
exec dbus-run-session -- sh -c '
    pipewire >/tmp/pipewire.log 2>&1 &
    wireplumber >/tmp/wireplumber.log 2>&1 &
    pipewire-pulse >/tmp/pipewire-pulse.log 2>&1 &
    for _ in $(seq 50); do
        [ -S "$XDG_RUNTIME_DIR/pipewire-0" ] && break
        sleep 0.1
    done
    exec python -m agent
'
