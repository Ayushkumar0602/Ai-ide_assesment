# Container Architecture

- **Status:** Baseline (Phase 0 / P1)
- **Last updated:** 2026-12-28
- **Source of truth:** [production-plan.md](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/docs/architecture/production-plan.md), [AGENTS.md](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/AGENTS.md)

## 1. Plane separation and deployable boundaries

The platform separates **control-plane orchestration** from **interactive workspace data-plane traffic** and isolates **build**, **AI**, and **hidden grading** trust domains.

- **Control plane** handles assessment definitions, session authorization, placement decisions, admission control, and submission metadata. It is **not** in the synchronous critical path of editor keystrokes, file reads/writes, terminal PTY bytes, or preview HTTP/WebSocket frames.
- **Data plane** routes authenticated WebSocket and HTTP traffic through regional `edge-gateway` instances directly to the owning cell's `workspace-agent` / `IdeProvider` / registered application preview ports using a rebuildable workspace routing directory.

```mermaid
flowchart LR
    subgraph Clients["Browser Clients"]
        RC["Recruiter Console\n(React + TS)"]
        CP_UI["Candidate Portal + IDE Shell\n(React + TS)"]
        PV_UI["Isolated Preview Origin\n(*.preview.domain)"]
    end

    subgraph Edge["Regional Edge / Gateway Layer"]
        EG["edge-gateway (Rust/Axum or Envoy)\nTLS, AuthZ, WS Multiplexing,\nPreview SSRF/Origin Guard"]
    end

    subgraph ControlPlane["Control Plane (Modular Rust Monolith)"]
        CP["control-plane\n(domain / application / ports / adapters)\nAssessments, Sessions, Policy, Submissions"]
        WC["workspace-controller\nPlacement, Admission, Leases, Reconciliation"]
    end

    subgraph BuildPlane["Environment Build Plane"]
        EB["environment-builder\nSafe Unpack, Static Analysis,\nSandbox Build, SBOM/Scan"]
    end

    subgraph Cell["Regional Execution Cell"]
        HA["host-agent (Rust)\nQuotas, ExecutionProvider, Drain"]
        subgraph Sandbox["Isolated Workspace Runtime (OCI + gVisor / microVM)"]
            IDE["IdeProvider\n(code-server / OpenVSCode)"]
            WA["workspace-agent (Rust)\nFiles, PTY, Processes, Ports, LSP/DAP"]
            APP["Candidate App Processes\n(backend / frontend / tests)"]
        end
        DB["Optional Database Fleet\n(Shared Sharded / Dedicated Pool)"]
    end

    subgraph AsyncAI["AI & Hidden Grading Planes"]
        AI["ai-gateway (Rust)\nRead-Only Context, Quotas, Audit"]
        GW["grading-worker\nIsolated Hidden-Test Sandbox"]
    end

    subgraph Infra["State & Messaging Infrastructure"]
        PG[("PostgreSQL\nDurable Source of Truth")]
        RD[("Redis\nEphemeral Leases & Routing Cache")]
        NATS[("NATS JetStream\nDurable Async Jobs")]
        S3[("S3 Object Store\nRepos, Checkpoints, Snapshots")]
        OCI[("OCI Registry\nSigned Digest Images")]
    end

    RC -->|"REST / JSON"| EG
    CP_UI -->|"REST + WSS"| EG
    PV_UI -->|"HTTPS / WSS (Isolated Origin)"| EG

    EG -->|"Control APIs"| CP
    EG -->|"Data Plane: IDE / PTY / Files / Preview"| WA
    EG -->|"IDE Static/WS"| IDE
    EG -->|"AI Stream"| AI

    CP --> PG
    CP --> RD
    CP --> NATS
    CP --> S3

    WC --> PG
    WC --> RD
    WC --> NATS
    WC -->|"ExecutionProvider"| HA

    EB --> NATS
    EB --> S3
    EB --> OCI

    HA --> Sandbox
    WA -->|"Checkpoints"| S3
    APP -->|"Scoped Credentials"| DB
    AI -->|"Read-only authorized files/logs"| WA
    GW --> NATS
    GW --> S3
    GW --> OCI
```

## 2. Deployable components and responsibilities

| Component | Language / Stack | Primary responsibility | Must NOT do |
| :--- | :--- | :--- | :--- |
| `control-plane` | Rust (Tokio, Axum, SQLx) | Modular monolith owning `Assessment`, `AssessmentVersion`, `EnvironmentDefinition` metadata, `CandidateSession`, `Workspace` metadata, `DatabaseBinding`, `Submission`, and audit events. | Sit in keystroke/PTY data path; expose cross-module direct SQL writes; depend on Kubernetes/cloud SDKs inside `domain`. |
| `workspace-controller` | Rust (Tokio) | Admission control, cell/host scoring, workspace state transitions (`REQUESTED` to `TERMINATED`), lease expiry checks, reconciliation after restarts. | Hardcode Kubernetes Pod IDs as logical `WorkspaceId`. |
| `edge-gateway` | Rust / Envoy | Terminates TLS, validates session/workspace ownership, routes IDE/PTY/file-sync WebSockets, enforces preview origin isolation and SSRF protections. | Allow unauthenticated access to IDE server or arbitrary internal ports/metadata IPs. |
| `environment-builder` | Rust + BuildKit (sandboxed) | Unpacks uploaded archives safely, runs repository inspection, executes restricted builds against approved package proxy, runs smoke checks, produces SBOM + signed OCI digest. | Mount host Docker socket, run privileged builds, or execute README commands blindly. |
| `host-agent` | Rust | Reports node allocatable CPU/RAM/disk/IOPS/FDs/PIDs, owns local `ExecutionProvider` adapter, enforces cgroup/runtime quotas, drains hosts safely. | Expose host filesystem or host PIDs to candidate requests. |
| `workspace-agent` | Rust | Runs inside/beside workspace; owns workspace-scoped file operations (path containment + atomic writes + revision checks), PTYs, process manager, port registry, LSP/DAP launch, and checkpoint uploads. | Trust client-supplied host paths/PIDs or skip workspace ownership checks. |
| `ai-gateway` | Rust | Enforces per-assessment AI policy, read-only context retrieval, prompt-injection delimiting, token/rate quotas, and minimized audit logs. | Expose file-write, shell-exec, submit, or hidden-test access in read-only mode. |
| `grading-worker` | Rust + Isolated Sandbox | Consumes finalized `Submission` snapshot, provisions isolated grader runtime with hidden tests and grading secrets, records `EvaluationRun`. | Share runtime, network, filesystem, or credentials with candidate workspace or AI context. |

## 3. Control-plane internal layering (hexagonal / modular monolith)

Inside `services/control-plane`, dependencies point strictly inward:

```text
api-http / api-grpc (adapters)  --->  application (use cases)  --->  domain (pure Rust invariants)
                                             |
                                             v
                                           ports (narrow traits)
                                             ^
                                             |
adapter-postgres / adapter-redis / adapter-messaging / adapter-execution / adapter-storage
```

- `domain` has **zero** dependencies on Axum, Tonic, SQLx, Redis, NATS, kube-rs, or cloud SDKs.
- Shared primitives live in narrow crates (`platform-types`, `contracts`, `config`, `telemetry`, `security`) rather than a generic `common` dumping ground.
