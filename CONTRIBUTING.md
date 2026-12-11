# Contributing to DataStudio

You can help by reporting a bug, improving a guide, testing a preview on your platform, or sending a code change. A small, reproducible report is often enough to get started.

## Report a bug or suggest a feature

Search the [issue tracker](https://github.com/ThantThureinHtut/Database-Studio/issues) for an existing discussion. For a bug, include the DataStudio version, operating system and CPU architecture, database engine if relevant, and the shortest steps that show the problem. Describe what you expected and what happened. For a feature, describe the task you are trying to complete and where the current workflow falls short.

Use **Try sample data** or a disposable local database for reproductions. Before sharing logs or screenshots, remove credentials, connection strings, customer records and identifying file paths. For a suspected vulnerability, check the [repository Security page](https://github.com/ThantThureinHtut/Database-Studio/security) for a private reporting option. If it is unavailable, ask a maintainer for a private channel before sharing sensitive details.

## Set up a development build

Fork the repository, clone your fork, and create a branch for your change. Install Rust through rustup so the checkout can select the version in [rust-toolchain.toml](rust-toolchain.toml).

| Target | Setup | Launch from the repository root |
| --- | --- | --- |
| macOS 15+, Apple Silicon or Intel | Install full Xcode and its command-line tools. | `make run` |
| Ubuntu 24.04 x64 | Install the native build packages with `sh packaging/linux/install-build-deps.sh`. | `cargo run --locked --release` |
| Windows x64 | Use the MSVC Rust toolchain, Visual Studio C++ build tools, CMake and Windows SDK with x64 FXC. See the workflow for FXC configuration. | `cargo run --locked --release` |

Open **Try sample data** on first launch. The [project guide](docs/project-guide.md#find-code-and-checks) maps each feature to its source and tests. Read the [project rules](AGENTS.md) before editing. The [native CI workflow](.github/workflows/native-check.yml) gives the build steps used on each platform.

## Test your change

For a Rust change, run `make check`, which checks formatting, runs Clippy and executes the tests. Without Make, run the same checks directly from the repository root.

```sh
cargo fmt --all -- --check
cargo clippy --locked --release --all-targets -- -D warnings
cargo test --locked --release
```

- **UI changes:** Exercise the affected screen in the native app with sample data. Check mouse and keyboard input. Include a screenshot when it helps reviewers see the change.
- **Database changes:** Add coverage for the changed behavior. Use a disposable fixture and check what happens when the account lacks permission. The [database security guide](docs/database-security-tests.md) explains how to run the real-server tests.
- **Documentation changes:** Verify links, commands, and menu labels. Preview the Markdown on GitHub and check that screenshots remain readable on a narrow screen.
- **Packaging changes:** Use the checks for the affected operating system. Record which package you built and whether it installed and launched. [Platform checks](docs/native-release.md)

## Open a pull request

Keep the pull request focused on one change. Link the relevant issue if one exists. Explain what changed for the user, list the commands or manual checks you ran, and name any platforms or workflows you could not verify. Update the user guide when behavior changes and include regression coverage for code fixes.

DataStudio’s original code is distributed under the [MIT License](LICENSE). Keep existing notices, and include the source and redistribution terms for any third-party material you add.
