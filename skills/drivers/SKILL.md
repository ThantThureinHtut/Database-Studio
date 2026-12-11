---
name: drivers
description: Own dialect-specific adapters, capability discovery, TLS, cancellation and isolated integration fixtures.
---
# Workflow

1. Read [docs/engineering-review.md](../../docs/engineering-review.md) for the contract.
2. Implement one engine/version pair and record effective TLS, role, retry, pool reset and cancellation settings.
3. Use disposable fixtures for failed identity checks, timeouts and reconnect. Disable capabilities without evidence.
4. Return evidence using the root handoff format.

Record exact transaction capabilities and failure semantics for the supported version and topology. See [database integrity standards](../../docs/data-integrity.md#adapter-evidence-required).

Keep a fixture for each advertised query mode and verify unsupported commands are rejected by the service. See the [engine workflow gates](../../docs/dialect-workflow.md#acceptance-and-release-gates).
