# DataStudio on macOS

DataStudio uses GPUI and Rust for the native workbench. The app offers six offline sample profiles, an Explorer, data and query tabs, and preview tools for structure, row changes, relationships, conversion and seeding. The interface uses the system font, Lucide icons, and System, Light and Dark appearance. Query contents, table text, schema identifiers and SQL, and relationship tables use bundled JetBrains Mono. The editor colors SQL, MongoDB JSON, and Redis commands and keys.

## Check for app updates

DataStudio checks GitHub shortly after opening and every six hours while it stays open. The toolbar’s download icon also checks on demand. When a newer compatible release is available, choose a package to download in your browser or select **Later**. Open **Update available** in the toolbar to return to the choices. Windows offers Setup or Portable. Linux offers AppImage or Ubuntu DEB. macOS offers the DMG for the running app’s architecture.

The check sends the app version to GitHub along with normal network request metadata. It uses public release metadata and keeps database details out of the request. Set `DATASTUDIO_CHECK_UPDATES=0` in the launch environment to turn off scheduled checks. The toolbar still supports checks on demand. Verify the downloaded package using the release checksums and follow your operating system’s installation steps. [DataStudio releases](https://github.com/ThantThureinHtut/Database-Studio/releases)

## Connect to a real database

Start with **Connect to a database** for a server, **Open a SQLite file** for an existing local file, or **Try sample data** for the offline demo. You can also use **New connection → Live** from any workspace. Select your engine and enter a profile name. For a server, enter its host, port, database where applicable, and login.

Click **Test Connection** to open a temporary connection and check basic catalog access before saving. It leaves the connection form open. For Redis it checks connectivity without reading any keys. Use **Cancel test** to stop waiting. Changes to the settings or password clear the result. Error messages point to the host and port, TLS certificate, database name, login, or permissions when the server reports a specific cause. Some drivers return a general error when they cannot identify the stage. A passing check does not guarantee access to every object.

Click **Connect** to save the profile and load the catalog. Available tables, views, and other objects appear under **Database Objects**. PostgreSQL, MySQL, and SQL Server also show **Server Objects**. The account’s permissions determine which entries appear. **Query Files** remains available for local scripts.

Network connections verify the server’s hostname and certificate. For a server with a private CA, choose its public CA certificate in the connection dialog. MongoDB currently uses a single host and authenticates against its admin database. Redis currently uses logical database 0. Use a read-only account. [MySQL TLS](https://dev.mysql.com/doc/refman/8.4/en/connection-options.html#option_general_ssl-mode) · [PostgreSQL TLS](https://www.postgresql.org/docs/current/libpq-ssl.html) · [MongoDB TLS](https://www.mongodb.com/docs/drivers/rust/current/security/tls/) · [Redis TLS](https://redis.io/docs/latest/operate/oss_and_stack/management/security/encryption/)

Use **Quick Open → Database** to find and select objects. Click **Refresh** after a change made outside DataStudio. The app keeps credentials in memory for the connected session and clears them when you disconnect or quit. Profiles reopen read-only and disconnected.

## Browse a live SQLite database

Choose **Open a SQLite file**, pick an existing database file, keep **Read only**, and click **Connect**. In **Database Objects → main**, open a table or view with a double-click or **Return**. The object tab shows **Data** and **Structure**. Data loads up to 256 rows. Structure shows column names, declared types, whether columns allow NULL, primary key order, and defaults. Use **Refresh** in the object tab to load a new snapshot.

Open a query file, highlight one supported `SELECT`, and press **Command–Return** or click **Run**. **Database Output** shows the returned rows or an error. Run requires highlighted SQL. The read adapter opens the file read-only, authorizes one statement, limits the result and query time, and supports **Stop**. Live reads stay out of saved query history. Use **Reviewed CREATE** separately in a Local / Test session to enable reviewed table and view creation through the same Run button.

## Browse a live PostgreSQL, MySQL, or SQL Server database

Connect in **Live → Read only** with a database account that has only the read and metadata permissions it needs. In **Database Objects**, double-click a table or use **Return**. **Data** shows a bounded read-only preview of a supported local base table. **Structure** shows columns, types, nullable fields, primary key order, and defaults where the server exposes them. Views open in **Structure**. The server read path limits previews to 256 rows and can shorten large text or binary values.

Highlight one `SELECT` over one table, then click the same **Run** button or press **Command–Return**. Use `*` or column names, an optional comparison against one number or text value, and optional single-column sorting. PostgreSQL and MySQL accept `LIMIT`, and SQL Server accepts `TOP`. This read workflow requires a supported local table and column types. Joins, functions, writes, external tables, and multi-statement selections require a different workflow. A read uses a dedicated connection with verified TLS. **Stop** closes out the app-side read. The server may need time to stop work and release locks.

## Browse MongoDB documents

Open a live MongoDB collection or view in **Database Objects** with a double-click or **Return**. The tab shows up to 20 documents per page in Extended JSON. Click **Next** or **Previous** to page, or **Refresh** to reload the current page. Large documents show a placeholder when they exceed the preview size.

Use **Filter (JSON)** with a field and value, such as `{"status":"ready"}`. You can combine up to 12 fields, use dotted field paths, and enter text, numbers, booleans, or null. Clear the field and apply to see all documents. Pagination sorts by `_id`. Page contents can shift while data changes or if a view has no unique `_id`. [MongoDB find](https://www.mongodb.com/docs/drivers/rust/current/crud/query/retrieve/) · [MongoDB equality](https://www.mongodb.com/docs/manual/reference/operator/query/eq/)

## Browse Redis keys

Connecting, testing and refreshing a Redis profile leave key names private. In **Production**, choose **Open key…**, enter the **Exact key name**, then click **Open key** or press **Return**. The server checks the permissions of the signed-in account. Characters such as `*` are part of the name.

In **Local / Test**, choose **Browse keys**. Enter a literal **Key prefix** and use **Search keys** or **Return**. An empty prefix requests all names in database 0. Each batch shows matching names. Use **Scan more** when available. A batch may be empty while the scan has more keys to check, and keys can change during a scan. [Redis SCAN](https://redis.io/docs/latest/commands/scan/)

Select a key to see its type, expiration when read, and a bounded value preview. String previews read up to the first 1,024 bytes. Lists, hashes, sets, sorted sets, and streams show a sample. Use **Refresh key** for the latest value and expiration, or search again if a key has expired. [Redis PTTL](https://redis.io/docs/latest/commands/pttl/)

## Create a table or view in a live database

1. Open a live connection in **Local / Test** mode and choose **Reviewed CREATE**. This setting applies only to the current connection session. Production connections are read-only.
2. To use the structure editor, choose **Create table…** in the catalog or **New → Create table…** from the connection, Database Objects, or a schema or Tables folder. Enter the table name and columns, then choose **Review create**.
3. To use a query file, select one supported `CREATE TABLE` or simple `CREATE VIEW` statement and click **Run**. Use **Command–A** or **Ctrl–A** if the whole file contains one supported statement.
4. Check the target and SQL in the review, then click **Create**. After the database confirms success, Explorer refreshes and selects the new object in **Database Objects → schema → Tables** or **Views**. If its visibility is restricted or the catalog is limited, DataStudio reports that separately.

A SQL Server file can hold both statements. Run the table statement first, then select and run the view statement on its own.

The structure workflow is available for SQLite, PostgreSQL, MySQL, and SQL Server. The allowed table form uses supported built-in column types, nullability, and a primary key. View statements support a simple column projection. PostgreSQL requires version 15 or later for view creation, and MySQL table creation requires MySQL 8 with InnoDB. Database-side permissions and DDL triggers still apply. An uncertain result triggers a catalog read, and further creation requires an explicit reconnect. [PostgreSQL CREATE VIEW](https://www.postgresql.org/docs/current/sql-createview.html) · [MySQL atomic DDL](https://dev.mysql.com/doc/refman/8.4/en/atomic-ddl.html)

If the selected SQLite database file is replaced, reconnect and review the creation again. The reviewed operation checks the connected file before writing and again before commit.

**Database Objects** and **Server Objects** follow the database catalog. They stay in their standard locations. Drag, cut, and paste work only within **Query Files**.

## Build and open

```sh
sh packaging/macos/build-app.sh --open
```

The native build targets macOS 15 or later and uses full Xcode and the Rust version in `rust-toolchain.toml`. It signs `target/macos/DataStudio.app` for local use. Use `make app-intel` for a separate Intel build after installing the Intel Rust target. [Build troubleshooting](gpui-troubleshooting.md) · [Release gates](native-release.md)

The Finder and Dock icon comes from [DataStudio.svg](../packaging/macos/DataStudio.svg). After editing the SVG, run this from the project folder to regenerate the Mac icon file, then run `make app` and `make test-bundle`.

```sh
swift packaging/macos/draw-icon.swift packaging/macos/DataStudio.svg packaging/macos/DataStudio.icns
```

## Window, appearance, and alerts

The workbench opens in a centered, resizable window. It starts at 1,120 × 720 points when there is room and uses at most 90% of the available width and height so some desktop stays visible on smaller displays. The top bar holds the database panel icon, **New connection**, and appearance. Use the green window button or **View → Toggle Full Screen** to enter or leave full screen.

DataStudio starts in Dark appearance with pure white main text. The editor uses deep charcoal (`#141414`), the Explorer uses dark gray (`#1a1a1a`), and the title bar uses `#202020`. Selections, primary actions, and keyboard focus use saturated blue. In both appearances, **Run** is green, active **Stop** is vivid red, and idle **Stop** is gray. Error text and destructive actions use the shared red palette. Choose Light or System from the appearance menu.

In-app toasts appear at the top right. The severity label and icon mark information in blue, success in green, warnings in amber, and errors in red. Error messages also use red text. Cards fade in and out in place and respect the system Reduce Motion setting. Use the visible close button to dismiss a toast. Temporary toasts stay open while you hover or focus them.

## Explorer groups

The database tree uses 24-pixel rows and a 19-pixel indent per level. Spacing and chevrons show the hierarchy without vertical guide lines. The Explorer renders its original SVGs at 17 pixels in 18-pixel slots. On the 16-unit SVG canvas, folder and badge outlines use a 0.875-unit stroke. Each folder badge reuses its own outline to cut a one-unit gap from the folder behind it. The gap follows the database curves, the server's rounded trays, the folded query document, or the rounded filegroup grid. Database Objects, Server Objects, and Query Files use the same blue badge color. Selected rows in Dark use a brighter tint for contrast. Click a row to select it or use the arrow keys to move focus. The connection picker and tree use database logos where the brand guidelines permit them. [Database artwork notices](../assets/database-logos/NOTICE.md)

DataStudio adds **Database Objects** and **Query Files** to each connection profile automatically. PostgreSQL, MySQL, and SQL Server also get **Server Objects**. These are Explorer groups. Their appearance requires no database writes or additional folders on disk.

| Engine | Explorer groups |
| --- | --- |
| PostgreSQL | Tables, views, materialized views, routines, sequences, and types under the selected schema. Extensions at the database level. Users and roles, and tablespaces under Server Objects. |
| MySQL | Tables, views, routines, triggers, and events under the database. Users and roles under Server Objects. |
| SQL Server | Tables, views, routines, sequences, and types under the selected schema. Assemblies, filegroups, and database principals at the database level. Collations, linked servers, and server principals under Server Objects. |
| SQLite | Tables, views, indexes, and triggers under `main`. |
| MongoDB | Collections and views under the database. |
| Redis | Keys under the sample logical database. |

The offline workspace shows sample objects and uses zero counts for empty groups. The old `customer_summary` demo view has been removed. New demo tables appear under **Tables**. **Query Files** shows local queries and their folders.

Double-click a connection or folder to expand or collapse it. The chevron and Return on a focused folder also toggle it. Double-click a table or query file to open its tab. Right-click, press Shift–F10, or use the row’s three-dot button to open the actions menu.

## Query files and folders

Open the **Query Files** menu or the menu next to one of its folders. Choose **New Query File…** or **New Folder…**, then enter a name. DataStudio adds the file extension for the connection if you leave it out. Use a folder’s own menu to create a file or another folder inside it. The same name can be used in different folders. A name already used in the selected folder is protected from overwrite.

Files and folders in the connection’s `queries` directory appear in Explorer. Expand folders and double-click a file to open its tab. **File → Open Query File**, **Import SQL File…**, or the folder icon can also open an existing file in its own tab. Existing files keep their disk paths and appear in Explorer again after restart. Each tab has its own edit history, save status, and query output. **Save** and Command–S update the file in the focused query tab. Closing a dirty tab asks what to do with that tab’s changes. **Save Changes** on quit saves all dirty query tabs.

## Quick Open

Press **Command–P** (Control–P on Windows and Linux) or choose **File → Quick Open…** to search across your DataStudio connections. Quick Open refreshes each connection’s **Query Files** folder in the background. It includes files in collapsed folders, imported files that are still on disk, and listed query consoles such as an unsaved `query.sql`. Type part of a name, its initials, or part of its path. Matching letters are highlighted.

Choose **All items**, **Files**, **Folders**, or **Database** to filter results without clearing what you typed. **Database** searches the Explorer catalog for connections, databases, schemas, tables, collections, keyspaces, catalog folders, and supported server objects, including collapsed groups. Try `customers` or `public.customers`. The desktop app uses its offline catalog for these results. Drag the **Quick Open** header to move it within the app window. It reopens at that position during the same session. Click **Reset position** to put it back near the top center without clearing your search.

Use **Up** and **Down** to change the selection, then press **Return** or click a result. Query files and consoles open in the editor. Tables, collections, and keyspaces open in their usual data tabs. Quick Open selects the matching item in Explorer and expands its parent folders. Choosing a folder, database, or schema also opens that branch in Explorer. Press **Escape**, click **Esc**, or click outside the popup to close it and return to where you were.

## File safety and recovery

Query files must be UTF-8 and at most 1 MiB. The connection engine determines the supported extensions. SQL connections use `.sql`, MongoDB uses `.json`, and Redis uses `.txt` or `.redis`. Refresh the Explorer to find changes made outside DataStudio.

If a saved query link cannot be opened, the tab shows the reason and the saved location. Missing filenames appear muted and crossed out in tabs and Explorer. Refresh Explorer to check for files moved or restored outside DataStudio. Use **Retry** after restoring access, or use **Open Another File…** to choose a file from disk and open it in its own tab.

Use the **···** menu or **F2** on a query file or folder to rename it. Saving an open query after a rename writes to the new path. Renaming its parent folder also updates the paths of any open files inside. The editor keeps your unsaved text. In macOS, **Delete Query File…** and **Delete Folder…** ask for confirmation and then move the item to Finder Trash. Deleting a folder moves its contents too. Save or close affected query tabs if they have unsaved edits.

In **Query Files**, click the first row and then Shift-click an end row. DataStudio selects both ends and all visible files and folders between them. The row’s indentation is clickable too. Command-click (Control-click on Windows and Linux) adds or removes one item at a time. A plain click on a folder arrow opens or closes the folder and keeps the other selected rows. Collapsing a folder removes its hidden children from the selection. Shift–Up/Down extends the range by keyboard. Command–A (Control–A) selects all visible query files and folders in the focused connection, including imported links. Rename works on one selected item. On macOS, press **Command–Backspace** or right-click a selection and choose **Move … Items to Trash…**. Review the paths, then choose **Move to Trash**. A folder includes all its contents, even when collapsed. A selected child inside a selected folder is counted once with its folder. Cancel keeps every item in place.

From an open query file’s tab menu, choose **Locate in Explorer** to open its parent folders and select the file in DataStudio.

For a connection with a workspace folder, drag a selected item onto a folder under the same connection, or drop the group on **Query Files** to move it to the top level. A selected folder moves with everything inside it. A folder highlights when it can accept the drop and opens after the move. Open query tabs keep their edits and **Save** uses each file’s new path. Existing names are protected. If a filesystem error interrupts the move after it starts, DataStudio reports how many items moved and keeps their tabs linked to the correct paths.

On macOS, **Show in Finder** in the file or folder menu selects the item on disk. Query tabs with a saved file also offer it under **Open In**.

Use **Command–C** to copy the selected query files and folders or **Command–X** to cut them. Select a folder or the **Query Files** root in the same connection, then press **Command–V**. Pasting on a query file uses its parent folder. You can also use **Copy**, **Cut**, and **Paste** in the Explorer menu. Use Control in place of Command on Windows and Linux. Copy uses the saved contents on disk, including the query files and subfolders shown inside a selected folder. Copying into the original folder adds a number to the copy’s name. Cut moves the files when you paste and keeps unsaved edits in open tabs.

With a **Query Files** row focused, press **Command–Z** to undo the last move, copy, rename, or deletion for that connection and **Shift–Command–Z** to redo it. The Explorer menu also shows the available Undo and Redo actions. Each group is one step. DataStudio saves recent Undo and Redo steps with the connection and restores them when you reopen the app. Open query tabs keep their edits through moves and renames, including Undo and Redo. **Save** uses the file’s current location. On macOS, Undo Copy moves the copies to Trash. Redo can restore them after a restart as long as they are still in Trash. Save any unsaved edits in the copies before undoing the copy. **Undo Delete** restores the whole reviewed group to its original locations in one step, including imported files. If an original name is taken, Undo stops before replacing it. **Redo Delete** moves the restored group to Trash again. Redo Delete stops for the whole group if a restored file has been edited or a folder has gained or lost contents. A file linked in another connection stays listed there, marked missing while it is in Trash. If a folder is too large to track safely, it can still be restored but must be deleted again from Explorer.

Use **File → Export SQL File** or the export icon next to Save to write a separate copy of the current editor text, including unsaved edits. Choose a new filename. DataStudio adds `.sql` if you leave out the extension. Use **Save** to update the file linked to the tab. Both import and export operate on local files.

When you create a connection, **Workspace folder → Choose folder…** lets you choose a location on your disk. DataStudio creates a folder named after the connection inside that location. The default on macOS is `~/Library/Application Support/DataStudio/Connections`. Each connection folder contains `connection.json` for its settings, file links, and demo table state, plus a `queries` folder. A small app index remembers where to find the connections.

The first **Save** for a new query creates the file in that connection’s `queries` folder. If the name is taken, DataStudio adds a number. Later saves update the same file. **Save Changes** when closing a tab or quitting uses the same location. Explicitly opened files and files already linked to older connections keep their original paths. For an older connection, set a workspace location from **Connection settings** before saving a new query, or let its first new query use the default.

DataStudio remembers connections, linked queries, and relational demo tables across restarts. Double-click a restored file under **Query Files** to load its current contents from disk. If a connection folder is unavailable, reconnect its drive and restart the app. Query text stays in the query file. Sample usernames are kept out of connection files.

To remove a linked SQL file, right-click it under **Query Files** and choose **Delete Query File**. The confirmation appears in place, shows the filename and path, and gives Cancel initial keyboard focus. Save or close affected query tabs with unsaved edits before moving the file to Trash. On macOS, the file moves to Trash. Its query tab closes and its Explorer link stays removed after restart.

On macOS, right-click the connection's empty **Query Files** folder and choose **Undo Delete** to restore an older SQL deletion that was recorded before the shared Explorer history. DataStudio remembers this action across restarts. If macOS restricts access, DataStudio shows the file in Finder. Choose **Put Back** there and DataStudio relinks the file. If a file already uses the original path, it stays in place and the deleted file stays in Trash.

After undoing a deletion, **Redo Delete** moves the restored SQL file back to Trash. It remains available after restarting DataStudio. Redo applies only to the restored version of the file. A changed file or unsaved editor changes stop the redo.

Use an Explorer item's menu or F2 to rename the demo database, a table, or a query. Database renames update the demo endpoint. A query with an attached file is renamed in its current folder, and the tree and tab update after the move. If the name is already taken, both files are kept. Save or press Command–S to write edits back to the attached file. Use **Reload from Disk…** to read changes made outside the app.

## Design tables and handle unsaved edits

In a writable relational demo, use **New → Create table** in Explorer. The table designer fills the available width of the editor. The **Table name** field above the grid shows **Enter the table name** when empty. The first column is the required row ID. Click the name or data type cell in the row marked **+** to start another column. Entering a name fills in the default data type, and another blank row appears while there is room. Saving includes the columns you started and skips the untouched **+** row. Each started row needs a name and a supported type.

After typing a column name, press Enter or Tab to open that row's data type picker. You can also open it with the arrow in the data type cell. The current type has a check mark. Type to filter or use Up and Down to move through the list. Press Enter or Tab to select the highlighted type and jump to the next blank column name. From that blank name, press Shift+Tab to reopen the previous row's picker. You can also click a type and then press Tab to jump. When there is no blank column below, focus moves to the next control. Press Escape, click outside, or click the arrow again to close the list. Choose **Save table** or press Command–S. The table opens and appears in Explorer.

On a writable offline table, choose **Structure → Edit columns** to see the existing columns and add more in the **+** row. Edit a column name, data type, or **Allow nulls** in the grid. The row ID keeps its type and required setting. New columns allow nulls. Choose **Review changes**, check the additions and edits, then choose **Apply columns**. Existing values must already fit any new type or null setting. DataStudio keeps those values as entered and saves all column changes in one undo step. Use Command–Z with the Data grid focused to undo the changes.

Close a table design from its tab’s **×**. Closing a tab with an edited table design, a changed query, or an unfinished cell edit asks whether to save. **Don’t Save** discards the changes on that tab, and **Cancel** keeps the tab open. The tab closes after the save succeeds.

Close the main window or choose **DataStudio → Quit DataStudio** to quit. If a query file or table edit has unsaved changes, **Cancel** keeps DataStudio open and **Save Changes** works through the pending edits across connections. Table designs show their proposed changes for approval. If you cancel a save or a save fails, DataStudio stays open with the remaining edits. Once the saves succeed, the app and its windows close.

## Run selected queries

A blue dot beside a query name in the tab and Explorer means the file has unsaved changes. A red dot marks a syntax issue detected locally or an error from running the current query. Both dots can appear together. The live check uses the bundled grammars for SQL and MongoDB JSON files up to 32 KiB. Redis errors appear after running the query.

The focused query caret fades out and in. It stays steady during typing, after a period of inactivity, and when macOS Reduce Motion is enabled.

In a SQL editor, highlight the statements you want to run. Click the green **Run** button, choose **Query → Run**, or press **Command–Enter** (Control–Enter on Windows and Linux). With no selection, the toolbar button is disabled and the shortcut does nothing. To run the entire editor, press **Command–A** (Control–A on Windows and Linux), then **Run**.

You can select up to 16 statements in 4 KiB of SQL. Only semicolons outside strings, quoted identifiers, and comments separate statements. DataStudio checks every selected statement before executing the batch. If the demo denies any statement, execution stops before the batch starts. Use the **Statement** menu in Database Output to switch result grids after a successful run. MongoDB and Redis use their single-command workflow.

## Database Output and Query History

Running a query opens **Database Output** below the Explorer and editors. It shows the query's rows or the full error message in one panel. A failed query also shows a short alert in its editor. Use **Show details** to focus the output, or use **Copy query error** in the output header. **Output** in the status bar hides or reopens the current result. Query file save status stays in the status bar.

Click the **Query History** clock between **Copy query** and **Convert query** in the query toolbar, or choose **Query History** from a connection’s menu. The list shows the latest completed demo reads for that connection and its current engine. Search the query text, then click a row or use **Up** and **Down** from the search field and press **Return**. The query opens in **Query from History**. Opening a query leaves the original editor and its draft intact. You can edit the reopened query, run it, or save it as a query file. Save or close an edited history tab before reopening another entry for the same connection.

Query History keeps up to 40 completed statements per connection in local workspace storage. Each completed batch contributes its individual statements. History stores the approved replay text with comments removed. Failed and canceled runs and result rows stay outside history.

Click **Copy** beside a history entry to put its full query text on the clipboard while Query History stays open. Use the trash button to delete that entry. **Clear History** asks you to confirm the connection name and total entry count before clearing that connection’s history across all engines, including entries hidden by a search.

Drag the top edge of **Database Output** up or down to resize it. Double-click the edge to reset the height. The panel keeps its chosen height for the connection while you switch between results and errors or hide and reopen it.

The output header shows the query source and elapsed time. Use the source menu to view current output from another connection, or use **Go to query** to return to its editor. The output options let you dock the panel at the bottom, left, or right, reset its size, or remove its footer button. If the window is narrow, the panel docks at the bottom. Command–J toggles the panel on macOS. The message toolbar offers **Soft wrap**, **Scroll to end**, **Print output** on macOS, and **Clear output**. Option–Z toggles wrapping with output focused.

The editor footer shows the connection, tab, caret position, selection size, line endings, UTF-8, and indent width. Query errors use white text in the red editor alert and strong red text in Database Output.

In a query editor, **Edit → Find…** and **Replace…** search the active draft. Command–F opens Find. Enter moves to the next match and Escape returns to the editor. **File → Save Query File** saves the focused draft. Use **File → Reload from Disk…** or the query tab's right-click menu after an external edit. Cancel keeps any unsaved edits, and **Discard and Reload** loads the reviewed version from disk. If the file is missing, unreadable, or changes again during confirmation, the editor keeps its text. Reload reads the file without saving to it.

## Browse and export results

In a result grid, click a row number to select a whole row or **#** to select the current page. Shift-click a column header or use its **Select Column** menu action to select the column on this page. Shift-click another row number or column header to extend the selection. Command–A (Control–A) selects the page with the results focused. **Copy with Headers** includes the selected column names in the same tab-separated format as regular Copy. The existing clipboard size limit applies to both.

Click a column header to sort the whole tabular result and return to the first page. Click it again for descending order, and a third time to restore the original order. You can also focus a header with Tab and press Enter or Space. A header arrow shows the active direction. Sorting is local to the grid. It uses the rows from the completed query and respects its row limit. Numeric columns sort by value, Boolean columns group equivalent values, text sorts without regard to case, and NULL values stay last. Timestamp columns use their displayed text. In a table grid, edits and Undo still apply to the original record, even if the edit changes where that row appears in the sort.

In the query results toolbar, choose **Export CSV…**. **Current page** exports every row on the page shown in the dialog. **All results** exports every row from the completed run, including rows on later pages. Select **Choose File…** and enter a new filename. Both options include the column headers and follow the active sort order. NULL and empty text appear as empty fields. Export uses the original cell values, including long text, and respects the query’s row limit. It does not rerun the query or overwrite an existing file.

**Protect formula-like text** is on by default. It adds a leading apostrophe to text that could be read as a spreadsheet formula, while keeping ordinary numbers unchanged. Turn it off when you need the exact text for another system. Spreadsheet apps can interpret CSV differently. Use the **× Cancel CSV Export** button in the results toolbar to stop a write before the file is published.

Click the search icon on a results toolbar or press Command–F (Control–F) with the results focused. **Find in this page** matches text regardless of letter case, including full cell values, even when the display shortens them. Enter and Shift–Enter move through matches. Changing pages repeats the search on the new page. Escape closes Find and returns focus to the results.

## Edit offline table data

In a writable offline table or its editable view, use **Add row** beside the grid or **Edit row** from the row menu. The form opens over the table and applies the change when you save. **Delete row** shows the target and row ID. Choose **Delete** to remove it. The editable SQL Server view uses the same row store as its backing table.

Double-click a cell and press Return to save, or paste a value into a selected editable cell. Escape cancels the cell editor. Each row change is one undo step and is saved locally across restarts. Use Command–Z and Shift–Command–Z with the grid focused. A new edit after Undo clears that table’s redo steps. **Table history → Restore starting point** opens a confirmation for returning to the initial demo data and columns.

Row drafts from older versions are available under **Table history → Saved row changes**. Previously saved drafts on a row must be resolved before saving or deleting that row. The **Remove saved drafts** menu item opens a confirmation. Saved drafts are excluded from the committed grid and are applied only through their existing recovery review.

Tooltips appear on a few controls where a name, shortcut, or extra detail helps. Rest the pointer on one for about a second to see the hint.

## SQL autocomplete

In a live SQLite, PostgreSQL, MySQL, or SQL Server editor, type after `FROM` or `JOIN` to find schemas, tables, and views. When the statement names a table, type a column name or use an alias followed by a dot to see matching columns. DataStudio uses the connected profile's visible catalog and refreshes the metadata when you refresh Explorer. Metadata is bounded, and columns may take a moment to appear on a new connection. The editor reads the stored schema snapshot while you type.

Use **Query → Show Completions** or press **Control–Space** to open suggestions. Use Up or Down to move through them, Return or a click to insert, and Escape to dismiss. Names use the database engine’s identifier quoting. In a demo SQL query, `SE` suggests `SELECT` and the sample query snippet. The MongoDB and Redis demo editors also suggest their own sample commands.

## Workspace and tab layout

Choose **New connection → Open demo workspace** to start with a sample profile. Use the database panel icon or the close control in the **Databases** pane. The Explorer and workspace have separate rounded panels. Drag the narrow seam between them to resize the Explorer. The pointer changes to a resize cursor at the seam. The Explorer width is bounded to leave space for the workspace, and long names shorten to fit. Double-click the seam or choose **Reset width** in the Explorer menu to restore the default. The panel keeps its width and selected item while you work. At narrow widths, opening an object or query returns you to the main workspace. Double-click or right-click a tab to open its actions. Close tabs individually, in groups, or to either side of the clicked tab. Pin a tab to keep it open when closing a group. **Copy Path or Reference** copies the on-disk path, object reference, or tab name. **Open In → Path Popup** displays the same reference. **Open in Terminal** opens the folder of an attached query file on macOS.

**Split Right** and **Split Down** add a second pane. A connection has one split. Both editors sit flush in the same rounded workspace with separate tab strips and a thin divider. Drag the divider between the panes to resize them, or double-click it to return to the default split. If both panes show the same tab, **Edit Here** transfers editing to that pane. **Split and Move** moves the tab to the second pane. **Join split panes** returns it to the main tab strip. **Open Tab in New Window** moves a data, view, or query tab into a separate window. **Dock Tab** returns it to the main window with the same contents.

Use **Configure Editor Tabs** to set tab title length, icons, close buttons, and pinned tab order. **Bookmarks** can mark and reopen data, query, and view tabs. Editor tab settings and bookmarks last for the current session.

Control–Tab and Control–Shift–Tab switch through the active connection's visible workspace tabs and wrap at the ends. They follow the displayed order, including pinned tabs and a tab moved to a split pane. The same commands are in **View → Next Tab** and **Previous Tab**.

## Keyboard shortcuts

| macOS shortcut | Action |
|---|---|
| Command–N | Open New Connection |
| Command–O | Open a local query file for the active connection |
| Shift–Command–S in the SQL editor | Export a copy of the current query to a new SQL file |
| Control–Command–F | Enter or exit full screen |
| Command–1 | Show or hide the Explorer |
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
