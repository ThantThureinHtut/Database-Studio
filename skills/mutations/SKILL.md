---
name: mutations
description: Own staged edits, concurrency preconditions, transactions, affected row checks and unknown outcomes.
---
# Workflow

1. Read [docs/safety.md](../../docs/safety.md) for the contract.
2. Bind original identity and row version to each staged edit. Freeze reviewed inputs and claim the permit once.
3. Race two sessions, double-submit a plan and disconnect around commit. Assert outcomes and write attempt counts.
4. Return evidence using the root handoff format.

Check match versus modified counts, rollback evidence and lease cleanup. See [database integrity standards](../../docs/data-integrity.md#apply-a-reviewed-operation).

Verify stale prepared mutations fail after profile changes and no conversion result can authorize a write. See the [engine workflow gates](../../docs/dialect-workflow.md#acceptance-and-release-gates).
