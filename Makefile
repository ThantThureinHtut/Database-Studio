.PHONY: help check fmt lint test app app-intel run test-bundle verify-macos-release test-preview audit

help:
	@printf '%s\n' \
	  'make check         Check formatting, lint Rust, and run the Rust tests' \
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
