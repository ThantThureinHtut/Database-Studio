#!/usr/bin/env bash
# Starts only new, per-run fixtures. Accepts an optional engine to run one suite.
set -euo pipefail
umask 077
cd "$(dirname "$0")/../.."
test_binary=
if [ "${1:-}" = --test-binary ]; then
    test_binary=${2:?Expected the path to a compiled DataStudio release test binary}
    [[ -f "$test_binary" && -x "$test_binary" ]] || { echo "Missing release test binary" >&2; exit 2; }
    [[ "$test_binary" = /* ]] || test_binary="$PWD/$test_binary"
    shift 2
fi
case "${1:-all}" in
    all) engines=(postgres mysql sqlserver) ;;
    postgres|mysql|sqlserver) engines=("$1") ;;
    *) echo "Usage: bash tests/sql-security/run.sh [--test-binary PATH] [postgres|mysql|sqlserver]" >&2; exit 2 ;;
esac

temp_dir=$(mktemp -d "${TMPDIR:-/tmp}/ds-sql-security.XXXXXXXX")
fixture_id="ds-sql-$(openssl rand -hex 8)"
active_container=
network_created=false
cleanup() {
    local status=$? failed=0
    trap - EXIT
    if [ -n "$active_container" ]; then
        docker rm -fv "$active_container" >/dev/null 2>&1 || { echo "SQL fixture container cleanup failed" >&2; failed=1; }
    fi
    if "$network_created"; then
        docker network rm "$fixture_id" >/dev/null 2>&1 || { echo "SQL fixture network cleanup failed" >&2; failed=1; }
    fi
    rm -rf -- "$temp_dir" || { echo "SQL fixture credential cleanup failed" >&2; failed=1; }
    if [ "$status" -eq 0 ] && [ "$failed" -ne 0 ]; then exit "$failed"; fi
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# Build before provisioning. All three engines use the same release test binary.
if [ -z "$test_binary" ]; then
    cargo test --locked --release --bin datastudio --no-run --message-format=json-render-diagnostics > "$temp_dir/build.jsonl"
    test_binary=$(python3 - "$temp_dir/build.jsonl" <<'PY'
import json
import sys
with open(sys.argv[1], encoding="utf-8") as messages:
    binaries = [
        row["executable"] for row in map(json.loads, messages)
        if row.get("reason") == "compiler-artifact" and row["target"]["name"] == "datastudio"
        and row["profile"]["test"] and row.get("executable")
    ]
if len(binaries) != 1:
    sys.exit("Could not identify the release SQL test binary")
print(binaries[0])
PY
    )
fi

. tests/sql-security/servers.sh
make_fixture_certificate
docker network create "$fixture_id" >/dev/null
network_created=true

for engine in "${engines[@]}"; do
    echo "Checking $engine on a disposable loopback endpoint"
    reader_password="Qa!$(openssl rand -hex 20)"
    builder_password="Qa!$(openssl rand -hex 20)"
    printf '%s\n' "$builder_password" > "$temp_dir/builder.secret"
    admin_password="Db!$(openssl rand -hex 20)"
    printf '%s\n' "$engine" > "$temp_dir/engine"
    printf '%s\n' "$reader_password" > "$temp_dir/reader.secret"
    start_fixture_server
    case "$engine" in
        postgres)
            admin_sql >/dev/null 2>&1 <<SQL
CREATE TABLE public_rows(id INTEGER PRIMARY KEY);
CREATE TABLE private_rows(id INTEGER PRIMARY KEY);
CREATE TABLE linked_rows(owner_id INT, qty INT, code VARCHAR(20), FOREIGN KEY(owner_id) REFERENCES public_rows(id));
INSERT INTO public_rows VALUES (7);
INSERT INTO linked_rows VALUES (7, 2, 'red'), (7, 4, 'blue'), (NULL, 9, 'red');
INSERT INTO private_rows VALUES (9);
CREATE ROLE ds_builder LOGIN CREATEDB PASSWORD '$builder_password';
CREATE ROLE ds_reader LOGIN PASSWORD '$reader_password';
REVOKE CREATE ON SCHEMA public FROM PUBLIC;
GRANT USAGE ON SCHEMA public TO ds_reader;
GRANT SELECT ON public_rows TO ds_reader;
GRANT SELECT ON linked_rows TO ds_reader;
SQL
            ;;
        mysql)
            admin_sql >/dev/null 2>&1 <<SQL
CREATE TABLE public_rows(id INTEGER PRIMARY KEY);
CREATE TABLE private_rows(id INTEGER PRIMARY KEY);
CREATE TABLE linked_rows(owner_id INT, qty INT, code VARCHAR(20), FOREIGN KEY(owner_id) REFERENCES public_rows(id));
INSERT INTO public_rows VALUES (7);
INSERT INTO linked_rows VALUES (7, 2, 'red'), (7, 4, 'blue'), (NULL, 9, 'red');
INSERT INTO private_rows VALUES (9);
CREATE USER 'ds_builder'@'%' IDENTIFIED BY '$builder_password' REQUIRE SSL;
GRANT SELECT ON ds_security.public_rows TO 'ds_builder'@'%';
GRANT SELECT, CREATE, INSERT, UPDATE, DELETE, TRIGGER ON ds_target.* TO 'ds_builder'@'%';
CREATE USER 'ds_reader'@'%' IDENTIFIED BY '$reader_password' REQUIRE SSL;
GRANT SELECT ON ds_security.public_rows TO 'ds_reader'@'%';
GRANT SELECT ON ds_security.linked_rows TO 'ds_reader'@'%';
SQL
            ;;
        sqlserver)
            admin_sql >/dev/null 2>&1 <<SQL
CREATE DATABASE ds_security;
GO
CREATE LOGIN ds_builder WITH PASSWORD='$builder_password';
GRANT CREATE ANY DATABASE TO ds_builder;
CREATE LOGIN ds_reader WITH PASSWORD='$reader_password';
GO
USE ds_security;
GO
CREATE TABLE dbo.public_rows(id INT PRIMARY KEY);
CREATE TABLE dbo.private_rows(id INT PRIMARY KEY);
CREATE TABLE dbo.linked_rows(owner_id INT, qty INT, code VARCHAR(20), FOREIGN KEY(owner_id) REFERENCES dbo.public_rows(id));
INSERT INTO dbo.public_rows VALUES (7);
INSERT INTO dbo.linked_rows VALUES (7, 2, 'red'), (7, 4, 'blue'), (NULL, 9, 'red');
INSERT INTO dbo.private_rows VALUES (9);
CREATE USER ds_builder FOR LOGIN ds_builder;
CREATE USER ds_reader FOR LOGIN ds_reader WITH DEFAULT_SCHEMA=dbo;
GRANT SELECT ON OBJECT::dbo.public_rows TO ds_reader;
GRANT SELECT ON OBJECT::dbo.linked_rows TO ds_reader;
GO
SQL
            ;;
    esac
    test_name=desktop::live_catalog::sql_security_fixture::network_sql_security_fixture
    DATASTUDIO_SQL_SECURITY_DIR="$temp_dir" "$test_binary" \
        "$test_name" --ignored --exact --format pretty | tee "$temp_dir/test-result"
    grep -Fx "test $test_name ... ok" "$temp_dir/test-result" >/dev/null
    docker rm -fv "$active_container" >/dev/null
    active_container=
done
