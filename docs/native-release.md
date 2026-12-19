# Native release gates

DataStudio ships by platform and architecture. A passing build qualifies that artifact for testing. A supported release also needs native install and use, security review, and a package the operating system trusts.

## Publish a version tag

Set the version in `Cargo.toml` and refresh `Cargo.lock`. Add release highlights in `docs/releases/<version>.md`, update the README download links for the new version and run `python3 tests/release-assets.py`. Commit the release files before tagging. Use `v` followed by that exact version, for example `v0.2.0-preview.1`. Version tags support prereleases and omit SemVer build metadata. Restrict creation and changes of release tags to trusted maintainers in GitHub repository rules. Pushing a tag starts the [release workflow](../.github/workflows/release.yml), which builds and tests the tag’s source. It publishes on GitHub after all required native, dependency and database security checks pass.

The release includes two macOS DMGs, a Windows installer, a Windows portable ZIP, a standalone Windows EXE for legacy update clients, the Ubuntu DEB, the Linux x86-64 AppImage and one `SHA256SUMS` file. Mac packages currently use local signatures. Windows and Linux files lack a publisher signature. Keep this signing status visible in the release notes.

The publisher verifies the tag commit, creates a draft and keeps its numeric GitHub release ID. It checks every asset against the local digest before publishing. A failed run can resume a matching draft by ID. Never repoint a released tag or replace a mismatched file. Re-run failed jobs for a transient upload error. For a source change, select a new version and tag.

Use **Run workflow** from GitHub Actions to test packaging and checks before pushing a tag. Manual runs store the packages as workflow artifacts. Preview builds can offer newer previews and stable releases. Stable builds check GitHub’s latest stable release. [App update behavior](native-ui.md#check-for-app-updates)

## Build and check

| Target | Build checks | Required native evidence |
| --- | --- | --- |
| Apple Silicon Mac, macOS 15+ | `make check`, `make test-bundle`, `make app`. Check the executable with `xcrun lipo -archs`. | Clean install and launch, Metal rendering, Retina scaling, VoiceOver, trusted TLS and SQLite review. |
| Intel Mac, macOS 15+ | `rustup target add x86_64-apple-darwin`, then `make app-intel` on a Mac with Xcode. The separate bundle is `target/macos/x86_64/DataStudio.app`. | The same checks on physical Intel hardware, including the minimum supported OS. |
| Linux x64 | On Ubuntu 24.04 run `sh packaging/linux/install-build-deps.sh`, `make check`, and `cargo build --locked --release`. Check ELF architecture, glibc and libraries on the clean target. | Wayland and X11, Vulkan rendering, install/upgrade/uninstall, clipboard, file dialogs and AT-SPI. |
| Windows x64 | Use the MSVC Rust toolchain, Visual Studio C++ tools, Windows SDK with x64 FXC, and CMake. Run format, Clippy, tests and `cargo build --locked --release` on Windows. | Windows 11 on native x64 hardware, signed installer, DirectX, scaling, Narrator, file dialogs and safe workspace operations. Qualify SQLite reads and file replacement on each supported filesystem. |

The [native CI workflow](../.github/workflows/native-check.yml) runs the corresponding build checks on pull requests, pushes to main, version tags starting with `v`, and manual runs when the project is hosted on GitHub. Require the native, dependency audit and database security checks on the release revision. [Database security checks](database-security-tests.md) The workflow uses synthetic fixtures, read-only repository access, and no signing or production credentials. [GitHub runner platforms](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)

## Download a QA candidate

In GitHub Actions, open a successful **Native checks** run and download the artifact for the operating system and processor under test. Each artifact contains a package, `SHA256SUMS`, and `candidate.json` with its source revision, Cargo lockfile hash, executable hash, archive hash and byte size. Compare the package with the checksum and the run with the revision you intend to test. CI retains the artifacts for 14 days. A public source release and customer binary approval are separate decisions. [Native workflow](../.github/workflows/native-check.yml)

| QA candidate | Packaging checks |
| --- | --- |
| Apple Silicon and Intel ZIPs | Each ZIP contains the native Mac app and the project license. The packager verifies the CPU, macOS 15 declaration and local signature before archiving. It extracts the app, verifies its signature again and compares the executable digest. CI opens a fresh extraction with an isolated workspace and checks for a visible native window. |
| Ubuntu 24.04 amd64 DEB | The package contains `/usr/bin/datastudio-candidate`, a desktop launcher, an icon and notices. The packager detects linked runtime packages and includes the Vulkan loader. The runner installs the DEB, verifies the installed executable digest, opens the app on a fresh Xvfb display using Mesa Vulkan and checks for a visible window before uninstalling. Desktop rendering still needs a working Vulkan driver. |
| Windows x64 portable ZIP | Extract the folder and run `DataStudio.exe` on a QA PC. The packager verifies x64 PE headers, archive contents and extracted file digests. CI lists the executable's direct DLL imports and checks their availability on the runner. It extracts the ZIP into a fresh directory and checks that the process displays a native window. Clean Windows runtime and graphics checks are still required. |

To package a local Mac build, run `python3 packaging/desktop/candidate.py macos-arm64 target/macos/DataStudio.app target/qa-apple-silicon`. For the Intel cross-build use `macos-x86_64` and `target/macos/x86_64/DataStudio.app`. Use a new output directory. On Ubuntu and Windows use `ubuntu-amd64` or `windows-x64` with the release executable. A local manifest records whether the checkout has uncommitted files. [Candidate packager](../packaging/desktop/candidate.py)

### Historical 0.1.0 packages

The public 0.1.0 Preview 1 Mac disk images wrap the corresponding verified Mac apps with an Applications shortcut. The direct Windows `.exe` is the portable binary from the verified Windows ZIP. The ZIP includes its license and third-party notices. Ubuntu uses the verified `.deb` directly. The release provides separate SHA-256 lists for the DMG and EXE files and for the original DEB and ZIP packages. [Preview 1 downloads](https://github.com/ThantThureinHtut/Database-Studio/releases/tag/v0.1.0-preview.1)

New desktop packages include the Bearded data pack, its license, and its source. Future Windows portable releases use `windows-x64-portable.zip`. Extract the full folder before running DataStudio so the executable can find its theme files. The Windows installer installs the same files together. [Bearded theme sources](../assets/themes/bearded/NOTICE.txt)

The Windows x64 Setup uses the binary and notices from the verified Preview 1 ZIP. It installs into the current user’s Programs folder and adds a Start menu shortcut and an Installed Apps entry. The [Windows Setup workflow](../.github/workflows/windows-setup.yml) builds with the hosted runner’s Inno Setup compiler and checks installation, native startup, uninstall, and preservation of the separate workspace file. The release publishes `SHA256SUMS-Windows-Setup` for the setup executable.

The Linux x86-64 AppImage contains the same executable and license notices as the verified Preview 1 DEB. It uses the host’s glibc, display libraries and Vulkan driver. The [AppImage workflow](../.github/workflows/linux-appimage.yml) pins the input digests, checks the executable inside the image, and opens a fresh workspace on Fedora. The release publishes `SHA256SUMS-AppImage` for the AppImage download.

## Approve a package

1. Use the pinned toolchain and lockfile. Run `make check`, the platform’s package checks, and `make audit`. Review dependency advisories and verify the packaged architecture and minimum OS.
2. Exercise read-only production policy against isolated fixtures. Verify credentials and TLS, blocked writes, changed file or session identity, cancellation, and safe handling of uncertain outcomes. Use the same UI entry points as users. [Data integrity tests](data-integrity.md#release-evidence)
3. Confirm clean install, upgrade and uninstall. Use Developer ID Application signing, hardened runtime, a trusted timestamp, and notarization on macOS. Windows needs a trusted, timestamped installer signature. Linux needs a package with declared library requirements and signed repository metadata or a signed artifact digest. [Apple notarization](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution) · [Windows signing](https://learn.microsoft.com/en-us/windows/uwp/packaging/sign-app-package-using-signtool)
4. Record the exact package hash and the successful checks. Have security and QA reviewers approve that artifact. Publish support only for the tested OS, architecture and capabilities.

The local Mac packages use development signatures. For a distribution candidate, run `make verify-macos-release APP=/path/to/DataStudio.app ARCH=arm64 TEAM=YOURTEAMID` using the actual Apple Team ID. Use `ARCH=x86_64` for the separate Intel package. The check verifies the architecture, signature, team, signing timestamp, hardened runtime, notarization ticket and Gatekeeper assessment. Packaging tests confirm that a local ad-hoc app fails the distribution check.

## Measure performance

Use the same build type, hardware, database fixture, selected columns, order and row limit for each comparison. Separate database execution from time to the first visible row. Record median and p95 for startup, query display, scrolling and cancellation. Record idle and peak memory, process CPU, GPU work and download and installed size separately. Keep default settings visible in a second pass. Avoid claims about an app or platform without matched measurements. [Resource budgets](architecture.md#resource-budgets-and-measurement)

To time page construction after fetching, run `cargo test --locked --release --bin datastudio time_snapshot_page_construction -- --ignored --nocapture`. This compares 30 paired batches on an in-memory, 1 MiB result. Record the CPU and build mode alongside the timings.
