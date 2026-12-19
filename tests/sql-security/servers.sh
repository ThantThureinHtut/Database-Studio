# Shared by the security checks and interactive SQL Preview workspace.
# The caller owns the temporary directory, network and cleanup trap.
make_fixture_certificate() {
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
}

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

# Only a new container with a random loopback port can become active.
start_fixture_server() {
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
}
