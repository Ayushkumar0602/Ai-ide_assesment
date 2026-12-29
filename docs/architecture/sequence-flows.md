# Sequence Flows

- **Status:** Baseline (Phase 0 / P1)
- **Last updated:** 2026-12-28
- **Source of truth:** [production-plan.md](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/docs/architecture/production-plan.md), [AGENTS.md](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/AGENTS.md)

## 1. Recruiter upload, analysis, build, and immutable publish

```mermaid
sequenceDiagram
    autonumber
    actor Recruiter
    participant CP as Control Plane
    participant S3 as Object Store
    participant NATS as NATS JetStream
    participant Builder as Environment Builder
    participant Proxy as Package Proxy
    participant OCI as OCI Registry

    Recruiter->>CP: POST /v1/assessments (draft)
    Recruiter->>CP: Upload repo archive
    CP->>S3: Store immutable repo artifact + sha256 digest
    CP->>NATS: Enqueue AnalyzeRepositoryJob (idempotency_key)
    Builder->>NATS: Consume AnalyzeRepositoryJob
    Builder->>S3: Fetch archive, safe unpack (no traversal/symlink escape/bombs)
    Builder-->>CP: Proposed EnvironmentDefinition + confidence score + questions
    Recruiter->>CP: Review & confirm EnvironmentDefinition (v1)
    CP->>NATS: Enqueue BuildEnvironmentJob (manifest digest)
    Builder->>NATS: Consume BuildEnvironmentJob
    Builder->>Proxy: Resolve pinned dependencies (restricted sandbox, no host docker sock)
    Builder->>OCI: Push immutable signed image + SBOM + smoke-test pass
    Builder-->>CP: Update EnvironmentBuild = READY (image_digest)
    Recruiter->>CP: POST /v1/assessments/{id}/publish
    CP->>CP: Lock AssessmentVersion as immutable (PUBLISHED)
```

**Invariants:**
- Published `AssessmentVersion` and its `image_digest` are immutable.
- Untrusted repository hints/Compose files never bypass schema validation and sandbox limits.

---

## 2. Candidate session start, admission, and workspace provisioning

```mermaid
sequenceDiagram
    autonumber
    actor Candidate
    participant GW as Edge Gateway
    participant CP as Control Plane
    participant PG as PostgreSQL
    participant WC as Workspace Controller
    participant HA as Host Agent (Cell)
    participant WA as Workspace Agent + IDE

    Candidate->>GW: POST /v1/sessions (Idempotency-Key)
    GW->>CP: Authorize candidate & create/get AssessmentSession
    CP->>PG: Upsert session idempotently
    Candidate->>GW: POST /v1/workspaces (session_id, Idempotency-Key)
    GW->>CP: Validate session eligibility
    CP->>WC: RequestWorkspace (REQUESTED)
    WC->>WC: Admission check (cell headroom, quota, DB pool, gateway capacity)
    WC->>PG: Transition REQUESTED -> RESERVED -> PROVISIONING (optimistic version)
    WC->>HA: ExecutionProvider.create(spec, image_digest, quotas, network_policy)
    HA->>WA: Start isolated runtime + IdeProvider (private connection token)
    WA-->>WC: Authenticated register & heartbeat + IDE readiness
    WC->>PG: Transition PROVISIONING -> READY -> ACTIVE + routing entry
    CP-->>Candidate: Workspace READY (gateway session route, never raw host/IDE URL)
```

**Invariants:**
- Duplicate `POST /v1/sessions` or `POST /v1/workspaces` with the same `Idempotency-Key` returns the existing logical entity without allocating a second runtime.
- Under cell saturation, admission control queues or rejects cleanly with a retryable status rather than overloading hosts.

---

## 3. Browser disconnect and authenticated reconnect

```mermaid
sequenceDiagram
    autonumber
    actor Candidate
    participant GW as Edge Gateway
    participant RD as Redis / Routing Cache
    participant CP as Control Plane
    participant WA as Workspace Agent

    Note over Candidate,GW: Browser tab closes or network drops
    GW->>RD: Mark browser presence disconnected (lease remains active)
    CP->>CP: Workspace transitions ACTIVE -> DISCONNECTED (runtime preserved)
    Note over Candidate,WA: Processes & unsubmitted files stay alive within grace policy

    Candidate->>GW: POST /v1/workspaces/{id}/reconnect
    GW->>CP: Verify ownership (org, assessment, candidate, session, workspace)
    CP-->>GW: Return owning cell & workspace route
    Candidate->>GW: Re-open WSS (with last_acked_seq)
    GW->>WA: Forward stream resume from last_acked_seq
    CP->>CP: Transition DISCONNECTED -> ACTIVE
    WA-->>Candidate: Replay missed terminal/file deltas or resync state
```

**Invariants:**
- Browser disconnect never terminates the logical workspace or deletes candidate files.
- Reconnect is bound to verified ownership, not merely knowing an opaque `workspace_id`.

---

## 4. Batched file synchronization and periodic checkpoint

```mermaid
sequenceDiagram
    autonumber
    actor Candidate
    participant GW as Edge Gateway
    participant WA as Workspace Agent
    participant FS as Workspace Local FS (NVMe)
    participant S3 as Object Store
    participant CP as Control Plane

    Candidate->>GW: FileMutation (workspace_id, path, op_seq, expected_rev, sha256, bytes)
    GW->>WA: Authorized forward
    WA->>WA: Validate path containment & symlink safety
    WA->>WA: Check file revision == expected_rev (else return VERSION_CONFLICT)
    WA->>FS: Atomic temp-file write + fsync/rename; increment file_rev & high_water_seq
    WA-->>Candidate: FileAck (op_seq, new_rev, high_water_seq)

    Note over WA,S3: Periodic / event-triggered checkpoint (bounded RPO)
    WA->>S3: Upload incremental/tar snapshot (manifest + content digest + high_water_seq)
    WA->>CP: Record WorkspaceSnapshot metadata
```

**Invariants:**
- Every keystroke is **not** written as a PostgreSQL row; edits batch through the data plane (`edge-gateway` -> `workspace-agent`).
- Stale `expected_rev` returns an explicit conflict instead of silent overwrite.

---

## 5. Application process start and isolated preview routing

```mermaid
sequenceDiagram
    autonumber
    actor Candidate
    participant GW as Edge Gateway
    participant WA as Workspace Agent
    participant App as Candidate Frontend/Backend

    Candidate->>GW: StartProcess (workspace_id, declared_service_or_command)
    GW->>WA: Forward authorized command
    WA->>App: Spawn inside workspace cgroup/sandbox; assign logical process_id
    App-->>WA: Listen on internal port (e.g. 5173) + pass readiness check
    WA->>GW: RegisterPreviewPort (workspace_id, service_name, port, health=READY)
    GW-->>Candidate: Issue short-lived preview URL on isolated preview origin

    Candidate->>GW: HTTPS/WSS request to *.preview.domain (HMR / API)
    GW->>GW: Verify session ownership, CSP, registered port, block private/metadata IPs
    GW->>App: Proxy HTTP / WebSocket upgrade
```

---

## 6. Submission finalization barrier and isolated hidden grading

```mermaid
sequenceDiagram
    autonumber
    actor Candidate
    participant CP as Control Plane
    participant WA as Workspace Agent
    participant S3 as Object Store
    participant NATS as NATS JetStream
    participant Grader as Grading Worker (Hidden Sandbox)

    Candidate->>CP: POST /v1/workspaces/{id}/finalize (Idempotency-Key)
    CP->>CP: Transition ACTIVE -> FINALIZING (stop accepting new mutations)
    CP->>WA: Freeze(workspace_id) -> drain acknowledged writes up to final_high_water_seq
    WA->>S3: Write immutable final submission snapshot (repo_digest, env_version, rev, content_digest)
    WA-->>CP: FinalSnapshotCreated (snapshot_ref, content_digest)
    CP->>CP: Persist immutable Submission; transition FROZEN -> TERMINATING -> TERMINATED
    CP->>CP: Revoke workspace/DB credentials
    CP->>NATS: Publish EvaluateSubmissionJob (submission_id, idempotency_key)

    Grader->>NATS: Consume EvaluateSubmissionJob
    Grader->>S3: Fetch candidate submission snapshot + separate hidden test suite
    Grader->>Grader: Run hidden tests in isolated grader sandbox (no candidate/AI access)
    Grader-->>CP: Record EvaluationRun (score, exit_code, duration, grader_version)
```
