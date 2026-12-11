---
name: testing
description: Own independent test matrix, regression fixtures, fault injection and release gate; block unsafe release.
---
# Workflow

1. Read [docs/roadmap.md](../../docs/roadmap.md) for the contract.
2. Build an independent matrix by engine version, operation, permissions and failure point. Use synthetic fixtures only.
3. Re-run the normal UI path on the candidate artifact. Record provenance, unsupported cells and a release decision separate from implementation.
4. Return evidence using the root handoff format.

Use the engine-specific failure matrix and verify stored effects as well as UI outcomes. See [database integrity standards](../../docs/data-integrity.md#release-evidence).

Run positive, rejected and ambiguous translation cases. Compare result semantics on paired disposable fixtures before declaring support. See the [engine workflow gates](../../docs/dialect-workflow.md#acceptance-and-release-gates).
