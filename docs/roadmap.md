# Implementation sequence and acceptance
0. Review the WebKit demo on macOS. Verify driver versions, licenses and supported platforms before adding live adapters.
1. Native shell, keyboard navigation, connection selector, OS vault, SQLite read-only adapter. Test UI responsiveness and no secret logging.
2. PostgreSQL/MySQL/SQL Server adapters; introspection and streaming; database/schema/table creation via dialect-specific forms and manual editor. Integration fixtures and cancellation tests.
3. Visual schema and staged row edits; conflict tests with two concurrent sessions; transactional/nontransactional behavior, typed confirmation, read-only enforcement.
4. MongoDB document workspace and Redis key workspace. Qualify engine capabilities and file modes. Release the offline read-query converter only for engine pairs supported by semantic fixture tests.
5. BYOK relational seeding, strict JSON parser and dependency planner; tests for composite FK, cycles, generated IDs, duplicate keys, injection, stale schema, failed transactions.
6. Release hardening: fuzz parsers, credential and TLS review, audit redaction, crash recovery, backup guidance, and repeatable performance benchmarks. Qualify Apple Silicon, Intel Mac, Windows x64, and Linux x64 with native checks and trusted packages. Qualify Windows on Arm separately. [Release gates](native-release.md)

Acceptance: every supported feature tested on declared DB versions; no silent overwrite or unknown-write retry; protected sessions cannot mutate via UI or raw commands; UI remains responsive under slow network and large results; provider receives approved schema only. Independent security and QA review required. This is a plan, not a claim of production readiness.
