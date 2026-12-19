.PHONY: help check fmt lint test bench bench-ui bench-ui-fullscreen app app-intel run test-bundle verify-macos-release test-preview audit

help:
	@printf '%s\n' \
	  'make check         Check formatting, lint Rust, and run the Rust tests' \
	  'make bench         Measure release grid and page preparation (SQLite on Unix)' \
	  'make bench-ui      Measure Mac window startup, redraws and memory with a sample' \
	  'make bench-ui-fullscreen   Repeat in native Mac full screen' \
	  'make fmt           Format Rust source' \
	  'make app           Build and sign the native Mac app' \
	  'make app-intel     Build a separate Intel Mac bundle' \
	  'make run           Build and open the native Mac app' \
	  'make test-bundle   Check Mac app packaging' \
	  'make verify-macos-release APP=path ARCH=arm64 TEAM=team-id' \
	  'make test-preview  Run offline prototype tests (Node.js)' \
	  'make audit         Check Cargo.lock against RustSec (cargo-audit)'

check:
	cargo fmt --all -- --check
	$(MAKE) lint test

fmt:
	cargo fmt --all

lint:
	cargo clippy --locked --release --all-targets -- -D warnings

test:
	cargo test --locked --release --quiet

# Run only local measurements. Other ignored tests may need real fixtures.
bench:
	cargo test --locked --release --bin datastudio -- --ignored --nocapture --test-threads=1 time_sqlite_ time_grid_text_preparation time_snapshot_page_construction time_wide_grid

bench-ui bench-ui-fullscreen:
	@test "$$(uname -s)" = Darwin || { echo "The native UI benchmark requires macOS."; exit 1; }
	cargo build --release --locked --features ui-bench --bin datastudio
	/usr/bin/time -l "$${CARGO_TARGET_DIR:-target}/release/datastudio" --bench-ui $(if $(filter bench-ui-fullscreen,$@),--fullscreen)

app:
	sh packaging/macos/build-app.sh

app-intel:
	sh packaging/macos/build-app.sh --arch=x86_64

run:
	sh packaging/macos/build-app.sh --open

test-bundle:
	sh tests/macos-bundle.sh

verify-macos-release:
	sh packaging/macos/verify-release.sh "$(APP)" "$(ARCH)" "$(TEAM)"

test-preview:
	node --test tests/prototype.test.cjs

audit:
	cargo audit --file Cargo.lock $(AUDIT_ARGS)
