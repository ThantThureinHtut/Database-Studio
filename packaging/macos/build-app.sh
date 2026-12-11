#!/bin/sh
set -eu

root="$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)"
target="$root/target"
bundle="$target/macos/DataStudio.app"
mode=gpui
launch=no
arch=

for option in "$@"; do
    case "$option" in
        --open) launch=yes ;;
        --gpui) mode=gpui ;;
        --webkit) mode=webkit ;;
        --diagnostics) mode=diagnostics ;;
        --arch=arm64|--arch=x86_64) arch="${option#--arch=}" ;;
        *) printf '%s\n' "Usage: $0 [--open] [--gpui | --webkit | --diagnostics] [--arch=arm64 | --arch=x86_64]" >&2; exit 2 ;;
    esac
done

assets="$root/prototype"
checks=
if [ "$mode" = gpui ]; then
    if [ -z "${DEVELOPER_DIR:-}" ]; then
        active_developer="$(xcode-select -p 2>/dev/null || true)"
        if [ -d "$active_developer/Platforms/MacOSX.platform" ]; then
            DEVELOPER_DIR="$active_developer"
        else
            DEVELOPER_DIR=/Applications/Xcode.app/Contents/Developer
        fi
    fi
    export DEVELOPER_DIR
    export MACOSX_DEPLOYMENT_TARGET="$(/usr/libexec/PlistBuddy -c 'Print LSMinimumSystemVersion' "$root/packaging/macos/Info.plist")"
    cargo_target="${CARGO_TARGET_DIR:-$target}"
    case "$cargo_target" in
        /*) ;;
        *) cargo_target="$root/$cargo_target" ;;
    esac
    triple=
    if [ -n "$arch" ]; then
        case "$arch" in
            arm64) triple=aarch64-apple-darwin ;;
            x86_64) triple=x86_64-apple-darwin ;;
        esac
        bundle="$target/macos/$arch/DataStudio.app"
    else
        arch="$(uname -m)"
    fi
    (
        cd "$root"
        set --
        if [ -n "${DATASTUDIO_RUST_TOOLCHAIN:-}" ]; then
            set -- "+$DATASTUDIO_RUST_TOOLCHAIN"
        fi
        set -- "$@" build --locked --target-dir "$cargo_target" --release
        if [ -n "$triple" ]; then
            set -- "$@" --target "$triple"
        fi
        cargo "$@"
    )
    binary="$cargo_target/${triple:+$triple/}release/datastudio"
    if [ "$(xcrun lipo -archs "$binary")" != "$arch" ]; then
        printf '%s\n' "Expected a $arch macOS executable." >&2
        exit 1
    fi
    assets=
else
    if [ -n "$arch" ]; then
        printf '%s\n' 'An explicit architecture is supported for the native GPUI app only.' >&2
        exit 2
    fi
    build="$target/macos/build"
    if [ "$mode" = diagnostics ]; then
        build="$target/macos/diagnostics/build"
        bundle="$target/macos/diagnostics/DataStudio UI Check.app"
        checks="$build/DiagnosticChecks.js"
        mkdir -p "$build"
        cat "$root/tests/studio.scenario.js" "$root/tests/macos-ui.js" > "$checks"
        set -- -D UI_DIAGNOSTICS
    else
        bundle="$target/macos/webkit/DataStudio.app"
        set --
    fi
    mkdir -p "$build"
    binary="$build/datastudio"
    xcrun swiftc -swift-version 6 -warnings-as-errors -O \
        -target "$(uname -m)-apple-macos14.0" -module-cache-path "$build/module-cache" \
        "$@" "$root/src/macos/main.swift" -o "$binary"
fi

sh "$root/packaging/macos/bundle-app.sh" "$binary" "$bundle" "$assets" "$checks"

if [ "$launch" = yes ]; then
    if [ "$mode" = webkit ]; then
        open -n "$bundle"
    else
        open "$bundle"
    fi
fi
