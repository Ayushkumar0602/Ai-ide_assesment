# Runbook: Workspace Host Failure and Safe Drain

## Impact
Candidates hosted on an impaired execution host experience temporary IDE/terminal disconnect (`ACTIVE -> DEGRADED -> RECOVERING`) while uncheckpointed edits up to the checkpoint interval are at risk if local NVMe fails catastrophically.

## Symptoms and detection
- Host agent heartbeat missing > 30s (`host_heartbeat_age_seconds`).
- Surge in `workspace_degraded_total` for a single `cell_id` / `host_id`.
- `workspace-controller` reconciliation logs showing `ExecutionProvider` timeouts.

## Immediate mitigation
1. Mark the affected host draining (`HostInventory::mark_draining(host_id, true)` / `HostAgent::start_draining`) so no new workspaces are placed on it.
2. Confirm admission control still has healthy headroom in the cell; pause non-critical prewarming if headroom < 15%.

## Diagnosis
- Inspect `workspace-controller` structured traces filtered by `cell_id` and `host_id` (never log candidate source or tokens).
- Check node disk/inode/memory pressure and `containerd` / `gVisor` (`runsc`) health.

## Recovery
1. Trigger `drain_host(host_id)` so active workspaces checkpoint (if reachable), transition `DEGRADED -> RECOVERING`, and re-provision onto healthy hosts with `WorkspaceId` unchanged.
2. Browser clients automatically reconnect via `POST /v1/workspaces/{id}/reconnect` and restart terminal/app processes cleanly.

## Data integrity checks
- Verify `latest_checkpoint.high_water_seq` matches restored `FileSyncStore::high_water_seq()`.
- Verify PostgreSQL `workspaces` optimistic `state_version` progressed cleanly without duplicate active runtimes.

## Communication
- Notify affected assessment organizers if `RTO` exceeds threshold; apply assessment timer extension policy if approved.

## Follow-up
- Record root cause, affected workspace count, measured RPO/RTO, and node replacement ticket.
