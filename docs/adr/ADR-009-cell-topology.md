# ADR-009: Regional Cell Topology, Session Directory, and Capacity Boundaries

- **Status:** Proposed
- **Date:** 2026-12-28
- **Owners:** Platform Architecture & SRE
- **Related decisions:** ADR-002, ADR-004, ADR-005, ADR-006

## Context
Large scheduled assessments create sharp regional concurrency spikes. Putting all global workloads into a single Kubernetes cluster or a single global control-plane bottleneck creates catastrophic blast radius, exceeds documented Kubernetes cluster design limits (v1.38 large-cluster guidance cites up to 5,000 nodes / 150,000 Pods / 110 Pods per node as a reference configuration ceiling, not a guaranteed density target), and forces interactive traffic across continents.

## Decision drivers
- Blast-radius containment: a cluster, node pool, or regional cell failure must affect only one bounded cell.
- Low-latency interactive IDE/terminal/preview routing directly to the owning cell.
- Explicit admission control so overload queues or rejects gracefully rather than destabilizing active candidates.
- Empirically derived cell capacity limits (no unverified million-session claims).

## Options considered

### Option A: Bounded Regional Cells + Global Session/Workspace Directory
- **Benefits:** Each regional cell is an autonomous failure and capacity unit containing its own execution Kubernetes cluster(s), `edge-gateway` pool, `workspace-controller`, `host-agent` fleet, Redis lease cache, cell-local database shard pool, and observability stack. A global directory maps `session_id` / `workspace_id -> cell_id + route_endpoint` so existing interactive traffic flows straight to the owning cell.
- **Drawbacks:** Requires cell-aware placement logic, directory synchronization, and cross-cell capacity visibility.
- **Failure modes:** Cell saturation rejects/queues new allocations; cell outage requires either cell recovery or workspace rehydration from S3 checkpoints in a healthy regional cell (per declared DR/RTO policy).

### Option B: Single mega-cluster per region (or global)
- **Benefits:** Simpler initial routing (no cell directory).
- **Drawbacks:** Single control-plane/etcd blast radius, hard Kubernetes scaling ceilings, noisy-neighbor control-plane throttling across concurrent assessments.

## Decision
1. **Adopt a bounded cell-based architecture:**
   - Every workspace is assigned to exactly one `CellId` at placement (`RESERVED`) and recorded in a global directory (`PostgreSQL` + rebuildable gateway routing cache in `Redis`).
   - Interactive traffic (`edge-gateway` -> `workspace-agent` / `IdeProvider` / preview) routes directly within the owning cell—never traversing a central global DB on every keystroke or PTY frame.
2. **Enforce cell-level admission control before runtime allocation:**
   - `workspace-controller` checks cell headroom (CPU, RAM, NVMe, IOPS, FDs, Pod count, DB shard pool capacity, gateway connections, pre-pulled image readiness) and rejects/queues new requests when safety headroom is exhausted.
3. **Design Phase 1–2 for single-cell local/dev operation while keeping `CellId` as a first-class typed field** in domain models, placement records, telemetry, and routing contracts so multi-cell expansion requires no domain rewrite.
4. **Never assume a single cluster or untested cell limit can serve arbitrary concurrency.** Scale out by adding bounded cells whose safe capacity has been measured empirically.

## Consequences
- **Positive:** Bounded failure domains, predictable scaling unit (`1 cell`), and clean regional latency localization.
- **Negative:** Early plumbing must carry `CellId` and routing lookup even when only one cell is deployed initially.
- **Neutral:** Prewarming jobs (image pre-pull, gateway/DB pool warm-up) target specific cells ahead of scheduled cohorts.

## Security and privacy implications
- Cell credentials, Kubernetes control planes, and cell-local DB shards are isolated per cell; compromising one cell's runtime plane must not grant lateral access to other cells.
- Routing tokens returned by the directory remain bound to verified `(organization_id, assessment_id, candidate_id, session_id, workspace_id, cell_id)`.

## Operations and observability
- Track active workspaces vs. safe cell ceiling, admission rejection/queue rate, directory lookup latency, and cross-cell health status.
- Support draining an entire cell from new placement (`draining` state) for maintenance or incident mitigation without terminating active sessions immediately.

## Validation / benchmark plan
**Benchmark requirement:** Establish one cell's measured maximum safe workspace capacity across all 8 workload profiles (`P15`), including synchronized assessment-start bursts, host drain recovery, and gateway failover, before sizing multi-cell production footprints.

## Revisit trigger
- Directory read latency or cross-region metadata replication conflicts arise during multi-region active-active rollouts, requiring partitioned regional metadata ownership.
