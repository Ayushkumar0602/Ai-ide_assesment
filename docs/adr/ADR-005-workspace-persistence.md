# ADR-005: Workspace Persistence, Write Acknowledgements, and Recovery (RPO / RTO)

- **Status:** Proposed
- **Date:** 2026-12-28
- **Owners:** Platform Architecture & Storage
- **Related decisions:** ADR-002, ADR-007, ADR-009

## Context
Candidates edit repositories, run `npm install`/builds producing thousands of small files, and expect edits to survive browser disconnects, process crashes, and recoverable host failures. At the same time, writing every keystroke directly to PostgreSQL or running heavy network-attached block storage IOPS for `node_modules` across thousands of workspaces would cause severe latency and cost bottlenecks.

## Decision drivers
- Fast local filesystem I/O for compilers, bundlers, Git, and package trees.
- Clear durability contract: browser edits acknowledged only when safely persisted to the workspace working filesystem; periodic/event-driven durable checkpoints to object storage.
- Explicit separation between filesystem recovery and running process recovery (never claim process state is magically preserved on host replacement).
- Bounded, measurable RPO and RTO.

## Options considered

### Option A: Local NVMe active working directory + periodic & event-triggered S3 object checkpoints
- **Benefits:** Native local-disk performance for builds, tests, `node_modules`, and Git; S3-compatible object storage provides cheap, durable, cross-AZ snapshots and immutable submission artifacts without per-workspace CSI PVC attach/detach latency.
- **Drawbacks:** Uncheckpointed edits on a sudden physical host failure can be lost up to the checkpoint interval (bounded RPO). Restoring on a new host rehydrates the workspace filesystem, after which processes/terminals must restart.
- **Failure modes:** Host NVMe failure loses delta since last checkpoint; excessive checkpoint frequency creates S3/network write amplification.

### Option B: Network Block Storage (CSI PVC / EBS / PD) per workspace
- **Benefits:** Survives pod rescheduling on a healthy AZ if block volume reattaches.
- **Drawbacks:** Cloud CSI attach/detach latency during failover, AZ-pinned failure domains, per-volume provisioning limits/IOPS caps, and high cost per GB-hour for mostly idle or ephemeral `node_modules`.
- **Failure modes:** Multi-attach race during fast failover; CSI volume attach storms during synchronized assessment starts.

### Option C: Storing every file/keystroke in PostgreSQL
- **Benefits:** Transactional consistency.
- **Drawbacks:** Completely unworkable for `node_modules`, build artifacts, Git objects, compilers, and high-frequency editor/terminal workloads.

## Decision
1. **Use fast host-local ephemeral storage (local NVMe where available) for the active workspace filesystem** coupled with **durable checkpoints to S3-compatible object storage**.
2. **Enforce an explicit write-acknowledgement contract (`workspace-agent`):**
   - File mutations carry `workspace_id`, `path`, monotonic `op_seq`, `expected_rev`, `sha256`, and `size`.
   - `workspace-agent` validates path containment, verifies `expected_rev` (returning `VERSION_CONFLICT` on mismatch), performs an atomic temp-file write + rename, advances `high_water_seq`, and sends `FileAck`.
   - Edits are synced in bounded batches—never one PostgreSQL write per keystroke.
3. **Checkpoint strategy:**
   - Trigger incremental/content-addressed checkpoints periodically (baseline config target: 30s, subject to benchmark tuning) and on key lifecycle events (explicit save bursts, pre-drain, pre-finalization).
   - Exclude rebuildable/ignorable cache bloat where policy permits only if reproducible, while **always** preserving candidate-modified source and Git state; submission snapshots freeze the exact `final_high_water_seq` state.
4. **Honest recovery semantics:** Host failure triggers `ACTIVE -> DEGRADED -> RECOVERING`, restores the latest durable checkpoint onto a healthy host, and transitions to `READY` so IDE/terminals/services can restart cleanly.

## Consequences
- **Positive:** High build/test I/O speed, no CSI attach bottlenecks during start spikes, and clean immutable submission artifacts in S3.
- **Negative:** A sudden ungraceful node loss has a non-zero RPO bounded by the checkpoint interval, and running processes do not live-migrate across hosts.
- **Neutral:** Requires `workspace-agent` checkpointing and restore tooling with content-digest verification.

## Security and privacy implications
- All checkpoints and submission snapshots are encrypted at rest (SSE/KMS), tenant-scoped by prefix/metadata, and verified via SHA-256 content digests.
- Path containment and symlink escape checks run before any local filesystem write or checkpoint archive extraction.
- Retention/deletion jobs purge expired workspace checkpoints according to assessment data-retention policy.

## Operations and observability
- Monitor checkpoint duration, checkpoint failure rate, **checkpoint age** (time since last successful durable checkpoint for active workspaces), local disk/inode usage, and restore duration.
- Alert when `checkpoint_age` breaches configured RPO warning threshold.

## Validation / benchmark plan
**Benchmark requirement:** Establish empirical targets before publishing customer SLAs:
- **File save ack latency (`p50`/`p95`/`p99`)** under concurrent edits;
- **Checkpoint throughput & S3 write amplification** at 30s intervals across `100` and `500` active workspaces (especially during `npm install` / build bursts);
- **Measured RPO** (max acknowledged edit age at crash) and **Measured RTO** (host loss detection + reschedule + S3 rehydrate + IDE ready).

## Revisit trigger
- Benchmark shows S3 checkpointing cannot sustain target RPO under peak write rates; or
- Assessment workloads require transparent cross-node block-storage persistence despite CSI attach overhead.
