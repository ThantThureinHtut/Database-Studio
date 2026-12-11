#!/usr/bin/env bash
set -euo pipefail
packages="$(cd "$(dirname "$1")" && pwd -P)"
export IMAGE="${1##*/}"
docker run --rm -i --platform linux/amd64 -e IMAGE \
  -v "$packages:/packages:ro" \
  fedora@sha256:f01112b9a1f1d0504ad962d9adfa401425033f8ab067e0a821904ebdde5b8ca5 bash -se <<'FEDORA'
dnf -qy install mesa-vulkan-drivers vulkan-loader openssl-libs libX11 libxcb libxkbcommon libxkbcommon-x11 libXrandr libXcursor libXi libXinerama fontconfig dejavu-sans-fonts dbus-daemon xorg-x11-server-Xvfb xwininfo
export DISPLAY=:37
export DATASTUDIO_SESSION_FILE=/tmp/datastudio-appimage-test/session.json
export XDG_RUNTIME_DIR=/tmp/datastudio-appimage-test/runtime
mkdir -p -m 700 "$XDG_RUNTIME_DIR"
Xvfb "$DISPLAY" -screen 0 1280x800x24 -nolisten tcp &
display=$!
trap 'kill "$display" 2>/dev/null || true' EXIT
for attempt in {1..20}; do
  if xwininfo -root >/dev/null 2>&1; then break; fi
  sleep 1
done
dbus-run-session -- "/packages/$IMAGE" --appimage-extract-and-run > /tmp/datastudio.log 2>&1 &
app=$!
trap 'kill "$app" "$display" 2>/dev/null || true' EXIT
for attempt in {1..40}; do
  if xwininfo -root -tree | grep -F '"DataStudio"'; then
    sleep 2
    kill -0 "$app"
    xwininfo -root -tree | grep -F '"DataStudio"'
    exit 0
  fi
  if ! kill -0 "$app" 2>/dev/null; then break; fi
  sleep 1
done
cat /tmp/datastudio.log
exit 1
FEDORA
