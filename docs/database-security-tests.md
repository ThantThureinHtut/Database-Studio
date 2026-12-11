# Database permission and TLS tests

The **Database security** workflow starts real servers containing only generated records. It builds the locked release tests and runs the same Rust job interfaces used by the native connection dialog and workbench. The SQL and NoSQL jobs run separately on Ubuntu 24.04 for pull requests, pushes to main, version tags starting with `v`, and manual runs. [CI workflow](../.github/workflows/database-security.yml)

## Run locally

Use a local Docker-compatible engine, the project's pinned Rust toolchain, OpenSSL and Python 3. On Linux, install the build packages with `sh packaging/linux/install-build-deps.sh`. On macOS, use full Xcode and the same build environment as the native app. The engine must allow containers to bind an available loopback port. Allow the initial image downloads.

```sh
python3 tests/nosql-security/run.py
bash tests/sql-security/run.sh
```

For Kiri, run `CONTAINER_CLI=kiri python3 tests/nosql-security/run.py`. The SQL runner uses the Docker CLI. To select one SQL engine, pass `postgres`, `mysql`, or `sqlserver` to the SQL script. SQL Server requires a supported x86-64 container environment. [SQL fixture runner](../tests/sql-security/run.sh)

The SQL job also checks that SQLite Production reads return the expected value and a denied write leaves the fixture file unchanged.

## What the NoSQL tests check

| Fixture | Checks |
| --- | --- |
| Redis 7.4.12 | The named reader can read type, lifetime and a bounded value for an allowed key. Its account has no SCAN permission. Production connect and refresh return an empty key list. List requests are rejected. A known forbidden key and a missing key give the same unavailable result. Local/Test prefix browsing uses a separate account with SCAN permission. The harness verifies that server-side SCAN, KEYS and RANDOMKEY counters stay unchanged during the Production tests. It also checks the reader's ACL log for rejected enumeration attempts. |
| MongoDB 8.0.40 | A named user has find permission on a single collection. The catalog shows only that collection. An allowed document read succeeds and an ordinary read of a second, existing collection is denied. |
| Both engines | A verified private CA permits login. An incorrect password is rejected. Using an unrelated CA or a hostname outside the certificate blocks the connection. The verified connection succeeds before and after those checks. MongoDB can report an unavailable server for the failed certificate check. |

The runner pins official multi-platform image digests, generates fresh credentials and a private CA, and binds both servers to random ports on 127.0.0.1. It creates a separate container network for each run and removes the containers, network, volumes and temporary fixture files on exit. [NoSQL fixture runner](../tests/nosql-security/run.py) · [Adapter tests](../src/desktop/live_catalog/nosql_security_fixture.rs)

To exercise a native workflow on these same fixtures, pass `--with-fixtures` followed by a local test command. While that command runs, `DATASTUDIO_NOSQL_SECURITY_FIXTURE` points to a private directory containing `redis-port`, `mongo-port`, `ca.pem` and `reader-password`. Use the host `localhost` and username `fixture_reader`. The Redis keys are `allowed:one` and `private:one`. The MongoDB database is `fixture`, with collections `allowed` and `private`. The fixtures are removed when the command finishes.

These checks cover database permissions and TLS against the fixture versions. Native install, accessibility, operating-system trust, and production release approval have separate checks. [Native release gates](native-release.md)
