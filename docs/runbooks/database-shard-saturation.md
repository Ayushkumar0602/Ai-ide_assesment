# Runbook: Database Shard Saturation

## Impact
New database-backed workspaces fail or queue with `ShardSaturated`, or existing candidates observe elevated query latency (`p95`) on a shared shard.

## Symptoms and detection
- `database_shard_saturation_ratio > 0.85` or `ShardSaturated` errors in `database-provider`.
- Elevated query duration or `ConnectionLimitExceeded` rejections.

## Immediate mitigation
1. Mark saturated shard unhealthy/full for new bindings so placement routes to healthy shards.
2. Verify per-candidate `max_connections` and `statement_timeout_ms` are enforced.

## Diagnosis
- Identify noisy-neighbor bindings via shard active connection and statement duration metrics (without logging query parameter literals).

## Recovery
1. Revoke stale bindings from `TERMINATED` workspaces (`revoke_and_cleanup`).
2. Route overflow or noisy assessments to `IsolationClass::Dedicated` or add a new bounded shard.

## Data integrity checks
- Confirm revoked bindings cannot acquire new connections (`CredentialsRevoked`).

## Communication
- Update assessment operations channel if new DB-backed sessions are queued.

## Follow-up
- Tune shard `max_bindings` and noisy-neighbor query timeouts based on observed workload.
