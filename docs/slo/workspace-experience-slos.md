# Service Level Objective: Workspace Experience & Durability

## User promise
Authenticated candidates receive a ready, isolated browser IDE workspace promptly, acknowledged file saves survive browser disconnects, and finalized submissions are durably preserved for isolated hidden grading.

## Service boundary
Includes `edge-gateway`, `control-plane`, `workspace-controller`, `host-agent`, `workspace-agent`, `IdeProvider`, `grading-worker`, and S3 snapshot storage. Excludes external OIDC provider and third-party LLM outages (AI degrades independently).

## Indicator
- **IDE Ready Latency:** `workspace_ready_ms` (`p50` / `p95` / `p99`) from `POST /v1/workspaces` to `READY`.
- **File Save Ack Latency:** `file_sync_ack_ms` (`p50` / `p95` / `p99`) from mutation receipt to atomic write acknowledgement.
- **Checkpoint Freshness (RPO bound):** `checkpoint_age_seconds` across active workspaces.
- **Submission Durability:** Ratio of `finalize` requests producing verified `content_digest` snapshots in object storage without data loss.

## Target
*Pending empirical cluster benchmark per P15 (`production-plan.md` §13.3). Numeric p95/p99 targets must be populated from multi-node gVisor/IDE benchmarks, never guessed.*

## Error budget and policy
When burn rate exceeds 2x over 1 hour, freeze non-essential runtime catalog changes and prioritize cell headroom/stability.

## Alerting
- High `admission_rejections_total` -> page cell on-call (`workspace-recovery-and-host-drain.md`).
- Elevated `checkpoint_failures_total` -> page storage/cell on-call.
- `ai_provider_degraded` -> warning only; verify IDE/terminal remain unaffected.

## Failure modes
- Host loss (mitigated via S3 checkpoint restore and host drain).
- Cell saturation (mitigated via admission control and prewarming).
- AI provider outage (isolated via `CircuitBreaker` + `AiGatewayService`).

## Review cadence
Reviewed after every P15 load/soak benchmark cycle and prior to each assessment peak tier.
