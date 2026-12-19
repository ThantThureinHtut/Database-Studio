# Seed Studio

## Available today

In the native app, **Seed Studio** previews 1–12 locally generated rows for a sample Customers or Products table. It requires a writable Local / Test relational demo. The review shows the planned rows and completes locally. The native and WebKit previews use zero model tokens and leave the database untouched. [Native seed planner](../src/desktop/demo/seed.rs)

## WebKit demo

Open **Seed Studio** from a writable relational demo profile. Choose a single or related table scope, enter 1–20 sample rows per table and use **Generate local preview**. The preview uses synthetic fixtures. Provider choices do not send requests and the form asks for no credentials.

## Requirements for optional provider support

Seed Studio uses a separate provider contract from [SQL Assistant](sql-assistant.md). Keep local generation available by default. Future provider use requires an explicit choice, a separate API key stored in the OS vault, and approval of the exact data projection and request budget. Use fixed approved endpoints and timeouts. Allow Local / Test, require explicit staging policy, and disable production AI seeding in v1.

Send only the approved synthetic field aliases, types, constraints, and generator hints needed for the task. Keep database credentials, real records, existing keys, raw schema text, comments, defaults, and tools local. If the projection is insufficient, use local generation or ask for a revised projection. Generate bulk rows, values constrained by database rules, and key assignments locally.

Bound requests and responses before making a call. Prefer small typed suggestions over generated row batches. Validate output locally and use the same review and write policy as local plans. Compare cost per accepted preview and valid-plan rate on synthetic fixtures before adding caching, another model, or a retry path. Keep provider content and secrets out of measurement logs.

## Planned seeding pipeline

1. Select single table or explicitly selected related table scope. Inspect live metadata only; classify unsupported engines. Show exact tables and counts.
2. Build dependency graph from FK constraints, not guessed column names. For single table with external FK require approved local existing key selection (never send keys to provider), or stop. For related tables include required parents after user approval; topological ordering. Composite keys and generated IDs handled as tuples. Cycles: use supported deferred constraints or nullable two-pass update after review; otherwise reject. Never disable FK checks.
3. Provider returns JSON only: semantic field hints or bounded synthetic values conforming to strict schema; reject unknown fields, instructions, SQL strings as commands, invalid JSON, excessive output. Treat all metadata and responses as untrusted (prompt injection). Prefer deterministic local generators for bulk data, PKs and FK assignment. No real PII; use example.test addresses.
4. Validate names, types, ranges, length, nullability, uniqueness, checks, identity/default/generated fields, FK existence and database-specific constraints. For server-generated IDs obtain returned IDs safely and map child rows. Never guess key sequence or reuse arbitrary IDs. Existing data uniqueness checked locally and enforced at insert; conflicts rollback or report partial if non-atomic (v1 reject non-atomic related plans).
5. Preview synthetic rows, graph, row counts, target, reversibility, and SQL/operation plan. User confirms. Freeze plan fingerprint and expiry. Recheck metadata, permissions, constraints and preconditions before executing parameterized inserts in transaction. Insert only; no UPDATE/DELETE except explicitly reviewed nullable cycle completion (defer to later version). No automatic retry on ambiguous commit.
6. Report inserted counts and audit operation metadata, never log provider key or raw rows. Rollback on validation or transaction error. No cross-connection seeding.

V1 relational seed support first; MongoDB single-collection synthetic documents later after schema validation support; Redis seeding deferred until key collision/TTL/type policy exists. Related-table seeding is relational only; do not invent relationships for NoSQL.
