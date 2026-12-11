---
name: security
description: Own threat model, credential vault, least privilege, safe logging and independent policy review.
---
# Workflow

1. Read [docs/engineering-review.md](../../docs/engineering-review.md) for the contract.
2. Map external inputs, privilege boundaries, secret lifetime and dependency changes for this diff.
3. Check fixture canary secrets against logs and crash metadata. Record independent findings with affected versions and release decision.
4. Return evidence using the root handoff format.

Check that mixed statements, unknown syntax and pasted native commands fail closed in the authorized execution path. See the [engine workflow gates](../../docs/dialect-workflow.md#acceptance-and-release-gates).
