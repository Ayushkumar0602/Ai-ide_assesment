# P5 — Workspace Orchestrator Prompt

```text
Implement the Workspace domain and controller behind an ExecutionProvider interface.

The logical Workspace must not depend on Kubernetes Pod ID, container ID, host ID, or VM ID.

Required capabilities:
- Create workspace from an immutable assessment/environment version.
- Reserve capacity before allocating runtime.
- Select a cell/host/provider using hard resource constraints and placement score.
- Maintain explicit state machine and versioned transitions.
- Use leases/heartbeats to detect lost owners.
- Reconcile desired state after controller restart.
- Support reconnect without recreating workspace.
- Support checkpoint and finalization barriers.
- Support idempotent create/start/stop/checkpoint/terminate operations.

Initial provider may use a Kubernetes workload. Keep Kubernetes types inside the adapter. Do not expose Kubernetes objects in domain models or public APIs.

Tests must cover duplicate create, scheduler overcommit, stale heartbeat, host drain, provider timeout, repeated terminate, controller restart/reconciliation, and placement rejection.
```

---
