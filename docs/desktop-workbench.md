# Desktop workbench design and qualification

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

Right-click a connection row, use its ellipsis, or press Shift+F10 to open the same menu. Keep query and creation commands in one level. Filter entries by adapter capabilities. When the explorer grows, place object-specific actions on their own nodes. Escape returns focus to the invoking row or button. [DataGrip query file workflow](https://www.jetbrains.com/help/datagrip/query-files.html) · [VS Code context menus](https://code.visualstudio.com/api/ux-guidelines/context-menus) · [WAI menu keyboard behavior](https://www.w3.org/WAI/ARIA/apg/patterns/menubar/)

Keep Run and Save separate. The native SQL editor has one **Run** command for the active selection. Use Select All before running the whole editor. The shared demo query policy checks each selected statement before starting. Each statement in a successful batch gets its own result grid. The optional browser prototype reads only the synthetic customers fixture and supports SELECT with optional LIMIT. The native test build uses bounded offline data. Live usage still requires adapter validation and streaming. [Native workflow guide](native-ui.md) · [DBeaver SQL execution](https://dbeaver.com/docs/dbeaver/SQL-Execution/) · [DataGrip query execution](https://www.jetbrains.com/help/datagrip/run-a-query.html)

## Relationships tab

Open **Relationships** from a relational connection's menu. The prototype shows a synthetic music catalog with table cards, named keys, cardinality markers and a table finder. For example, select `tracks.album_id` to highlight that row, the connector, and `albums.id` with a visible selection marker. Clearing the selection restores the diagram. The junction example labels Playlists ↔ Tracks as M:N and retains both underlying 1:M links. See [the schema graph contract](architecture.md#schema-relationships-workspace) for metadata and scope rules.

The diagram also supports row browsing. Select `tracks.album_id`, choose **Browse related rows**, and pick a track to see its album. Switch to **Referencing rows** and pick an album to see its tracks. The local fixture demonstrates both directions without adding extra explorer menus.

## WebKit workspace

The optional macOS preview loads the browser prototype in system WebKit. See the [native GPUI workbench](native-ui.md) for the default app. **Explorer** shows or hides the connection tree. Tabs and the compact query toolbar show the active profile and dialect. Results open below the editor, with fixed table headers, visible-row rendering, and one pending redraw at a time.

Dark is the default. The appearance button also offers Light and System. The same palette extends to the native window, connection form, menus and tool panels. Check **New connection**, **Run**, **Stop**, result scrolling and focus restoration in the [bundled WebKit diagnostic](native-ui.md#webkit-preview-verification).

## Compact explorer and interaction states

The native offline tree has Database Objects, Server Objects, and Query Files groups under each profile. Database Objects opens through the sample namespace to the table, collection, or keyspace. SQL Server also has demo folders for assemblies, filegroups, and database principals. Its Server Objects group contains collations, linked servers, and server principals. Query Files contains the active engine's query draft. Each folder shows the count of its immediate items, even while collapsed. Each profile retains its own expansion state for the current session. Arrow keys move through visible nodes. Right opens a branch and Left collapses it or moves to its parent. Shift+F10 opens the menu for an actionable row.

In GPUI, the selected workspace tab uses a soft fill and a thin outline. Keyboard focus changes the color of that same outline. Query tabs show the profile name in brackets beside the filename. The grid header starts at the bottom of the toolbar divider. Its keyboard focus cue leaves the viewport bounds unchanged. A menu has one active item: pointer hover transfers focus and clears the previous item, keyboard arrows use the same active state, Escape restores the opener, and an outside click dismisses it. Selection, hover, and visible keyboard focus are separate states. The regression scenario checks these states in the bundled WebKit app, along with tab navigation and compact alignment.
