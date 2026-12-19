# Desktop workbench design and qualification

## Shared UI and interaction standard

Use this checklist for every new desktop command. It applies to human and AI contributors.

1. Start with the [workspace actions](../src/desktop/workbench/commands.rs) or the feature's own actions. Bind once in the narrowest focus context. Route mouse, keyboard and menu activation to one handler. Use the live binding for hints and the offline shortcut list.
2. Use `workspace_command` for workspace and Explorer layout menus. Each row has a 30 pt content height, 16 pt icon, 9 pt gap, 13 pt system label and a muted shortcut aligned right. Keep the shortcut visible before truncating a long label. Group related commands with a separator. Use named theme colors and the shared button, dialog and toast helpers.
3. Bind the command to its connection, tab and window. Check capabilities in the handler. Hide unavailable features or disable them with a reason. Show useful empty, busy, canceled, denied and failed states. Never display success until the operation succeeds. Preserve explicit database review and confirmation.
4. Use the available pane width after reserving chat, dividers and side panels. Check narrow and wide layouts, both appearances, long labels, keyboard focus and a detached tab. Test click, shortcut, arrows, Return and Escape. Restore focus after closing or hiding a panel.
5. Keep I/O and full result conversion out of rendering. Bound pages by rows and bytes. Test scrolling in both directions, including the last row and column. Confirm selection, editing, copy and export still refer to the original cells.

## Editor research translated into decisions

| Source | Relevant pattern | DataStudio decision |
|---|---|---|
| [VS Code UX guidelines](https://code.visualstudio.com/api/ux-guidelines/overview) | Separate navigation, editors and contextual actions | Explorer stays put while a table, query or form occupies the work area. Pair icons with verbs. Keep uncommon actions out of the primary navigation. |
| [Beekeeper Studio repository](https://github.com/beekeeper-studio/beekeeper-studio) | A database-focused cross-platform editor | Put a short creation menu beside the explorer. Use task names a new SQL user can recognize. |
| [DBeaver table creation](https://dbeaver.com/docs/dbeaver/New-Table-Creation/) | Structured column and type entry during table design | Start with table name and column rows, show the selected engine beside the type field and update the DDL preview after each edit. |
| [DataGrip query files](https://www.jetbrains.com/help/datagrip/query-files.html) | Query text can belong to a file and have an execution context | Separate saving a file from running it. Native editor tabs must show their bound connection and environment. |

The screenshot puts common actions inside a nested menu. DataStudio exposes database, table and query file actions in a short menu on the named connection. The connection dialog keeps its detailed settings. The native workbench uses the system font for the interface and JetBrains Mono for query contents, table text, schema identifiers and SQL, and relationship tables. See the [desktop UI skill](../skills/ui/SKILL.md) for selection, spacing, and focus conventions. Native controls should follow system appearance, scaling, keyboard shortcuts and accessibility preferences. These are design choices to test with beginners and experienced SQL users.

## Engine-aware editing

The prototype uses small curated type lists. The native adapter must supply a versioned catalog including aliases, length, precision, scale, generated values, nullability and constraints. Preserve unknown existing types without silently converting them. Schema edits use an immutable snapshot and reviewed plan. Types entered manually must pass the same dialect checks as picker values.

| Engine | First choices in context | Source |
|---|---|---|
| PostgreSQL | UUID for identifiers, TIMESTAMPTZ for timestamps with time zone | [Type catalog](https://www.postgresql.org/docs/current/datatype.html) |
| MySQL | DATETIME, JSON, sized VARCHAR | [MySQL data types](https://dev.mysql.com/doc/refman/8.4/en/data-types.html) |
| SQL Server | UNIQUEIDENTIFIER, NVARCHAR, DATETIME2. Keep rowversion distinct from time | [Microsoft date/time types](https://learn.microsoft.com/en-us/sql/t-sql/functions/date-and-time-data-types-and-functions-transact-sql) |
| SQLite | Affinity choices for ordinary tables. Use a separate restricted catalog if STRICT mode is enabled | [SQLite typing](https://sqlite.org/datatype3.html) |
| MongoDB | Collection and document editor with BSON field types | [BSON types](https://www.mongodb.com/docs/manual/reference/bson-types/) |
| Redis | Key name and value structure, such as String or Hash | [Redis data types](https://redis.io/docs/latest/data-types/) |

## Platform release matrix

| Environment | Build target | Required native evidence |
|---|---|---|
| Apple Silicon Mac | arm64 | Signed launch, GPUI rendering, Retina scaling, VoiceOver |
| Intel Mac | x86_64 | Signed launch, GPUI rendering, keyboard and VoiceOver checks |
| Windows on Intel and AMD | x86_64-pc-windows-msvc | Test the same signed x64 installer on both CPU vendors, common integrated GPUs, 125/150% DPI, Narrator and OS credential storage |
| Windows on Arm | aarch64-pc-windows-msvc | Native launch, matching driver libraries and installed-app update on Arm hardware |
| Linux on Intel and AMD | x86_64-unknown-linux-gnu | Clean Ubuntu install, Wayland and X11, Vulkan, file dialogs and AT-SPI |

The native package targets macOS 15 or later. The optional WebKit preview targets macOS 14. Verify clean install and uninstall, remote desktop behavior, keyboard-only navigation, contrast, clipboard, file dialogs and trust store on each platform. Avoid native-CPU compiler flags in distributed builds. For optional accelerated code, feature-detect at runtime. On unsupported GPUs, show a diagnostic and record the actual driver. Announce compatibility only after passing on a named OS and hardware combination. [Native release gates](native-release.md)

## Data throughput and responsiveness

Engine tasks read bounded pages off the UI thread. Budget bytes before decoding large values and limit queued pages across tabs. A slow grid pauses its producer. Render only visible cells and overscan, update dirty rows and cancel obsolete reads by session generation. Catalog expansion reads one level at a time. Prefer stable-key pagination for large tables. Opening a table must never fetch its entire contents.

Benchmark each target in release mode using identical seeded local fixtures, driver versions and query text. Record server time separately from time to first visible row. Measure p95 frame time during scroll, peak RSS during wide-value streaming, cancellation and memory after closing tabs. Initial targets remain p95 under 16.7 ms at 60 Hz and startup under one second. Report cold and warm samples and retain failures. The HTML prototype supplies interaction evidence only.


## Connection-first navigation and query results

Start with an empty explorer. Adding a profile validates a draft. The native engine must complete the connection handshake before the explorer shows a connected state. Use the profile display name in the tree and show the current environment and engine in the query toolbar. Bind tabs and metadata to stable profile ID and session generation. When a session disconnects or is replaced, require an explicit reconnect before running a retained draft.

Right-click a connection row or press Shift+F10 to open the same menu. Keep query and creation commands in one level. Filter entries by adapter capabilities. When the explorer grows, place object-specific actions on their own nodes. Escape returns focus to the invoking row or button. [DataGrip query file workflow](https://www.jetbrains.com/help/datagrip/query-files.html) · [VS Code context menus](https://code.visualstudio.com/api/ux-guidelines/context-menus) · [WAI menu keyboard behavior](https://www.w3.org/WAI/ARIA/apg/patterns/menubar/)

Keep Run and Save separate. The native SQL editor has one **Run** command for the active selection. Use Select All before running the whole editor. The shared demo query policy checks each selected statement before starting. Each statement in a successful batch gets its own result grid. The optional browser prototype reads only the synthetic customers fixture and supports SELECT with optional LIMIT. The native test build uses bounded offline data. Live usage still requires adapter validation and streaming. [Native workflow guide](native-ui.md) · [DBeaver SQL execution](https://dbeaver.com/docs/dbeaver/SQL-Execution/) · [DataGrip query execution](https://www.jetbrains.com/help/datagrip/run-a-query.html)

## Relationships tab

Open **Relationships** from a relational connection's menu. The prototype shows a synthetic music catalog with table cards, named keys, cardinality markers and a table finder. For example, select `tracks.album_id` to highlight that row, the connector, and `albums.id` with a visible selection marker. Clearing the selection restores the diagram. The junction example labels Playlists ↔ Tracks as M:N and retains both underlying 1:M links. See [the schema graph contract](architecture.md#schema-relationships-workspace) for metadata and scope rules.

The diagram also supports row browsing. Select `tracks.album_id`, choose **Browse related rows**, and pick a track to see its album. Switch to **Referencing rows** and pick an album to see its tracks. The local fixture demonstrates both directions without adding extra explorer menus.

## WebKit workspace

The optional macOS preview loads the browser prototype in system WebKit. See the [native GPUI workbench](native-ui.md) for the default app. **Explorer** shows or hides the connection tree. Tabs and the compact query toolbar show the active profile and dialect. Results open below the editor, with fixed table headers, visible-row rendering, and one pending redraw at a time.

Islands Dark is the default. The appearance button also offers Light and System. The same palette extends to the native window, connection form, menus and tool panels. Check **New connection**, **Run**, **Stop**, result scrolling and focus restoration in the [bundled WebKit diagnostic](native-ui.md#webkit-preview-verification).

## Compact explorer and interaction states

In-app popups open and close in place in a single frame, including dialogs, menus, dropdowns, tooltips, and notifications. The native app enables GPUI's reduced-motion policy at startup so toolkit overlays use their final position immediately. New overlays follow the same rule. Tooltips keep their hover delay and temporary notifications keep their display time. System file pickers and print panels use the operating system's presentation. [Desktop UI skill](../skills/ui/SKILL.md)

SQL diagnostic hovers and F8 navigation share a static card anchored to the marked text. Use a severity icon and label, one-based line and column, a short message and a specific suggestion. Keep the underline and hide only the duplicate inline message while the card is visible. Check the popup with autocomplete open, at window edges and with both light and dark themes.

Keep missing-file text and recovery actions centered in the editor. Center the footer contents between the lower edge of the workspace and the window edge, including the pane gutter and separator. Stack static notifications upward from the bottom right, leaving 12 points above the footer.

Dialogs use compact padding, and short previews and confirmations open at smaller widths. Larger forms and lists scroll inside the popup. Popup action buttons share the compact 84 by 26 point size. The connection editor uses three matching 122 by 30 point actions to fit **Test connection**. Rows wrap when the window is narrow. SQL previews use the same highlighting as the SQL editor, including the selected SQL text theme. Copy uses the original SQL.

The main title bar is 40 points tall, with a centered group of 30-point workspace controls. The connection selector and New connection use icons when space is tight. The connection menu puts the name on the first line and the engine on the second. Same-name connections also show their workspace folders. The active connection has a filled circle on the right and retains its checked menu state. Long menus scroll. The Files tool reuses the Explorer tree in a view limited to connection roots and query entries. The overflow menu keeps the workspace tools available at narrow widths. Database Output opens to an empty panel when no query has run. A manually opened panel shows new results even when automatic opening is off. Preferences for appearance, toolbar shortcuts, SQL editor typography, and output share the existing workspace save path. Use the native editor’s font metrics for letter spacing so wrapping, the caret, and selections use the same measurements. The optional wider fonts are derived from bundled JetBrains Mono and retain its SIL Open Font License. Query selection, authorization, and review continue through the existing query runner.

Settings uses a centered 900 × 700 point frame, constrained to the viewport. Use a 225 point search and category column, 25 point tree rows, 13.25 point system text and a fixed 50 point footer with 72 × 28 point actions. Narrow windows get a horizontal page list. Keep the draft local until Apply or OK. Apply stays open, OK closes, and Cancel, Escape or close discard only unapplied edits. Test dirty pages, Back, Forward, pinning, numeric validation, both levels of reset, theme preview and the separate plugin and shortcut filters. Verify new grid preferences on newly opened grids. The active session, query selection, server read bounds and existing grid state must be preserved. [Menu and plugin behavior](native-ui.md#workspace-toolbar-and-settings)

The app palette sets workbench and editor surfaces. Islands Dark keeps the stored `dark` identifier. It uses the JetBrains Islands Dark gray scale for the whole app, including System in dark mode. The header and footer share the raised surface. The sidebar, editor and grid share the base surface. Use blue for menu commands, focused Explorer rows, grid selections, highlighted input text and the current theme choice. Keep a visible blue border on the active cell and on the edge of a selected range. The quick theme picker has one keyboard cursor. Moving it leaves the saved theme unchanged until confirmation. The Appearance list moves through filtered results in the draft only. Keep inactive selections neutral. Use a lighter gray for inactive line numbers. Keep the original Islands Dark SQL colors, including comment gray, on its own surface. See the [visual comfort research](../reports/Visual%20comfort%20in%20DataStudio.md). SQL tabs, previews and Database Output share the same SQL highlighting rules. Capture bare numeric literals before the grammar’s general string rule. Keep quoted numbers as strings. SQL-only choices change text colors independently. When mixing palettes, DataStudio adjusts the ink for contrast against the app’s editor background. The desktop packages include all 64 Bearded palettes as a separate data resource. Existing workspace preferences resolve to the same theme identifiers in the bundled catalog. [Theme sources and licenses](../assets/themes/NOTICE.txt)

The [Explorer hierarchy](native-ui.md#explorer-groups) uses 24-point rows, up to 19 points of indentation per level and 13.25-point system labels. The default sidebar is 458 points wide, subject to the minimum editor width. The 40-point header and 39-point toolbar sit above the first row. The tree menus use 13-point labels and keep keyboard shortcuts on the right. Keep database roots directly under the connection. Schemas and Database Objects are siblings. Group metadata by its kind and database identity, independently of a schema's displayed name. Server Objects, Query Files and SQL Server virtual views belong to the connection. Keep system schemas separate from query targets. The Data Source submenu opens the selected engine’s editor. Disable creation when review is unavailable. Show the count on categories and Query Files, and outline visibility counts. Keep the focused selection blue in Islands Dark and the inactive selection gray. Do not change the query target when selecting a row.

[Quick Open](native-ui.md#quick-open) opens with input focus. Use blue for the selected scope and the current result. The preferred panel is 664 × 442 points with 34-point rows. Keep the name and type visible when the location column collapses. Draw only visible results. Cache search keys only for the open dialog, reuse match storage, and keep file refresh off the UI thread. Recheck the original file or visible catalog identity on activation. Changes to selection and disclosure alone must not rebuild the search index. A live category owns a contiguous block of leaves. Resolve their shared visibility once and retain the original row indices.

When testing Quick Open, open a query file, switch to a table with Quick Open, then press the shortcut again without clicking the grid. Verify the search field takes focus. Press Escape and repeat.

Right-click and Shift+F10 use the same row menu. Bind commands to the selected connection and keep grouped file selections intact. Show database and schema creation on supported writable roots only. Open the List follows the Right arrow. Keep the demo table folder and query file destinations separate. Verify the parent with Left, Quick Open and the footer, including after hiding schemas or collapsing one of two databases.

In GPUI, the selected workspace tab uses a soft fill and a thin outline. Keyboard focus changes the color of that same outline. Query tabs show the profile name in brackets beside the filename. The grid header starts at the bottom of the toolbar divider. Its keyboard focus cue leaves the viewport bounds unchanged. A menu has one active item: pointer hover transfers focus and clears the previous item, keyboard arrows use the same active state, Escape restores the opener, and an outside click dismisses it. Selection, hover, and visible keyboard focus are separate states. The regression scenario checks these states in the bundled WebKit app, along with tab navigation and compact alignment.

Database Output uses a single background for its 40-point header, toolbars, grid body and messages. Use the shared Islands Dark surface (#191A1C), dividers and active tab (#26282C), tab outline (#40434A) and console text (#BCBEC4). A specific SQL text theme takes precedence over the console syntax colors. Other app themes supply their own table and text colors. The output log belongs to the current run and uses only the approved demo SQL already eligible for history. Do not save a second transcript or add live SQL, result values, or denied text to it.

The native footer is 34 points tall with 12-point side insets. It uses small, muted chevrons between the parts of the active editor or object path. Each breadcrumb gets a soft gray fill on hover and a stronger gray fill while pressed. A workspace query starts with the connection, followed by any nested folders and the file. Keep the file icon and leave the background clear at rest. The panel icon at the right toggles output. In split and detached editors, use the tab's own path and status. Breadcrumb buttons reveal an item through the existing Explorer tree.
