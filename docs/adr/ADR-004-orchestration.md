# ADR-004: Cell Orchestration (Kubernetes + Custom Workspace Controller)

- **Status:** Proposed
- **Date:** 2026-12-28
- **Owners:** Platform Architecture & SRE
- **Related decisions:** ADR-002, ADR-003, ADR-009

## Context
The platform must place, monitor, lease, checkpoint, drain, and reclaim candidate workspaces across regional execution fleets while enforcing admission control during assessment spikes and keeping the control plane resilient to controller restarts.

## Decision drivers
- Leverage proven container/node scheduling primitives without premature custom scheduler engineering.
- Domain-specific placement rules: admission control, reserved capacity, cell saturation, database pool locality, and image prewarming.
- Explicit Kubernetes scale ceilings (v1.38 large-cluster guidance cites up to 5,000 nodes / 150,000 Pods / 110 Pods per node as design boundaries, not guaranteed economic capacity).
- Crash recovery and reconciliation after controller restarts.

## Options considered

### Option A: Kubernetes per regional cell + custom Rust `workspace-controller`
- **Benefits:** Uses Kubernetes for node lifecycle, cgroups, CSI/ephemeral storage, `RuntimeClass`, and `NetworkPolicy`, while `workspace-controller` owns domain admission control, logical workspace state machine, leases/heartbeats, and reconciliation.
- **Drawbacks:** Kubernetes API server / etcd limits cap single-cluster size, requiring multi-cluster/multi-cell topology at scale.
- **Failure modes:** API server throttling during massive synchronized assessment starts if admission control and prewarming are absent.

### Option B: Custom bare-metal/VM scheduler replacing Kubernetes
- **Benefits:** Full control over placement latency and high-density host packing without etcd limits.
- **Drawbacks:** Massive operational and engineering burden (node health, networking, storage, upgrades, autoscaling) before product validation.
- **Failure modes:** Long delay to initial vertical slice; fragile homegrown infrastructure.

## Decision
1. **Use Kubernetes per regional cell** as the initial fleet orchestrator, staying well below published Kubernetes cluster limits (see ADR-009).
2. **Implement a domain-focused `workspace-controller` in Rust** that owns admission control, capacity reservation, workspace lifecycle state transitions (`REQUESTED -> RESERVED -> PROVISIONING -> READY -> ACTIVE -> ... -> TERMINATED`), lease/heartbeat expiry, and periodic reconciliation against `ExecutionProvider`.
3. **Do not replace the Kubernetes pod scheduler initially.** Use Kubernetes scheduling primitives (node pools, taints/tolerations, topology spread, resource requests/limits) and only introduce custom bin-packing or host-agent multiplexing behind `ExecutionProvider` if empirical benchmarks require it.

## Consequences
- **Positive:** Fast, reliable orchestration path with clear separation between domain state (PostgreSQL) and physical runtime state (Kubernetes).
- **Negative:** Requires careful rate-limiting and prewarming of Pod creation calls during synchronized assessment spikes.
- **Neutral:** `workspace-controller` must expose idempotent reconciliation loops safe under leader failover.

## Security and privacy implications
- `workspace-controller` holds cluster-scoped RBAC only in the cell's control namespace/operator boundary; candidate Pods receive zero Kubernetes API credentials (`automountServiceAccountToken: false`).

## Operations and observability
- Monitor controller reconciliation queue depth, placement failure rate, admission rejections, Pod scheduling latency, API server request latency/429s, and lease expiration recovery counts.

## Validation / benchmark plan
**Benchmark requirement:** Measure synchronized burst creation of `100`, `500`, and `1,000` workspaces in a single test cell cluster (with pre-pulled vs. uncached images) to establish safe Pod creation rate limits, API server headroom, and node autoscaler warm-up lead time.

## Revisit trigger
- Synchronized assessment start rates exceed Kubernetes Pod scheduling throughput despite prewarming and multiple cells; or
- Host-agent packing (ADR-002 Option B) proves necessary for unit economics.
