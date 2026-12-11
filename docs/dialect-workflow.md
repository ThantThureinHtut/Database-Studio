# Engine workspaces and query conversion

Architecture decision and pre-native verification scope, 3 December 2026.

## Connection-first workflow

Connect → open the named profile's menu → choose a query file, a native object action, or Convert query. The editor shows the bound profile, dialect and environment. Saving a file only saves the draft. Running a file applies the target adapter's command classification, permission checks, time and result limits. Opening a file with a different dialect requires an explicit target choice. Never silently reinterpret a saved draft when the profile changes.

This follows the connection-bound dialect pattern documented by DataGrip. DataStudio keeps its own short menu and engine-specific designers. [DataGrip dialects](https://www.jetbrains.com/help/datagrip/settings-languages-sql-dialects.html)

| Engine | Query workbench | Visual object workflow |
|---|---|---|
| PostgreSQL | PostgreSQL SQL, including LIMIT in the demo | Databases, schemas, tables and rows. Type choices include UUID, JSONB and TIMESTAMPTZ. |
| MySQL | MySQL SQL with LIMIT | Databases, tables and rows. Type choices include sized VARCHAR, DATETIME and JSON. |
| SQL Server | T-SQL with TOP | Databases, schemas, tables and rows. Type choices include UNIQUEIDENTIFIER, DATETIME2 and NVARCHAR. |
| SQLite | SQLite SQL with LIMIT on a selected file | Local file, tables and rows. Distinguish regular tables and STRICT tables in the native catalog. |
| MongoDB | Structured find request and document results | Databases and collections, document fields with BSON types, and document deletion by stable identity under policy. |
| Redis | Command draft and key results | Keys with type-specific value forms. No CREATE DATABASE or SQL table designer. |

The demo supports single-target profiles, a curated set of type choices, and local fixtures only. It previews database, collection and table creation. MongoDB's query file uses a bounded demo JSON form and the Redis runner accepts GET and TYPE. Converted MongoDB output is formatted for mongosh. The native app must support admitted operations through the command service. A mongosh preview cannot be pasted into the demo JSON runner as-is. Design types that the server version, topology and credentials support. Hidden or disabled actions still require backend enforcement. [T-SQL TOP](https://learn.microsoft.com/en-us/sql/t-sql/queries/top-transact-sql) · [MySQL SELECT](https://dev.mysql.com/doc/refman/8.4/en/select.html) · [SQLite SELECT](https://www.sqlite.org/lang_select.html) · [MongoDB BSON](https://www.mongodb.com/docs/manual/reference/bson-types/) · [Redis types](https://redis.io/docs/latest/develop/data-types/)

## Architecture boxes

```mermaid
flowchart TD
    P["Connection profile"] --> W["Engine-specific workspace"]
    W --> G["Command service and policy"]
    G --> A["Session and engine adapter"]
    A --> D["Database"]
    A --> R["Bounded results"]
    W --> T["Offline query converter"]
    T --> C["Preview and copy"]
```

The converter is a pure domain module. Its input is the source text, explicit source and target language, an optional approved mapping and limits. The output is preview text with assumptions, or a typed unsupported result with location and reason where available. It has no connection handle, credential access, storage side effect, remote inference or route to a write permit. A user can copy the output and submit it in a target editor. That editor performs a new policy check based on the target dialect and session. The original draft is preserved.

## Conversion coverage and limits

| Route | Implemented in offline demo | Native qualification requirement |
|---|---|---|
| SQL Server ↔ MySQL, PostgreSQL, SQLite and SQL-to-SQL between these engines | Single-table SELECT with simple lower-case identifiers, explicit fields or star, and optional TOP or LIMIT. Converts quoting and limit syntax. | Pick a reviewed parser for the exact dialects and versions. Translate an allowlisted AST into a typed intermediate query and use target renderers. Test execution against disposable paired fixtures before claiming equivalence. |
| Relational SQL → MongoDB | Explicit fields and confirmed same-name table-to-collection mapping. Generates find projection and limit for mongosh, omitting implicit _id when the field was not requested. | Require mapping and validation for BSON types, missing fields, arrays and identifiers. Any future filters require proven equivalence for nulls, collation, coercion and comparison. |
| MongoDB → SQL | Unsupported | Needs an explicit document-to-relational model and a proven operator subset. |
| SQL ↔ Redis and MongoDB ↔ Redis | Unsupported | A generic mapping cannot infer the key pattern, data structure or secondary index. A future feature requires an explicit key model and evidence per command. |
| Joins, filters, order expressions, pagination offsets, scripts, DDL, DML and stored procedures | Unsupported in the conversion preview | Add one shape at a time. Preserve semantics or fail with the specific unsupported construct. |

A SQL row limit without ORDER BY has an unspecified selection order. Warn that results can differ even when syntax is portable. SQL-to-Mongo requires a collection and field mapping because BSON data is not a relational schema. For future parser evaluation, sqlparser-rs exposes dialect-aware ASTs, but parsing only establishes syntax and the dependency remains a candidate. Verify semantics with tests and retain the existing security policy boundary. [PostgreSQL LIMIT](https://www.postgresql.org/docs/current/queries-limit.html) · [SQL to MongoDB mapping](https://www.mongodb.com/docs/manual/reference/sql-comparison/) · [sqlparser-rs upstream](https://github.com/apache/datafusion-sqlparser-rs) · [Redis keyspace](https://redis.io/docs/latest/develop/using-commands/keyspace/)

## Acceptance and release gates

- On profile change, verify the editor, sample language, file format, type picker, data view and capability-filtered actions. Verify cross-profile draft and review isolation. On reconnect, require a current session generation.
- Cover converter source parsing, output quoting, target limits, mappings, mixed statements, unsupported syntax, stale previews and explicit copying. A native translator never evaluates output or quietly omits operations. Bound source length, tokens, depth, execution time and output size.
- In live fixtures, exercise typed round-trips, streaming cancellation, privilege denial, scope changes, duplicate keys and review-before-delete. SQL writes follow the integrity contract. MongoDB and Redis use declared adapter-specific guards. Keep results bounded by bytes and rows.
- Independently verify target OS and engine versions, test output equivalence with disposable databases and review parser dependencies. The prototype suite does not qualify Rust adapters or production access.

## Verification for this prototype revision

The Node suite checks sample query results for six profiles, T-SQL and LIMIT translation, unsupported shapes, output reset on edits, profile-scoped review and native value types. A disposable SQLite database ran translated SELECT output from three source dialects. This validates that particular SQLite output shape. The browser launch aborted in the local environment. Native server connection, TLS, live mutations, render behavior and end-to-end performance remain release gates.
