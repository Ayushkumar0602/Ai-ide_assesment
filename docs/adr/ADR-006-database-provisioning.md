# ADR-006: Optional Database Provisioning and Tenant Isolation (`DatabaseProvider`)

- **Status:** Proposed
- **Date:** 2026-12-28
- **Owners:** Platform Architecture & Data Infrastructure
- **Related decisions:** ADR-002, ADR-010, ADR-011

## Context
Many assessments (CLI tools, frontend-only, stateless backend APIs) do not need a database at all, while full-stack assessments may require MongoDB, PostgreSQL, Redis, MySQL, or SQLite. Provisioning a dedicated physical database server per candidate by default would waste memory/compute and fail economically at high concurrency, yet sharing a database server naively introduces cross-tenant access and noisy-neighbor risks.

## Decision drivers
- Zero database cost when an assessment does not declare a database.
- Strong per-candidate authorization and credential isolation without assuming one physical DB server per candidate.
- Protection against connection exhaustion and noisy-neighbor queries.
- Clean abstraction (`DatabaseProvider` and `DatabaseBinding`) supporting shared sharded fleets, dedicated per-workspace DB instances, and workspace-local SQLite.

## Options considered

### Option A: `DatabaseProvider` with shared sharded regional database fleet as default + dedicated DB service class + local SQLite
- **Benefits:** Only provisions databases when declared in `EnvironmentDefinition`. Uses bounded regional shard pools with unique per-candidate database/schema/namespace, unique credentials, strict least-privilege grants, connection pooling, and per-candidate connection/timeout limits. Supports dedicated container/instance class when workloads require incompatible versions, superuser extensions, or strict noisy-neighbor isolation.
- **Drawbacks:** Shared database engines still share buffer pools/CPU/storage I/O on a shard, requiring strict shard admission limits and per-engine isolation validation (especially MongoDB vs. PostgreSQL).
- **Failure modes:** One candidate running unbounded queries/inserts degrades shard latency for neighbors if quotas/timeouts are misconfigured.

### Option B: One physical database container/pod per candidate workspace unconditionally
- **Benefits:** Simple process/cgroup isolation per candidate.
- **Drawbacks:** Severe baseline memory/CPU and startup penalty across thousands of concurrent workspaces; explicitly prohibited as the default in `AGENTS.md` and the production plan.

## Decision
1. **Make databases strictly optional**, provisioned only when declared in the validated `EnvironmentDefinition` service catalog.
2. **Implement a `DatabaseProvider` port and `DatabaseBinding` domain record** mapping `workspace_id -> (engine, version, shard_or_instance_id, logical_db_name, secret_ref, isolation_class)`.
3. **Default to a shared, bounded, sharded regional database fleet** where engine authorization allows strong per-database/user isolation:
   - Unique per-candidate database/namespace and short-lived credentials injected via runtime secret channel (never baked into OCI images or logged).
   - Strict connection limits (`max_connections`), query/statement timeouts, and storage quotas where supported.
   - Network access restricted strictly to the owning workspace's network identity.
4. **Provide two additional isolation classes under the same `DatabaseProvider` interface:**
   - `local-file`: SQLite stored inside the candidate's workspace filesystem (no external DB server).
   - `dedicated`: Dedicated DB instance/sidecar for assessments needing admin privileges, custom extensions, incompatible versions, or strict resource isolation.
5. **Only enable engines in production after passing engine-specific isolation, quota, noisy-neighbor, and cleanup verification** (starting with PostgreSQL, MongoDB, Redis, and SQLite as validated).

## Consequences
- **Positive:** Dramatically lower memory/CPU per database-backed candidate and zero overhead for non-DB assessments.
- **Negative:** Requires careful operational management of shard placement, connection poolers, and engine-specific quota enforcement (notably MongoDB resource fairness).
- **Neutral:** Credentials must be reliably revoked and logical databases wiped/archived upon workspace finalization.

## Security and privacy implications
- Never claim strong isolation merely because database names differ; enforce engine-level authentication, per-DB/schema RBAC, TLS, and network identity binding.
- Redact connection strings/passwords from logs, traces, terminal output wrappers where possible, and AI context.
- Revoke candidate DB credentials immediately on `FINALIZING`/`TERMINATED`.

## Operations and observability
- Monitor per-shard CPU, memory, IOPS, storage saturation, active connection count vs. pool limit, `p95` query latency, and provisioning/revocation failures.
- Enforce shard-level admission thresholds so saturated shards stop accepting new bindings cleanly.

## Validation / benchmark plan
**Benchmark requirement:** For each supported engine (PostgreSQL, MongoDB, Redis):
- Run cross-candidate authorization penetration tests (Candidate A attempting to read/write/list Candidate B's DB);
- Run noisy-neighbor stress tests (runaway query/collection growth/connection flood by Candidate A while measuring Candidate B latency);
- Measure provisioning latency, credential revocation latency, and max safe bindings per shard.

## Revisit trigger
- An engine's shared-shard noisy-neighbor controls prove insufficient in benchmarking, requiring dedicated per-assessment or per-workspace database pools for that engine.
