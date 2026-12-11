# DataStudio — open-source desktop database client

DataStudio is a native database workbench for PostgreSQL, MySQL, Microsoft SQL Server, SQLite, MongoDB and Redis. Browse a schema, run a selected SQL query, or inspect a document or key from one desktop app built with Rust and GPUI.

## Download DataStudio 0.1.0 Preview 1

[![Download DataStudio for Windows x64 (ZIP)](docs/assets/downloads/windows.svg)](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.1.0-preview.1/DataStudio-0.1.0-candidate-windows-x64-51433bc717cc.zip)
[![Download DataStudio for Mac · Apple Silicon (ZIP)](docs/assets/downloads/mac-arm.svg)](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.1.0-preview.1/DataStudio-0.1.0-candidate-macos-arm64-51433bc717cc.zip)
[![Download DataStudio for Mac · Intel (ZIP)](docs/assets/downloads/mac-intel.svg)](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.1.0-preview.1/DataStudio-0.1.0-candidate-macos-x86_64-51433bc717cc.zip)
[![Download DataStudio for Ubuntu x64 (DEB)](docs/assets/downloads/ubuntu.svg)](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.1.0-preview.1/DataStudio-0.1.0-candidate-ubuntu-amd64-51433bc717cc.deb)

On a Mac, open **Apple menu → About This Mac**. Choose **Apple Silicon** if you see an Apple M-series chip, or **Intel** if you see an Intel processor. Both builds require macOS 15 or later. On Windows x64, extract the ZIP before launching the executable. On Ubuntu 24.04 x64, install the downloaded DEB with App Center.

These are preview builds for evaluation with sample data. The Mac apps use local signatures and have no Apple notarization. The Windows and Ubuntu packages have no publisher signature. Compare your download with the SHA-256 checksum on the release page. [Release notes and checksums](https://github.com/ThantThureinHtut/Database-Studio/releases/tag/v0.1.0-preview.1) · [All releases](https://github.com/ThantThureinHtut/Database-Studio/releases)

## Get started

1. **Try the sample workspace.** Choose **Try sample data** on the welcome screen. Expand a connection in Explorer, open a table, and switch between its data and structure. The sample workspace works offline.
2. **Open your own test database.** Choose **Open a SQLite file** to inspect an existing file. For a server, choose **Connect to a database**, select the engine, and enter its host, port and login. Use **Test Connection**, then **Connect**. For a private certificate authority, select its public CA certificate.
3. **Run your first read.** Open a table under **Database Objects** to see its columns. Open a query file, enter a supported query using that table’s name, highlight the statement, and click **Run**. Read the rows or error in **Database Output**.
4. **Work with the results.** Use **Find in this page** to locate a value or export the loaded results to CSV. Spreadsheet formula protection is enabled by default.

For example, if your SQLite test database has a table named `customers`, highlight and run this query to preview ten rows.

```sql
SELECT * FROM main.customers LIMIT 10;
```

## Features by database

| Database | What you can do in a live connection |
| --- | --- |
| PostgreSQL, MySQL and SQL Server | Browse schemas and tables, inspect columns and keys, preview rows, and run supported single-table reads with filtering and sorting. |
| SQLite | Open a local database read-only, inspect table structure and run supported read queries. On Windows, live reads require a supported local NTFS or ReFS volume. |
| MongoDB | Open collections and views, browse pages of documents, and apply supported document filters. |
| Redis | Open an exact key name to inspect its type, expiration and value preview. Production connections keep key names private. Local / Test also offers explicit prefix searches. |

**SQL editing and navigation.** Get local completion suggestions from the connected SQL schema, organize query files by connection, and use Quick Open to jump to a file, folder or database object. Split the workspace to keep a query and its data in view. [SQL editor and autocomplete](docs/native-ui.md#sql-autocomplete) · [Query files](docs/native-ui.md#query-files-and-folders)

**Schema changes and offline tools.** On supported Local / Test connections, review the target and SQL before creating a table or view. Use the offline workspace to try staged row edits, explore sample relationships, preview a query conversion or generate synthetic seed data. [Reviewed creation](docs/native-ui.md#create-a-table-or-view-in-a-live-database) · [Query conversion](docs/dialect-workflow.md) · [Seed Studio](docs/seeding.md)

**Connection security.** Network drivers verify TLS certificates. Login credentials stay in memory for the connected session. Production profiles enforce read-only app operations. Use a database account with only the permissions it needs, and review the release limits before connecting company data. [Security guide](docs/safety.md) · [Database security tests](docs/database-security-tests.md) · [Production readiness](docs/production-readiness.md)

## Keyboard shortcuts

| Action | macOS | Windows and Linux |
| --- | --- | --- |
| New connection | Command + N | Ctrl + N |
| Open a query file | Command + O | Ctrl + O |
| Quick Open | Command + P | Ctrl + P |
| Show or hide Explorer | Command + 1 | Ctrl + 1 |
| Run the highlighted query | Command + Return | Ctrl + Enter |
| Show completions in the editor | Control + Space | Ctrl + Space |
| Find text on the current results page | Command + F | Ctrl + F |
| Next workspace tab | Control + Tab | Ctrl + Tab |
| Close the active tab | Command + W | Ctrl + W |

See the [desktop user guide](docs/native-ui.md) for more workflows and the [full shortcut reference](docs/native-ui.md#keyboard-shortcuts) for additional commands.

## Build and contribute

Use the Rust toolchain pinned in this repository. On macOS 15 or later with full Xcode installed, run `make run` to build and launch the app. Run `make check` for formatting, Clippy and Rust tests. [Platform build requirements](docs/native-release.md) · [Project guide](docs/project-guide.md) · [Contribution rules](AGENTS.md)

## License

DataStudio’s original code is available under the [MIT License](LICENSE) for personal and commercial use. Keep the copyright and license notice when redistributing it. Bundled fonts, icons, database marks and dependencies retain their own terms. [Database marks and attribution](assets/database-logos/NOTICE.md)
