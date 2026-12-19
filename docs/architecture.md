# Architecture
The default Mac app is the native GPUI workbench in `src/desktop`. It is one Rust crate. `src/desktop/workbench` owns workspace state and input routing. Component modules own individual workflows, including Explorer selection, results, query files, and tab actions. `src/desktop/live_catalog` owns live driver operations. `src/desktop/demo` supplies offline engine behavior. The app uses `packaging/macos` to build its native bundle. `src/macos` and `prototype` provide the optional WebKit preview and diagnostics. Find the current implementation and its owner in the [project guide](project-guide.md#find-code-and-checks).

In the Explorer, `explorer/selection.rs` owns the current row, selected rows, and range anchor. `explorer/file_actions.rs` connects Explorer commands to the clipboard and existing query-file operations. `query_files/organize.rs` owns validation and filesystem changes. Keep those checks at the operation boundary even when the UI disables a command.

The following shows planned backend responsibilities. They can start as modules and split into crates when there is a clear dependency or testing boundary.
```
crates/
  domain/            # schema, values, operation plans, capabilities
  engine/            # query sessions, streams, cancellation, transactions
  policy/            # environment, permissions, confirmations, limits
  adapters/          # postgres, mysql, mssql, sqlite, mongodb, redis
  schema/            # introspection, type catalogs, dialect-aware DDL
  seeding/           # provider gateway, validation, dependency planner
  vault/             # OS keychain, redacted config
  audit/             # local redacted operation metadata
  integration-tests/ # isolated fixtures for each engine
```
UI -> typed command -> policy -> engine -> adapter -> DB. Responses stream to a bounded result buffer and a virtualized grid. The synthetic data gateway only receives an approved schema projection and returns untrusted structured suggestions. Database access and execution belong to the command service.

## Drivers and capabilities (candidate dependencies, verify current versions/licenses)
| Engine | Candidate | Native objects | Mutation guarantees |
|---|---|---|---|
| PostgreSQL | SQLx | schemas/tables/rows | transactions; row version or compare-and-swap |
| MySQL | SQLx | databases/tables/rows | transactions for supported engines; DDL implicit commits |
| SQL Server | Tiberius or Microsoft driver | databases/schemas/tables/rows | transactions; rowversion where available |
| SQLite | SQLx or rusqlite | local file/tables/rows | transactions; writer contention handling |
| MongoDB | mongodb | databases/collections/documents | atomic document changes; multi-document transactions only supported deployments |
| Redis | redis | keys, strings, hashes, lists, sets, streams | WATCH/MULTI/EXEC or guarded atomic operation; no general rollback |

No relational table UI for Redis or MongoDB: collection/document editor and key/value editor respectively. Redis logical databases are server-defined; SQLite database creation is local file creation. Engine capability flags hide unsupported operations. Schema catalog preserves vendor-specific type parameters, generated values, unique/check constraints and FK metadata.

## Component contracts

Use four responsibility layers. **Presentation** is the native workbench. **Application** is command routing, schema validation, and policy. **Data access** is the engine, adapters, and credential leases. **Database** is the selected engine, which enforces its available permissions and constraints. The [integrity and performance standards](data-integrity.md) specify transaction, indexing, and concurrency behavior.

| Owner | Input and output |
|---|---|
| Desktop | Sends UI intent and renders typed state, bounded pages and errors. Keeps editor drafts and diagram selection by session. |
| Command service and policy | Resolve session identity, validate capabilities, authorize reads and prepare reviewed write plans. Manual commands use the same boundary. |
| Schema service | Supplies immutable schema snapshots with fingerprints and stable table, column and constraint IDs. Reuses them for editors and relationship navigation. |
| Engine, adapters and vault | The engine owns driver handles and cancellation. Adapters translate approved requests to dialect commands and decode typed results. The vault only leases credentials at connection time. |

A schema snapshot preserves database-native types, defaults and generated values. Result column metadata stays ordered and keeps duplicate labels separate by ordinal. A result row can optionally carry stable row identity and source lineage. Preserve composite and natural keys, UUIDs and generated IDs. Tables without verified row identity can still be browsed, with graphical row edits disabled unless the adapter can prove a stable unique locator and enforce concurrency checks.

An `OperationPlan` includes connection ID, target, snapshot fingerprint, expected row count, preconditions, typed operations, risk class and expiry. Authorization uses statement effects and adapter capabilities. Result shape is separate: row pages, affected counts and completion may coexist. PostgreSQL `RETURNING` and SQL Server `OUTPUT` can produce rows from a mutation. Display them under the write operation and update committed status only after the transaction outcome is known. Supported outcomes are not applied, committed, rolled back, partial and unknown. [PostgreSQL RETURNING](https://www.postgresql.org/docs/current/dml-returning.html) · [SQL Server OUTPUT](https://learn.microsoft.com/en-us/sql/t-sql/queries/output-clause-transact-sql/)

Bind values with explicit database types when the adapter requires them. Resolve target identifiers from authorized schema metadata and quote them with the adapter's dialect. Classify manual SQL through policy and preserve the user's original text. [OWASP SQL injection prevention](https://cheatsheetseries.owasp.org/cheatsheets/SQL_Injection_Prevention_Cheat_Sheet.html)

## Performance
Dedicated async runtime for drivers; no blocking on UI thread. Virtualized rows and columns, lazy schema expansion, bounded result pages, cancel on view disposal, timeouts, LRU metadata cache, explicit invalidation after DDL, single SQLite writer coordination. Measure startup, idle RSS, CPU, scrolling p95 frame time, first-row latency and peak memory on same Mac/dataset as competitors. Targets: startup <1s, basic idle RSS <100MB, p95 frame <16.7ms; aspirational until benchmarked.

## Session ownership and execution contract

These contracts govern the planned backend. The engine owns all driver handles. Keep adapter constructors and raw execution private to the engine implementation. Expose domain commands and result streams to the workbench. Build the provider gateway with schema-projection and synthetic-output types only. A module boundary helps code review but cannot isolate malicious code running in the same process.

1. **Connect.** The UI submits a typed profile with a vault reference. Parse imported URLs into an allowlisted options struct, reject duplicate or unsupported security options, strip secrets from display, and show the resolved host, database and environment before saving. Explicit profile policy controls TLS. Production profiles require a restricted account. A failed verification ends the handshake.
2. **Establish identity.** The session manager resolves the credential just before use. Bound connect, authentication and checkout times. Probe version, topology, active database, role and supported operations through the adapter. Missing capability defaults to unavailable. Key session identity by profile, credential identity, environment and a new generation on reconnect. A profile edit invalidates old sessions and plans.
3. **Isolate work.** Pin interactive consoles and open transactions to one physical session. Use separate bounded leases for short metadata reads. Reset pooled state including role, database and transaction state before reuse, or discard the connection when reset cannot be proven. Never pool across identities or share an elevated session with a read-only tab.
4. **Authorize every entry.** Both typed graphical edits and manual text enter the command service. Even the read-stream entry requires an authorized read request. A statement returning rows can change data. Protected manual reads require a supported dialect classification and database-enforced restricted privileges. Reject unknown code, compound commands with unknown effects and unsupported session changes. Deny client-side shell, file and extension commands.
5. **Review and apply.** Only the policy service issues a one-use permit bound to the exact plan and bound values, session generation, expiry, target, preconditions and risk. Keep the payload in memory. Atomically claim it before dispatch so double-clicks cannot start two writes. Recheck authorization and schema on the pinned connection, use a conditional write for concurrency, verify affected count before commit where atomicity is supported. Disable actions whose required guarantees the adapter cannot provide.
6. **Settle.** Report not applied, committed, rolled back, partial or unknown with a local operation ID. A disconnect after commit dispatch may leave the outcome unknown. Retire that session and reconcile through a fresh read before offering a new reviewed operation. Never interpret a cancelled UI future as database rollback. Persist only allowlisted audit metadata. Disable raw SQL history and result persistence by default.

The native offline workbench keeps a bounded local history for completed fixture reads. The replay text comes from the fixture policy’s restricted read syntax and the statement scanner removes comments. The workspace stores the approved replay text, engine, and completion time per profile. Live adapter audit and retention rules remain part of the planned backend.

## Resource budgets and measurement

On macOS, run [`make bench-ui`](../src/desktop/workbench/ui_bench.rs) in a local desktop session. This builds a release binary with the optional `ui-bench` feature. Only `--bench-ui` enters the test. It uses the normal app, assets and window with an empty session and an offline SQL Server sample. It skips saved profiles, update checks and live queries. Keep the window active and let it close itself. Use the same display, scale, power mode and dataset, pause other builds, warm each binary, then compare both run orders. Check `inactive` for focus changes.

For the same workload in a native full-screen window, run `make bench-ui-fullscreen`. This passes `--bench-ui --fullscreen` to the benchmark binary. It waits for the transition, then checks the window mode and logs the actual viewport at each measurement. A full redraw in a normal window and native full screen have different surface sizes. Compare the same mode and size in each pair. Skip startup comparisons in full screen because they include a window transition. A 60 Hz frame lasts 16.67 ms. The `over_25ms` count flags callback intervals above one and a half such frames. At 30 Hz, use the equivalent `over_50ms` count. Check `max_interval_us` and `max_draw_us` for stalls that fall outside the p95. OS delays and loss of focus can also cause long intervals.

The [Mac adapter](../vendor/gpui-kit/src/lib.rs) uses two Metal drawables for each new window. The GPU can display one while the app prepares the other. Avoid changing resolution, scaling, texture quality or frame limits to obtain lower memory numbers. Review the process peak physical footprint as well as peak RSS. The OS can evict clean pages or compress memory between readings.

The [shared flat button](../src/desktop/chrome.rs) uses one interactive GPUI node for simple, enabled controls such as Explorer rows and search filters. The caller supplies the icon, label, selected state and actions. Keep full buttons for loading, disabled, menu and mixed-state behavior. Check focus, activation, hover, hints and accessibility when converting a control.

Welcome uses one button per action with a spoken description. Settings keeps the navigation filter until the search changes. The Font and Appearance pages share a read-only [SQL preview](../src/desktop/workbench/workspace_controls/settings/preview.rs) created on demand. Its fixed example resolves semantic colors through the selected theme. Its test checks the real SQL grammar, including clipped text.

A blank [SQL console](../src/desktop/workbench/query/highlighting.rs) starts without a syntax tree or compiled highlight query. On typing it parses the registered SQL grammar incrementally. [Visible colors](../src/desktop/workbench/query/highlighting/colors.rs) use that grammar’s token groups, field roles and the same number pattern as the editor theme. Compare the rendered spans with GPUI when upgrading the grammar. Existing nonempty drafts keep the normal GPUI highlighter. The editor tries a foreground parse for up to 256 KiB with a 2 ms progress budget. Larger inputs and interrupted parses go to a cancellable worker after 80 ms. Each worker can publish only to its own snapshot. Replacing a draft also cancels its fold scan and releases the worker’s tree off the input thread.

An empty console clears stale diagnostics and skips the background syntax check until typing starts. Diagnostics and the pre-run syntax gate use the registered parser directly, without color rules. A failed pre-run parse still blocks execution. [Line wrapping](../src/desktop/workbench/workspace_controls/editor_style.rs) skips font calibration for blank buffers and short plain text with spare width. Narrow views, long lines, tabs and Unicode use normal wrapping when enabled.

[Live Explorer rows](../src/desktop/workbench/explorer/live.rs) allocate focus handles on first display or keyboard navigation. Preserve each handle for the row’s lifetime. A matching display label can supply the search reference, but actions still need the original identifier.

- Startup times are microseconds from entry to the benchmark. `init_us` ends just before opening the window. `window_us` covers opening the platform window and renderer until the content callback. `first_draw_us` ends after building the first scene. OS launch, display scanout and restoring a saved session are outside this measurement.
- Each scene warms up for 24 frames and records 120. `fps` uses the elapsed time between GPUI frame callbacks. `interval_us` and `draw_us` are median and p95 pairs. The former includes frame pacing. The latter measures CPU work through scene construction, excluding GPU submission. Neither is a GPU presentation counter. Low Power Mode can limit callbacks on a 60 Hz display to 30 per second.
- Welcome, grid, Explorer resize, query editor, Quick Open, Settings and closed tabs force a full refresh. `search-nav` alternates selection with the picker’s Up and Down actions. `settings-local` draws the same settings page without forcing a window refresh. The workbench behind a dialog can reuse layout and paint until a view notifies, the bounds change or the window refreshes. The dialog still renders independently.
- `rss` and `footprint` are whole-process resident bytes and physical footprint at the end of each scene. macOS `time -l` supplies both peaks. The final scene checks that closing tabs releases the result view. Allocators and graphics caches may retain resident pages.
- Mac builds use [the pinned GPUI Kit adapter](../vendor/gpui-kit/README.md) to compile Metal at build time. The normal app overlaps session loading with UI initialization and builds each syntax palette on first use. The benchmark feature uses the already locked MIT or Apache-2.0 `libc` for local process statistics. Production builds omit the benchmark entry point.

Run `make bench` for the local release measurements. [Desktop QA and timings](../reports/desktop-quality.md) describe the workloads, baseline and scope. The result grid keeps headers and absolute cell positions available for navigation. It prepares text lazily per page and limits wide body rows to the visible columns with a small margin. While a cell editor is active, it retains the full row so moving the viewport cannot discard the draft.

Live SQLite reads keep up to 256 whole rows within a 2 MiB result budget. A BLOB uses two hex digits per byte plus the three characters in `X''`. The reader checks this size against the remaining budget before allocating the display string. When the next BLOB cannot fit, the result contains the preceding whole rows and shows the limit.

The reader fills the hex display in one pre-sized byte buffer. To time the full read, run `cargo test --locked --release --bin datastudio time_sqlite_blob_page -- --ignored --nocapture`. The fixture contains two 600,000-byte BLOBs. One fits on the page. The test uses five warm-up reads and then reports the median and p95 over 30 reads.

On an Apple M1 running macOS 27.2.1 with bundled SQLite 3.54.1, the previous release build read that page in 771 µs median and 785 µs p95. With the new formatter and release profile it took 520 µs median and 535 µs p95. Testing the optimized build first in a second timing run gave medians of 524 µs and 773 µs respectively. A separate verification of the integrated preview build recorded 530 µs median and 542 µs p95. The README uses this last measurement against the 771 µs baseline. The app crate uses Rust's size optimization in release builds. Dependencies retain their existing optimization. The signed arm64 executable fell from 56,428,080 to 54,952,432 bytes. The corresponding candidate ZIP including notices and the project license fell from 18,614,057 to 17,925,608 bytes. These measurements cover the local fixture and Apple Silicon package.

Start the prototype benchmarks with two active reads and one foreground console per profile, two queued pages per stream and a shared 16 MiB decoded-result cache per workspace. These are tuning proposals. Apply a process-wide cap across workspaces and measure driver buffers separately. Bound bytes before large field decoding where supported. When a driver cannot bound a large value, fetch a capped preview through a dialect-specific projection or disable the unbounded browsing path. Fetch full blobs only on explicit request with a size limit. Release leases on close. Fairly schedule metadata and foreground work.

Use ordered keyset pages when a stable unique order exists. Otherwise stream from a pinned cursor with a deadline and label the consistency limits. Cancel obsolete reads when users change tabs or filters and drop late pages by generation. Backpressure must reach the producer. Never accumulate every visited row in a hidden cache. [Tokio channels](https://tokio.rs/tokio/tutorial/channels)

Measure a release build on a named Mac, OS and engine version with the same local synthetic data and selected columns. Record cold launch to usable window, first visible page, idle RSS, peak RSS, cancellation latency and p95 frame time. Use 30 repeated runs, distinguish cold and warm cache, and retain median and p95. Exercise one million narrow rows, wide text, a slow consumer and repeated tab open/close. Compare with the previous build under identical conditions. Report a miss or memory growth before raising a budget.

## Connection editor contract

The [connection editor design](connection-editor.md) defines the draft, saved profile and active session boundary. The editor consumes adapter descriptors. A profile service owns validation and revision-guarded persistence, the vault owns secrets, the transport service owns tunnels and verified TLS configuration, and the engine owns cancellable probes and live sessions. Catalog selection scopes metadata work only. Policy remains authoritative for every operation.

## Desktop platform scope

The native release targets are macOS on Apple Silicon and Intel, Windows x64, and Linux x64. Use native credential and rendering backends behind shared interfaces. Qualify each CPU and GPU combination using the [release gates](native-release.md). Scope editor drafts by stable profile and object identity in the native app. The offline demo illustrates per-engine drafts.

## Schema relationships workspace

The native [relationship diagram](native-ui.md#relationship-diagram) uses the existing column job for PostgreSQL, MySQL, SQL Server and SQLite. The snapshot carries primary flags, grouped foreign key indices, nullable child columns and evidence of an unconditional unique child key. Only complete ordered tuples between visible identities become lines. The budget remains 4,096 columns or 2 MiB plus 512 foreign key pairs. Missing or truncated metadata can leave gaps. MySQL uses the current database. PostgreSQL and SQL Server omit unvalidated or disabled/untrusted keys respectively. SQLite resolves omitted target names by primary-key order. The Explorer generation check discards old loads. Invalidation clears the graph and selection.

Crow’s-foot endpoints describe the declarations. Each child refers to one parent, or zero or one if a child key column is nullable. A parent may have zero or many children, limited to one when uniqueness is established. Enforcement, actual counts and minimum child participation are unknown. A bridge keeps two separate edges. Matching names alone never create relationships.

[Preview SQL](native-ui.md#preview-sql) reads the local statement scanner and syntax tree. It creates a temporary graph for the owning profile and refreshes or drops metadata on graph replacement. Each alias has its own card. Nested SELECTs bind sources and output names per scope. Derived tables, subqueries and CTEs are ordered by dependency with the final result last. A permitted recursive back edge is drawn after expansion. Unused CTEs and other cycles cannot form a diagram. Limits include 4 KiB per statement, 16 query blocks, 64 clause steps, 128 projection terms per block, 1,024 catalog fields across aliases, 512 expanded output fields and 256 flow links. Ambiguous or missing metadata can produce a partial diagram.

A solid relationship requires every pair of a declared key between two aliases. The resolver uses direct equality conjuncts in JOIN conditions and correlated filters, and unambiguous USING columns. Other resolved equality pairs are dashed. Separate arrows trace projected fields or row dependencies. Cross joins do not invent key matches. Neither comparisons nor dependencies create key flags or related-row requests. Preview never dispatches Run or changes execution policy.

### Read-only preview contract

Opening the dialog performs local analysis. Clicking an enabled step header, JOIN badge, JOIN connection or outline read button requests data, as do Load rows, Final result, Count matches and Refresh. Column selection, dragging, modifier clicks and outline navigation stay local. A new request cancels the previous request and invalidates late completions. Only one grid is retained. The modal owns its read task and snapshot. Its editor identity, profile, engine and connection generation must still match at dispatch and completion. Closing, canceling or invalidating the preview drops the job. The grid uses query ownership and cannot stage edits. No preview rows enter Run, history or model context.

The [preview plan](../src/desktop/live_catalog/server_select/preview.rs) reuses the selected-read tokenizer. Server adapters resolve each base table using the same permitted catalog, connection, quoting and identity checks as selected reads. The [SELECT grammar](../src/desktop/live_catalog/server_select/preview/select.rs) collects physical sources inside definitions, derived relations, projections and predicates. CTEs can use earlier definitions and a validated direct recursive reference. Each table occurrence has its own identity check, including aliases of the same table. The [compiler](../src/desktop/live_catalog/server_select/preview/select/render.rs) binds local names before correlated outer names. CTEs and derived tables have independent scopes. Only scalar and predicate subqueries can refer to their enclosing query. An ambiguous, unavailable or unsupported column fails the read.

The compiler emits fixed SQL operators, approved aggregates, catalog-quoted relations, generated aliases and bound literals in source order. It keeps native types across stages, preserves explicit TOP and LIMIT clauses and applies the 257-row probe and display conversion only at the outer boundary. The grid publishes up to 256 rows. It never appends the editor text to a statement. The limits are 4 KiB of input, 16 SELECT blocks, 12 nesting levels, 8 physical table occurrences, 32 inputs, 128 parameters, 64 projected columns per block and 128 KiB of generated SQL. PostgreSQL and MySQL reuse their read-only transactions, role checks and time limits. SQL Server retains each table's identity checks before, during and after the generated read. It drains the bounded result before publication. An unsupported statement has no fallback to raw execution.

For PostgreSQL, MySQL and SQL Server the [advanced diagram](../src/desktop/workbench/query/preview/join/advanced.rs) uses the same parsed tree as the read. Byte spans preserve the editor text for each step. Nested definitions receive unique IDs and are lifted into dependency order. CTEs cannot capture an outer row. The compiler reorders anonymous bindings after lifting and retains numbered parameter identities on PostgreSQL and SQL Server. A literal-only seed requires no table permissions. Every physical source in every member still passes the usual checks. SQL Server guards the complete set.

The [step actions](../src/desktop/workbench/query/preview/steps.rs) associate a card or JOIN with a parsed SELECT member or input occurrence. A reused CTE has one output and can participate in multiple distinct joins. The [step compiler](../src/desktop/live_catalog/server_select/preview/select/render/stage.rs) resolves the entire original statement against all checked sources before selecting a new output. It retains required definitions in dependency order and renumbers bound parameters. A JOIN reads the input prefix through the selected ON or USING clause and projects referenced fields under qualified names. A Cartesian product without fields shows a match marker. The first recursive expansion uses only the anchor as its input. The complete CTE reads the recursive output. The display limit applies at the selected boundary.

A directly correlated subquery is evaluated for rows of the enclosing FROM before outer filters. Referenced outer fields appear beside the nested results. The compiler uses [PostgreSQL LATERAL](https://www.postgresql.org/docs/current/queries-table-expressions.html#QUERIES-LATERAL), [MySQL LATERAL](https://dev.mysql.com/doc/refman/8.4/en/lateral-derived-tables.html) or [SQL Server CROSS APPLY](https://learn.microsoft.com/en-us/sql/t-sql/queries/from-transact-sql?view=sql-server-ver17) internally. SQLite and sample mode support correlated single-column aggregates and single-row limits, with a matching existence test. Unsupported correlations fail closed. The native SQLite adapter checks every base table in one read transaction and applies its authorizer, file identity checks and byte budget.

A recursive definition has an anchor and one UNION member with one direct self reference. Its visible fields come from the anchor and the optional column list. A bare self-repeating UNION ALL with no join or predicate is rejected. Preview retains statement deadlines, cancellation, engine recursion limits and existing display limits. A row cap alone cannot stop a recursive sort. SQL Server uses WITH and UNION ALL. PostgreSQL and MySQL emit WITH RECURSIVE when needed. UNION uses positional fields and preserves duplicate semantics before the final display conversion. Inline and named [window specifications](../src/desktop/live_catalog/server_select/preview/select/window.rs) use fixed operations, validated frame bounds and resolved columns. The diagram expands branch outputs by position, separates recursive feedback from the dependency order, and marks window inputs without creating foreign keys.

SQLite SELECTs go through the native reader and authorizer. UPDATE and DELETE use a single-table count projection with validated filters and no SET evaluation. Unsupported trailing tokens fail closed. The count measures matches visible to SELECT at read time and says nothing about write permission, cascades or later changes. Samples use bounded values in a private in-memory SQLite SELECT. They do not contact a server.

### Target contract

Add a read-only Relationships tab per relational connection and schema scope. The command service requests a bounded, cancellable catalog snapshot for that profile, role and session generation. The adapter reports constraint IDs, ordered child and referenced column IDs, key uniqueness and validation/enforcement status. The schema service builds edges from those constraints. The workbench owns layout, selection and viewport. The graph does not query table rows or grant any database privilege.

An edge identifies one foreign-key constraint and its referenced key, which can be a primary key or another eligible unique key. Use stable catalog identities so same-named tables in different schemas cannot link accidentally. Keep one ordered group for composite keys. If a column belongs to multiple constraints, offer a choice before highlighting. If the referenced table is outside the loaded scope or inaccessible, show the endpoint as unavailable. Mark incomplete catalogs and unvalidated relationships clearly. Discard stale graph results after reconnect and refresh on catalog invalidation.

Show maximum cardinality parent-to-child. A confirmed unique constraint covering the child FK tuple, or a subset that guarantees uniqueness for participating rows, gives 1:1. Without that guarantee, an enforced FK permits 1:M. Report optionality separately when nullability and match rules establish it. Show M:N through a junction only when the two declared FK links each permit many join rows. Keep both physical links visible, and display the junction explicitly. [PostgreSQL constraint examples](https://www.postgresql.org/docs/current/ddl-constraints.html)

Selection stays local to the tab. A foreign-key selection highlights its ordered columns, the exact referenced key columns and the one connecting edge. Use a yellow border and fill for the key rows, a yellow line and thicker stroke for the edge, and a text status that names both endpoints. Table lookup brings a card into view. The planned native graph loads scoped metadata in pages, keeps the previous viewport on refresh, and draws only visible cards and edges within a measured viewport budget.


### Related rows

The diagram remains a metadata view. Selecting a foreign key highlights its edge and endpoints. **Browse related rows** is a separate read action that keeps the selected relationship visible. The same action can appear from an identifiable row in the native data grid. For query results, enable it only for trustworthy base-table lineage and projected values for all required relationship columns.

`RelatedRowsRequest` carries the session generation, schema fingerprint, constraint ID, direction, typed source-key tuple, page size and cursor. Resolve the endpoints against the same authorized snapshot. Bind every tuple value and project only the requested target columns. Apply database match rules and return an empty or unavailable state for a null or incomplete reference as appropriate. Keep the previous read cache isolated by connection identity, role, snapshot, constraint, direction and tuple. Cancel a read when selection changes and drop late pages by request generation. Preserve the parent view and use the standard paged result grid for child rows. Foreign-key selection, row selection and index changes never create relationships or issue writes.

Release checks include composite tuples, shared targets, missing or hidden endpoints, null references, keyless source and target tables, stale selections, untrusted query projections and read permission failures. Use synthetic fixtures and check that no unrelated rows leak across connections. [DataGrip data exploration](https://www.jetbrains.com/help/datagrip/explore-data-in-data-editor.html) · [DBeaver result navigation](https://dbeaver.com/docs/dbeaver/Navigation/)

## Engine workspaces

Each profile binds an engine, dialect, namespace and generation. Its adapter declares the presentation capabilities for query files and object designers. Shared editor and result surfaces consume those capabilities. Query conversion is a separate pure preview service. See the [architecture boxes and dialect workflow](dialect-workflow.md) for boundaries, mappings and release checks.


## Mac app bundle size

The Apple Silicon DataStudio 0.1.0 Preview 1 bundle from the [published ZIP](https://github.com/ThantThureinHtut/Database-Studio/releases/tag/v0.1.0-preview.1) contained 55,713,020 bytes of regular files. A local Apple Silicon installation of DataGrip 2026.3.1 (build DB-263.8311.197) contained 3,451,234,536 bytes, including its runtime. The measurement covers the complete contents of each `.app` and excludes user settings, downloaded drivers and caches stored outside the bundle. MB and GB are decimal units. Package contents vary by release and architecture.

To repeat on macOS, extract the release for your architecture and pass the path of each app to this command. It sums file lengths, skips symlinks and counts hard-linked files once.

```sh
find "/path/to/Application.app" -type f -exec stat -f '%d %i %z' {} + |
  awk '!seen[$1 ":" $2]++ { bytes += $3 } END { printf "%.0f bytes\n", bytes }'
```
