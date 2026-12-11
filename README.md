<p align="center"><img src="packaging/macos/DataStudio.svg" width="72" height="72" alt=""></p>

<h1 align="center">DataStudio</h1>

<p align="center">An open-source desktop database client for PostgreSQL, MySQL, SQL Server, SQLite, MongoDB and Redis.</p>

<p align="center"><a href="#download">Download</a> · <a href="#why-choose-datastudio">Why DataStudio?</a> · <a href="#get-started">Quick start</a> · <a href="docs/native-ui.md">User guide</a> · <a href="CONTRIBUTING.md">Contribute</a></p>

![DataStudio on macOS opening the offline sample workspace, running a selected SQL query and displaying the customer rows](docs/assets/screenshots/sample-workflow.gif)

[Follow the steps](#get-started) · [View the results as a still image](docs/assets/screenshots/results.png)

## Download

**0.1.0 Preview 1** · [Browse all releases](https://github.com/ThantThureinHtut/Database-Studio/releases)

| Platform | Download | How to open |
| --- | --- | --- |
| macOS 15+, Apple Silicon (M-series) | [Download .dmg](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.1.0-preview.1/DataStudio-0.1.0-preview.1-macos-arm64.dmg) | Open the disk image and drag DataStudio to Applications. |
| macOS 15+, Intel | [Download .dmg](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.1.0-preview.1/DataStudio-0.1.0-preview.1-macos-x86_64.dmg) | Check **About This Mac** for an Intel processor, then drag the app to Applications. |
| Windows 11 x64 | [Windows Setup .exe](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.1.0-preview.1/DataStudio-0.1.0-preview.1-windows-x64-setup.exe) | Install for your account and launch from the Start menu. |
| Windows 11 x64 | [Portable .exe](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.1.0-preview.1/DataStudio-0.1.0-preview.1-windows-x64.exe) | Run directly without installing. |
| Ubuntu 24.04 x64 | [Download .deb](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.1.0-preview.1/DataStudio-0.1.0-candidate-ubuntu-amd64-51433bc717cc.deb) | Open the package in App Center to install it. |
| Other compatible Linux distros, x86-64 | [Download .AppImage](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.1.0-preview.1/DataStudio-0.1.0-preview.1-linux-x86_64.AppImage) | Mark the file executable, then open it. |

[Release notes and ZIP archives](https://github.com/ThantThureinHtut/Database-Studio/releases/tag/v0.1.0-preview.1) · [Windows Setup checksum](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.1.0-preview.1/SHA256SUMS-Windows-Setup) · [DMG and portable EXE checksums](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.1.0-preview.1/SHA256SUMS-native) · [AppImage checksum](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.1.0-preview.1/SHA256SUMS-AppImage) · [DEB and ZIP checksums](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.1.0-preview.1/SHA256SUMS)

These preview builds are intended for evaluation with sample data. The Mac builds are locally signed and lack Apple notarization. The Windows and Linux downloads lack a publisher signature.

### Install or uninstall on Windows

Open **Windows Setup** and follow the wizard. It installs for your Windows account and adds **DataStudio** to the Start menu. To remove it, go to **Settings → Apps → Installed apps → DataStudio → Uninstall**. Your saved workspace stays in your user data folder. Choose **Portable .exe** if you want to run DataStudio without an installer.

### Run the Linux AppImage

The AppImage uses your system’s desktop graphics libraries and Vulkan driver. It requires glibc 2.39 or later. Run these commands in the folder containing the download.

```bash
chmod +x DataStudio-0.1.0-preview.1-linux-x86_64.AppImage
./DataStudio-0.1.0-preview.1-linux-x86_64.AppImage
```

If FUSE is unavailable, add `--appimage-extract-and-run` to the second command. [AppImage launch guide](https://docs.appimage.org/user-guide/run-appimages.html)

## Why choose DataStudio?

- **Inspect several databases in one place.** Use the same Explorer to check a local SQLite table, browse MongoDB documents or look up a known Redis key. Production Redis connections let you inspect a permitted key without listing other key names.
- **Try the workflow before sharing credentials.** The offline workspace includes tables, query files and sample records. You can run the example below without setting up a server or entering a database password.
- **Keep the desktop install small.** On Apple Silicon, the DataStudio Preview 1 app bundle contained **55.7 MB** of files. On the same Mac, the installed DataGrip 2026.3.1 bundle contained **3.45 GB**, including its bundled runtime. DataGrip also offers SQL inspections and refactoring for teams that need a full database IDE. [Measurement method](docs/architecture.md#mac-app-bundle-size) · [DataGrip features](https://www.jetbrains.com/datagrip/features/)

**How fast is a SQLite binary preview?** On an Apple M1, the median time to read a page containing a 600,000-byte binary value fell from **771 µs to 530 µs** after DataStudio changed how it formats binary data. That is **31% less time** than the earlier DataStudio build on the same workload. Query speed against other database clients has yet to be benchmarked. [Fixture and benchmark command](docs/architecture.md#resource-budgets-and-measurement)

## Get started

1. **Try the sample workspace.** Choose **Try sample data** on the welcome screen, then **Open demo workspace**. Expand a connection in Explorer, open a table, and switch between its data and structure. The sample workspace works offline.
2. **Open your own test database.** Choose **Open a SQLite file** to inspect an existing file. For a server, choose **Connect to a database**, select the engine, and enter its host, port and login. Use **Test Connection**, then **Connect**. For a private certificate authority, select its public CA certificate.
3. **Run your first read.** Open a table under **Database Objects** to see its columns. Open a query file, enter a supported query using that table’s name, highlight the statement, and click **Run**. Read the rows or error in **Database Output**.
4. **Work with the results.** Use **Find in this page** to locate a value or export the loaded results to CSV. Spreadsheet formula protection is enabled by default.

To reproduce the screenshots, open a PostgreSQL connection in **Demo** mode. In its query editor, highlight this statement and click **Run**. The sample table contains three customers.

```sql
SELECT id, name, email
FROM customers
LIMIT 10;
```

### Connection settings

Choose **Demo** and then **Open demo workspace** to explore the PostgreSQL sample locally.

![PostgreSQL connection settings for the Sample store demo workspace](docs/assets/screenshots/connection.png)

### SQL editor

The editor and Explorer share the same connection. The selected statement reads the ID, name and email from the sample table.

![Highlighted SELECT statement in query.sql beside the customers table in Explorer](docs/assets/screenshots/sql-editor.png)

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

## Contributing

Bug reports, documentation corrections, accessibility improvements and code changes are welcome. The [contributor guide](CONTRIBUTING.md) explains how to build DataStudio, reproduce a problem with sample data, and submit a pull request.

## License

DataStudio’s original code is available under the [MIT License](LICENSE) for personal and commercial use. Keep the copyright and license notice when redistributing it. Bundled fonts, icons, database marks and dependencies retain their own terms. [Database marks and attribution](assets/database-logos/NOTICE.md)
