# The Pattie demo: creates a virtual microphone, records it from another program
# and checks the recording. No sound card, keys or meeting needed.
#
#   docker build -t pattie-demo .
#   docker run --rm pattie-demo

FROM python:3.14-slim-bookworm

# PipeWire is the sound server Pattie's Linux backend needs, and WirePlumber links apps to
# it over D-Bus. pulseaudio-utils has only the client tools (`pactl`, `parec`): they stand
# in for the other app, and reach PipeWire through pipewire-pulse, as browsers do.
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        pipewire pipewire-pulse wireplumber dbus dbus-user-session pulseaudio-utils tini \
    && rm -rf /var/lib/apt/lists/* \
    && pip install --no-cache-dir pattie==0.3.1 \
    && useradd --create-home --uid 1000 demo

WORKDIR /app
COPY --chmod=755 entrypoint.sh ./
COPY demo.py speak.py clip.wav ./

ENV PYTHONUNBUFFERED=1
USER demo
ENTRYPOINT ["/usr/bin/tini", "--", "/app/entrypoint.sh"]
