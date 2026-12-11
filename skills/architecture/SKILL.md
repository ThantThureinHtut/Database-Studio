---
name: architecture
description: Own domain contracts and dependency direction; review driver capabilities and ADRs.
---
# Workflow

1. Read [docs/architecture.md](../../docs/architecture.md) for the contract.
2. Trace each public call from desktop to driver. Specify who can construct a permit, invalidate a session and consume a plan.
3. Check the dependency graph and test that a stale generation or reused permit is rejected.
4. Return evidence using the root handoff format.

When designing a data-grid flow, keep statement effects, returned rows and commit status separate. Model related-row navigation as a scoped read against a declared constraint and typed key tuple. See [component contracts](../../docs/architecture.md#component-contracts).

Verify only the normal editor-to-policy path can submit converted text for execution. See the [engine workflow gates](../../docs/dialect-workflow.md#acceptance-and-release-gates).
