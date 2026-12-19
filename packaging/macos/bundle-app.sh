#!/bin/sh
set -eu

assets="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
binary="$1"
bundle="$2"
output="$(dirname -- "$bundle")"
workbench="${3:-}"
checks="${4:-}"
bundle_id=local.datastudio.desktop

if [ ! -x "$binary" ] || ! file -b "$binary" | grep -q 'Mach-O.*executable'; then
    printf '%s\n' 'A compiled macOS executable is required to create the app.' >&2
    exit 1
fi

mkdir -p "$output"
staging="$(mktemp -d "$output/.datastudio.XXXXXX")"
trap 'rm -rf "$staging"' EXIT
app="$staging/$(basename -- "$bundle")"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 644 "$assets/DataStudio.icns" "$app/Contents/Resources/DataStudio.icns"
install -m 755 "$binary" "$app/Contents/MacOS/datastudio"
install -m 644 "$assets/Info.plist" "$app/Contents/Info.plist"
version="$(cargo metadata --manifest-path "$assets/../../Cargo.toml" --locked --offline --no-deps --format-version 1 |
    python3 -c 'import json, sys; print(next(p["version"] for p in json.load(sys.stdin)["packages"] if p["name"] == "datastudio"))')"
numeric=${version%%[-+]*}
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $numeric" "$app/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $numeric" "$app/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Add :DataStudioVersion string $version" "$app/Contents/Info.plist"
if [ -z "$workbench" ]; then
    # Keep the Cargo executable intact for local debugging. Strip the packaged
    # copy before the signature is applied.
    xcrun strip -S -x "$app/Contents/MacOS/datastudio"
    install -m 644 "$assets/LICENSE-LUCIDE" "$app/Contents/Resources/LICENSE-LUCIDE"
    install -m 644 "$assets/../../vendor/gpui-kit/LICENSE-APACHE" "$app/Contents/Resources/LICENSE-GPUI-KIT"
    install -m 644 "$assets/../../assets/database-logos/NOTICE.md" \
        "$app/Contents/Resources/NOTICE-DATABASE-LOGOS.md"
    install -m 644 "$assets/LICENSE-SYNTAX" "$app/Contents/Resources/LICENSE-SYNTAX"
    install -m 644 "$assets/../../assets/fonts/OFL.txt" \
        "$app/Contents/Resources/LICENSE-JETBRAINS-MONO"
    install -m 644 "$assets/../../assets/themes/NOTICE.txt" \
        "$app/Contents/Resources/NOTICE-THEMES"
    mkdir -p "$app/Contents/Resources/themes/bearded"
    for file in catalog.json LICENSE NOTICE.txt upstream-source.tar.gz; do
        install -m 644 "$assets/../../assets/themes/bearded/$file" \
            "$app/Contents/Resources/themes/bearded/$file"
    done
else
    /usr/libexec/PlistBuddy -c 'Set :LSMinimumSystemVersion 14.0' "$app/Contents/Info.plist"
    mkdir "$app/Contents/Resources/Workbench"
    awk -v workbench="$workbench" -f "$assets/pack-workbench.awk" \
        "$workbench/index.html" > "$app/Contents/Resources/Workbench/index.html"
fi
if [ -n "$checks" ]; then
    bundle_id=local.datastudio.desktop.diagnostics
    install -m 644 "$checks" "$app/Contents/Resources/DiagnosticChecks.js"
    /usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier $bundle_id" "$app/Contents/Info.plist"
    /usr/libexec/PlistBuddy -c 'Set :CFBundleName DataStudio UI Check' "$app/Contents/Info.plist"
fi
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"

if [ -e "$bundle" ]; then
    existing_id="$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$bundle/Contents/Info.plist" 2>/dev/null || true)"
    if [ "$existing_id" != "$bundle_id" ]; then
        printf '%s\n' "Refusing to replace a different app at $bundle" >&2
        exit 1
    fi
    mv "$bundle" "$staging/previous.app"
fi

if ! mv "$app" "$bundle"; then
    if [ -e "$staging/previous.app" ]; then
        mv "$staging/previous.app" "$bundle"
    fi
    exit 1
fi

printf '%s\n' "$bundle"
