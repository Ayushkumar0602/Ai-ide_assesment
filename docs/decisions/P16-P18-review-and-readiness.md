# P16–P18 Security, LLD, and Release Readiness Review

- **Date:** 2026-12-28
- **Scope:** Implemented vertical slice and core platform crates (`P0` through `P15`)

## 1. P16 Security Review

### Verified Mitigations (Backed by Automated Tests)
- **Multi-tenant & Workspace Ownership:** Enforced via `AuthContext` (`crates/security`) across `control-plane-application`, `api-http` (`AuthenticatedCaller` `FromRequestParts` runs before JSON deserialization), `workspace-agent`, `edge-gateway`, `database-provider`, `ai-gateway`, and `grading-worker`.
- **Archive & Filesystem Containment:** `SafeUnpacker` (`services/environment-builder`) rejects malformed ZIPs, `../` traversal, Unix symlink escapes, oversized files, and decompression bombs. `FileSyncStore` (`agents/workspace-agent`) validates canonical workspace root containment, rejects symlinks/sockets/devices/FIFOs, uses atomic temp-file + `sync_all` + `rename`, and enforces freeze barriers.
- **Preview SSRF & Origin Isolation:** `edge-gateway` blocks `169.254.169.254`, link-local/multicast/unspecified IPs, privileged ports `< 1024`, path traversal, and unsafe redirect targets (`Policy::none()` + location check), while returning CSP + isolated origin headers.
- **Read-Only AI & Hidden Grader Isolation:** `ai-gateway` exposes zero write/shell tools, strips `.hidden*`, `grading/`, `secrets`, and `.env` paths, wraps repository content in `<UNTRUSTED_REPOSITORY_DATA>` tags, and enforces per-candidate request/token budgets. `grading-worker` freezes workspace writes before creating immutable submissions and runs hidden tests via a separate `HiddenGraderSandbox`.
- **Secret Redaction:** `Redacted<T>` masks credentials in `Debug`/`Display` (`crates/telemetry`, `crates/database-provider`).

### Open High/Medium Findings Before Public Pilot (Requires Live Infrastructure Wiring)
1. **[Blocker for Prod] Token Verification:** `BearerScaffoldAuthenticator` in `services/control-plane/crates/bootstrap/src/main.rs` and `x-gateway-auth` in `services/edge-gateway/src/lib.rs` are local/dev scaffolding and must be replaced with cryptographic OIDC JWT / signed session-ticket verification and mTLS before external deployment.
2. **[High for Prod] Live Sandbox & NetworkPolicy Execution:** `KubernetesExecutionProvider`, `BuildSandbox`, `HiddenGraderSandbox`, and `RegionalDatabaseProvider` enforce contracts and hardened specs in Rust, but require live Kubernetes (`kube-rs`), `gVisor` (`runsc`), CNI `NetworkPolicy`, BuildKit, S3, and NATS JetStream adapters plus cluster-level penetration tests.

## 2. P17 Code Quality & LLD Review
- **Dependency Direction:** `scripts/check-domain-boundaries.sh` verifies `control-plane-domain` has zero HTTP, SQLx, Redis, NATS, or Kubernetes dependencies.
- **Rust Safety & Concurrency:** Workspace lints enforce `unsafe_code = "forbid"` and `clippy::{unwrap_used, expect_used, panic, todo, unimplemented, dbg_macro} = "deny"` across all production code. Async operations use `tokio::time::timeout` and bounded buffers (`ProcessManager` line cap, `PtyManager` ring buffer, `FileSyncStore` coalesced watch queue).
- **Idempotency & Optimistic Concurrency:** Session creation, workspace creation, file `op_seq`, submission finalization, and grading evaluation are idempotent; state transitions use `StateVersion` optimistic locking (verified against live PostgreSQL 16).

## 3. P18 Release Readiness Recommendation
- **Recommendation:** **NO-GO for public production** (ready for **Phase 2–6 local vertical-slice review and cluster adapter integration**).
- **Remaining Gates for Production GO:**
  1. Wire cryptographic OIDC JWT auth + mTLS + live `kube-rs`, BuildKit, S3, NATS JetStream, and real DB fleet drivers.
  2. Run `ADR-001` (`code-server` vs `OpenVSCode Server`) and `ADR-003` (`gVisor`) empirical cluster benchmarks across all 8 profiles in `crates/capacity-model` (`P15`).
  3. Populate numeric `p95`/`p99` SLO targets in `docs/slo/workspace-experience-slos.md` from measured load/soak/chaos tests.
