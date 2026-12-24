#!/usr/bin/env bash
# Restores driver/packages.config into target/nuget, as `nuget restore` does, but each
# package is downloaded and unpacked at the same time, once, and without what an x64
# driver build never reads. `nuget restore` took over a minute of the driver job.
# Windows only: its own tar unpacks a .nupkg (a zip).
set -euo pipefail
cd "$(dirname "$0")/../../.."

# SHA-512 of each package. A new version in packages.config needs its hash here.
declare -A sha512=(
  [Microsoft.Windows.SDK.CPP.10.0.28000.2526]=6101550577ef29daa397c57a61db81b4309cbba562f2ff9a2e9a1cf28a8ceddf913b5a7c1509d2d4e37cbb7c7d7ff839d9ad0c704162383b6fc6a9e42cce65b4
  [Microsoft.Windows.SDK.CPP.x64.10.0.28000.2526]=acc214a215407a18e536ebc01f3139d01ae08b8ce3536c90e7eefee83fe2d35d7b8edaf3a809b6382af4ae74d565c7df031054ca05c5d492d410ad3ea29b6d9c
  [Microsoft.Windows.WDK.x64.10.0.28000.2526]=7401926e48d3af89455fa8559dcc9cb410d283ceceef1dd0494afc61ff5d14b6744f74d6ba8fa2e16ad776f8925bbec1766ce7da2bb5a40f37c067b557fd5a92
)
unused=(
  '*/arm64/*' '*/ARM64/*' '*/Redist/*' '*/References/*' '*/UnionMetadata/*' '*/cppwinrt/*'
  '*/Extension SDKs/*' '*/Assessment and Deployment Kit/*'
)

restore() {
  local id=$1 version=$2 name=$1.$2 lower
  local into=target/nuget/$name package=target/nuget/$name.nupkg
  [ -e "$into/.restored" ] && return
  if [ -z "${sha512[$name]:-}" ]; then
    echo "$name has no SHA-512 in $0: add it" >&2
    return 1
  fi
  lower=$(tr '[:upper:]' '[:lower:]' <<< "$id")
  curl --proto '=https' --retry 5 --retry-all-errors --connect-timeout 30 -sSfL -o "$package" \
    "https://api.nuget.org/v3-flatcontainer/$lower/$version/$lower.$version.nupkg"
  sha512sum --check --quiet <<< "${sha512[$name]}  $package"
  rm -rf "$into"
  mkdir -p "$into"
  "$(cygpath "$SYSTEMROOT")/System32/tar.exe" -xf "$package" -C "$into" "${unused[@]/#/--exclude=}"
  rm "$package"
  touch "$into/.restored"
  echo "$name: ${SECONDS} s"
}

mkdir -p target/nuget
jobs=()
while read -r id version; do
  # In its own shell, so `set -e` still ends it at the first failure.
  (restore "$id" "$version") &
  jobs+=($!)
done < <(sed -n 's/.*<package id="\([^"]*\)" version="\([^"]*\)".*/\1 \2/p' driver/packages.config)
[ ${#jobs[@]} -gt 0 ] || { echo 'driver/packages.config names no package' >&2; exit 1; }
for job in "${jobs[@]}"; do wait "$job"; done
