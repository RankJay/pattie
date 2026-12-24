#!/bin/sh
# Starts the sound system a Linux desktop already runs, then the demo.
# No systemd in a container, so the services are started by hand.
set -eu

export XDG_RUNTIME_DIR="/tmp/runtime-$(id -u)"
# The sound server and its first client both create "pulse" if it is missing, and the
# server quits if the client wins, so it is made here.
mkdir -p "$XDG_RUNTIME_DIR/pulse"
chmod 700 "$XDG_RUNTIME_DIR" "$XDG_RUNTIME_DIR/pulse"

# With no sound card, PipeWire keeps time with its built-in Dummy-Driver.
exec dbus-run-session -- sh -c '
    pipewire >/tmp/pipewire.log 2>&1 &
    for _ in $(seq 100); do
        [ -S "$XDG_RUNTIME_DIR/pipewire-0" ] && break
        sleep 0.1
    done
    wireplumber >/tmp/wireplumber.log 2>&1 &
    pipewire-pulse >/tmp/pipewire-pulse.log 2>&1 &
    for _ in $(seq 100); do
        if pactl info >/dev/null 2>&1; then
            python /app/demo.py "$@" && exit 0
            status=$?
            [ "$status" = 1 ] || exit "$status"  # 2 is a file it cannot play
            break
        fi
        sleep 0.1
    done
    echo "The sound system says:" >&2
    cat /tmp/pipewire.log /tmp/wireplumber.log /tmp/pipewire-pulse.log >&2
    exit 1
' demo "$@"
