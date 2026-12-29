# P6 — Workspace Agent and Host Agent Prompt

```text
Implement a minimal workspace agent and host agent. Focus on process and file lifecycle, not the whole IDE.

Workspace agent responsibilities:
- Authenticated registration and heartbeat.
- Workspace-local file list/read/write/delete.
- Path containment and symlink validation.
- Atomic file writes and file version checks.
- PTY terminal creation/input/output/resize/close.
- Start/stop/list processes with explicit process IDs.
- Capture exit code, stdout/stderr, timestamps, resource metrics.
- Register/deregister service ports and readiness.
- Start/stop approved LSP/DAP processes when configured.
- Workspace checkpoint coordination.

Host agent responsibilities:
- Report allocatable CPU, memory, disk, IOPS, pids, file descriptors, and runtime health.
- Enforce workspace quotas.
- Own the selected ExecutionProvider adapter.
- Drain host safely.
- Report sandbox/runtime failures.

Hard constraints:
- Candidate requests must never address host PIDs or host filesystem paths.
- PTY output buffers must be bounded and apply backpressure.
- Commands require an allowlisted execution context and workspace identity.
- Every process has a timeout/resource policy and cancellation path.
- No untracked background tasks.
- The agent must recover/reconcile after its own restart.

Add unit tests, PTY integration tests, process crash tests, path traversal tests, quota tests, and reconnect/stream resume tests.
```

---
