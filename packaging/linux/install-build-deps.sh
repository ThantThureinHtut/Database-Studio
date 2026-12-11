#!/bin/sh
set -eu

if [ "$(id -u)" -ne 0 ]; then
    set -- sudo
else
    set --
fi
set -- "$@" apt-get -o Acquire::Retries=3
# Hosted Ubuntu images also register unrelated vendor repositories. These build
# packages come from Ubuntu; update its signed indexes directly on that runner.
if [ "${GITHUB_ACTIONS:-}" = true ] && [ -f /etc/apt/sources.list.d/ubuntu.sources ]; then
    set -- "$@" -o Dir::Etc::sourcelist=/etc/apt/sources.list.d/ubuntu.sources -o Dir::Etc::sourceparts=-
fi
"$@" update
"$@" install -y --no-install-recommends \
    build-essential clang cmake pkg-config \
    libfontconfig-dev libssl-dev libvulkan1 libwayland-dev \
    libx11-xcb-dev libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev
