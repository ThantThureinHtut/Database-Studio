# Test the DataStudio Explorer on a Mac

Open **DataStudio Sample.app** in `target/macos`. Wait for the local SQL Server to start. Both connections open automatically. The first launch can take longer if Docker needs the SQL Server image.

## Try it

1. Expand **@localhost → Nov2026Db → Nov2026Db → tables**. The first Nov2026Db is the database. The second is its schema. Right-click **customers** and choose **Open Object** to see five rows.
2. Under **@localhost → Query Files**, open **Query.sql**. Click in the editor, press Command–A and then Command–Return. Check for the same five rows. For a larger grid, open **batch_rows** to see 125 rows.
3. Expand **Reports**. Try **Orders.sql** for six orders or **OrderLines.sql** for nine order lines. In **Practice**, select one query at a time. Use **Preview SQL** for joins, common table expressions and window functions.
4. Expand **DbTest → dbo**. The quantity for item 1 is 210 here and 10 in Nov2026Db. The **locations** table identifies each copy. The **low_stock** view is deliberately empty in DbTest.
5. Expand **Sample store → main** to compare SQLite with SQL Server. Right-click a database, its **Database Objects** folder, a table, a query folder and a file to compare the available commands.

| Location | Tables | Rows | Views | Extra SQL Server objects |
| --- | ---: | ---: | ---: | --- |
| SQL Server · Nov2026Db / Nov2026Db | 16 | 185 | 4 | A function, procedure and sequence |
| SQL Server · DbTest / dbo | 16 | 185 | 4 | A function, procedure and sequence |
| SQLite · Sample store / main | 16 | 185 | 4 | — |

The three locations reuse synthetic shop data. There are 10 SQL Server scripts and 6 SQLite scripts. Explorer counts direct children, so Query Files initially shows two folders and one file. The server also exposes its existing system database **master**. The launcher does not add sample tables there. Counts of system objects can vary.

## Reset and storage

Quit the sample with Command–Q. A normal quit removes its temporary SQL Server container and network. The launcher stops Kiri only when it started Kiri and no other containers are running. Reopen the sample for a fresh workspace. SQLite, the public test certificate, workspace state and local SQL files remain in a separate `Store.*` folder per launch under `~/Library/Application Support/DataStudio Explorer Sample/`. Copy any scripts you want to keep before removing an old sample folder.

This app uses a random loopback port, a per-launch certificate and an isolated, read-only login. The login goes through an anonymous pipe and expires with the container. No change to the Mac's trust store or any existing SQL Server is needed. The regular DataStudio build excludes the automatic login. If the server is disconnected, quit and reopen the sample to reconnect. Do not use a personal password.

## Build and check

Requires the Mac project toolchain, Bash, Python 3, OpenSSL 3, a local Docker socket and the project's [SQL Server 2022 Developer fixture](../../docs/sql-security-tests.md). Apple Silicon needs amd64 emulation. Use the local Kiri context or start your local Docker engine. The launcher refuses a non-Unix socket. If startup fails, run the disposable check below to diagnose it.

```sh
python3 -B tests/explorer-sample/test_workspace.py
bash tests/explorer-sample/run.sh --check
cargo test --locked --release --features explorer-sample --bin datastudio preview_cannot_redirect_login_or_change_profiles
bash tests/explorer-sample/build.sh
cargo build --release --locked --bin datastudio
```

The check runs all SQL Server scripts as the sample reader on both fresh databases. The Python test runs the SQLite scripts. The build script assembles a separate, locally signed sample bundle. The last command restores the default executable in `target/release`. To stop using the sample, quit it and open **DataStudio.app**. The two app bundles and workspaces are separate.
