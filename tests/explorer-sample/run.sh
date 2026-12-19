#!/bin/bash
# All SQL goes to a new, per-launch container. Never accept a host or login.
set -euo pipefail
umask 077
export PATH="/opt/homebrew/opt/openssl@3/bin:/usr/local/opt/openssl@3/bin:$HOME/.kiri/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
here="$(cd "$(dirname "$0")" && pwd)"
. "$here/../sql-security/servers.sh"
case "${1:-}" in
    --check) check=true ;;
    "") check=false ;;
    *) exit 2 ;;
esac
socket=$(docker context inspect --format '{{.Endpoints.docker.Host}}')
[[ "$socket" = unix:///* ]] || { echo "Select local Docker or Kiri."; exit 1; }
unset DOCKER_CONTEXT
export DOCKER_HOST="$socket"
readonly DOCKER_HOST
temp_dir=$(mktemp -d "${TMPDIR:-/tmp}/ds-explorer.XXXXXXXX")
fixture_id="ds-explorer-$(openssl rand -hex 8)"
active_container=
network_created=false
started_kiri=false
cleanup() {
    local status=$?
    trap - EXIT
    if [ -n "$active_container" ]; then
        docker rm -fv "$active_container" >/dev/null || status=1
    fi
    if "$network_created"; then docker network rm "$fixture_id" >/dev/null || status=1; fi
    rm -rf -- "$temp_dir" || status=1
    if "$started_kiri" && running=$(docker ps -q) && [ -z "$running" ]; then
        kiri engine stop || status=1
    fi
    exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT HUP TERM
make_fixture_certificate
if [[ "$socket" = */.kiri/run/docker.sock ]] && [[ "$(kiri engine status 2>&1 || true)" = "Kiri engine: stopped"* ]]; then
    kiri engine start
    started_kiri=true
fi
docker network create "$fixture_id" >/dev/null
engine=sqlserver
admin_password="Db!$(openssl rand -hex 20)"
start_fixture_server
unset admin_password
login="Pr!$(openssl rand -hex 12)"
if ! printf '%s' "$login" | python3 -B "$here/workspace.py" seed | admin_sql >"$temp_dir/result" 2>&1; then
    echo "SQL Server sample setup failed."
    grep -Eo 'Msg [0-9]+|Line [0-9]+' "$temp_dir/result" | head -6 || true
    exit 1
fi
if "$check"; then
    python3 -B "$here/workspace.py" check-queries | admin_sql >"$temp_dir/queries" || {
        echo "SQL Server sample query check failed."
        grep -Eo 'Msg [0-9]+|Line [0-9]+' "$temp_dir/queries" | head -6 || true
        exit 1
    }
    folder="$temp_dir/sample"
    mkdir "$folder"
else
    samples="$HOME/Library/Application Support/DataStudio Explorer Sample"
    mkdir -p "$samples"
    folder=$(mktemp -d "$samples/Store.XXXXXXXX")
fi
python3 -B "$here/workspace.py" workspace "$folder" "$temp_dir"
echo "Ready. Two SQL Server databases and one SQLite store passed the sample checks."
if "$check"; then exit; fi
export DATASTUDIO_SAMPLE_PORT="$(cat "$temp_dir/port")"
export DATASTUDIO_SESSION_FILE="$folder/Workspace.json"
printf '%s' "$login" | "$here/../../MacOS/datastudio"
