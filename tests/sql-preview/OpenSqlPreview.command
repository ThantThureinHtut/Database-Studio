#!/usr/bin/env bash
# Make three isolated, short-lived servers. No existing connection is accepted.
set -euo pipefail
umask 077
cd "$(dirname "$0")/../.."
export PATH="/opt/homebrew/opt/openssl@3/bin:/usr/local/opt/openssl@3/bin:$PATH:$HOME/.kiri/bin:/opt/homebrew/bin:$HOME/.cargo/bin"
. tests/sql-security/servers.sh
case "${1:-}" in
    "") mode=app ;;
    --check) mode=test ;;
    *) echo 'Use OpenSqlPreview.command [--check]' >&2; exit 2 ;;
esac

# A named remote context must not receive a local test session or its keys.
socket=$(docker context inspect --format '{{.Endpoints.docker.Host}}')
[[ "$socket" = unix:///* && "${DOCKER_HOST:-$socket}" = unix:///* ]] || { echo "Use a local Docker socket."; exit 1; }
# Keep setup and cleanup on the same engine even if the user switches contexts.
unset DOCKER_CONTEXT
export DOCKER_HOST="$socket"
readonly DOCKER_HOST
app=target/macos/DataStudio.app/Contents/MacOS/datastudio
if [ "$mode" = app ] && [ ! -x "$app" ]; then
    cargo build --locked --release
    sh packaging/macos/bundle-app.sh target/release/datastudio target/macos/DataStudio.app
fi
temp_dir=$(mktemp -d "${TMPDIR:-/tmp}/ds-preview.XXXXXXXX")
fixture_id="ds-preview-$(openssl rand -hex 8)"
containers=()
started_kiri=false
network_created=false
active_container=
cleanup() {
    local status=$? failed=0
    trap - EXIT
    if [ -n "$active_container" ]; then containers+=("$active_container"); fi
    for id in "${containers[@]:-}"; do
        if [ -n "$id" ]; then docker rm -fv "$id" >/dev/null || failed=1; fi
    done
    if "$network_created"; then docker network rm "$fixture_id" >/dev/null || failed=1; fi
    rm -rf -- "$temp_dir" || failed=1
    if "$started_kiri" && running=$(docker ps -q) && [ -z "$running" ]; then
        kiri engine stop || failed=1
    fi
    if [ "$failed" != 0 ]; then echo "Check cleanup of $fixture_id." >&2; exit 1; fi
    exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT HUP
trap 'exit 143' TERM

make_fixture_certificate
# Kiri can answer docker info even with the engine stopped.
if [[ "$DOCKER_HOST" = */.kiri/run/docker.sock ]] && [[ "$(kiri engine status 2>&1 || true)" = "Kiri engine: stopped"* ]]; then
    kiri engine start
    started_kiri=true
fi
docker info >/dev/null || { echo "Start Docker before opening the workspace."; exit 1; }
docker network create "$fixture_id" >/dev/null
network_created=true
printf 'Pr!%s' "$(openssl rand -hex 12)" > "$temp_dir/preview.secret"
for engine in postgres mysql sqlserver; do
    echo "Preparing $engine sample tables…"
    admin_password="Db!$(openssl rand -hex 20)"
    start_fixture_server
    mv "$temp_dir/port" "$temp_dir/$engine.port"
    if ! python3 -B tests/sql-preview/workspace.py "$engine" "$temp_dir" | admin_sql >"$temp_dir/result" 2>&1; then
        echo "Could not load $engine. No existing database was used." >&2
        grep -Eo 'ERROR [0-9]+|Msg [0-9]+|at line [0-9]+' "$temp_dir/result" >&2 || true
        exit 1
    fi
    containers+=("$active_container")
    active_container=
done
if [ "$mode" = test ]; then
    DATASTUDIO_PREVIEW_FIXTURE="$temp_dir" cargo test --release --locked --bin datastudio \
        sample_workspace_on_disposable_servers -- --ignored --nocapture --test-threads=1
    exit
fi

mkdir -p target/SqlPreview
folder=$(mktemp -d "$PWD/target/SqlPreview/Session.XXXXXXXX")
python3 -B tests/sql-preview/workspace.py workspace "$temp_dir" "$folder"
# Display the session login only in the user's local text viewer. Never put it
# into application settings, SQL, command arguments or terminal output.
{
    printf 'DataStudio SQL Preview\n\nUser\npreview\n\nTemporary password for all three servers\n'
    cat "$temp_dir/preview.secret"
    printf '\n\nConnect in Local / Test. Choose Review each to test writes.\nOpen QueryFiles → StartHere.sql. Select one statement, then choose Preview SQL.\nQuit this sample app to remove the temporary databases. Save any work you need first.\n'
} > "$temp_dir/PreviewLogin.txt"
echo "Open StartHere.sql in QueryFiles. Test databases last until this app quits."
echo "Your query file copies are in $folder"
echo "Session login is in $temp_dir/PreviewLogin.txt"
open -a TextEdit "$temp_dir/PreviewLogin.txt"
DATASTUDIO_SESSION_FILE="$folder/Workspace.json" "$app"
