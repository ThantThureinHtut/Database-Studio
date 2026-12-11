# DataStudio

DataStudio is an open-source desktop database workbench built with Rust and GPUI. It targets Windows x64, Ubuntu x64 and macOS on Apple Silicon and Intel. It connects to SQLite, PostgreSQL, MySQL, SQL Server, MongoDB, and Redis. You can inspect live databases, or try the sample data offline.

## Get started

Source releases are available from [GitHub Releases](https://github.com/ThantThureinHtut/Database-Studio/releases). GitHub Actions builds separate test packages for each desktop target. The Mac test packages use local signatures and have no Apple notarization. [Build requirements and platform checks](docs/native-release.md)

On macOS 15 or later, install full Xcode and the Rust toolchain pinned in this repo, then run `make run` from this folder. The local app builds to `target/macos/DataStudio.app`. [Build and troubleshooting](docs/project-guide.md#build-and-troubleshoot) · [Platform and release checks](docs/native-release.md)

On the welcome screen, choose **Open a SQLite file**, **Connect to a database**, or **Try sample data**. **Test Connection** checks a server before you save the connection. In a live SQL editor, **Query → Show Completions** suggests names from the connected database. [Mac user guide](docs/native-ui.md)

For company databases, select **Production** and use a database account limited to the reads your team needs. Production Redis profiles open keys by exact name. See the current release status before connecting customer data. [Security guide](docs/safety.md) · [Production readiness](docs/production-readiness.md)

## Work on the project

Start with the project rules and the row for your task. Each row links to the code, owner, and checks you need. [AGENTS.md](AGENTS.md) · [Project guide](docs/project-guide.md#find-code-and-checks)

Run `make check` for formatting, Clippy, and Rust tests. Use `make test-bundle` for Mac packaging and `make test-preview` for the optional WebKit/browser preview. [Verification guide](docs/project-guide.md#verify-a-change)

The app includes local SQL completion, query conversion, and synthetic data previews. These features use zero model tokens. [Seed Studio and provider plans](docs/seeding.md)

## License

DataStudio's original code is available under the [MIT License](LICENSE). You may use it in personal and commercial projects. Keep the copyright and license notice when redistributing it. Bundled fonts, icons, database marks and dependencies retain their own licenses and trademark terms. [Database marks](assets/database-logos/NOTICE.md)
