#!/usr/bin/env bash
# Installs PipeWire and WirePlumber on the runner (12 to 20 s, nearly all of it waiting
# for downloads). `start`, early in a job, does it behind the steps that follow; `wait`
# ends when it's done, and does it there and then if nothing started it.
set -euo pipefail
out=${RUNNER_TEMP:?}/pipewire-install

install() {
  # Ubuntu's mirrors sometimes answer 503: retry each download, then the whole install.
  # No recommends (pipewire-pulse and more): fewer downloads, none of them needed.
  # needrestart would look for services to restart: 2 s, for a machine soon thrown away.
  local attempt
  for attempt in 1 2 3; do
    sudo apt-get -o Acquire::Retries=5 -o DPkg::Lock::Timeout=120 update -qq &&
      sudo NEEDRESTART_SUSPEND=1 apt-get -o Acquire::Retries=5 -o DPkg::Lock::Timeout=120 \
        install -y -qq --no-install-recommends pipewire pipewire-bin wireplumber dbus &&
      return
    [ "$attempt" = 3 ] || sleep 15
  done
  return 1
}

case ${1:-} in
  start)
    nohup bash "$0" run > "$out.log" 2>&1 < /dev/null &
    echo $! > "$out.pid"
    ;;
  run)
    install && touch "$out.done"
    ;;
  wait)
    if [ ! -e "$out.pid" ]; then
      install
      exit
    fi
    while kill -0 "$(cat "$out.pid")" 2> /dev/null; do sleep 0.2; done
    cat "$out.log"
    [ -e "$out.done" ] || { echo 'Installing PipeWire failed' >&2; exit 1; }
    ;;
  *)
    echo "usage: $0 start|run|wait" >&2
    exit 2
    ;;
esac
