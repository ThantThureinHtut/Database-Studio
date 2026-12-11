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

# Generate a private CA and server certificate for this run. Only the public CA
# and leaf material enter the server. The CA signing key stays on the test host.
openssl req -x509 -newkey rsa:2048 -nodes -sha256 -days 2 -subj '/CN=DataStudio SQL Fixture CA' \
    -addext 'basicConstraints=critical,CA:TRUE' -addext 'keyUsage=critical,keyCertSign' \
    -keyout "$temp_dir/ca.key" -out "$temp_dir/ca.pem" >/dev/null 2>&1
openssl req -new -newkey rsa:2048 -nodes -subj '/CN=sql-fixture.invalid' \
    -keyout "$temp_dir/server.key" -out "$temp_dir/server.csr" >/dev/null 2>&1
cat > "$temp_dir/server.ext" <<'EXT'
basicConstraints=critical,CA:FALSE
keyUsage=critical,digitalSignature,keyEncipherment
extendedKeyUsage=serverAuth
subjectAltName=IP:127.0.0.1,DNS:sql-fixture.invalid
EXT
openssl x509 -req -sha256 -days 2 -in "$temp_dir/server.csr" -CA "$temp_dir/ca.pem" \
    -CAkey "$temp_dir/ca.key" -CAcreateserial -extfile "$temp_dir/server.ext" \
    -out "$temp_dir/server.pem" >/dev/null 2>&1
# /tmp inside these private containers is accessible to their unprivileged server user.
# The enclosing host directory is mode 0700.
chmod 644 "$temp_dir/ca.pem" "$temp_dir/server.pem"
docker network create "$fixture_id" >/dev/null
network_created=true

postgres_image=postgres@sha256:cc4e2396139bef278ab10859a6c70354cdf388d845381a01ca0aadce12f104c0
mysql_image=mysql@sha256:32e5836cf9530d670b55a27114f647c7d6bca27efacb87b47f83b41e7362c378
# SQL Server 2022 CU28 GDR1 for Ubuntu 22.04, registry manifest (not a local image ID).
sqlserver_image=mcr.microsoft.com/mssql/server@sha256:aa8b3d8c1fcfbc2613c30c9f47df4cdb83cca7d1af3793809be23d9268dc8aff

# These commands authenticate only inside the new container. Bootstrap SQL is
# sent through stdin. Its generated credentials stay out of command arguments.
admin_sql() {
    case "$engine" in
        postgres) docker exec -i "$active_container" psql -X -v ON_ERROR_STOP=1 -U postgres -d ds_security ;;
        mysql) docker exec -i "$active_container" sh -ec 'export MYSQL_PWD="$MYSQL_ROOT_PASSWORD"; exec mysql --protocol=SOCKET -u root ds_security' ;;
        sqlserver) docker exec -i "$active_container" sh -ec 'export SQLCMDPASSWORD="$MSSQL_SA_PASSWORD"; exec /opt/mssql-tools18/bin/sqlcmd -S 127.0.0.1 -U sa -N -F sql-fixture.invalid -l 2 -b' ;;
    esac
}

for engine in "${engines[@]}"; do
    echo "Checking $engine on a disposable loopback endpoint"
    reader_password="Qa!$(openssl rand -hex 20)"
    admin_password="Db!$(openssl rand -hex 20)"
    printf '%s\n' "$engine" > "$temp_dir/engine"
    printf '%s\n' "$reader_password" > "$temp_dir/reader.secret"
    name="$fixture_id-$engine"
    common=(--name "$name" --network "$fixture_id" --env-file "$temp_dir/settings")
    case "$engine" in
        postgres)
            port=5432
            printf 'POSTGRES_PASSWORD=%s\nPOSTGRES_DB=ds_security\n' "$admin_password" > "$temp_dir/settings"
            active_container=$(docker create "${common[@]}" -p "127.0.0.1::$port" --entrypoint sh "$postgres_image" \
                -ec 'chown postgres:postgres /tmp/server.key; chmod 600 /tmp/server.key; exec docker-entrypoint.sh postgres -c ssl=on -c ssl_cert_file=/tmp/server.pem -c ssl_key_file=/tmp/server.key')
            ;;
        mysql)
            port=3306
            printf 'MYSQL_ROOT_PASSWORD=%s\nMYSQL_DATABASE=ds_security\n' "$admin_password" > "$temp_dir/settings"
            active_container=$(docker create "${common[@]}" -p "127.0.0.1::$port" --entrypoint sh "$mysql_image" \
                -ec 'chown mysql:mysql /tmp/server.key; chmod 600 /tmp/server.key; exec docker-entrypoint.sh mysqld --require-secure-transport=ON --ssl-ca=/tmp/ca.pem --ssl-cert=/tmp/server.pem --ssl-key=/tmp/server.key')
            ;;
        sqlserver)
            port=1433
            printf 'ACCEPT_EULA=Y\nMSSQL_PID=Developer\nMSSQL_SA_PASSWORD=%s\n' "$admin_password" > "$temp_dir/settings"
            active_container=$(docker create "${common[@]}" --platform linux/amd64 -p "127.0.0.1::$port" "$sqlserver_image")
            cat > "$temp_dir/mssql.conf" <<'CONF'
[network]
forceencryption = 1
tlscert = /tmp/server.pem
tlskey = /tmp/server.key
tlsprotocols = 1.2
CONF
            chmod 644 "$temp_dir/mssql.conf"
            docker cp "$temp_dir/mssql.conf" "$active_container:/var/opt/mssql/mssql.conf"
            ;;
    esac
    for file in ca.pem server.pem; do docker cp "$temp_dir/$file" "$active_container:/tmp/$file"; done
    # SQL Server's default user is unprivileged. Give that user a readable key
    # without making the original private key broadly readable on the test host.
    if [ "$engine" = sqlserver ]; then
        cp "$temp_dir/server.key" "$temp_dir/mssql.key"
        chmod 644 "$temp_dir/mssql.key"
        docker cp "$temp_dir/mssql.key" "$active_container:/tmp/server.key"
    else
        docker cp "$temp_dir/server.key" "$active_container:/tmp/server.key"
    fi
    docker start "$active_container" >/dev/null
    if [ "$engine" = sqlserver ]; then
        docker exec -u 0 "$active_container" sh -ec 'chown mssql /tmp/server.key; chmod 400 /tmp/server.key; cp /tmp/ca.pem /usr/local/share/ca-certificates/ds-test.crt; update-ca-certificates >/dev/null 2>&1'
    fi
    endpoint=$(docker port "$active_container" "$port/tcp")
    [[ "$endpoint" =~ ^127\.0\.0\.1:([0-9]+)$ ]] || { echo "Expected loopback fixture port" >&2; exit 1; }
    printf '%s\n' "${BASH_REMATCH[1]}" > "$temp_dir/port"

    # Both relational image entrypoints start a temporary bootstrap server;
    # wait for their final PID 1 server before opening an admin session.
    ready=false
    for ((attempt=0; attempt<90; attempt++)); do
        case "$engine" in
            postgres) docker exec "$active_container" sh -c 'test "$(cat /proc/1/comm)" = postgres' >/dev/null 2>&1 || { sleep 2; continue; } ;;
            mysql) docker exec "$active_container" sh -c 'test "$(cat /proc/1/comm)" = mysqld' >/dev/null 2>&1 || { sleep 2; continue; } ;;
        esac
        if printf 'SELECT 1;\n' | admin_sql >/dev/null 2>&1; then ready=true; break; fi
        sleep 2
    done
    "$ready" || { echo "$engine did not become ready" >&2; exit 1; }
    case "$engine" in
        postgres)
            admin_sql >/dev/null 2>&1 <<SQL
CREATE TABLE public_rows(id INTEGER PRIMARY KEY);
CREATE TABLE private_rows(id INTEGER PRIMARY KEY);
INSERT INTO public_rows VALUES (7);
INSERT INTO private_rows VALUES (9);
CREATE ROLE ds_reader LOGIN PASSWORD '$reader_password';
REVOKE CREATE ON SCHEMA public FROM PUBLIC;
GRANT USAGE ON SCHEMA public TO ds_reader;
GRANT SELECT ON public_rows TO ds_reader;
SQL
            ;;
        mysql)
            admin_sql >/dev/null 2>&1 <<SQL
CREATE TABLE public_rows(id INTEGER PRIMARY KEY);
CREATE TABLE private_rows(id INTEGER PRIMARY KEY);
INSERT INTO public_rows VALUES (7);
INSERT INTO private_rows VALUES (9);
CREATE USER 'ds_reader'@'%' IDENTIFIED BY '$reader_password' REQUIRE SSL;
GRANT SELECT ON ds_security.public_rows TO 'ds_reader'@'%';
SQL
            ;;
        sqlserver)
            admin_sql >/dev/null 2>&1 <<SQL
CREATE DATABASE ds_security;
GO
CREATE LOGIN ds_reader WITH PASSWORD='$reader_password';
GO
USE ds_security;
GO
CREATE TABLE dbo.public_rows(id INT PRIMARY KEY);
CREATE TABLE dbo.private_rows(id INT PRIMARY KEY);
INSERT INTO dbo.public_rows VALUES (7);
INSERT INTO dbo.private_rows VALUES (9);
CREATE USER ds_reader FOR LOGIN ds_reader WITH DEFAULT_SCHEMA=dbo;
GRANT SELECT ON OBJECT::dbo.public_rows TO ds_reader;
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
