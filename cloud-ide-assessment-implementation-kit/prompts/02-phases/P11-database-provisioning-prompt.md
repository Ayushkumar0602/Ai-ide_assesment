# P11 — Database Provisioning Prompt

```text
Implement the optional DatabaseProvider and candidate-specific database binding.

The platform must not assume every workspace needs a database.

Initial engines may include MongoDB, PostgreSQL, Redis, and SQLite, but only enable engines that have tested isolation and operational support.

Requirements:
- DatabaseBinding maps workspace to engine, version, shard/instance, database identity, and secret reference.
- Shared sharded database fleet is the default candidate isolation model where engine semantics allow it.
- Unique candidate credentials and minimum grants.
- Connection pooling and per-candidate connection limits.
- Query/statement timeout, storage and workload monitoring.
- Dedicated DB process/instance class for cases requiring stronger isolation or incompatible features.
- SQLite uses workspace-local file storage.
- Credentials are injected at runtime and never stored in images/logs.
- Revoke credentials and apply retention/cleanup on finalization.

Add cross-candidate authorization tests, connection saturation tests, noisy-neighbor tests, shard failure tests, restore tests, and secret-redaction tests. Document engine-specific limits; do not claim a database-per-candidate model is strongly isolated merely because database names differ.
```

---
