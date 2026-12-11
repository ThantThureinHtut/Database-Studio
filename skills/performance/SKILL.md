---
name: performance
description: Own bounded streams, profiling and reproducible comparative benchmarks; never claim unmeasured speed.
---
# Workflow

1. Read [docs/architecture.md](../../docs/architecture.md) for the contract.
2. Profile one reproducible workload. Record machine, release build, dataset, cache state and baseline.
3. Test a slow consumer and tab disposal. Report queue bytes, peak RSS, first-page latency and frame-time percentiles.
4. Return evidence using the root handoff format.

Record the actual workload and plans before proposing indexes. See [database integrity standards](../../docs/data-integrity.md#index-and-performance-review).

Exercise malformed and oversized conversion input and measure latency and memory before increasing limits. See the [engine workflow gates](../../docs/dialect-workflow.md#acceptance-and-release-gates).
