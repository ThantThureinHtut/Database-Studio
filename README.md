<p align="center"><img src="packaging/macos/DataStudio.svg" width="72" height="72" alt=""></p>

<h1 align="center">DataStudio</h1>

<p align="center">An open-source desktop database client for PostgreSQL, MySQL, SQL Server, SQLite, MongoDB and Redis.</p>

<p align="center"><a href="#download">Download</a> · <a href="#why-choose-datastudio">Why DataStudio?</a> · <a href="#get-started">Quick start</a> · <a href="docs/native-ui.md">User guide</a> · <a href="CONTRIBUTING.md">Contribute</a></p>

![DataStudio on macOS opening the offline sample workspace, running a selected SQL query and displaying the customer rows](docs/assets/screenshots/sample-workflow.gif)

[Follow the steps](#get-started) · [View the results as a still image](docs/assets/screenshots/results.png)

## Download

**0.2.0 Preview 2** · [What’s new](https://github.com/ThantThureinHtut/Database-Studio/releases/tag/v0.2.0-preview.2) · [Checksums](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.2.0-preview.2/SHA256SUMS) · [All releases](https://github.com/ThantThureinHtut/Database-Studio/releases)

| Platform | Download | How to open |
| --- | --- | --- |
| macOS 15+, Apple Silicon | [Apple Silicon DMG](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.2.0-preview.2/DataStudio-0.2.0-preview.2-macos-arm64.dmg) | Open the image and drag DataStudio to Applications. |
| macOS 15+, Intel | [Intel DMG](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.2.0-preview.2/DataStudio-0.2.0-preview.2-macos-x86_64.dmg) | Check **About This Mac** for the processor, then copy the app to Applications. |
| Windows 11 x64 | [Windows Setup](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.2.0-preview.2/DataStudio-0.2.0-preview.2-windows-x64-setup.exe) | Install for your account and open DataStudio from the Start menu. |
| Windows 11 x64 | [Portable ZIP](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.2.0-preview.2/DataStudio-0.2.0-preview.2-windows-x64-portable.zip) | Extract the entire folder, then run DataStudio.exe. |
| Ubuntu 24.04 amd64 | [Ubuntu DEB](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.2.0-preview.2/DataStudio-0.2.0-preview.2-ubuntu-amd64.deb) | Open the package in App Center. |
| Compatible Linux x86-64 | [AppImage](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.2.0-preview.2/DataStudio-0.2.0-preview.2-linux-x86_64.AppImage) | Mark the file executable and open it. |

Use sample data for this preview. Mac apps use local signatures without Apple notarization. The Windows and Linux packages have no publisher signature. Check the download against **SHA256SUMS**. Follow your system’s security warnings.

### Updates

Upgrading from 0.1.0 Preview 1? Download the new package once using the table above. The original public preview predates automatic update checks.

DataStudio now checks GitHub on startup and every six hours. Choose **Update DataStudio → Download Update** and select a folder. DataStudio checks the file and shows it in your file manager. Save your work and quit the app before installation. You can also choose **Remind Me Later**, skip one release or turn off checks in **Settings → Appearance & Behavior → Updates**. [Update guide](docs/native-ui.md#check-for-app-updates)

### Highlights

- Open a blank SQL editor with less waiting and memory use. Search for database objects, folders and files with fuzzy Quick Open.
- Explore query history, SQL previews and the [built-in guide](docs/desktop-guide.md).
- Adjust your grid, editor, toolbars and themes. The full packages include 64 Bearded themes. The extra [standalone Windows EXE](https://github.com/ThantThureinHtut/Database-Studio/releases/download/v0.2.0-preview.2/DataStudio-0.2.0-preview.2-windows-x64.exe) keeps older update clients compatible and omits the optional theme pack.

### Install or uninstall on Windows

Open **Windows Setup** and follow the wizard. It installs for your Windows account and adds **DataStudio** to the Start menu. To remove it, go to **Settings → Apps → Installed apps → DataStudio → Uninstall**. Your saved workspace stays in your user data folder. Choose **Portable ZIP** if you want to run DataStudio without an installer.

### Run the Linux AppImage

The AppImage uses your system’s desktop graphics libraries and Vulkan driver. It requires glibc 2.39 or later. Run these commands in the folder containing the download.

```bash
chmod +x DataStudio-0.2.0-preview.2-linux-x86_64.AppImage
./DataStudio-0.2.0-preview.2-linux-x86_64.AppImage
```

If FUSE is unavailable, add `--appimage-extract-and-run` to the second command. [AppImage launch guide](https://docs.appimage.org/user-guide/run-appimages.html)

## Why choose DataStudio?

- **Inspect several databases in one place.** Use the same Explorer to check a local SQLite table, browse MongoDB documents or look up a known Redis key. Production Redis connections let you inspect a permitted key without listing other key names.
- **Try the workflow before sharing credentials.** The offline workspace includes tables, query files and sample records. You can run the example below without setting up a server or entering a database password.
- **Work offline.** Open the built-in guide, search your workspace and use the bundled theme packs without a remote account. [Appearance and settings](docs/native-ui.md#workspace-toolbar-and-settings)

**How fast is a SQLite binary preview?** On an Apple M1, the median time to read a page containing a 600,000-byte binary value fell from **771 µs to 530 µs** after DataStudio changed how it formats binary data. That is **31% less time** than the earlier DataStudio build on the same workload. Query speed against other database clients has yet to be benchmarked. [Fixture and benchmark command](docs/architecture.md#resource-budgets-and-measurement)

## Get started

1. **Try the sample workspace.** Choose **Try sample data** on the welcome screen, then **Open demo**. Expand a connection in Explorer, open a table, and switch between its data and structure. The sample workspace works offline.
2. **Open your own test database.** Choose **Open a SQLite file** to inspect an existing file. For a server, choose **Connect to a database**, select the engine, and enter its host, port and login. Use **Test**, then **Connect**. For a private certificate authority, select its public CA certificate.
3. **Run your first read.** Expand the connection, open the database or schema, then open **tables** to choose a table. Open a query file, enter a supported query using that table’s name, highlight the statement, and click **Run**. Read the rows or error in **Database Output**.
4. **Work with the results.** Use **Find in this page** to locate a value or export the loaded results to CSV. Spreadsheet formula protection is enabled by default.

To reproduce the screenshots, open a PostgreSQL connection in **Demo** mode. In its query editor, highlight this statement and click **Run**. The sample table contains three customers.

```sql
SELECT id, name, email
FROM customers
LIMIT 10;
```

On macOS, open the [SQL Preview test workspace](tests/sql-preview/README.md) for live PostgreSQL, SQL Server and MySQL sample data, query files and safe write reviews.

### Connection settings

Choose **Demo** and then **Open demo** to explore the PostgreSQL sample locally.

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

DataStudio’s original code is available under the [MIT License](LICENSE) for personal and commercial use. Keep the copyright and license notice when redistributing it. Bundled fonts, icons, database marks and dependencies retain their own terms. The optional [Bearded palette data](assets/themes/bearded/NOTICE.txt) is distributed under [GPLv3](assets/themes/bearded/LICENSE). [Theme credits](assets/themes/NOTICE.txt) · [Database marks and attribution](assets/database-logos/NOTICE.md)
