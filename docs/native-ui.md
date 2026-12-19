# DataStudio desktop guide

DataStudio uses GPUI and Rust for the native workbench. The app offers six offline sample profiles, an Explorer, data and query tabs, and preview tools for structure, row changes, relationships, conversion and seeding. The interface uses the system font, Lucide icons, and System, Light and Dark appearance. Query contents, table text, schema identifiers and SQL, and relationship tables use bundled JetBrains Mono. The editor colors SQL, MongoDB JSON, and Redis commands and keys.

## Check for app updates

The first public 0.1.0 preview needs a one-time [manual download](../README.md#download). Starting with 0.2.0 Preview 1, the app checks GitHub about five seconds after launch and every six hours while open. A preview can receive a newer preview or stable version. A stable build offers stable updates only. There is no sign-in.

1. Click **Update DataStudio** or the download icon in a compact window. Choose **What’s New…** to review the release or **Download Update** to choose a package. You can also use **Settings → Appearance & Behavior → Updates → Check for Updates**.
2. Choose your package and select a folder. You can cancel from the toolbar. The app checks the size and GitHub SHA-256 digest, refuses to overwrite a file and reveals the verified download. Older packages without a digest open in the browser. If downloads are blocked, use **Releases…** and compare the download with the release’s **SHA256SUMS** file.
3. Save your work, close DataStudio and install the package using the steps below. The app never runs an installer automatically. Package integrity and publisher identity are separate checks. This preview has local Mac signatures without Apple notarization and no Windows or Linux publisher signature.

| Platform | Finish the update |
| --- | --- |
| macOS 15+ | Open the DMG for the running architecture. Drag DataStudio into Applications and confirm replacement when ready. |
| Windows 11 x64 | Run Setup for the same user, or extract the portable ZIP to a new folder and start DataStudio.exe. Keep the themes folder beside the executable. |
| Ubuntu 24.04 amd64 | Open the DEB in App Center to install or upgrade. |
| Linux x86-64 AppImage | Mark the new file executable and launch it. Update any shortcuts to the new file. [AppImage instructions](../README.md#run-the-linux-appimage) |

Choose **Later** to close the dialog, **Remind Me Later** to hide the notice for one day, or **Options → Skip This Update** to hide only that release. Manual checks remain available. You can disable automatic checks in **Updates** or set `DATASTUDIO_CHECK_UPDATES=0` in the launch environment. Isolated test sessions also skip scheduled checks.

The check sends DataStudio’s version and standard network metadata to GitHub. Connection settings, credentials and SQL stay out of the request. Update downloads accept only the project’s matching package for the running architecture. [GitHub releases](https://github.com/ThantThureinHtut/Database-Studio/releases)

## Connect to a real database

Start with **Connect to a database** for a server, **Open a SQLite file** for an existing local file, or **Try sample data** for the offline demo. You can also use **New connection → Live** from any workspace. Select your engine and enter a profile name. For a server, enter its host, port, database where applicable, and login.

Click **Test connection** to open a temporary connection and check basic catalog access before saving. It leaves the connection form open. For Redis it checks connectivity without reading any keys. Use **Cancel test** to stop waiting. Use **Copy test details** to copy the result, suggested next step and elapsed time. Changes to the settings or password clear the result. Error messages point to the host and port, TLS certificate, database name, login, or permissions when the server reports a specific cause. Some drivers return a general error when they cannot identify the stage. A passing check does not guarantee access to every object.

Click **Connect** to save the profile and load the catalog. Expand a database or schema to see tables and views. PostgreSQL, MySQL, SQL Server and SQLite can also show **Server Objects**. The account’s permissions determine which entries appear. **Query Files** remains available for local scripts.

Network connections verify the server’s hostname and certificate. For a server with a private CA, choose its public CA certificate in the connection dialog. MongoDB currently uses a single host and authenticates against its admin database. Redis currently uses logical database 0. Use a read-only account. [MySQL TLS](https://dev.mysql.com/doc/refman/8.4/en/connection-options.html#option_general_ssl-mode) · [PostgreSQL TLS](https://www.postgresql.org/docs/current/libpq-ssl.html) · [MongoDB TLS](https://www.mongodb.com/docs/drivers/rust/current/security/tls/) · [Redis TLS](https://redis.io/docs/latest/operate/oss_and_stack/management/security/encryption/)

Use **Quick Open → Database** to find and select objects. Click **Refresh** after a change made outside DataStudio. The app keeps credentials in memory for the connected session and clears them when you disconnect or quit. Profiles reopen read-only and disconnected.

## Browse a live SQLite database

Choose **Open a SQLite file**, pick an existing database file, keep **Read only**, and click **Connect**. Under **main**, open a table or view with a double-click or **Return**. The object tab shows **Data** and **Structure**. Data loads up to 256 rows. Structure shows column names, declared types, whether columns allow NULL, primary key order, and defaults. Use **Refresh** in the object tab to load a new snapshot.

Open a query file, highlight one supported `SELECT`, and press **Command–Return** or click **Run**. **Database Output** shows the returned rows or an error. Run requires highlighted SQL. The read adapter opens the file read-only, authorizes one statement, limits the result and query time, and supports **Stop**. Live reads stay out of saved query history. Use **Reviewed CREATE** separately in a Local / Test session to enable reviewed table and view creation through the same Run button.

## Browse a live PostgreSQL, MySQL, or SQL Server database

Connect in **Live → Read only** with a database account that has only the read and metadata permissions it needs. Expand the database, then double-click a table or use **Return**. **Data** shows a bounded read-only preview of a supported local base table. **Structure** shows columns, types, nullable fields, primary key order, and defaults where the server exposes them. Views open in **Structure**. The server read path limits previews to 256 rows and can shorten large text or binary values.

Highlight one `SELECT` over one table, then click the same **Run** button or press **Command–Return**. Use `*` or column names, an optional comparison against one number or text value, and optional single-column sorting. PostgreSQL and MySQL accept `LIMIT`, and SQL Server accepts `TOP`. This read workflow requires a supported local table and column types. Joins, functions, writes, external tables, and multi-statement selections require a different workflow. A read uses a dedicated connection with verified TLS. **Stop** closes out the app-side read. The server may need time to stop work and release locks.

## Browse MongoDB documents

Open a live MongoDB collection or view under its database with a double-click or **Return**. The tab shows up to 20 documents per page in Extended JSON. Click **Next** or **Previous** to page, or **Refresh** to reload the current page. Large documents show a placeholder when they exceed the preview size.

Use **Filter (JSON)** with a field and value, such as `{"status":"ready"}`. You can combine up to 12 fields, use dotted field paths, and enter text, numbers, booleans, or null. Clear the field and apply to see all documents. Pagination sorts by `_id`. Page contents can shift while data changes or if a view has no unique `_id`. [MongoDB find](https://www.mongodb.com/docs/drivers/rust/current/crud/query/retrieve/) · [MongoDB equality](https://www.mongodb.com/docs/manual/reference/operator/query/eq/)

## Browse Redis keys

Connecting, testing and refreshing a Redis profile leave key names private. In **Production**, choose **Open key…**, enter the **Exact key name**, then click **Open key** or press **Return**. The server checks the permissions of the signed-in account. Characters such as `*` are part of the name.

In **Local / Test**, choose **Browse keys**. Enter a literal **Key prefix** and use **Search keys** or **Return**. An empty prefix requests all names in database 0. Each batch shows matching names. Use **Scan more** when available. A batch may be empty while the scan has more keys to check, and keys can change during a scan. [Redis SCAN](https://redis.io/docs/latest/commands/scan/)

Select a key to see its type, expiration when read, and a bounded value preview. String previews read up to the first 1,024 bytes. Lists, hashes, sets, sorted sets, and streams show a sample. Use **Refresh key** for the latest value and expiration, or search again if a key has expired. [Redis PTTL](https://redis.io/docs/latest/commands/pttl/)

## Choose a query target

1. Connect to PostgreSQL, SQL Server or MySQL. Click the outlined count on the connection or choose **Navigation → Visible databases…**. Filter by name, check the databases to show and choose **Apply**. Up to six databases can be loaded at a time, including the connection default. The badge shows the visible count and, when different, the number discovered. Discovery is bounded and subject to database permissions. This follows the [DataGrip Explorer convention](https://www.jetbrains.com/help/datagrip/database-explorer.html).
2. Click a database count on PostgreSQL or SQL Server to show or hide schemas, including empty ones. Databases sit directly under the connection. **Database Objects** sits beside the schemas inside each database that has database-level metadata.
3. Open a query file or console. Click the database button on the right of the query toolbar. Filter by database or schema, then pick one destination for this tab. MySQL has one level because [CREATE SCHEMA is a synonym for CREATE DATABASE](https://dev.mysql.com/doc/refman/8.4/en/create-database.html).
4. Check the target before **Run** or **Preview SQL**. An unpinned read uses the connection default. An explicit target scopes unqualified table names, including the sources in a JOIN or an intermediate preview. A conflicting qualifier blocks the request. Switching clears old results. Browsing, checking a visibility box or creating an object never switches a tab to another database.

Visibility and query targets belong to the connection session. A hidden or unavailable target or a new session makes a previous selection unavailable. Choose the target again before running. These controls leave saved connection settings and query files unchanged.

## Create a database or schema

In **Local / Test**, connect with **Reviewed CREATE** enabled. Right-click a connection and choose **New → Database**. To add a schema on SQL Server or PostgreSQL, right-click the intended database and choose **New → Schema**. Enter a single name, choose **Review** and check the endpoint, name and generated SQL before **Create**. Use the menu for database and schema creation. The query editor accepts only its existing restricted statement forms.

The app verifies the selected database, sends a single quoted statement on a fresh session, and checks the resulting catalog name. Database creation uses the engine's standalone execution rules for [PostgreSQL](https://www.postgresql.org/docs/current/sql-createdatabase.html) and [SQL Server](https://learn.microsoft.com/en-us/sql/t-sql/statements/create-database-transact-sql?view=sql-server-ver17). The account needs the appropriate rights. A new database is added to Explorer when space is available. An uncertain outcome blocks further creation until reconnect. Inspect the server before retrying. Production stays read-only.

## Create a table or view in a live database

1. Open a live connection in **Local / Test** mode and choose **Reviewed CREATE**. This setting applies only to the current connection session. Production connections are read-only.
2. To use the structure editor, right-click a schema or its tables folder, or a MySQL database, and choose **New → Create table…**. Enter the table name and columns, then choose **Review create**.
3. In a server query tab, [choose the database and schema](#choose-a-query-target) explicitly. Select one supported `CREATE TABLE` or simple `CREATE VIEW` statement and click **Run**. Use **Command–A** or **Ctrl–A** if the whole file contains one supported statement.
4. Check the target and SQL in the review, then click **Create**. After the database confirms success, Explorer refreshes and selects the new object in **tables** or **views** under the target database and schema. If its visibility is restricted or the catalog is limited, DataStudio reports that separately.

A SQL Server file can hold both statements. Run the table statement first, then select and run the view statement on its own.

The structure workflow is available for SQLite, PostgreSQL, MySQL, and SQL Server. The allowed table form uses supported built-in column types, nullability, and a primary key. View statements support a simple column projection. PostgreSQL requires version 15 or later for view creation, and MySQL table creation requires MySQL 8 with InnoDB. Database-side permissions and DDL triggers still apply. An uncertain result triggers a catalog read, and further creation requires an explicit reconnect. [PostgreSQL CREATE VIEW](https://www.postgresql.org/docs/current/sql-createview.html) · [MySQL atomic DDL](https://dev.mysql.com/doc/refman/8.4/en/atomic-ddl.html)

If the selected SQLite database file is replaced, reconnect and review the creation again. The reviewed operation checks the connected file before writing and again before commit.

**Database Objects** and **Server Objects** follow the database catalog. They stay in their standard locations. Drag, cut, and paste work only within **Query Files**.

## Build and open

```sh
sh packaging/macos/build-app.sh --open
```

Mac builds compile and embed [GPUI’s Metal shaders](../vendor/gpui-kit/README.md). Developers can check the compiler with `xcrun -sdk macosx metal --version`. If it is missing, run `xcodebuild -downloadComponent MetalToolchain` with full Xcode selected. If Xcode still reports a missing tool after installation, refresh its lookup cache with `xcrun --kill-cache` and check again. Running the packaged app does not require Xcode. macOS may still prepare GPU pipelines on the first launch.

The native build targets macOS 15 or later and uses full Xcode and the Rust version in `rust-toolchain.toml`. It signs `target/macos/DataStudio.app` for local use. Use `make app-intel` for a separate Intel build after installing the Intel Rust target. [Build troubleshooting](gpui-troubleshooting.md) · [Release gates](native-release.md)

The Finder and Dock icon comes from [DataStudio.svg](../packaging/macos/DataStudio.svg). After editing the SVG, run this from the project folder to regenerate the Mac icon file, then run `make app` and `make test-bundle`.

```sh
swift packaging/macos/draw-icon.swift packaging/macos/DataStudio.svg packaging/macos/DataStudio.icns
```

## Window, appearance, and alerts

The workbench opens in a centered, resizable window. It starts at 1,120 × 720 points when there is room and uses at most 90% of the available width and height so some desktop stays visible on smaller displays. The top bar holds the database panel icon, **New connection**, and appearance. Use the green window button or **View → Toggle Full Screen** to enter or leave full screen.

DataStudio starts in **Islands Dark**. The editor, Explorer, results and Database Output use `#191A1C`. The header and footer use `#26282C`, with soft gray labels and muted secondary text. Existing Dark workspaces use the updated colors automatically. System also uses Islands Dark when the operating system is dark. In both appearances, **Run** is green, active **Stop** is vivid red, and idle **Stop** is gray. Error text and destructive actions use the shared red palette. Choose Light or System from the appearance menu.

In-app dialogs, menus, and notifications appear and disappear in place immediately. Notifications appear at the bottom right above the footer. The severity label and icon mark information in blue, success in green, warnings in amber, and errors in red. Keep body text neutral, use a subtle border and let long messages scroll inside the card. Use the visible close button to dismiss a notification. Temporary notifications stay open while you hover or focus them.

## Explorer groups

The database tree uses 24-point rows and a 19-point indent per level. In narrow panels, the indent shrinks and long file paths hide to leave room for names. Spacing and chevrons show the hierarchy without vertical guide lines. The Explorer renders its original SVGs at 16 pixels in 18-pixel slots. On the 16-unit SVG canvas, folder and badge outlines use a 0.875-unit stroke. Each folder badge reuses its own outline to cut a one-unit gap from the folder behind it. The gap follows the database curves, the server's rounded trays, the folded query document, or the rounded filegroup grid. Database Objects, Server Objects, and Query Files use the same blue badge color. Selected rows in Dark use a brighter tint for contrast. Click a row to select it or use the arrow keys to move focus. The connection picker and tree use database logos where the brand guidelines permit them. [Database artwork notices](../assets/database-logos/NOTICE.md)

Expand the connection to see the databases. For SQL Server and PostgreSQL, expand one database to see its schemas followed by **Database Objects** when metadata is available. **Server Objects** and **Query Files** stay under the connection. Category names are lowercase. The tree keeps the spelling of your database, schema, table, folder and file names.

An outlined count shows database or schema visibility. A plain number shows how many objects a category contains. A saved query shows its workspace path in muted text. External queries show only a shortened path.

| Engine | Explorer groups |
| --- | --- |
| PostgreSQL | Tables, views, materialized views, routines, sequences, and types under the selected schema. Extensions at the database level. Users and roles, and tablespaces under Server Objects. |
| MySQL | Tables, views, routines, triggers, and events under the database. Users and roles under Server Objects. |
| SQL Server | Tables, views, routines, sequences, and types under the selected schema. Assemblies, filegroups, and database principals at the database level. Server Objects contains collations, linked servers and server principals. Query Files and virtual views follow at the same level. |
| SQLite | Tables, views, indexes, and triggers under `main`. Server Objects lists the SQLite engine’s collations, modules and routines. Counts use distinct names. |
| MongoDB | Collections and views under the database. |
| Redis | Keys under the sample logical database. |

On live SQL Server connections, the schema count includes system schemas. The tree starts with the schema named after the database when it exists. Otherwise it shows normal user schemas, including dbo. The guest schema starts hidden. Choose **Object Actions → Visible schemas…** on a database to adjust the list. **Set Color** changes the database icon for this connection session and survives refresh. You can reveal system schemas in the chooser. They remain unavailable as query and table creation targets. The primary connection reads at most 8,192 collation names separately from the object budget. When SQL Server permits it, **virtual views → sessions** shows the number of user sessions visible at refresh. It does not load session commands or user details.

The offline workspace shows sample metadata. For example, expand the SQL Server demo database, then expand **Database Objects** to see **assemblies**, **filegroups** and **database principals**. Expand **dbo → tables** to see tables. Live groups depend on the metadata returned by the driver.

Double-click a connection or folder to expand or collapse it. The chevron and Return on a focused folder also toggle it. Double-click a table or query file to open its tab. Right-click a row or press Shift–F10 on a focused row to open the actions menu. **Open the List** (F4) expands a folder or moves to its first visible child. **New** shows commands for the selected row and connection permissions. For example, choose **New → Schema** on a writable SQL Server database, or **New → Create table…** on the target schema. **SQL Scripts** opens files and query history. **Diagrams** opens relationships on supported connections.

## Query files and folders

Right-click **Query Files** or a folder inside it. Choose **New → Query File…** or **New → Folder…**, then enter a name. DataStudio adds the file extension for the connection if you leave it out. Use a folder’s own menu to create a file or another folder inside it. With Explorer focused, use Command–Shift–J for a new query file and Command–O to open an existing file. Use Control in place of Command outside macOS. The same name can be used in different folders. A name already used in the selected folder is protected from overwrite.

Files and folders in the connection’s `queries` directory appear in Explorer. Expand folders and double-click a file to open its tab. **File → Open Query File**, **Import SQL File…**, or the folder icon can also open an existing file in its own tab. Existing files keep their disk paths and appear in Explorer again after restart. Each tab has its own edit history, save status, and query output. **Save** and Command–S update the file in the focused query tab. Closing a dirty tab asks what to do with that tab’s changes. **Save Changes** on quit saves all dirty query tabs.

## Workspace toolbar and settings

Use the connection selector in the title bar to switch between saved connections. The engine appears below each name. Connections with the same name also show their workspace folder. A filled circle on the right shows the active connection. **Database Explorer** opens the catalog and **Query Files** shows the files and folders for your connections in the same side panel. File actions and connection bindings work from either view. **Database Output** can be opened before your first query, including in a workspace with no connection. The search icon opens **Quick Open**.

Use **Workspace tools** for tools that are unpinned or hidden by a narrow window. Open the gear menu for Settings, Plugins, Backup and Restore, Theme, Keymap, View Mode and Customize Main Toolbar. Quick theme and toolbar choices take effect immediately. Choose **Settings** with Command–Comma or Control–Comma for an editable draft.

Open **Theme…** from the gear menu. The blue row starts on the current theme. Use ↑ and ↓ to move through the nine choices. Moving past either end wraps around. Home and End jump to the first and last rows. Return or Space selects the highlighted row. Escape closes the picker without changing the theme. Clicking a theme or pressing 1 through 8 applies it immediately. Number 9 opens **Get More Themes…**. Themes outside the quick list start on this last row.

In **Appearance**, click a theme or focus **Search themes**. Use ↑ and ↓ to preview the visible results for **Whole app** or **SQL text only**. The preview follows the search and color filters. Apply or OK keeps your changes.

Search by a page name or a term such as `pagination`. Expand a category to see its pages. Use Back and Forward to revisit pages. Pin a page and apply the change to open it first next time. **Apply** saves all valid drafts and leaves Settings open. **OK** saves and closes it. **Cancel**, Escape and × discard any edits since the last Apply. Fix invalid fields or reset the affected page before saving.

**Database → Data Editor and Viewer** sets defaults for new grids. Choose a page size from 1 to 1,000 rows, a floating or toolbar pager, up to 50 recent Find terms, alternate row colors, type labels, matching value highlights and JetBrains Mono size and line height. Clearing the page limit uses the maximum local page size. Existing grids keep their own choices. These controls never raise a server read limit.

**Appearance & Behavior → Updates** controls automatic release checks. The rightmost toolbar control shows a download icon when no newer release is known. If an update is available, open it to review download choices or release notes, skip that version or hide the notice for one day. **Restore hidden update notices** clears both choices on Apply. Manual checks still work while notices are hidden. **Releases…** opens the public GitHub releases page in a browser, including when the in-app request times out.

**Plugins** opens with Command–Shift–X or Control–Shift–X. Search the local list. Use ↑ and ↓ in the search field to browse the matching packs without installing them. Click **Install**, then choose **Use theme** and **Apply**. Installed themes can be disabled, enabled or uninstalled. Disabling an active pack returns that theme choice to its default. **Import Theme JSON** accepts a local VS Code color theme or JetBrains `.theme.json` up to 512 KB. Use plain JSON with six-digit hex colors. The import keeps the background, foreground and accent when readable. Each editor has one import slot. Includes, scripts, archives and plugin binaries do not run. The two marketplace buttons send just your typed search to the chosen website through your browser.

**Backup and Restore** exports the last applied preferences to a new local file. Connections, credentials, history and scripts stay out of the file. Import puts preferences into the draft for review. This is a manual transfer between computers.

Use the text button at the top of each editable page to preview its defaults.

- **Whole app** has **Reset app theme** for Islands Dark.
- **SQL text only** has **Reset SQL colors** for Follow app theme. It keeps the editor layout and app theme.
- **Editor → Font** has **Reset editor** for typography, line numbers, active line highlighting and wrapping. Both theme choices stay the same.
- **Menus and Toolbars** has **Reset toolbar** to pin Query Files, Database Output, Documentation and SQL Assistant again.
- **Query Execution** has **Reset queries** to restore the bottom dock, show Output in the footer and open Output on Run.

**Reset all** in the footer restores all these defaults. Resets stay in the preview until you click **Apply**. Connections, query files and history stay intact.

In **Appearance**, choose **Whole app** or **SQL text only**. Search by name or filter to dark, light, or Bearded palettes. The app preview shows a sample query, result and window colors. The SQL text preview shows the query alone on the current draft background. **System** follows your operating system. Choose **Islands Dark** for the whole app. Under **SQL text only**, choose **Follow app theme** for the default SQL colors or select another palette to change SQL text while keeping the same editor background, gutter and current line. Tokyo Night, One Dark Pro, Dracula, Catppuccin Mocha, and Catppuccin Latte are built-in choices adapted from VS Code themes. [Theme sources and licenses](../assets/themes/NOTICE.txt)

The **Bearded** filter shows all 64 themes bundled with DataStudio from Bearded Theme v10.1.0. They work offline with no VS Code installation. The **SQL text only** choice changes SQL text colors while the editor background, gutter, and selection follow the whole app. Choose **Follow app theme** to link the colors again. [Bearded Theme](https://github.com/BeardedBear/bearded-theme/releases/tag/v10.1.0) · [Bundled theme notice](../assets/themes/bearded/NOTICE.txt)

In **Islands Dark**, **Follow app theme** uses DataGrip’s keyword orange (`#CF8E6D`), number teal (`#2AACB8`), string green (`#6AAB73`) and comment gray (`#7A7E85`). For example, `501` is teal and `'501'` is green. The SQL editor, previews and Output use the same text theme. Execution logs still omit comments.

In **Editor → Font**, type the font size in pixels or line height as a percentage, and watch the preview. Enter and the step buttons only update the draft. Use **Display** to control line numbers, the active line highlight, and wrapping. The live preview reflects your settings. Use **Query Execution** to control the Database Output dock and when it opens. **Keymap** lists keyboard commands. Click **Apply** to keep these choices with the workspace.

## Quick Open

Press **Command–P** (Control–P on Windows and Linux) or choose **File → Quick Open…** to search across your DataStudio connections. Quick Open refreshes each connection’s **Query Files** folder in the background. It includes files in collapsed folders, imported files that are still on disk, and listed query consoles such as an unsaved `query.sql`. Start typing as soon as it opens. The current result is blue. The list shows the name, location and type with the full reference below. On narrow windows the full reference stays in the footer. With an empty search, files and tables come before metadata within the active connection.

Try `cstmrs` for `customers`, `dbo.cstmrs` to include the schema, or `table cust` to combine a type with a name. Use either slash to separate path terms. Every term must match. Exact names and prefixes come first. Tighter matches and word boundaries help break ties between abbreviations. Quick Open also accepts a single missing, extra, swapped or incorrect letter in common ASCII names and filename stems when the search term has 5–64 characters. For example, `custmoers` can find `customers`. Matching letters are highlighted. A corrected word is highlighted as a whole. Check its location before opening it. Click the clear button to start again.

Choose **All items**, **Files**, **Folders**, or **Database** to filter results without clearing what you typed. **Database** searches the Explorer catalog for connections, databases, schemas, tables, collections, keyspaces, catalog folders, and supported server objects, including collapsed groups. Try `customers` or `public.customers`. Results use the in-memory demo catalog and the loaded, visible portions of live catalogs. Typing never runs SQL or sends a search to a server. Drag the **Quick Open** header to move it within the app window. It reopens at that position during the same session. Click **Reset** to put it back near the top center without clearing your search.

Use **Up** and **Down** to change the selection, then press **Return** or click a result. Query files and consoles open in the editor. Tables, collections, and keyspaces open in their usual data tabs. Quick Open selects the matching item in Explorer and expands its parent folders. Choosing a folder, database, or schema also opens that branch in Explorer. Press **Command–P** again (**Control–P** on Windows and Linux), press **Escape**, click **Esc**, or click outside the popup to close it and return to where you were.

## File safety and recovery

Query files must be UTF-8 and at most 1 MiB. The connection engine determines the supported extensions. SQL connections use `.sql`, MongoDB uses `.json`, and Redis uses `.txt` or `.redis`. Refresh the Explorer to find changes made outside DataStudio.

If a saved query link cannot be opened, the tab shows the reason and the saved location. Missing filenames appear muted and crossed out in tabs and Explorer. Refresh Explorer to check for files moved or restored outside DataStudio. Use **Retry** after restoring access, or use **Open Another File…** to choose a file from disk and open it in its own tab.

Use the right-click menu or **F2** on a query file or folder to rename it. Saving an open query after a rename writes to the new path. Renaming its parent folder also updates the paths of any open files inside. The editor keeps your unsaved text. In macOS, **Delete Query File…** and **Delete Folder…** ask for confirmation and then move the item to Finder Trash. Deleting a folder moves its contents too. Save or close affected query tabs if they have unsaved edits.

In **Query Files**, click the first row and then Shift-click an end row. DataStudio selects both ends and all visible files and folders between them. The row’s indentation is clickable too. Command-click (Control-click on Windows and Linux) adds or removes one item at a time. A plain click on a folder arrow opens or closes the folder and keeps the other selected rows. Collapsing a folder removes its hidden children from the selection. Shift–Up/Down extends the range by keyboard. Command–A (Control–A) selects all visible query files and folders in the focused connection, including imported links. Rename works on one selected item. On macOS, press **Command–Backspace** or right-click a selection and choose **Move … Items to Trash…**. Review the paths, then choose **Move to Trash**. A folder includes all its contents, even when collapsed. A selected child inside a selected folder is counted once with its folder. Cancel keeps every item in place.

From an open query file’s tab menu, choose **Locate in Explorer** to open its parent folders and select the file in DataStudio.

For a connection with a workspace folder, drag a selected item onto a folder under the same connection, or drop the group on **Query Files** to move it to the top level. The original rows stay in place until you release the pointer. A small label follows the pointer, and a folder highlights when it can accept the drop. A selected folder moves with everything inside it, and the destination opens after the move. Open query tabs keep their edits and **Save** uses each file’s new path. Existing names are protected. If a filesystem error interrupts the move after it starts, DataStudio reports how many items moved and keeps their tabs linked to the correct paths.

On macOS, **Show in Finder** in the file or folder menu selects the item on disk. Query tabs with a saved file also offer it under **Open In**.

Use **Command–C** to copy the selected query files and folders or **Command–X** to cut them. Select a folder or the **Query Files** root in the same connection, then press **Command–V**. Pasting on a query file uses its parent folder. You can also use **Copy**, **Cut**, and **Paste** under **Copy/Paste** in the Explorer menu. Use Control in place of Command on Windows and Linux. Copy uses the saved contents on disk, including the query files and subfolders shown inside a selected folder. Copying into the original folder adds a number to the copy’s name. Cut moves the files when you paste and keeps unsaved edits in open tabs.

With a **Query Files** row focused, press **Command–Z** to undo the last move, copy, rename, or deletion for that connection and **Shift–Command–Z** to redo it. The Explorer menu also shows the available Undo and Redo actions. Each group is one step. DataStudio saves recent Undo and Redo steps with the connection and restores them when you reopen the app. Open query tabs keep their edits through moves and renames, including Undo and Redo. **Save** uses the file’s current location. On macOS, Undo Copy moves the copies to Trash. Redo can restore them after a restart as long as they are still in Trash. Save any unsaved edits in the copies before undoing the copy. **Undo Delete** restores the whole reviewed group to its original locations in one step, including imported files. If an original name is taken, Undo stops before replacing it. **Redo Delete** moves the restored group to Trash again. Redo Delete stops for the whole group if a restored file has been edited or a folder has gained or lost contents. A file linked in another connection stays listed there, marked missing while it is in Trash. If a folder is too large to track safely, it can still be restored but must be deleted again from Explorer.

Use **File → Export SQL File** or the export icon next to Save to write a separate copy of the current editor text, including unsaved edits. Choose a new filename. DataStudio adds `.sql` if you leave out the extension. Use **Save** to update the file linked to the tab. Both import and export operate on local files.

When you create a connection, **Workspace folder → Choose folder…** lets you choose a location on your disk. DataStudio creates a folder named after the connection inside that location. The default on macOS is `~/Library/Application Support/DataStudio/Connections`. Each connection folder contains `connection.json` for its settings, file links, and demo table state, plus a `queries` folder. A small app index remembers where to find the connections.

The first **Save** for a new query creates the file in that connection’s `queries` folder. If the name is taken, DataStudio adds a number. Later saves update the same file. **Save Changes** when closing a tab or quitting uses the same location. Explicitly opened files and files already linked to older connections keep their original paths. For an older connection, set a workspace location from **Connection settings** before saving a new query, or let its first new query use the default.

DataStudio remembers connections, linked queries, and relational demo tables across restarts. Double-click a restored file under **Query Files** to load its current contents from disk. If a connection folder is unavailable, reconnect its drive and restart the app. Query text stays in the query file. Sample usernames are kept out of connection files.

To remove a linked SQL file, right-click it under **Query Files** and choose **Delete Query File**. The confirmation appears in place, shows the filename and path, and gives Cancel initial keyboard focus. Save or close affected query tabs with unsaved edits before moving the file to Trash. On macOS, the file moves to Trash. Its query tab closes and its Explorer link stays removed after restart.

On macOS, right-click the connection's empty **Query Files** folder and choose **Undo Delete** to restore an older SQL deletion that was recorded before the shared Explorer history. DataStudio remembers this action across restarts. If macOS restricts access, DataStudio shows the file in Finder. Choose **Put Back** there and DataStudio relinks the file. If a file already uses the original path, it stays in place and the deleted file stays in Trash.

After undoing a deletion, **Redo Delete** moves the restored SQL file back to Trash. It remains available after restarting DataStudio. Redo applies only to the restored version of the file. A changed file or unsaved editor changes stop the redo.

Use an Explorer item's menu or F2 to rename the demo database, a table, or a query. Database renames update the demo endpoint. A query with an attached file is renamed in its current folder, and the tree and tab update after the move. If the name is already taken, both files are kept. Save or press Command–S to write edits back to the attached file. Use **Reload from Disk…** to read changes made outside the app.

## Where new tables appear

Open the target schema or database and expand **tables**. Selecting a folder before running SQL has no effect on the destination. A query file can live anywhere in **Query Files**.

| Engine | Demo location | Live location for an unqualified name |
| --- | --- | --- |
| SQL Server | dbo → Tables | The selected database and schema → Tables |
| PostgreSQL | public → Tables | The selected database and schema → Tables |
| MySQL | shop → Tables | The selected database → Tables |
| SQLite | main → Tables | main → Tables |

In a writable demo, select one statement such as `CREATE TABLE orders (id INTEGER PRIMARY KEY);` and click **Run**. Check the destination and click **Create**. The table opens in Explorer. Use a primary key on the first column and types from the demo designer. The demo supports up to eight new tables per connection and engine. For a live database, follow [Reviewed CREATE](#create-a-table-or-view-in-a-live-database).

Click the arrow next to a table to inspect its structure. Double-click its name to open the data grid. The arrow reads metadata only. Expand **Columns**, **Keys**, **Foreign keys**, **Indexes** or **Defaults** to see names and details. Only populated groups appear. A gold key marks the primary key, a blue key marks a foreign key, and a small circle marks a required column. Hover over clipped text for its full description. Collapse and reopen a table to reload its details. The demo model has columns and a primary key. Live tables show the details available to the connected account, up to 512 entries and 128 KiB per table. Table read errors have a **Details** button. Use **Refresh** to retry the read.

**Tables** counts tables, including those inside folders. The demo hides empty object groups. In a live catalog, the database determines which objects belong to **Tables**, **Views** and other groups. Dragging cannot change a database object’s type or schema.

### Organize demo tables

Right-click **tables** and open **New** to create a table or a folder. All custom table folders live inside **Tables**. Drag a table or folder onto a custom folder to nest it. Drop it on **Tables** to bring it back to the top level. The schema and database name are shortcuts to the same top level. **Move to Folder** lists valid destinations. To place a table directly in a custom folder, choose **New → Create table here…** on that folder.

These folders organize the local demo only. Moving a table keeps its SQL name, rows and schema. When you reopen an older workspace, folders beside **Tables** move inside it with their contents. If two folders would have the same name there, the incoming folder gets a number.

## Design tables and handle unsaved edits

In a writable relational demo, use **New → Create table** in Explorer. The table designer fills the available width of the editor. The **Table name** field above the grid shows **Enter the table name** when empty. The first column is the required row ID. Click the name or data type cell in the row marked **+** to start another column. Entering a name fills in the default data type, and another blank row appears while there is room. Saving includes the columns you started and skips the untouched **+** row. Each started row needs a name and a supported type.

After typing a column name, press Enter or Tab to open that row's data type picker. You can also open it with the arrow in the data type cell. The current type has a check mark. Type to filter or use Up and Down to move through the list. Press Enter or Tab to select the highlighted type and jump to the next blank column name. From that blank name, press Shift+Tab to reopen the previous row's picker. You can also click a type and then press Tab to jump. When there is no blank column below, focus moves to the next control. Press Escape, click outside, or click the arrow again to close the list. Choose **Save table** or press Command–S. The table opens and appears in Explorer.

On a writable offline table, choose **Structure → Edit columns** to see the existing columns and add more in the **+** row. Edit a column name, data type, or **Allow nulls** in the grid. The row ID keeps its type and required setting. New columns allow nulls. Choose **Review changes**, check the additions and edits, then choose **Apply columns**. Existing values must already fit any new type or null setting. DataStudio keeps those values as entered and saves all column changes in one undo step. Use Command–Z with the Data grid focused to undo the changes.

Close a table design from its tab’s **×**. Closing a tab with an edited table design, a changed query, or an unfinished cell edit asks whether to save. **Don’t Save** discards the changes on that tab, and **Cancel** keeps the tab open. The tab closes after the save succeeds.

Close the main window or choose **DataStudio → Quit DataStudio** to quit. If a query file or table edit has unsaved changes, **Cancel** keeps DataStudio open and **Save Changes** works through the pending edits across connections. Table designs show their proposed changes for approval. If you cancel a save or a save fails, DataStudio stays open with the remaining edits. Once the saves succeed, the app and its windows close.

## Relationship diagram

Open **Diagrams → Relationships** in a relational connection’s Explorer menu or choose **ER diagram** in the query toolbar. Tables have neutral headers. **PK** marks a primary key, **FK** a foreign key and **REF** another referenced column. A circle allows zero, a bar means one and a fork means many. A bridge table keeps its individual foreign keys. The diagram uses the loaded declarations. Missing or incomplete metadata can leave gaps.

Click a table to trace its direct keys, or a key row or line to focus a relationship. All pairs of a composite key highlight together. Shift-click, Command-click or Control-click to toggle another selection. The first relationship is gold. Other relationships on the same table use distinct colors. The line, endpoint markers and matching rows share the color. A composite key keeps one color across all its lines. The six accents can repeat for separate groups or larger graphs. **Details** lists the constraints and explains the symbols. The status bar shows the current selection. Use **Clear** or Escape on the canvas to clear it.

Search for a table, column, constraint or endpoint. Use Up and Down to move through suggestions, Enter to show a match, Shift–Enter to toggle it or Escape to dismiss suggestions. Drag a header to move a table. Drag empty space or scroll to pan. Use **+** and **−** or Command or Control with scroll to zoom. **Keys only** hides ordinary fields. Home or **Reset layout** arranges the tables again. Refreshing the catalog resets positions. Related row browsing and virtual links are available only in the sample. Virtual links do not create database constraints.

## Preview SQL

In a sample SQL query tab, choose **Examples** for 13 read-only previews. Start with **Four tables · composite key**. It follows customers, orders, warehouses and statuses. The two warehouse columns form a single key. One order has no customer. Compare **UNION** with **UNION ALL**, inspect a recursive CTE or a window function, or use **Count matches** for UPDATE and DELETE. The examples use fixed synthetic rows. They leave the editor and any edits to sample tables untouched.

Choose **Preview SQL** or press Command–Shift–E on Mac, Control–Shift–E elsewhere. Preview reads one highlighted statement of up to 4 KiB, or the whole editor if nothing is selected. The numbered list shows the source, joins, filters and output for a simple SELECT. For nested queries, read each SELECT in dependency order. This is a logical view. The database chooses its own execution order.

**Data flow** shows single tables, joins, common table expressions (CTEs), derived tables, scalar subqueries and supported IN and EXISTS conditions. Table names match the colors in the outline. Pick a colored heading to locate its table or intermediate result. Used columns have a stripe. Follow the same color from each key to the other end of its line. A solid crow’s-foot line represents a complete declared key match. A dashed line represents an SQL comparison. Arrows lead to query outputs or show a dependency between query blocks. A cross join can multiply rows and has no join condition.

**Used only** hides other columns. Large UNION diagrams with complete metadata start in this view. Turn it off to see every field. Drag a header to rearrange the diagram or scroll to pan. Click a column to highlight its connections. On supported queries a plain click on a JOIN line loads the joined rows. Hold Shift while clicking to select without reading. **Reset layout** returns to the full trace. A partial diagram means some names or conditions could not be mapped. Review the SQL beside the diagram. Closing Preview leaves the Relationships tab unchanged.

Opening Preview SQL uses the current text and loaded schema locally. Check the connection and environment above the diagram before requesting data.

### Inspect one step

- Click a CTE, nested query or UNION branch **header** to read its output. Click the combined CTE or **Result** to see the merged rows. In a recursive query, **Previous rows** shows the anchor, **Next rows** shows the first expansion and the CTE shows the complete result within the grid limit.
- Click the **JOIN** badge or its connecting line to read the rows at that join. The grid includes the preceding joins, before later filters, grouping or final projection. It shows the fields used in the statement with each table alias. A LEFT JOIN can produce NULLs on the right.
- In the outline, **Rows** and named **JOIN** buttons read the same steps. The colored heading locates a card without reading. A directly correlated subquery shows the outer values used for each match. Steps that need more than one enclosing scope may be unavailable.
- **Diagram** returns to the graph. **Rows** in the top bar reopens the loaded grid. **Final result** loads the entire query's output. Each new read replaces the previous grid and can reflect concurrent database changes. The row count describes the loaded page.

### Read controls

- **Load rows** performs a bounded read on the selected connection. Switch between **Diagram** and **Rows** without reading again. **Refresh** reads a new snapshot. Close the dialog to discard the preview. For offline examples **Load sample rows** uses local snapshots.
- **Count matches** runs a separate SELECT count for a supported single-table UPDATE or DELETE. The original change and its SET values are never sent. With no WHERE, the count covers every visible row. Counts can change with concurrent edits and access rules. Unchanged values, triggers and cascades can also make the actual affected count different.
- **Cancel** stops waiting for a read and drops the job. Preview data stays out of query history and the SQL Assistant. **Run** keeps its existing rules.

Results are limited to 256 rows, the adapter’s column limit and 2 MiB. A limited preview can also mean a long value was clipped. Without a deterministic ORDER BY the database may return different rows on another read. SQLite uses its read-only SELECT and WITH policy. On PostgreSQL, MySQL and SQL Server, **Load rows** can read the final output of chained and nested CTEs, derived tables, correlated scalar queries, EXISTS, IN, grouped queries and JOINs. Inner queries keep their own TOP or LIMIT. The grid limit applies after grouping, sorting and joining. Use an alias for calculated columns that another query needs to reference.

The reader supports aliases, wildcards, DISTINCT, GROUP BY, HAVING, COUNT, SUM, AVG, MIN, MAX, COALESCE, simple numeric arithmetic, integer and text values, NULL checks, LIKE, BETWEEN, and AND or OR groups. JOIN conditions can match multiple fields or include extra filters. INNER, LEFT, RIGHT and CROSS JOIN are supported. FULL JOIN is available on PostgreSQL and SQL Server. INNER and LEFT JOIN can also use USING on PostgreSQL and MySQL. SQL Server accepts TOP and bracketed identifiers at multiple levels.

### Recursive queries, unions and window calculations

The following features work in SQL Preview on PostgreSQL, MySQL and SQL Server. [Sample recursive query](desktop-guide.md#follow-a-query-through-several-steps)

- Use `WITH RECURSIVE` on PostgreSQL and MySQL. Use `WITH` and `UNION ALL` on SQL Server. Preview supports one anchor and one recursive SELECT per recursive CTE. The recursive member must refer directly to itself once. Include a stopping condition or a join that ends the recursion. The arrow back to **Previous rows** shows the next iteration. A database timeout or recursion limit can stop the read.
- Independent nested WITH clauses keep their own scope. SQL Server disallows nested definitions in its [CTE syntax](https://learn.microsoft.com/en-us/sql/t-sql/queries/with-common-table-expression-transact-sql?view=sql-server-ver17). Preview converts them to one ordered list without editing your SQL. Use a flat list for native T-SQL.
- **UNION** removes duplicates. **UNION ALL** keeps them. Each branch must return the same number of compatible columns. Lines follow column position. Order the combined result by an output name or position.
- Use an inline OVER clause or a named WINDOW with column keys, PARTITION BY, ORDER BY and supported ROWS or RANGE frames. Preview supports ROW_NUMBER, RANK, DENSE_RANK, NTILE, CUME_DIST, PERCENT_RANK, LAG, LEAD, FIRST_VALUE, LAST_VALUE, supported NTH_VALUE and the five aggregates above. Window inputs and ordering keys lead to the calculated column. A top-level ORDER BY determines final output order.

Use up to eight base table references and 16 SELECT blocks. Unsupported expressions or types, mutual recursion, forward references, data-changing CTEs, arbitrary functions, locks and additional statements cannot load rows. Some queries can still show a local diagram. Sample mode uses the local sample data and SQLite semantics. Single-table match counts accept simple integer, text and NULL checks combined with AND or OR. Read-only Count matches excludes joined and limited changes. Without permission for SQL row changes, INSERT VALUES has a local outline only.

### Review SQL row changes

On a live Local / Test connection, enable **SQL row changes → Review each** for the current session. This is separate from **Create objects** and assistant access. Pick an explicit server database and schema on the query tab. **Run** checks one selected statement. **Preview SQL** opens the same review with **Check affected rows**. The editor recognizes supported joined statements even when the generic SQL grammar rejects a table alias. Errors in other statements stay visible. The check is read-only. The dialog identifies the connection, database, schema and table, shows before and after values and distinguishes matched and changed counts. Only the final action can apply rows. See [the walkthrough](desktop-guide.md#insert-update-or-delete-rows) and [scope and limits](data-integrity.md#manual-sql-row-changes).

For [INSERT INTO SELECT and joined writes](desktop-guide.md#copy-or-change-rows-with-a-join), **Target table** identifies the only table that may change. **Read from** shows the source names and aliases. The grid shows the actual target rows and proposed values. For LEFT and RIGHT JOIN, missing source values can produce NULL. Rows without a destination are excluded from updates and deletes. Check calculated values in After and compare them with Before. Inserts with explicit keys appear in destination key order. Delete counts exclude duplicate source matches. Multiple matches for an update block confirmation. An empty review or unchanged update has no confirmation action.

## Run selected queries

The query editor uses a subtle gray bar for the current line and a stronger gray for selected text. The line-number sidebar has a thin divider, and the current number is brighter. SQL uses a fixed-width font and displays the file's indentation and line breaks as written.

The query filename shows the highest-priority state in both the tab and Explorer. Red marks an error, yellow marks a warning or missing file, and green marks unsaved edits when there is no error or warning. The tab also shows the number of local problems. Saving a clean query returns its filename to the normal color.

The editor puts a red or yellow wavy underline under each problem. It tints the line and adds its highest-priority message after the SQL. Hold the pointer over a wavy underline for about a second. The popover shows the severity, line, column and a suggested fix. While it is open, the matching inline message is hidden. Move away or press Escape to dismiss it. Press **F8** to jump to the next problem or **Shift–F8** to go back. The local check runs as you edit SQL or MongoDB JSON files up to 32 KiB. It uses the bundled grammars and can miss engine-specific issues. For example, it warns about recognized wildcard projections such as `SELECT *`. Run errors appear in Database Output. Redis reports errors after Run.

The query caret stays steady while the editor has focus.

In a SQL editor, highlight the statements you want to run. Click the green **Run** button, choose **Query → Run**, or press **Command–Enter** (Control–Enter on Windows and Linux). With no selection, the toolbar button is disabled and the shortcut asks you to select SQL. To run the entire editor, press **Command–A** (Control–A on Windows and Linux), then **Run**.

Run is disabled when the selection contains a red syntax error. The button, keyboard shortcut, and Query menu share a fresh check before dispatch, even if the editor scan is still pending. Fix the error or select a complete statement outside the error. Yellow warnings still allow Run, subject to the connection's write policy.

You can select up to 16 statements in 4 KiB of SQL. Only semicolons outside strings, quoted identifiers, and comments separate statements. DataStudio checks every selected statement before executing the batch. If the demo denies any statement, execution stops before the batch starts. Use the **Statement** menu in Database Output to switch result grids after a successful run. MongoDB and Redis use their single-command workflow.

## Database Output and Query History

Open **Database Output** from the title bar, the Workspace tools menu, or Command–J (Control–J on Windows and Linux). It shows an empty state until a query runs. By default Run opens the panel, which shows the query's rows or the full error message. Turning off automatic opening in Settings keeps a closed panel closed. A failed query also shows a short alert in its editor. Use **Show details** to focus the output, or use **Copy query error** in the output header. **Output** in the status bar hides or reopens the current result. Query file save status stays in the status bar.

After a successful run, **Results** opens first. Click **Output** to see the UTC time, row count before grid filters, any result limit, and elapsed time for the run. For demo SQL, the console also shows the approved statement with comments removed. Use **Statement** to switch between results from the same batch. The elapsed time covers the whole batch. Live reads keep SQL out of the console. **Copy output** copies the displayed message and any visible SQL. **Stop query** is available while the query runs. **Clear output** removes the current run and its results.

Click the **Query History** clock between **Copy query** and **Convert query** in the query toolbar, or choose **Query History** from a connection’s menu. The list shows the latest completed demo reads for that connection and its current engine. Search the query text, then click a row or use **Up** and **Down** from the search field and press **Return**. The query opens in **Query from History**. Opening a query leaves the original editor and its draft intact. You can edit the reopened query, run it, or save it as a query file. Save or close an edited history tab before reopening another entry for the same connection.

Query History keeps up to 40 completed statements per connection in local workspace storage. Each completed batch contributes its individual statements. History stores the approved replay text with comments removed. Failed and canceled runs and result rows stay outside history.

Click **Copy** beside a history entry to put its full query text on the clipboard while Query History stays open. Use the trash button to delete that entry. **Clear** asks you to confirm the connection name and total entry count before clearing that connection’s history across all engines, including entries hidden by a search.

Drag the top edge of **Database Output** up or down to resize it. Double-click the edge to reset the height. The panel keeps its chosen height for the connection while you switch between results and errors or hide and reopen it.

The output header shows the query source and elapsed time. Use the source menu to view current output from another connection, or use **Go to query** to return to its editor. The output options let you dock the panel at the bottom, left, or right, reset its size, or remove its footer button. If the window is narrow, the panel docks at the bottom. Command–J toggles the panel on macOS. The message toolbar offers **Soft wrap**, **Scroll to end**, **Print output** on macOS, and **Clear output**. Option–Z toggles wrapping with output focused.

The footer follows the active tab, including the focused pane in a split and tabs in separate windows. A database tab shows its connection, database or schema, category, and object. A saved workspace query shows its connection, folders and filename. Click either editor in a split to highlight its tab and matching tree row. Select a breadcrumb button to find that item in Explorer. For a file outside the connection workspace, select the filename to see or copy its full path. The panel icon toggles Database Output when enabled in Settings. The query footer also shows the caret position, selection size, line endings, UTF-8, and indent width. Query errors use white text in the red editor alert and strong red text in Database Output.

In a query editor, **Edit → Find…** and **Replace…** search the active draft. Command–F opens Find. Enter moves to the next match and Escape returns to the editor. **File → Save Query File** saves the focused draft. Use **File → Reload from Disk…** or the query tab's right-click menu after an external edit. Cancel keeps any unsaved edits, and **Discard and Reload** loads the reviewed version from disk. If the file is missing, unreadable, or changes again during confirmation, the editor keeps its text. Reload reads the file without saving to it.

## Browse and export results

**Sample SELECT** and table definitions use your SQL text theme. **Copy** copies the original SQL.

Table tabs use a single toolbar. Switch between **Data** and **Structure** on the left. The clock opens **Table history** when a demo table has saved drafts or a starting point. In Data view, the gear at the right opens **Grid options**. In a narrow pane, use the left and right arrows to reach more actions. For connection settings, open the connection’s menu in the Explorer and choose **Connection Settings…**.

The toolbar works on the rows loaded in this grid. Hover over an icon to see its action. In a demo table, **SQL** shows a sample SELECT and **DDL** shows the table definition. Use **+** to add a row. Select a cell and use **−** to review deleting its row. Double-click an editable cell to change it. Preview the before and after values, press Enter to save or Escape to cancel. Undo and Redo use the table’s history. Live table previews are read-only. SQLite also shows stored DDL when available up to 64 KiB. Refresh reloads the current table. Use the clock for optional refresh every 30 seconds. It runs on the active table when there is no selection, open dialog, active search, filter editor or export. Stop cancels a pending read. An error turns automatic refresh off. Refresh keeps filters and sorting when column names and types match.

Type a condition such as `id >= 2 AND name LIKE 'S%'` in **WHERE** and an order such as `name ASC, id DESC` in **ORDER BY**. Press Enter or click the arrow to apply both. Use up to 12 comparisons joined by AND, including IS NULL and IS NOT NULL. LIKE supports % at the start and end. Use up to four sort columns. Escape restores the last applied text. The X beside the fields clears all filters and sorting. Hiding the fields keeps their settings. These are local controls. They never send text to the server. The column value filters and WHERE must all match. Clicking a column sort starts a single-column order.

Grid headers use one line by default. In **Grid options**, choose Record View, Value Editor or Aggregate View to show the inspector. Choose the checked item again to close it. The record button on the toolbar switches to Record View and closes it on a second click. Open **Grid options** to show column types, switch on alternating row colors or fit widths to the current page. The header and Explorer share the same column icons. A gold key marks a primary key and a small circle marks a required column. The toolbar and panels change immediately.

A blue fill marks selected cells and their row and column headers. The bright blue border follows the current cell. Use the arrow keys to move or hold Shift with an arrow to extend the range. When you enter an editable cell, its selected text also appears on blue. Press Escape to cancel editing.

Right-click a cell to find view, clipboard, row, and filter commands. The menu shows shortcuts beside commands that have them. With the grid focused, press **Enter** to edit an editable cell or preview a read-only value, **Shift–Enter** to show the Value panel, and **Shift–Command–Enter** (**Shift–Control–Enter** on Windows and Linux) to show the Record panel. **Control–Enter** opens Add Row in an editable table. Record follows the selected row. Double-click a field to edit the original grid cell when allowed, or open a preview. Aggregates count selected cells and NULLs. Numeric summaries use finite floating-point values and may round large numbers. Choose **Filter by Cell Value** for an exact match, including NULL. Shift-select two adjacent rows to compare them.

Select a numeric cell and click the line chart to plot that column by row number on the current page. Gaps indicate missing or nonnumeric values. Click the chart button again to close it.

The row count floats inside the grid. Click it to choose a page size from 10 to 1,000. The default is 256. Use the dots to move the control left, center, right, or into the toolbar. Scroll to the end to bring the last row above the floating control. These settings affect this grid only. Paging works within the loaded results and keeps the query limit in effect.

In a result grid, click a row number to select a whole row or the top-left header to select the current page. Shift-click a column header or use its **Select Column** menu action to select the column on this page. Shift-click another row number or column header to extend the selection. Command–A (Control–A) selects the page with the results focused. **Copy with Headers** includes the selected column names in the same tab-separated format as regular Copy. The existing clipboard size limit applies to both.

Click the sort arrow in a table or Database Output column header to cycle through ascending, descending, and original order. Click the separate filter icon to open a searchable list of that column’s values and counts. Select one or more values and choose **Apply**. Filters on different columns must all match. Use **Clear** in the popover for one column or **Clear filters** in the toolbar for every column. Counts, sorting, and filtering use the loaded rows, including rows on other pages of the result.

Click a column header to sort the whole tabular result and return to the first page. Click it again for descending order, and a third time to restore the original order. You can also focus a header with Tab and press Enter or Space. A header arrow shows the active direction. Sorting is local to the grid. It uses the rows from the completed query and respects its row limit. Numeric columns sort by value, Boolean columns group equivalent values, text sorts without regard to case, and NULL values stay last. Timestamp columns use their displayed text. In a table grid, edits and Undo still apply to the original record, even if the edit changes where that row appears in the sort.

In the table or query results toolbar, choose **Export CSV…**. **Current page** exports every row on the page shown in the dialog. **All results** exports every row from the completed run, including rows on later pages. With a filter active, **All matching rows** exports the filtered results. Select **Choose…** and enter a new filename. Both options include the column headers and follow the active sort order. NULL and empty text appear as empty fields. Export uses the original cell values, including long text, and respects the query’s row limit. It does not rerun the query or overwrite an existing file.

**Protect formula-like text** is on by default. It adds a leading apostrophe to text that could be read as a spreadsheet formula, while keeping ordinary numbers unchanged. Turn it off when you need the exact text for another system. Spreadsheet apps can interpret CSV differently. Use the **× Cancel CSV Export** button in the results toolbar to stop a write before the file is published.

Click the magnifier in a table or Database Output, or press **Command–F** (**Control–F** on Windows and Linux) with the grid focused. **Find on Current Page** temporarily replaces WHERE and ORDER BY. It searches full cell values on the current page. The active cell is blue and other matches are teal. Red search text means no match or an invalid pattern. **Enter** and **Shift–Enter** move forward and back through matching cells.

Use **Cc** for case-sensitive matching, `.*` for a Rust regular expression, and **W** for whole words. The bent arrow inserts a line break. The menu beside the search field recalls recent searches in this grid. The match arrows and **Filter rows** sit beside the search field and wrap below it when space is tight. **Filter rows** shows only matching rows on this page. It keeps original row numbers and the page total. Current-page CSV export includes only the visible rows. Exporting all results ignores this temporary search.

Clear the text with the small ×. Click the magnifier again, use the far-right ×, or press **Escape** to return to the grid. Search repeats when you change pages. Existing SQL filter and sort fields are preserved. The object's path and live or read-only status appear in the footer.

## Edit offline table data

In a writable offline table or its editable view, use **Add row** beside the grid or **Edit row** from the row menu. The form opens over the table and applies the change when you save. **Delete row** shows the target and row ID. Choose **Delete** to remove it. The editable SQL Server view uses the same row store as its backing table.

Double-click a cell and press Return to save, or paste a value into a selected editable cell. Escape cancels the cell editor. Each row change is one undo step and is saved locally across restarts. Use Command–Z and Shift–Command–Z with the grid focused. A new edit after Undo clears that table’s redo steps. **Table history → Restore starting point** opens a confirmation for returning to the initial demo data and columns.

Row drafts from older versions are available under **Table history → Saved row changes**. Previously saved drafts on a row must be resolved before saving or deleting that row. The **Remove saved drafts** menu item opens a confirmation. Saved drafts are excluded from the committed grid and are applied only through their existing recovery review.

Tooltips appear on a few controls where a name, shortcut, or extra detail helps. Rest the pointer on one for about a second to see the hint.

## Documentation

Choose the book in the main toolbar, **Workspace tools → Documentation**, **Help → Documentation** on macOS or press **F1**. The reader fills the current window and works offline. It does not change the system’s full-screen setting. Search by topic or step, then choose a guide. The sidebar groups the [built-in guide](desktop-guide.md) by workspace tasks, database work and assistant tools. Use the arrow keys in Search to browse matches. The Keyboard shortcuts guide shows the current platform’s bindings.

Choose **Back to workspace** or press **Escape** to return to the open workspace. The book inside Chat or MCP opens the guide for that tab. Reading examples and copying SQL never runs a statement.

## SQL Assistant

Open **Settings → AI providers** for session keys or **Settings → MCP** for client configuration. Use the sparkle button or **Query → SQL Assistant** for right-side chat and local plan imports. See [SQL Assistant](sql-assistant.md) for keys, permissions, examples and review limits.

## SQL autocomplete

In a live SQLite, PostgreSQL, MySQL, or SQL Server editor, type after `FROM` or `JOIN` to find schemas, tables, and views. When the statement names a table, type a column name or use an alias followed by a dot to see matching columns. DataStudio uses the connected profile's visible catalog and refreshes the metadata when you refresh Explorer. Metadata is bounded, and columns may take a moment to appear on a new connection. The editor reads the stored schema snapshot while you type.

Use **Query → Show Completions** or press **Control–Space** to open suggestions. Use Up or Down to move through them, Return or a click to insert, and Escape to dismiss. Names use the database engine’s identifier quoting. In a demo SQL query, `SE` suggests `SELECT` and the sample query snippet. The MongoDB and Redis demo editors also suggest their own sample commands.

## Workspace and tab layout

Choose **New connection → Open demo** to start with a sample profile. Use the database panel icon or the close control in the **Database Explorer** pane. The Explorer and workspace have separate rounded panels. Drag the narrow seam between them to resize the Explorer. The pointer changes to a resize cursor at the seam. The Explorer width is bounded to leave space for the workspace, and long names shorten to fit. Double-click the seam or choose **Reset width** in the Explorer menu to restore the default. The panel keeps its width and selected item while you work. At narrow widths, opening an object or query returns you to the main workspace. Double-click or right-click a tab to open its actions. Close tabs individually, in groups, or to either side of the clicked tab. Pin a tab to keep it open when closing a group. **Copy Path or Reference** copies the on-disk path, object reference, or tab name. **Open In → Path Popup** displays the same reference. **Open in Terminal** opens the folder of an attached query file on macOS.

**Split Right** and **Split Down** add a second pane. A connection has one split. Both editors sit flush in the same rounded workspace with separate tab strips and a thin divider. Drag the divider between the panes to resize them, or double-click it to return to the default split. If both panes show the same tab, **Edit Here** transfers editing to that pane. **Split and Move** moves the tab to the second pane. **Join split panes** returns it to the main tab strip. **Open Tab in New Window** moves a data, view, or query tab into a separate window. **Dock Tab** returns it to the main window with the same contents.

Use **Configure Editor Tabs** to set tab title length, icons, close buttons, and pinned tab order. **Bookmarks** can mark and reopen data, query, and view tabs. Editor tab settings and bookmarks last for the current session.

Control–Tab and Control–Shift–Tab switch through the active connection's visible workspace tabs and wrap at the ends. They follow the displayed order, including pinned tabs and a tab moved to a split pane. The same commands are in **View → Next Tab** and **Previous Tab**.

## Keyboard shortcuts

| macOS shortcut | Action |
|---|---|
| F1 | Open or close Documentation |
| Command–Shift–I | Open or close SQL Assistant |
| Command–N | Open New Connection |
| Command–O | Open a local query file for the active connection |
| Shift–Command–S in the SQL editor | Export a copy of the current query to a new SQL file |
| Control–Command–F | Enter or exit full screen |
| Command–1 | Show or hide the Explorer |
| Command–Shift–1 | Reset Explorer width |
| Command–Shift–U | Toggle Query Files |
| Command–J | Toggle Database Output in the focused window |
| Shift–Escape in the Explorer | Hide the Explorer and move focus to the workspace |
| Escape in the Explorer | Move focus back to the workspace |
| Arrow keys, Home, End in the tree | Move between visible nodes. Left and Right collapse, expand, or move between a parent and child. |
| Shift–F10 or right-click | Open actions for the focused or clicked row |
| Command–Return in the query editor | Run the highlighted SQL or a MongoDB or Redis demo command |
| Control–Space in the query editor | Show local code suggestions |
| Command–W | Close the active workspace tab |
| Control–Tab / Control–Shift–Tab | Select the next or previous workspace tab |
| Command–F in results | Find text on the current page |
| Command–Option–T | Close other tabs |
| Command–K, then Command–W | Close all unpinned tabs in the main strip |
| Command–Backslash | Split right |
| Control–Command–Right | Split and move right |
| Shift–Command–Backslash | Split down |
| Control–Command–Down | Split and move down |
| Command–K, then O | Open the active tab in a new window |
| Option–Command–F12 | Show the tab path or reference |
| F11 | Add or remove a tab bookmark |
| Command–Shift–T | Reopen the last closed data tab |
| Command–R or Control–R in the Explorer | Refresh the selected connection's demo catalog and grids |
| F2 in the Explorer | Rename the selected item when renaming is available |
| Shift–Command–L in the Explorer | Open the selected item's connection query console (Shift–Control–L on Windows and Linux) |
| Shift–Command–J in the Explorer | Open the file picker for the selected item's connection (Shift–Control–J on Windows and Linux) |
| Command–P | Search for workspace files, folders, and database objects |
| Command–Z / Shift–Command–Z in the query editor | Undo / redo a text edit in the current query |
| Command–Z / Shift–Command–Z in **Query Files** | Undo / redo a move, copy, rename, or deletion for the connection |
| **Undo Delete** / **Redo Delete** in the **Query Files** root menu | Restore the last group moved to Trash or move the restored group back to Trash |
| Command–Z / Shift–Command–Z in the grid | Undo / redo a change to the focused offline demo table |

## Verify the native app

Run `make check` and `make test-bundle` from the project folder. `make test-preview` checks the offline browser preview. `tests/macos-ui.sh` is the optional WebKit diagnostic, and the native GPUI app needs its own desktop workflow check.

To check the startup window, quit DataStudio and open it again. Check that the desktop is visible around the app. Enter full screen with Control–Command–F, then press it again to restore the window.

To check SQL file editing, open a sample `.sql` from **Query Files** and replace its text. Press Command–Z twice and check that both presses leave the original file text in the editor. Press Shift–Command–Z to bring back the edit. Export the edit to a new file and compare both files on disk. Try importing a second file, cancel the unsaved-edits prompt, and check that the first file’s edits are still in the editor.

## WebKit preview

```sh
sh packaging/macos/build-app.sh --webkit --open
```

The optional WebKit preview builds to `target/macos/webkit/DataStudio.app`. Its bundled diagnostics still use `sh packaging/macos/build-app.sh --diagnostics`.

## WebKit preview implementation

- `src/macos/main.swift` owns the window, app menus, navigation restrictions, and local save sheet. AppKit and WebKit are supplied by macOS. [Apple WebKit file loading](https://developer.apple.com/documentation/webkit/wkwebview/loadfileurl(_:allowingreadaccessto:))
- `packaging/macos` builds with Swift optimization and packages the checked-in workbench into one local document. WebKit has file-read access to that document and uses an in-memory website data store. The document's content policy blocks network requests. [Apple nonpersistent data store](https://developer.apple.com/documentation/webkit/wkwebsitedatastore/nonpersistent())
- `prototype` owns the same UI, theme, fixtures, and local conversion rules used by the browser demo and macOS app. The grid retains its sticky header, schedules at most one pending redraw, and renders only the visible range and a few neighboring rows. It returns sample results after a short cancellable delay.
- The host accepts two messages from the bundled main frame. Save file validates the draft name and size before opening the native save sheet. Appearance accepts Dark, Light, or System and changes the app window only. Profiles, results, and reviews are in memory. All six engines use synthetic fixtures.

## WebKit preview verification

| Check | Result |
|---|---|
| Apple Silicon build | Optimized AppKit and WebKit app built and passed strict local signature verification. The bundle uses system frameworks and adds no UI package dependencies. |
| Bundled WebKit diagnostic | 82 checks passed, including the expandable explorer, single menu highlight, menu positioning and dismissal, tab focus, six engine profiles, connection validation, query cancellation, review protections, and offline-only content. |
| Large result grid | The 10,002-row demo reached the last row and rendered at most 19 data rows at once. The final packaged diagnostic measured an 18 ms p95 scroll interval across 60 frames on this Mac. This is one synthetic sample, rather than a live-database benchmark. |
| Source and packaging checks | 12 Node tests passed. JavaScript syntax, Swift formatting, Swift compiler warnings as errors, and package assembly checks passed. |

The optional external browser test is skipped in the Node suite. The full interaction scenario passed inside system WebKit. VoiceOver, Intel, Windows, and live database support remain outside this check.

Build the separate diagnostics app with `sh packaging/macos/build-app.sh --diagnostics` and open `target/macos/diagnostics/DataStudio UI Check.app` for the on-screen report. In a regular macOS terminal, `sh tests/macos-ui.sh` builds the same test app and prints JSON. The diagnostics script and test mode are absent from the normal WebKit preview bundle.
