#!/bin/bash
# Build the opt-in sample separately from the regular DataStudio bundle.
set -euo pipefail
cd "$(dirname "$0")/../.."
export DEVELOPER_DIR="${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}"
export MACOSX_DEPLOYMENT_TARGET=15.0
mkdir -p target/explorer-sample target/macos
cargo build --release --locked --features explorer-sample --bin datastudio
stage=$(mktemp -d "$PWD/target/explorer-sample/build.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
app="$stage/DataStudio Sample.app"
sh packaging/macos/bundle-app.sh target/release/datastudio "$app"
resources="$app/Contents/Resources"
mkdir -p "$resources/explorer-sample" "$resources/sql-security" "$resources/sql-preview/Queries/SQLServer"
cp tests/explorer-sample/{run.sh,workspace.py} "$resources/explorer-sample/"
cp tests/sql-security/servers.sh "$resources/sql-security/"
cp tests/sql-preview/{Tables,Records}.sql "$resources/sql-preview/"
cp tests/sql-preview/Queries/{StartHere,JoinPaths,DataFlow,WindowsAndSets}.sql "$resources/sql-preview/Queries/"
cp tests/sql-preview/Queries/SQLServer/RecursiveQueries.sql "$resources/sql-preview/Queries/SQLServer/"
cat >"$app/Contents/MacOS/ExplorerSample" <<'LAUNCH'
#!/bin/bash
set -eu
exec /bin/bash "$(dirname "$0")/../Resources/explorer-sample/run.sh"
LAUNCH
chmod 755 "$app/Contents/MacOS/ExplorerSample"
/usr/libexec/PlistBuddy -c 'Set :CFBundleIdentifier local.datastudio.sample.explorer' -c 'Set :CFBundleName DataStudio Sample' -c 'Set :CFBundleExecutable ExplorerSample' "$app/Contents/Info.plist"
codesign --force --sign - --identifier local.datastudio.sample.viewer "$app/Contents/MacOS/datastudio"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
target="$PWD/target/macos/DataStudio Sample.app"
if [ -e "$target" ]; then
    test "$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$target/Contents/Info.plist")" = local.datastudio.sample.explorer
    mv "$target" "$stage/previous.app"
fi
if ! mv "$app" "$target"; then
    if [ -e "$stage/previous.app" ]; then mv "$stage/previous.app" "$target"; fi
    exit 1
fi
echo "$target"
