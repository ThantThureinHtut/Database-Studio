#!/bin/sh
set -eu

if [ "$(id -u)" -ne 0 ]; then
    set -- sudo
else
    set --
fi
"$@" apt-get update
"$@" apt-get install -y --no-install-recommends \
    build-essential clang cmake pkg-config \
    libfontconfig-dev libssl-dev libvulkan1 libwayland-dev \
    libx11-xcb-dev libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev
