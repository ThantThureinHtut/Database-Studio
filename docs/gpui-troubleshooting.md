# Cargo and GPUI troubleshooting

Use this guide for the macOS Rust desktop target built with `sh packaging/macos/build-app.sh --gpui`. Add --webkit to build the separate AppKit preview.

## Reproduce the first error

Run the checks from the folder containing `Cargo.toml`, using the same checkout and build target as the failing command. Use Ghostty or any available shell. If terminal access is unavailable, reproduce in the project shell. Ask for the first compiler error and its source location only if you cannot reproduce it. Keep full logs local and use redacted excerpts in the handoff.

```sh
pwd
test -f Cargo.toml && test -f rust-toolchain.toml
uname -m
command -v cargo
rustup toolchain list
rustup show active-toolchain
cargo --version
rustc --version
```

Once Cargo starts, run this quick check. It uses the local dependency cache and preserves the lockfile. The `DEVELOPER_DIR` default matches the GPUI packaging script and honors an existing override.

```sh
export DEVELOPER_DIR="${DEVELOPER_DIR:-/Applications/Xcode.app/Contents/Developer}"
cargo check --locked --offline --release --all-targets --message-format=short
```

Rerun with the default message format when the error needs its full compiler hint. Record the first actionable error, the crate and the `file:line` when available. A final line such as `could not compile ... due to N previous errors` is a summary. If the original failure happened during linking, packaging, or opening the app, reproduce that step too.

## Match the failure to the next check

| First symptom | What to check and fix |
|---|---|
| `could not find Cargo.toml` or `No such file or directory` for the build script | Verify `pwd`. Run from the DataStudio project root. |
| `no default is configured` or a toolchain is missing | Check that Cargo resolves to the expected rustup installation and compare the active version with [`rust-toolchain.toml`](../rust-toolchain.toml). Install the version named there with `rustup toolchain install <version>`. Check `RUSTUP_TOOLCHAIN` and the build script's `DATASTUDIO_RUST_TOOLCHAIN` override if the active version differs. Keep the fix project-scoped. |
| `Could not resolve host`, `failed to download`, or a missing crate in offline mode | Use the fetch and DNS checks below. |
| `Cargo.lock` is missing or `--locked` says it needs an update | Verify the checkout contains the expected `Cargo.lock` and compare it with `Cargo.toml`. Restore the matching project revision if the lockfile was omitted. If the manifest change is intentional, review the lockfile diff before continuing. |
| `E0658` in `gpui-pre`, including `drop_guard` | Read the feature name and check the Rust version where it became stable. The known `gpui-pre` 0.3.15 failure occurs with Rust 1.98.1 because [`DropGuard`](https://doc.rust-lang.org/std/mem/struct.DropGuard.html) requires Rust 1.100.0 or later. Verify that the failing shell actually uses the repo pin before proposing a pin change. |
| `E0277`, `E0599`, or `E0593` in `src/desktop/` | Read the diagnostic and inspect the exact locked GPUI version in the local Cargo registry or versioned docs. In GPUI Kit 0.12.0, `SelectEvent` takes the dropdown's list delegate type, `when_some` comes from `gpui_kit::prelude::FluentBuilder`, and `PopupMenuItem::on_click` receives the click event, window, and app context. Fix the affected app code and rerun `cargo check`. |
| `xcrun`, Metal shader compilation, or linker error | Check `xcodebuild -version` and the effective `DEVELOPER_DIR`. Run `xcrun metal --version` if the failure names Metal. If the build requires it and it is missing, use **Xcode → Settings → Components → Metal Toolchain** or `xcodebuild -downloadComponent metalToolchain` with full Xcode selected for the command. |
| `codesign`, `open`, or a startup error after compilation | Confirm that this GPUI build produced `target/macos/DataStudio.app`. Run `codesign --verify --strict target/macos/DataStudio.app` and `file target/macos/DataStudio.app/Contents/MacOS/datastudio`. Check `CFBundleExecutable` in `Contents/Info.plist` if launch says the binary is missing. Try opening the app from Finder or the desktop session if the project shell cannot launch GUI apps. Verify that the DataStudio window appears. |

For a missing cached package, fetch the locked dependencies for this Mac from a shell with network access:

```sh
cargo fetch --locked --target "$(rustc -vV | sed -n 's/^host: //p')"
```

For a crates.io DNS error, run `curl -fSs --max-time 15 https://index.crates.io/config.json` in the failing shell. For a rustup download error, check `static.rust-lang.org`. If the agent shell has restricted network access, verify the result in the normal macOS terminal before diagnosing the Mac's DNS. Keep TLS verification enabled.

Use the smallest fix supported by the error. Preserve the lockfile and build cache during triage. Review and record any intentional toolchain or dependency change under the [engineering review rules](engineering-review.md). Avoid editing the cached copy of a dependency or using compiler bootstrap flags to hide a version mismatch.

## Verify the fix

```sh
cargo fmt --check
cargo clippy --locked --release --all-targets
cargo test --locked --release
sh packaging/macos/build-app.sh --gpui
codesign --verify --strict target/macos/DataStudio.app
```

Open the app and exercise the affected workflow with sample data. For dropdown or popup menu changes, check keyboard selection and the resulting view. Report the original error, root cause, files changed, Rust and Xcode versions, checks run, and what remains unverified. Record compilation, packaging, and launch as separate results. To use the earlier AppKit preview, build with --webkit and open target/macos/webkit/DataStudio.app.
