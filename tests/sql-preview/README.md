# DataStudio SQL Preview workspace

On this Mac, double-click [OpenSqlPreview.command](OpenSqlPreview.command). It starts PostgreSQL, MySQL and SQL Server in separate containers, loads the tables and opens a separate DataStudio workspace. The first start can take a few minutes.

1. Use the temporary login shown in TextEdit. The user is `preview`. Each engine has its own connection in Explorer. Click **Connect…** on one of them.
2. Keep **Local / Test**. Read only is enough to explore. To test writes choose **SQL row changes → Review each**. Enable **Reviewed CREATE** only for creation tests.
3. Double-click **QueryFiles → StartHere.sql**. Use the target button at the right of the editor toolbar. Choose **retail / public** on PostgreSQL, **retail / dbo** on SQL Server or **retail** on MySQL. Each tab has its own target.
4. Highlight one SQL statement including its semicolon. Use **Run** for a simple SELECT or **Preview SQL → Load rows** for a complex query. Click a CTE, subquery, JOIN or UNION branch to read the intermediate results.
5. For writes, use **Preview SQL → Check affected rows**. Check the location, Before and After values. Cancel to keep the original data. To test saving, confirm once. Use only these disposable profiles.

To check keyboard confirmation, preview the two-row insert in [RowChanges.sql](Queries/RowChanges.sql). Click the table name field and leave the pointer there. Type `order_copies`. **Confirm insert** should enable immediately. Add `x` to disable it and press Backspace to enable it again. Cancel and preview the same insert again. Both rows should still appear as new.

**Quit the sample app to remove its databases.** Leave its Terminal window open while testing. Double-click the launcher again for fresh data. Each session keeps separate copies of your SQL files in `target/SqlPreview/Session.*/`. The login expires with the servers. Your regular app workspace and its saved connections are separate.

## What to try

| File or view | Check |
| --- | --- |
| [StartHere](Queries/StartHere.sql) | Location, stock, missing email, empty result, decimal prices and a 125-row grid |
| Relationships | Search for orders and warehouse_code. Drag a table, zoom, filter keys, then select orders. Both warehouse lines share one color. The customer link has another. |
| [JoinPaths](Queries/JoinPaths.sql) | Inner, left, right, self, optional one-to-one, many-to-many, missing rows and composite keys |
| [DataFlow](Queries/DataFlow.sql) | Nested SELECT, correlated query, IN, NOT EXISTS, aggregation, CTE and nested WITH |
| [WindowsAndSets](Queries/WindowsAndSets.sql) | UNION gives 6 rows, UNION ALL gives 8. Compare ranks and running totals. |
| RecursiveQueries | Follow employees from Ari to Gia. Inspect the first expansion and the final result. |
| SafetyChecks | Try these first. Each is blocked or has zero changes. The examples include a wrong schema, duplicate key, multiple matches, division by zero and too many rows. |
| [RowChanges](Queries/RowChanges.sql) | Single and bulk inserts, generated keys, updates, deletes, decimal rounding and calculated filters |
| [InsertSelect](Queries/InsertSelect.sql) | Copy rows with inner and outer joins, composite keys, CASE, CONCAT and COALESCE |
| JoinedUpdates | Compare matched and changed counts. A missing source has a fallback value. |
| JoinedDeletes | Test last. Each statement removes one row. Two matches for the same receipt remove it only once. |
| [CreateObjects](Queries/CreateObjects.sql) | Optional CREATE TABLE and VIEW. Use **Run** and review the destination. |

The launcher picks the correct dialect files from [PostgreSQL](Queries/PostgreSQL), [SQL Server](Queries/SQLServer) or [MySQL](Queries/MySQL). The nested WITH example uses DataStudio's preview compiler. Run and raw server SQL have narrower or different syntax rules.

## Check the destination

Click the count beside a connection and enable **retailcopy**. Keep the same query tab open and switch its target. Run the first two statements in StartHere separately. Before any writes, the Pen quantity identifies the selected location.

| Database | public or dbo | archive | MySQL |
| --- | ---: | ---: | ---: |
| retail | 10 | 110 | 10 |
| retailcopy | 210 | 310 | 210 |

Preview the first JoinedUpdates statement in both databases. Only Pen gains 5. Notebook matches but stays unchanged. Confirm in one location and check both again. For a stale preview test, edit the same test row through another connection after the first preview. DataStudio should require a fresh review.

For a new location, use **New → Database** with the name `previewsandbox`. PostgreSQL and SQL Server also support **New → Schema**. MySQL uses the database itself. The sample user has creation rights in these isolated servers. New locations start empty. Select the new destination on the query tab before creating the table and view.

## Setup and verification

The launcher uses Bash, Python 3, OpenSSL, a local Docker socket and the same pinned images as [the server tests](../../docs/sql-security-tests.md). SQL Server Developer needs amd64 emulation on Apple Silicon. Kiri starts automatically when its local socket is selected and its engine is stopped. If the Mac app is missing, the launcher builds it using the project's Rust toolchain.

Each location starts with 16 tables and 185 synthetic rows. [Tables.sql](Tables.sql) and [Records.sql](Records.sql) are setup fragments. [workspace.py](workspace.py) supplies the location marker and engine-specific generated key for receipts. The launcher uses new loopback ports, a private TLS CA and a random temporary login. It cannot select an existing database server. Do not import the setup fragments into your own database.

Run `tests/sql-preview/OpenSqlPreview.command --check` for the live preview suite. It checks the query examples against temporary servers with the native parsers, diagram steps and review code. The check never confirms a row change. The two optional CREATE statements are checked by the parser test in `make check`.
