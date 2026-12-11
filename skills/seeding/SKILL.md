---
name: seeding
description: Own BYOK gateway, strict JSON, local synthetic generator, FK graph, preview and insert-only policy.
---
# Workflow

1. Read [docs/seeding.md](../../docs/seeding.md) for the contract.
2. Use a fake provider first. Capture the exact outbound schema projection, validate structured output and map generated keys locally.
3. Exercise composite references, missing parents, cycles, oversized output and production denial before network access.
4. Return evidence using the root handoff format.

Confirm BYOK credentials, schema exports and provider clients are absent from the converter dependency path. See the [engine workflow gates](../../docs/dialect-workflow.md#acceptance-and-release-gates).
