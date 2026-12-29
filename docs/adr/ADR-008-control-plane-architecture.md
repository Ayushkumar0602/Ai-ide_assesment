# ADR-008: Control-Plane Modular Monolith Architecture

- **Status:** Proposed
- **Date:** 2026-12-28
- **Owners:** Platform Architecture & Core Engineering
- **Related decisions:** ADR-002, ADR-007, ADR-009

## Context
The platform spans several cohesive control-plane bounded contexts—identity/authorization, assessment authoring/versioning, environment catalog/build metadata, candidate session lifecycle, workspace metadata, database bindings, submission records, and audit events—alongside distinct runtime/security-boundary components (`edge-gateway`, `workspace-controller`, `environment-builder`, `ai-gateway`, `grading-worker`, `host-agent`, `workspace-agent`). Splitting every control-plane noun into its own microservice early would create distributed transaction headaches, network latency, and boilerplate without scaling or security benefits.

## Decision drivers
- Maintain strict bounded-context isolation and clean hexagonal layering (`domain` / `application` / `ports` / `adapters`).
- Keep deployables aligned with real scaling, security, or failure boundaries—not arbitrary nouns.
- Prevent a generic `common` crate dumping ground.
- Preserve future extractability of any bounded context if scaling demands it.

## Options considered

### Option A: Modular Rust monolith (`services/control-plane`) + small set of boundary-driven deployables
- **Benefits:** Single transactional PostgreSQL boundary for control-plane invariants (assessments, versions, sessions, workspace records, outbox), fast local development, strict Rust crate-level dependency enforcement (`domain` has zero DB/HTTP/K8s deps), and easy deployment. Separate deployables exist only where security/scaling/failure boundaries require them (`edge-gateway`, `workspace-controller`, `environment-builder`, `ai-gateway`, `grading-worker`, `host-agent`, `workspace-agent`).
- **Drawbacks:** Requires discipline to prevent cross-module direct SQL queries or tangled domain imports inside the monolith.
- **Failure modes:** Unbounded concurrency or lock contention in one endpoint affecting other control-plane endpoints if not properly isolated via pools/semaphores.

### Option B: Microservice per domain noun (`assessment-service`, `session-service`, `submission-service`, `policy-service`, etc.)
- **Benefits:** Independent deployment per small entity.
- **Drawbacks:** Cross-service sagas for simple invariants (e.g., session creation + workspace request + assessment version lock), duplicated boilerplate, and operational sprawl. Explicitly discouraged in `AGENTS.md` and `production-plan.md`.

## Decision
1. **Structure `services/control-plane` as a modular Rust monolith** with internal Cargo crates enforcing dependency direction:
   - `domain`: pure Rust entities, typed IDs, explicit state machines, domain errors (zero dependencies on `axum`, `sqlx`, `redis`, `async-nats`, `kube`, or cloud SDKs).
   - `application`: use cases, command/query handlers, authorization checks, transaction boundaries.
   - `ports`: narrow traits (`AssessmentRepository`, `SessionRepository`, `WorkspaceRepository`, `EventPublisher`, `Clock`, `IdGenerator`).
   - `adapter-postgres`, `adapter-redis`, `adapter-messaging`, `api-http`, `bootstrap`.
2. **Enforce module boundaries:** each bounded context owns its tables and invariants; cross-module interaction goes through application/domain ports, never direct cross-module SQL writes.
3. **Keep shared crates minimal and purposeful:** `platform-types`, `contracts`, `config`, `telemetry`, `security`, `storage`, `test-support`—never a generic `common` crate.
4. **Extract a module into its own deployable only when justified by an ADR** showing distinct scaling, security isolation, or failure-domain requirements.

## Consequences
- **Positive:** Atomic ACID transactions for assessment publish, idempotent session start, and submission finalization; clean Rust compile-time boundary checks.
- **Negative:** All control-plane HTTP APIs share process scaling (mitigated by stateless horizontal replicas behind load balancer + separate data/build/grading/AI deployables).
- **Neutral:** Database migrations live cleanly under `services/control-plane/migrations/`.

## Security and privacy implications
- Every application command enforces `(organization_id, assessment_id, candidate_id, session_id, workspace_id)` authorization context.
- HTTP adapters perform schema/input validation and auth extraction only; no business or authorization logic lives solely in HTTP handlers or frontend code.

## Operations and observability
- Expose health/readiness endpoints, structured OpenTelemetry spans with correlation IDs, and bounded connection/task pools.
- Reject `unwrap()`/`expect()` in production crates via clippy lints (`clippy::unwrap_used`, `clippy::expect_used`).

## Validation / benchmark plan
**Benchmark requirement:** Benchmark `control-plane` stateless horizontal scaling under synchronized assessment-start bursts (`POST /v1/sessions`, `POST /v1/workspaces`, `POST /v1/workspaces/{id}/finalize`) measuring PostgreSQL connection pool saturation and `p95`/`p99` API latency.

## Revisit trigger
- One control-plane module (e.g., high-volume audit ingestion or heavy cohort scheduling) exhibits vastly different scaling/resource characteristics causing contention for interactive session control APIs.
