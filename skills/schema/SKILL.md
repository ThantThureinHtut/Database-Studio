---
name: schema
description: Own introspection, visual DDL compilation, type catalog, defaults, keys and constraints; preview before apply.
---
# Workflow

1. Read [docs/architecture.md](../../docs/architecture.md) for the contract.
2. Preserve native identifier case, type parameters, defaults and generated-column metadata through introspection and preview.
3. Round-trip quoted identifiers in a disposable engine. Edit schema from another session and verify stale preview rejection.
4. Return evidence using the root handoff format.

Verify SQL table, BSON field and Redis value editors defer validation to their adapter-specific contract. See the [engine workflow gates](../../docs/dialect-workflow.md#acceptance-and-release-gates).
