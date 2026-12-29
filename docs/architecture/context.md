# System Context Architecture

- **Status:** Baseline (Phase 0 / P1)
- **Last updated:** 2026-12-28
- **Source of truth:** [production-plan.md](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/docs/architecture/production-plan.md), [AGENTS.md](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/AGENTS.md)

## 1. Purpose and system boundary

The Cloud IDE Assessment Platform provides persistent, isolated, browser-based VS Code-like development workspaces for software engineering assessments. Unlike single-file coding widgets, candidates receive a real workspace with file explorer, editor, terminal PTY, Git, language intelligence (LSP), debugging (DAP), background application processes, optional databases, live application preview, and policy-controlled read-only AI assistance.

The **first vertical slice** delivers one recruiter-uploaded Node.js repository and one candidate workspace (browser IDE, persistent files, terminal, backend process, authenticated preview, browser reconnect, and final snapshot), followed immediately by multi-tenant isolation verification across two concurrent candidates.

## 2. System context diagram

```mermaid
flowchart TB
    Recruiter["Recruiter / Assessment Author\n(Browser: Recruiter Console)"]
    Candidate["Candidate\n(Browser: Candidate Portal + Embedded IDE + Preview Origin)"]
    Operator["Platform Operator\n(Admin / SRE / Observability)"]

    Platform["Cloud IDE Assessment Platform\n(Edge Gateway, Control Plane, Build Plane,\nExecution Cells, AI Gateway, Grading Plane)"]

    IdP["External Identity Provider\n(OIDC / SSO)"]
    GitSrc["External Source Repositories\n(Optional approved Git remotes)"]
    PkgUpstream["Approved Upstream Registries\n(npm, PyPI, Maven, Cargo, Debian/Alpine via Package Proxy)"]
    LLM["External LLM Providers\n(Inference APIs behind AI Gateway)"]
    ObjStore["S3-Compatible Object Storage\n(Repo artifacts, checkpoints, submission snapshots)"]
    OciReg["OCI Container Registry\n(Immutable digest-addressed runtime images)"]

    Recruiter -->|"HTTPS / REST\nAuthor, analyze, validate, publish"| Platform
    Candidate -->|"HTTPS + WSS\nSession, IDE, files, PTY, preview, AI"| Platform
    Operator -->|"HTTPS / mTLS\nCapacity, prewarm, drain, incidents"| Platform

    Platform -->|"OIDC token verification"| IdP
    Platform -->|"Controlled fetch during build prep"| GitSrc
    Platform -->|"Cached/allowlisted pull only\n(build plane & package proxy)"| PkgUpstream
    Platform -->|"Bounded, policy-filtered prompts"| LLM
    Platform -->|"Durable blobs & snapshots"| ObjStore
    Platform -->|"Push/pull signed digest images"| OciReg
```

## 3. Actors and responsibilities

| Actor | Trust level | Primary interactions | Key security boundary |
| :--- | :--- | :--- | :--- |
| **Recruiter** | Authenticated tenant user (untrusted uploaded repo content) | Uploads repository archive or approved Git URL, reviews detected `EnvironmentDefinition`, resolves ambiguities, validates smoke tests, publishes immutable `AssessmentVersion`, schedules cohort, views reports. | Uploaded repositories, build scripts, and Compose/Docker hints are treated as untrusted until validated inside an isolated preparation sandbox. |
| **Candidate** | Untrusted execution actor | Authenticates into `AssessmentSession`, requests `Workspace`, edits files, runs terminal commands and processes, views preview, queries read-only AI, submits final snapshot. | Strictly confined to own `Workspace` identity. Cannot access host sockets, metadata IPs, other tenants, control-plane DB/secrets, or hidden grading assets. |
| **Platform Operator** | Privileged internal operator | Manages supported runtime catalog, cell admission limits, prewarming, host drains, incident response, and retention policies. | Audited administrative actions; separated from candidate data planes. |

## 4. External systems and interfaces

- **Identity Provider (OIDC):** Authenticates recruiters, candidates, and operators. Platform binds every session and request to `(organization_id, assessment_id, candidate_id, session_id, workspace_id)`.
- **Object Storage (S3-compatible):** Stores immutable uploaded repository archives, build logs/SBOMs, periodic workspace checkpoints, and frozen immutable submission snapshots.
- **OCI Registry:** Stores immutable, digest-pinned, scanned runtime images built ahead of assessment start.
- **Approved Package Proxy:** Mediates dependency fetches during environment builds and explicitly allowed workspace package installs under default-deny egress.
- **External LLM Providers:** Invoked exclusively through the `ai-gateway` after policy evaluation, quota enforcement, and context sanitization.

## 5. Core product invariant

> A candidate's browser connection, assessment session, logical workspace, runtime placement, and individual processes are separate lifecycles.
> - Browser disconnect does **not** destroy a workspace.
> - Process restart does **not** erase workspace files.
> - Runtime/host replacement does **not** change logical workspace identity.
> - Scale targets (including high-concurrency events) must be validated by empirical benchmarks per workload profile and bounded per cell—never assumed from architecture diagrams.
