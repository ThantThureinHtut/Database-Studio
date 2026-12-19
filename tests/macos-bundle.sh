#!/bin/sh
set -eu

root="$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)"
work="$(mktemp -d "${TMPDIR:-/tmp}/datastudio-bundle-test.XXXXXX")"
trap 'rm -rf "$work"' EXIT
bundle="$work/DataStudio.app"
packager="$root/packaging/macos/bundle-app.sh"

if sh "$packager" "$work/missing" "$bundle"; then
    printf '%s\n' 'Packaging unexpectedly accepted a missing executable.' >&2
    exit 1
fi
test ! -e "$bundle"

cat > "$work/fixture.c" <<'EOF'
static volatile int datastudio_local_fixture = 0;
int main(void) { return datastudio_local_fixture; }
EOF
xcrun clang -g "$work/fixture.c" -o "$work/fixture"
sh "$packager" "$work/fixture" "$bundle"

nm "$work/fixture" | grep -q 'datastudio_local_fixture'
if nm "$bundle/Contents/MacOS/datastudio" | grep -q 'datastudio_local_fixture'; then
    printf '%s\n' 'The packaged executable retained the fixture’s local symbol.' >&2
    exit 1
fi
test "$(/usr/libexec/PlistBuddy -c 'Print LSMinimumSystemVersion' "$bundle/Contents/Info.plist")" = 15.0
if sh "$root/packaging/macos/verify-release.sh" "$bundle" "$(uname -m)" ABCDEF1234 > "$work/release.log" 2>&1; then
    printf '%s\n' 'Distribution verification unexpectedly accepted an ad-hoc package.' >&2
    exit 1
fi
grep -q 'requires a Developer ID Application signature' "$work/release.log"
wrong_app="$work/WrongExecutable.app"
ditto "$bundle" "$wrong_app"
/usr/libexec/PlistBuddy -c 'Set :CFBundleExecutable other' "$wrong_app/Contents/Info.plist"
if sh "$root/packaging/macos/verify-release.sh" "$wrong_app" "$(uname -m)" ABCDEF1234 > "$work/wrong.log" 2>&1; then
    printf '%s\n' 'Distribution verification unexpectedly accepted another executable.' >&2
    exit 1
fi
grep -q 'must identify DataStudio and launch its packaged executable' "$work/wrong.log"
test "$(/usr/libexec/PlistBuddy -c 'Print CFBundleIconFile' "$bundle/Contents/Info.plist")" = "DataStudio.icns"
icon="$bundle/Contents/Resources/DataStudio.icns"
cmp "$root/packaging/macos/DataStudio.icns" "$icon"
iconutil --convert iconset --output "$work/DataStudio.iconset" "$icon"
test -s "$work/DataStudio.iconset/icon_16x16.png"
test -s "$work/DataStudio.iconset/icon_512x512@2x.png"
test -s "$bundle/Contents/Resources/LICENSE-LUCIDE"
cmp "$root/vendor/gpui-kit/LICENSE-APACHE" "$bundle/Contents/Resources/LICENSE-GPUI-KIT"
test -s "$bundle/Contents/Resources/NOTICE-DATABASE-LOGOS.md"
test -s "$bundle/Contents/Resources/LICENSE-SYNTAX"
test -s "$bundle/Contents/Resources/LICENSE-JETBRAINS-MONO"
for file in catalog.json LICENSE NOTICE.txt upstream-source.tar.gz; do
    cmp "$root/assets/themes/bearded/$file" "$bundle/Contents/Resources/themes/bearded/$file"
done
codesign --verify --strict "$bundle"
"$bundle/Contents/MacOS/datastudio"

sh "$packager" "$work/fixture" "$bundle" "$root/prototype"
test "$(/usr/libexec/PlistBuddy -c 'Print LSMinimumSystemVersion' "$bundle/Contents/Info.plist")" = 14.0
if sh "$root/packaging/macos/verify-release.sh" "$bundle" "$(uname -m)" ABCDEF1234 > "$work/preview.log" 2>&1; then
    printf '%s\n' 'Distribution verification unexpectedly accepted the preview.' >&2
    exit 1
fi
grep -q 'requires the native bundle' "$work/preview.log"
document="$bundle/Contents/Resources/Workbench/index.html"
test -s "$document"
if grep -Eq '<script src=|<link rel="stylesheet"' "$document"; then
    printf '%s\n' 'The app workbench must be self-contained.' >&2
    exit 1
fi
grep -q 'function queueDemoQuery' "$document"
codesign --verify --strict "$bundle"

mkdir "$work/incomplete"
cp "$root/prototype/index.html" "$work/incomplete/"
if sh "$packager" "$work/fixture" "$bundle" "$work/incomplete"; then
    printf '%s\n' 'Packaging unexpectedly accepted missing workbench source files.' >&2
    exit 1
fi
test -s "$document"
codesign --verify --strict "$bundle"
