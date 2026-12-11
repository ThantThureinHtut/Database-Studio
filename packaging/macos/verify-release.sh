#!/bin/sh
set -eu

if [ "$#" -ne 3 ]; then
    printf '%s\n' "Usage: $0 APP_PATH arm64|x86_64 DEVELOPER_TEAM_ID" >&2
    exit 2
fi
app=$1
arch=$2
team=$3
assets="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
plist="$app/Contents/Info.plist"
case "$arch" in
    arm64|x86_64) ;;
    *) printf '%s\n' 'Supply the expected architecture for this package.' >&2; exit 2 ;;
esac
if ! printf '%s\n' "$team" | grep -Eq '^[A-Z0-9]{10}$'; then
    printf '%s\n' 'Supply the expected 10-character Apple Developer Team ID.' >&2
    exit 2
fi
identifier="$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$assets/Info.plist")"
minimum="$(/usr/libexec/PlistBuddy -c 'Print LSMinimumSystemVersion' "$assets/Info.plist")"
if [ "$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$plist" 2>/dev/null)" != "$identifier" ] ||
    [ "$(/usr/libexec/PlistBuddy -c 'Print CFBundleExecutable' "$plist" 2>/dev/null)" != datastudio ]; then
    printf '%s\n' 'The release bundle must identify DataStudio and launch its packaged executable.' >&2
    exit 1
fi
if [ "$(/usr/libexec/PlistBuddy -c 'Print LSMinimumSystemVersion' "$plist" 2>/dev/null)" != "$minimum" ] ||
    [ -e "$app/Contents/Resources/Workbench" ] ||
    [ -e "$app/Contents/Resources/DiagnosticChecks.js" ]; then
    printf '%s\n' 'The release requires the native bundle and its declared minimum macOS version.' >&2
    exit 1
fi
if [ ! -x "$app/Contents/MacOS/datastudio" ] ||
    [ "$(/usr/bin/xcrun lipo -archs "$app/Contents/MacOS/datastudio")" != "$arch" ]; then
    printf '%s\n' "The bundle must contain a $arch DataStudio executable." >&2
    exit 1
fi
/usr/bin/codesign --verify --deep --strict "$app"
signature="$(/usr/bin/codesign -dv --verbose=4 "$app" 2>&1)"
if ! printf '%s\n' "$signature" | grep -Fxq "Identifier=$identifier"; then
    printf '%s\n' 'The signed application identifier must match DataStudio.' >&2
    exit 1
fi
if ! printf '%s\n' "$signature" | grep -Fxq "TeamIdentifier=$team" ||
    ! printf '%s\n' "$signature" | grep -q '^Authority=Developer ID Application:'; then
    printf '%s\n' 'The release requires a Developer ID Application signature from the expected team.' >&2
    exit 1
fi
if ! printf '%s\n' "$signature" | grep -Eq '^CodeDirectory .*flags=.*\([^)]*runtime' ||
    ! printf '%s\n' "$signature" | grep -q '^Timestamp='; then
    printf '%s\n' 'The release requires hardened runtime and a trusted signing timestamp.' >&2
    exit 1
fi
/usr/bin/xcrun stapler validate "$app"
/usr/sbin/spctl --assess --type execute "$app"
printf '%s\n' "Verified $arch signature, notarization ticket, and Gatekeeper assessment."
