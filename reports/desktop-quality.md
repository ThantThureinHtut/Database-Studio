# Desktop QA and timings

15 December 2026 · Apple M1 · macOS 27.2.1 · Rust 1.100.1 · locked release profile

## What changed

- [Commands](../src/desktop/workbench/commands.rs) owns the workbench key bindings, the shared menu row and the shortcut list. The list includes both keys of a sequence. Settings and offline help read the same list. The View menu and Explorer menu share Reset Explorer Width. Use Command–Shift–1 on Mac or Control–Shift–1 on Windows and Linux.
- [Layout](../src/desktop/workbench/panes.rs) reserves the assistant and divider widths before fitting the Explorer, split and output panes. A detached run preserves the main output selection. SQL without a selection gives feedback. Demo reads no longer wait on a 1.7 s timer. Live reads never used that timer.
- [Results](../src/desktop/workbench/results/viewport.rs) limits work per visible row and retains the full scroll extent. [SQLite](../src/desktop/live_catalog/sqlite_read.rs) accounts for row storage once, checks text length before allocation and counts malformed UTF-8 replacement bytes. The page limit still applies. Text conversion follows the [SQLite column API](https://www.sqlite.org/c3ref/column_blob.html).
- [Assistant request checks](../src/desktop/workbench/assistant/chat/request.rs) inspect credentials and control characters before JSON escaping. Help and plan accept only advice. Query and SQL commands reject writes. Nothing here grants new execution rights.
- [Contributor map](../CONTRIBUTING.md#where-code-belongs) and [UI standard](../docs/desktop-workbench.md#shared-ui-and-interaction-standard) apply to both human and AI changes. Keep the [task map](../docs/project-guide.md#find-code-and-checks) current.

## Repeatable measurements

Run `make bench` with no competing builds. It selects five local ignored tests on macOS. The SQLite tests run on Unix. For the SQLite comparison we added the same timer to the pre-change source copy, built both versions with the same toolchain and ran baseline, change, change, baseline. Each number below is a separate run of 30 warm page reads after five warmups. The clock covers query and page preparation on an open connection. Fixture creation and presentation are outside the timer.

| Synthetic SQLite page | Baseline medians | Changed medians | Baseline p95 | Changed p95 |
| --- | --- | --- | --- | --- |
| 256 rows from 1,000,000, integer and text | 65.81 / 65.65 µs | 58.73 / 58.75 µs | 66.88 / 68.63 µs | 59.50 / 62.58 µs |
| 254 rows of 8 KiB text | 1.044 / 1.046 ms | 0.448 / 0.447 ms | 1.056 / 1.060 ms | 0.453 / 0.568 ms |
| 600,000-byte BLOB converted to hex | 530 / 519 µs | 850 / 527 µs | 655 / 528 µs | 1,107 / 540 µs |

BLOB timing varied. There is no demonstrated improvement for BLOBs. Using `/usr/bin/time -l` on the entire SQLite test process, peak resident memory was 18.14–18.17 MiB before and 18.20 MiB after. CPU user and system time together were 0.43–0.45 s before and 0.42–0.46 s after. These include fixture generation. They do not show an overall memory or CPU reduction.

The wide-grid test compares two paths in the same release binary. Both use the same cache for 256 rows by 128 columns. Each pass moves an 18-row view through 239 positions with an 850 pt viewport. In the final run, preparing all columns took 7.87 ms median and 8.21 ms p95 per pass. Limiting the work to visible columns took 0.49 ms median and 0.50 ms p95. This measures column selection and text preparation only. GPU painting, input latency, sustained frame rate, network throughput and other clients were not benchmarked.

## Native checks

- Checked the Workspace tools menu in dark and light themes. Used arrow keys and Return to open Query Files. Checked Explorer layout, Reset width, Command–Shift–1, Command–1, Command–Shift–U, Command–J and Command–Shift–I. The Settings list uses five groups and shows complete sequences such as Command–K followed by O.
- Ran the sample SQL with and without a selection. The 10,002-row demo showed rows 1–256. Scrolled to row 256, advanced to row 257, detached the query, hid and reopened its output, then opened help via F1. Checked Escape and F1 again, Settings and saving the synthetic draft at quit.
- Used a separate temporary SQLite database with 1,000 rows and 41 columns. Read-only browsing showed the 256-row limit. Before the width fix, End selected the last column but the view stayed on the first one. After rebuilding, row 256 showed R256-40 under col_40. Home returned to the left. The native accessibility tree did not expose all controls in this wide view, so the final layout was also checked visually.

## Verification

- `make check` covers rustfmt, release Clippy with warnings denied and both Rust test binaries. The final run passed 373 desktop tests and 67 tests in the second binary with 23 ignored. `make bench` passed all five measurements on the final source. The paired SQLite comparison preceded the last layout and focus adjustments. The last standalone run returned 58.50 µs for the narrow page and 425.56 µs for wide text. Run the specialized checks separately.
- `bash tests/sql-security/run.sh` passed with disposable PostgreSQL, MySQL and SQL Server databases. `python3 tests/nosql-security/run.py` passed three MongoDB and Redis checks. Each used temporary local data and TLS. Kiri was restored to its stopped state after the fixtures were removed.
- `make test-preview` passed 13 of 13 tests with DATASTUDIO_BROWSER set to the local Chromium headless shell. `make test-bundle` passed including the expected missing-asset and missing-executable cases.
- `make app` built the arm64 bundle. `codesign --verify --deep --strict --verbose=2 target/macos/DataStudio.app` verified its local signature. A separately identified copy was launched with a temporary session and update checks disabled. This is a development build.
- The [RustSec](https://rustsec.org/) audit scanned 902 locked dependencies against 1,650 advisories. An initial refresh succeeded. A later network refresh timed out, so the confirmed repeat used `make audit AUDIT_ARGS=--no-fetch` with that local database. No known vulnerability was reported. Eight indirect packages have unmaintained warnings with no fixed upgrade listed. Track updates through their parent dependencies before release.

| Indirect packages | Area to review |
| --- | --- |
| chrono 0.4.45, instant 0.1.13, paste 1.0.15 | UI, scheduling and media dependencies |
| rustls-pemfile 2.2.0 | GPUI HTTP dependencies |
| ttf-parser 0.25.1 | Font loading |
| zbus_names 4.3.5, zvariant 5.15.1, zvariant_derive 5.15.1 | Linux desktop integration |

## Files for review

Under `src/desktop/` the changed owners are `mod.rs`, `assistant.rs`, `live_catalog.rs`, `live_catalog/{completion,redis_browse,sqlite_read}.rs` and `workbench.rs`. Under `workbench/` see `commands.rs`, `documentation.rs`, `explorer.rs`, `panes.rs`, `query.rs`, `query/output.rs`, `results.rs`, `results/viewport.rs`, `tab_surfaces.rs`, `workspace_controls.rs`, `workspace_controls/settings.rs`, `assistant/chat.rs` and `assistant/chat/request.rs`.

The other changes are `Makefile`, `AGENTS.md`, `CONTRIBUTING.md`, the desktop UI and performance agent guides, their two skills, and the architecture, project, desktop, workbench, native UI and SQL Assistant guides under `docs/`. The project dropped from 157 to 99 MiB after removing stale generated builds, fingerprints and 35 Finder metadata files. The current app, archived release evidence and existing demo databases were kept.

## Scope and rollback

These are focused checks. Windows, Linux, Intel Mac, screen readers, live provider accounts, every server version and full release qualification remain unverified. No production data was used. No schema, session format or dependency version changed. Do not infer release readiness or a token saving.

To back out, undo only this pass's changes in the affected files and rebuild. Keep unrelated edits, connections and query files. Restore the old grid renderer and cache together if reverting the viewport. Restore the workbench handlers and key bindings together if reverting the command extraction. Ignored Intel and diagnostics bundles can be regenerated with the packaging scripts.
