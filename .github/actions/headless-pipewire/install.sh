#!/usr/bin/env bash
# Installs PipeWire and WirePlumber on the runner from the packages in the folder given:
# action.yml caches it. If it's empty, or its packages don't fit, downloads them there.
set -euo pipefail
debs=${1:?the folder the packages are kept in}
mirrors=/etc/apt/apt-mirrors.txt
limit=45

# dpkg, not apt: given a file, apt still fetches the same package from the mirror.
install() { sudo dpkg --install "$debs"/*.deb > /dev/null; }

download() {
  # The time limit: Ubuntu's mirror on Azure sometimes takes minutes (335 s, 2026-12-24).
  # No recommends (pipewire-pulse and more): fewer downloads, none of them needed.
  sudo apt-get clean &&
    sudo timeout "$limit" apt-get -o Acquire::Retries=3 -o DPkg::Lock::Timeout=30 update -qq &&
    sudo timeout "$limit" apt-get -o Acquire::Retries=3 -o DPkg::Lock::Timeout=30 install \
      -y -qq --no-install-recommends --download-only pipewire pipewire-bin wireplumber dbus &&
    rm -rf "$debs" && mkdir -p "$debs" && cp /var/cache/apt/archives/*.deb "$debs"
}

if compgen -G "$debs/*.deb" > /dev/null; then
  install && exit
  echo "The cached packages don't fit this runner: downloading them again"
fi
for attempt in 1 2 3; do
  download && install && exit
  echo "Attempt $attempt failed"
  # The runner's list of mirrors has Azure's first: go on without it.
  [ ! -e "$mirrors" ] || sudo sed -i '/azure/d' "$mirrors"
done
exit 1
