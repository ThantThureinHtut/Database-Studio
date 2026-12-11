#!/bin/sh
set -eu

root="$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)"

sh "$root/packaging/macos/build-app.sh" --diagnostics
binary="$root/target/macos/diagnostics/DataStudio UI Check.app/Contents/MacOS/datastudio"
DATASTUDIO_UI_CHECK_CLI=1 "$binary"
