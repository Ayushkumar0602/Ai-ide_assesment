# P8 — Workspace File Synchronization Prompt

```text
Design and implement a versioned workspace file synchronization protocol.

Requirements:
- Workspace ID and session identity authorization on every operation.
- Operations: list, stat, read, create, update, rename, delete, watch.
- Monotonic operation sequence and file revision/version.
- Content hash and size checks.
- Atomic writes where possible.
- Explicit conflict response for stale version.
- Chunked/resumable upload for large files.
- Coalesced watch events and bounded queues.
- Reconnect with last acknowledged sequence.
- Periodic durable checkpoint with explicit RPO.
- Reject absolute paths, `..`, symlink escapes, device files, sockets, and disallowed file types.
- Avoid writing every keystroke as a DB row; sync bounded edit batches.

Define the protocol in a versioned contract. Add property tests for path normalization and state convergence. Add tests for out-of-order messages, duplicate messages, disconnect during write, reconnect, conflict, large file, and workspace finalization race.
```

---
