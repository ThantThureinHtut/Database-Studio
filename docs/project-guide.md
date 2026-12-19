# DataStudio project guide

The Mac app starts in [src/main.rs](../src/main.rs) and [desktop/mod.rs](../src/desktop/mod.rs). The native workbench owns tabs and input. Its engine workflows use the live catalog or offline fixtures. The browser preview in [prototype](../prototype) and its optional [Swift host](../src/macos/main.swift) are separate from the native app.

Live catalog discovery and browsing, selection-only SQL reads for supported shapes, and reviewed local database, schema, table and view creation are available today. [Mac user guide](native-ui.md)

Seed Studio previews synthetic fixtures offline. The query converter and SQL autocomplete also run locally. Planned providers, broader writes, and platform release gates are described in the [roadmap](roadmap.md) and [architecture](architecture.md).

## Find code and checks

Choose your task, then read the owner and its linked skill. Start at the linked source entry and follow the affected calls and tests.

| Task | Start in code | Owner and contract |
| --- | --- | --- |
| Connections, Test Connection, authentication, TLS | [Connection dialog](../src/desktop/connection.rs), [profile](../src/desktop/profile.rs), [live probe](../src/desktop/live_catalog/probe.rs) | [Adapters](../agents/adapters.md) · [Profile lifecycle](connection-editor.md#profile-lifecycle) |
| Database visibility, query target and reviewed database or schema creation | [Explorer choices](../src/desktop/workbench/explorer/live/locations.rs), [creation plan](../src/desktop/live_catalog/location.rs), [read scope](../src/desktop/live_catalog/read.rs) | [Choose a target](native-ui.md#choose-a-query-target) · [Creation](native-ui.md#create-a-database-or-schema) · [SQL checks](sql-security-tests.md) |
| Database Explorer tree, icons, row menus and keyboard navigation | [Tree](../src/desktop/workbench/explorer.rs), [live groups](../src/desktop/workbench/explorer/live.rs), [row menus](../src/desktop/workbench/explorer/menu.rs) | [Desktop UI](../agents/desktop-ui.md) · [Explorer groups](native-ui.md#explorer-groups) · [Interaction states](desktop-workbench.md#compact-explorer-and-interaction-states) |
| Explorer sample data on macOS | [Workspace builder](../tests/explorer-sample/workspace.py), [sample connection](../src/desktop/workbench/explorer/live/sample.rs) | [Open, test and reset the sample](../tests/explorer-sample/README.md) |
| Catalog objects, refresh, live table or NoSQL browsing | [Live Explorer](../src/desktop/workbench/explorer/live.rs), [live catalog](../src/desktop/live_catalog.rs), [SQL metadata](../src/desktop/live_catalog/relational.rs) | [Explorer groups](native-ui.md#explorer-groups) · [Adapters](../agents/adapters.md) · [Connect and browse](native-ui.md#connect-to-a-real-database) |
| Quick Open, folders, moving or restoring query files | [Quick Open picker](../src/desktop/workbench/query_files/picker.rs), [ranking and highlights](../src/desktop/workbench/query_files/picker/matching.rs), [catalog search](../src/desktop/workbench/explorer/catalog_search.rs), [file operations](../src/desktop/workbench/query_files/organize.rs) | [Desktop UI](../agents/desktop-ui.md) · [Quick Open](native-ui.md#quick-open) · [Query files and folders](native-ui.md#query-files-and-folders) |
| Selected SQL, preview, Run, history, autocomplete | [Query entry](../src/desktop/workbench/query.rs), [blank editor highlighting](../src/desktop/workbench/query/highlighting.rs), [SQL preview](../src/desktop/workbench/query/preview.rs), [Live sample workspace](../tests/sql-preview/README.md), [sample queries](../src/desktop/workbench/query/preview/examples.rs), [preview grid](../src/desktop/workbench/query/preview/data.rs), [step actions](../src/desktop/workbench/query/preview/steps.rs), [step compiler](../src/desktop/live_catalog/server_select/preview/select/render/stage.rs), [read plan](../src/desktop/live_catalog/server_select/preview.rs), [nested reader](../src/desktop/live_catalog/server_select/preview/select.rs), [query compiler](../src/desktop/live_catalog/server_select/preview/select/render.rs), [window expressions](../src/desktop/live_catalog/server_select/preview/select/window.rs), [advanced data flow](../src/desktop/workbench/query/preview/join/advanced.rs), [JOIN, CTE and subquery syntax](../src/desktop/workbench/query/preview/join.rs), [suggestions](../src/desktop/workbench/query/assist.rs), [live read policy](../src/desktop/live_catalog/read.rs) | [Desktop UI](../agents/desktop-ui.md) · [Preview SQL](native-ui.md#preview-sql) · [Preview reads](architecture.md#read-only-preview-contract) · [Run selected queries](native-ui.md#run-selected-queries) · [Manual SQL row changes](data-integrity.md#manual-sql-row-changes) · [Review dialog](../src/desktop/workbench/query/mutation.rs) · [Joined writes](../src/desktop/live_catalog/mutation/snapshot/input.rs) · [Calculated projections](../src/desktop/live_catalog/mutation/snapshot/input/formula.rs) · [Examples](desktop-guide.md#copy-or-change-rows-with-a-join) · [Autocomplete](native-ui.md#sql-autocomplete) |
| Data grids, filtering, sorting, export | [Results view](../src/desktop/workbench/results.rs), [selection colors](../src/desktop/theme.rs), [visible columns](../src/desktop/workbench/results/viewport.rs), [output](../src/desktop/workbench/query/output.rs) | [Desktop UI](../agents/desktop-ui.md) · [Browse and export results](native-ui.md#browse-and-export-results) |
| Relationship diagrams and related rows | [Relationships view](../src/desktop/tools/relationships.rs), [graph](../src/desktop/tools/relationships/graph.rs), [SQL data flow](../src/desktop/tools/relationships/trace.rs), [drawing](../src/desktop/tools/relationships/appearance.rs), [search and details](../src/desktop/tools/relationships/finder.rs), [live keys](../src/desktop/live_catalog/completion.rs), [offline graph](../src/desktop/demo/relationships.rs) | [Architect](../agents/architect.md) · [Relationship contract](architecture.md#schema-relationships-workspace) · [Diagram controls](native-ui.md#relationship-diagram) |
| Structure editor, row edits, and reviewed writes | [Structure editor](../src/desktop/tools/structure.rs), [row actions](../src/desktop/workbench/rows.rs), [live CREATE plan](../src/desktop/live_catalog/create_plan.rs) | [Schema editor](../agents/schema-editor.md) or [Data integrity](../agents/data-integrity.md) · [Apply contract](data-integrity.md#apply-a-reviewed-operation) |
| In-app documentation, topics and shortcuts | [Reader](../src/desktop/workbench/documentation.rs), [guide source](desktop-guide.md), [commands and shortcuts](../src/desktop/workbench/commands.rs) | [Desktop UI](../agents/desktop-ui.md) · [Documentation](native-ui.md#documentation) |
| Settings, themes, Plugins and release notices | [Settings](../src/desktop/workbench/workspace_controls/settings.rs), [Quick menu and theme keys](../src/desktop/workbench/workspace_controls/settings/quick.rs), [Theme packs](../src/desktop/workbench/workspace_controls/settings/plugins.rs), [Updates](../src/desktop/workbench/updates.rs), [release selection](../src/desktop/updates.rs), [verified downloads](../src/desktop/updates/download.rs), [release plan](../packaging/release/plan.py), [publisher](../packaging/release/publish.py) | [Release checks](native-release.md#publish-a-version-tag) · [Desktop UI](../agents/desktop-ui.md) · [Settings behavior](native-ui.md#workspace-toolbar-and-settings) · [Interaction states](desktop-workbench.md#compact-explorer-and-interaction-states) |
| Native layout, focus, icons, colors, toasts | [Workbench](../src/desktop/workbench.rs), [shared controls](../src/desktop/chrome.rs), [theme](../src/desktop/theme.rs), [toasts](../src/desktop/toast.rs) | [Desktop UI](../agents/desktop-ui.md) · [Native design](desktop-workbench.md#compact-explorer-and-interaction-states) |
| Query conversion | [Converter](../src/desktop/tools/converter.rs) | [Architect](../agents/architect.md) · [Conversion coverage](dialect-workflow.md#conversion-coverage-and-limits) |
| SQL Assistant, MCP, reviewed SQLite edits | [Plan parser](../src/desktop/assistant.rs), [provider](../src/desktop/assistant/provider.rs), [chat](../src/desktop/workbench/assistant/chat.rs), [settings](../src/desktop/workbench/workspace_controls/settings/ai.rs), [review](../src/desktop/workbench/assistant.rs), [SQLite review](../src/desktop/live_catalog/reviewed.rs) | [Security](../agents/security.md) · [Data integrity](../agents/data-integrity.md) · [SQL Assistant](sql-assistant.md) |
| Synthetic data preview | [Seed Studio](../src/desktop/tools/seed.rs), [local planner](../src/desktop/demo/seed.rs) | [Seeding](../agents/ai-seeding.md) · [Seed Studio](seeding.md) |
| Permission boundaries, secret handling, release evidence | [Session and authorization](architecture.md#session-ownership-and-execution-contract) | [Security](../agents/security.md) · [Release QA](../agents/qa-release.md) · [Safety](safety.md) |
| Performance or resource limits | [Mac UI benchmark](../src/desktop/workbench/ui_bench.rs), [Mac build](../vendor/gpui-kit/README.md), [Driver limits](../src/desktop/driver_limits.rs), [catalog jobs](../src/desktop/live_catalog.rs) | [Performance](../agents/performance.md) · [Resource budgets](architecture.md#resource-budgets-and-measurement) |

## Build and troubleshoot

- `make app` builds the macOS bundle. `make run` builds and opens it. [Native build](native-ui.md#build-and-open)
- For a Cargo or GPUI error, start with the first actionable error. [Troubleshooting](gpui-troubleshooting.md#reproduce-the-first-error)
- Open [prototype/index.html](../prototype/index.html) for the offline browser preview. [WebKit build](native-ui.md#webkit-preview) · [Preview checks](ui-preview.md#verification)
- For visual design references, use the [desktop design guide](desktop-workbench.md).

## Verify a change

| Change | Evidence to keep |
| --- | --- |
| Any code change | `make check`, relevant regression coverage, and updated documentation. |
| Fetch, rendering, or memory | Run `make bench` on the baseline and change. For Mac rendering changes, compare [`make bench-ui` and `make bench-ui-fullscreen`](architecture.md#resource-budgets-and-measurement). Record [workload and limits](../skills/performance/SKILL.md). |
| Native interaction | Build and exercise the reported workflow in the app using sample data or an isolated database. Check relevant mouse and keyboard input. |
| Driver or database policy | Use an isolated fixture. Verify capabilities, permission denial, cancellation, and relevant failure behavior. Use [release evidence](data-integrity.md#release-evidence) for writes. |
| Database security | Run the [Redis and MongoDB tests](database-security-tests.md) and the [SQL tests](sql-security-tests.md). The runners create disposable databases with synthetic records. |
| Bundle, browser preview, or dependency | Run `make test-bundle`, `make test-preview`, or `make audit` as applicable. |

Run searches from the DataStudio folder. Check `git rev-parse --show-toplevel` before a repo-wide Git command. If Git reports a parent folder, scope the command to the DataStudio path.

Search specific paths and symbols first. For example, `rg -n 'fn run_query|fn run_live_read_or_create' src/desktop/workbench/query.rs` gives the editor entry points. Read the complete affected function and its tests. Keep build output local and share the first useful error with secret values removed. Use `cargo test --locked --release` if you need the name of every passing test.

For a handoff, record the goal, changed paths and interfaces, checks run and their results, remaining gaps, and rollback. Link an existing decision when the next person needs it.

## Measure context cost

Compare equivalent tasks in fresh sessions with the same model, effort, checkout, tools, and fixtures. Try a UI fix, a driver change, and a policy regression. Repeat each task and record input, cached input, and output tokens where available, elapsed time, and whether the change passed the same tests and review. Track reopened bugs alongside accepted changes.

Use bytes or line counts only to compare how much text a route asks people or agents to load. Measure actual tokens when available. If quality falls or security checks fail, keep the missing context or fix the route before claiming a saving.
