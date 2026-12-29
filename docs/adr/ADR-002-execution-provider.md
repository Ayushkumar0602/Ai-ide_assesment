# ADR-002: Logical Workspace Contract and Execution Provider (`ExecutionProvider`)

- **Status:** Proposed
- **Date:** 2026-12-28
- **Owners:** Platform Architecture & Runtime Infrastructure
- **Related decisions:** ADR-001, ADR-003, ADR-004, ADR-005

## Context
A candidate's logical `Workspace` must survive browser disconnects, process crashes, and underlying host/Pod replacements without changing identity or losing acknowledged work. Coupling control-plane entities directly to Kubernetes `Pod` names, Docker container IDs, or VM instance IDs would lock the platform to one runtime substrate and prevent evolving toward denser host-packed sandboxes or stronger microVMs.

## Decision drivers
- Strict separation between logical `WorkspaceId` and ephemeral physical `RuntimeId` / `HostId`.
- Explicit idempotent lifecycle (`create`, `execute`, `checkpoint`, `terminate`) with bounded timeouts and cancellation.
- Support for heterogeneous workspace shapes (CLI-only, backend-only, frontend-only, full-stack, multi-service).
- Reversibility between Kubernetes Pods, host-agent-managed sandboxes, and microVMs.

## Options considered

### Option A: Narrow `ExecutionProvider` port backed initially by per-workspace Kubernetes OCI workloads
- **Benefits:** Clean domain boundary; fast time-to-delivery using standard Kubernetes scheduling, cgroups, and NetworkPolicies for the first vertical slice; allows swapping in host-packed or microVM providers later without changing `control-plane` domain logic.
- **Drawbacks:** One Pod per workspace adds Kubernetes API/kubelet/pause-container overhead at very high density.
- **Failure modes:** Pod eviction or node loss marks the runtime `DEGRADED`, requiring controller reconciliation to allocate a new `RuntimeId` while preserving `WorkspaceId`.

### Option B: Custom `host-agent` packing multiple sandboxes directly onto bare-metal/VM hosts from day one
- **Benefits:** Lower orchestration overhead per workspace and faster warm allocation at high density.
- **Drawbacks:** Requires building custom bin-packing, CNI/network namespace plumbing, disk quota enforcement, and node drain logic before validating the first vertical slice.
- **Failure modes:** Higher initial operational risk and slower Phase 2 delivery.

### Option C: MicroVM (`Firecracker` / Kata) per workspace as the sole day-one provider
- **Benefits:** Strong hardware-virtualized kernel isolation.
- **Drawbacks:** Requires nested virtualization or bare-metal nodes, custom rootfs/snapshot/network tooling, and adds guest kernel memory overhead.
- **Failure modes:** Infrastructure friction in standard cloud Kubernetes clusters delays initial product validation.

## Decision
1. **Define a narrow `ExecutionProvider` port** in the orchestration layer:
   - `create(spec: WorkspaceRuntimeSpec) -> Result<RuntimeHandle, ExecutionError>`
   - `execute(runtime: &RuntimeId, req: ExecRequest) -> Result<ExecHandle, ExecutionError>`
   - `checkpoint(runtime: &RuntimeId, target: CheckpointTarget) -> Result<CheckpointRef, ExecutionError>`
   - `terminate(runtime: &RuntimeId) -> Result<(), ExecutionError>`
   - `status(runtime: &RuntimeId) -> Result<RuntimeStatus, ExecutionError>`
2. **Start with a Kubernetes workload adapter** (`adapter-k8s`) implementing `ExecutionProvider` for Phase 2–3, keeping all Kubernetes types strictly inside the adapter crate.
3. **Keep `WorkspaceId` independent of `RuntimeId` and `HostId`** in PostgreSQL, gRPC contracts, and public REST APIs.
4. **Retain provider pluggability** so a `host-agent`-packed sandbox provider or `Firecracker` microVM provider (see ADR-003) can be selected per workload isolation class later.

## Consequences
- **Positive:** Domain and API contracts remain stable across runtime migrations; Phase 2 delivers end-to-end workspaces quickly.
- **Negative:** Early production deployments inherit Kubernetes Pod density limits until a denser provider is benchmarked if needed.
- **Neutral:** Every `ExecutionProvider` implementation must pass a shared contract test suite covering idempotency, timeouts, cancellation, and cleanup.

## Security and privacy implications
- No provider may grant privileged mode, host PID/IPC/network namespaces, host Docker sockets, or Kubernetes service-account tokens to candidate workloads.
- Workspace identity ownership is verified at gateway/control-plane boundaries; runtime tokens are short-lived and scoped to one `WorkspaceId` + `RuntimeId`.

## Operations and observability
- Track `ExecutionProvider` operation latency (`create`, `checkpoint`, `terminate`), timeout rate, reconciliation lag, and runtime replacement count per cell.
- Support idempotent retries with `operation_id` so controller restarts never leak orphaned runtimes.

## Validation / benchmark plan
**Benchmark requirement:** Measure `ExecutionProvider.create` cold-start and warm-image-cached startup (`p50`/`p95`/`p99`), Pod/node density ceiling, and `terminate` cleanup latency across `10`, `100`, `500`, and `1,000` workspaces before selecting a high-density provider.

## Revisit trigger
- Kubernetes Pod-per-workspace density or API server churn becomes a measured bottleneck; or
- Security/isolation requirements mandate hardware virtualization (microVMs) for specific assessment tiers.
