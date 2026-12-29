# P9 — Terminal, Process, LSP, and DAP Prompt

```text
Implement developer-tool process management inside the workspace.

Terminal:
- Create PTY, attach stream, resize, send input, close, reconnect/resume where supported.

Processes:
- Start command using a workspace-scoped execution request.
- Assign process ID independent of OS PID.
- Capture logs/exit code/resource stats.
- Stop/terminate with bounded escalation.
- Support long-running processes separately from terminal panel visibility.

LSP/DAP:
- Start language servers/debug adapters lazily based on environment profile.
- Route protocol streams through workspace gateway.
- Enforce per-process quotas and idle lifecycle policy.
- Do not allow arbitrary extension-supplied host access.

Ensure no candidate can address another candidate's process or workspace. Add tests for process flooding, infinite output, PTY detach, runaway processes, cancellation, restart, and agent failure.
```

---
