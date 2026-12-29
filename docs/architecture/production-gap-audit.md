# Production Readiness, Security & Scalability Gap Audit

**Date:** 2026-12-29  
**Release Gate Verdict:** **NO-GO for Public Production** (confirms [P16-P18-review-and-readiness.md](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/docs/decisions/P16-P18-review-and-readiness.md))  
**Scope:** End-to-end functional, security, resource-exploitation, recruiter-control, test/preview execution architecture, and non-functional scalability audit of `ai-assesment-ide-service`.

---

## 1. Executive Summary

The repository currently delivers a strong **vertical-slice architecture** with clean domain boundaries (`control-plane-domain`, `control-plane-application`, `control-plane-ports`), a working HackerRank-style Candidate IDE ([apps/candidate-portal/src/App.tsx](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/apps/candidate-portal/src/App.tsx)), a Recruiter Console ([apps/recruiter-console/src/App.tsx](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/apps/recruiter-console/src/App.tsx)), PostgreSQL persistence for assessments and candidate invites (`0001_initial_control_plane.sql`, `0002_invites_and_monitoring.sql`), and local on-demand test/preview orchestration inside [runtime.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/control-plane/crates/bootstrap/src/runtime.rs).

However, **every runtime-execution, isolation, authentication, AI-mode, grading-durability, and distributed-state component in the live executable (`control-plane-bootstrap`) still uses host-level or in-memory adapters**:

- **Zero workload sandboxing:** Candidate code (`node`, `npm`, `/bin/sh` PTYs, preview servers) executes directly as child processes of the control-plane host process.
- **Trivially spoofable auth:** `BearerScaffoldAuthenticator` parses unsigned `org_id:actor_id:role` headers; `/internal/*` gateway routes and `/v1/demo/bootstrap` have no cryptographic authentication.
- **Client-only policy enforcement:** Recruiter monitoring toggles (`ai_assistant_enabled`, `terminal_enabled`, `preview_enabled`, `max_tab_switches`, countdown timers, and locked files) can be bypassed directly via API calls or terminal shell commands.
- **In-memory state everywhere outside core Postgres rows:** Submissions/grades (`SubmissionAndGradingService`), AI usage/audit logs (`AiGatewayService`), workspace runtime maps (`LightweightOnDemandRuntime`), preview proxy tables (`PreviewRouteRegistry`), build caches (`InMemoryBuildCache`), database shards (`RegionalDatabaseProvider`), and Kubernetes execution (`KubernetesExecutionProvider`) are non-durable, single-node `HashMap`s.
- **Missing product features required for production parity:** Only `Disabled | ReadOnly` AI policy exists (`WriteCode` / agentic edit mode is absent; `ReadOnlyDiagnosticLlm` is a heuristic mock); multi-language runners (Python, Go, Rust, Java) and per-workspace real databases are unwired; recruiter per-candidate replay/code-diff/AI-transcript/proctoring analytics views are missing.

---

## 2. Current Architecture: How Tests, Previews, Hidden Grading & AI Run Today

Understanding what exists today explains why both cost efficiency and isolation gaps arise simultaneously.

```mermaid
flowchart LR
  C["Candidate Browser\n(Monaco + xterm.js)"] -->|HTTPS REST/WS| CP["control-plane-bootstrap (:8080)\nLightweightOnDemandRuntime"]
  C -->|"HTTP /preview/{token}/"| EG["edge-gateway (:8090)\nPreviewRouteRegistry (RAM)"]
  CP -->|"Direct tokio::process::Command\nSAME OS HOST & USER"| WS[".platform-data/workspaces/{ws_id}"]
  CP -->|"Same Host Disk"| HS[".platform-data/hidden-suites/{digest}"]
  CP -->|"node --test / server.js"| APP["Host Child Process\n(127.0.0.1:{ephemeral})"]
  EG -->|"HTTP Proxy (127.0.0.1:{port})"| APP
  CP -->|sqlx| PG[("PostgreSQL (:5432)\nMetadata & Invites ONLY")]
```

### 2.1 Public Test Execution Path
1. Candidate clicks **Run Tests** → `POST /v1/workspaces/{id}/tests/run` handled by [api-http/src/lib.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/control-plane/crates/api-http/src/lib.rs).
2. `LightweightOnDemandRuntime::run_tests` in [runtime.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/control-plane/crates/bootstrap/src/runtime.rs#L1020-L1070) discovers public tests on `.platform-data/workspaces/{ws_id}` and executes `node --no-warnings --test <files>` (or `npm test`) via `tokio::process::Command` with `env_clear()`, `PATH = safe_node_path()`, and a `30s` `tokio::time::timeout`.
3. `parse_public_test_cases` parses TAP/Node test output into structured `TestCaseResult` items, stores the latest run in an in-memory `Mutex<Option<TestRunOutput>>` (`entry.last_test_run`), and returns `stdout`/`stderr`/structured pass-fail counts plus `hidden_test_count` (count only, never hidden test code).
4. **Architectural gap:** Public tests run directly inside the host OS process namespace with full access to local loopback, sibling workspace directories, `.platform-data/hidden-suites/`, and outbound network — and only work natively for Node 22 test files.

### 2.2 Live Application Preview Proxy Path
1. Candidate clicks **Preview** → `POST /v1/workspaces/{id}/preview/start` handled by `LightweightOnDemandRuntime::start_preview` ([runtime.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/control-plane/crates/bootstrap/src/runtime.rs#L1071-L1131)).
2. Control plane binds an ephemeral host port (`127.0.0.1:0`), immediately drops the listener (race condition window before `node` binds), spawns `node --no-warnings server.js` (or `src/server.js`) with `PORT=<app_port>`, polls TCP readiness (`wait_for_tcp`), and registers the target with `edge-gateway` via `POST /internal/preview-routes`.
3. Candidate UI embeds `<iframe src="http://127.0.0.1:8090/preview/{token}/">`. `edge-gateway` ([services/edge-gateway/src/lib.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/edge-gateway/src/lib.rs)) forwards HTTP requests (up to `8 MiB` body buffer) to `127.0.0.1:<app_port>`.
4. **Architectural gap:** `PreviewRouteRegistry` is host-local memory, `/internal/preview-routes` has no authentication, `GatewayState::with_local_browser_mode(true)` sets `allow_unauthenticated_local_preview = true`, and all previews share one gateway origin (`127.0.0.1:8090`), enabling cross-preview XSS/storage access if multiple tenants use the gateway domain.

### 2.3 Hidden Grading & Submission Path
1. Candidate clicks **Submit** → `POST /v1/workspaces/{id}/finalize` handled by `LightweightOnDemandRuntime::finalize_and_grade` ([runtime.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/control-plane/crates/bootstrap/src/runtime.rs#L1244-L1309)).
2. Stops any running preview process, calls `SubmissionAndGradingService::finalize_submission` and `evaluate_submission` ([services/grading-worker/src/lib.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/grading-worker/src/lib.rs)) using `IsolatedHiddenGrader`.
3. Hidden suites live on the **same local disk** under `.platform-data/hidden-suites/{repository_digest}/` separated during repo ingest (`sample_repos.rs` separates `hidden-tests/`, `.hidden.`, `hidden.grade.`).
4. On completion, `SubmissionAndGradingService` writes the full `SubmissionRecord` and `EvaluationRun` **only to its in-memory `Mutex<HashMap<...>>`**, while `api-http` updates `candidate_invites.submission_score` (`"<passed>/<total>"`) and `status = 'submitted'` in PostgreSQL.

### 2.4 AI Assistant Path
1. Candidate sends a prompt → `POST /v1/workspaces/{id}/ai` routed to `LightweightOnDemandRuntime::ask_ai` ([runtime.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/control-plane/crates/bootstrap/src/runtime.rs#L1166-L1240)).
2. `ask_ai` collects up to 12 files (`active_file`, `context_files`, plus remaining files), `README.md`, and `last_test_run` logs, then calls `AiGatewayService::assist` ([services/ai-gateway/src/lib.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/ai-gateway/src/lib.rs)) passing **`&AssessmentAiPolicy::default()`** regardless of invite/recruiter policy.
3. `AiGatewayService` checks `is_hidden_or_restricted_path` (substring check), wraps snippets in `<UNTRUSTED_REPOSITORY_DATA>`, records token count in an in-memory `CandidateUsage` map, and calls `ReadOnlyDiagnosticLlm` (currently a deterministic keyword/heuristic response generator, not an external LLM API client).

---

## 3. Security Breaches & Resource Exploitation Audit

| ID | Severity | Vulnerability / Exploit Vector | Code Location | Immediate Risk |
|---|---|---|---|---|
| **SEC-01** | **P0 Critical** | **Zero Sandbox Isolation (Direct Host RCE & Hidden Test Theft)** | [runtime.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/control-plane/crates/bootstrap/src/runtime.rs#L1020-L1167), [pty_manager.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/agents/workspace-agent/src/pty_manager.rs) | Any candidate opening terminal (`/bin/sh`), editing `server.js` preview, or editing `test/public.test.js` runs directly on the control-plane host. Candidate code can read `.platform-data/hidden-suites/` (all hidden tests & answers!), read sibling candidate workspaces, exfiltrate `DATABASE_URL` (`127.0.0.1:5432` superuser), read `.env` / cloud metadata, pivot over LAN/internet, or compromise the control plane itself. |
| **SEC-02** | **P0 Critical** | **Forged Bearer Authentication & Hardcoded Recruiter Secrets** | [bootstrap/src/main.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/control-plane/crates/bootstrap/src/main.rs), [recruiter-console/src/App.tsx](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/apps/recruiter-console/src/App.tsx#L14-L16) | `BearerScaffoldAuthenticator` splits any raw header `org_id:actor_id:role` with zero cryptographic signature/JWT/OIDC verification. Anyone sending `11111111-...:22222222-...:recruiter` gains full admin control over assessments, invites, monitoring events, and org data. `DEFAULT_ORG_ID` and `RECRUITER_TOKEN` are compiled into frontend JS. |
| **SEC-03** | **P0 Critical** | **Unauthenticated Edge Gateway Control Plane & Local Preview Bypass** | [services/edge-gateway/src/lib.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/edge-gateway/src/lib.rs), [edge-gateway/src/main.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/edge-gateway/src/main.rs) | `POST/DELETE /internal/preview-routes` and `/internal/ide-routes` require no mTLS, HMAC, or bearer secret. `with_local_browser_mode(true)` sets `allow_unauthenticated_local_preview = true`, bypassing `x-gateway-auth`. Any SSRF or internal attacker can remap gateway preview routes to arbitrary targets. |
| **SEC-04** | **P0 Critical** | **Locked File & Read-Only Guard Bypass via Terminal** | [runtime.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/control-plane/crates/bootstrap/src/runtime.rs), [pty_manager.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/agents/workspace-agent/src/pty_manager.rs) | `is_locked_workspace_file` (locking `db/*`, `test/*`, `tests/*`, `README.md`, etc.) is enforced **only** inside HTTP `write_file`. A candidate with terminal access or writable `server.js` can overwrite, delete, or alter `test/public.test.js`, `db/schema.sql`, or `.ws_meta.json` directly on disk (`echo "" > test/public.test.js`), falsifying public test suites or breaking workspace metadata. |
| **SEC-05** | **P0 High** | **Client-Side-Only Enforcement of AI, Terminal, Preview & Timer** | [candidate-portal/src/App.tsx](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/apps/candidate-portal/src/App.tsx), [api-http/src/lib.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/control-plane/crates/api-http/src/lib.rs) | Recruiter flags (`ai_assistant_enabled`, `terminal_enabled`, `preview_enabled`) only hide UI tabs/buttons in React. `api-http` does **not** verify `MonitoringPolicy` when handling `POST /workspaces/{id}/ai`, `WS .../terminal/ws`, or `POST .../preview/start`. Countdown timer expiry is likewise client-only and does not lock mutations or auto-submit expired workspaces on the backend. |
| **SEC-06** | **P1 High** | **Low-Entropy Invite Access Codes + Zero Brute-Force / Rate Limiting** | [migrations/0002_invites_and_monitoring.sql](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/control-plane/migrations/0002_invites_and_monitoring.sql), [api-http/src/lib.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/control-plane/crates/api-http/src/lib.rs) | Candidate `access_code` is 8 hex chars (`32 bits` of entropy). Neither `POST /v1/candidate/login` nor `GET /v1/candidate/invite-info` enforces per-IP/per-email rate limits, exponential backoff, account lockout, or CAPTCHA verification, making credential stuffing and invite enumeration trivial. |
| **SEC-07** | **P1 High** | **Same-Origin Preview XSS / Cross-Tenant Session Hijacking** | [services/edge-gateway/src/lib.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/edge-gateway/src/lib.rs) | Previews mount on a shared origin path `/preview/{token}/...` with `Content-Security-Policy: default-src 'self' 'unsafe-inline' 'unsafe-eval' ws: wss: data:;` and `CorsLayer::permissive()`. Untrusted candidate HTML/JS runs under the gateway origin, exposing cookies, `localStorage`, and same-origin requests across previews if users visit multiple preview links on the same domain. Target must isolate each workspace onto `https://{ws-token}.{preview-domain}/` with `frame-ancestors` allowlist. |
| **SEC-08** | **P1 High** | **Unauthenticated Public Demo Endpoint & Host Git Clone SSRF/DoS** | [api-http/src/lib.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/control-plane/crates/api-http/src/lib.rs), [sample_repos.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/control-plane/crates/bootstrap/src/sample_repos.rs) | `POST /v1/demo/bootstrap` has zero auth/quota controls (anyone can allocate unlimited disk `.platform-data/workspaces/*` and trigger Node processes). `clone_github_repo_to_package` executes `git clone` directly on the control-plane host with outbound internet; `SafeUnpacker` and zip/git upload limits are not enforced uniformly across every GitHub/ZIP ingestion path in a sandboxed ephemeral builder pod. |
| **SEC-09** | **P1 High** | **Resource Exhaustion (Fork Bombs, Orphan Processes, Disk & FD DoS)** | [runtime.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/control-plane/crates/bootstrap/src/runtime.rs), [pty_manager.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/agents/workspace-agent/src/pty_manager.rs) | `PtyManager` caps PTY count (`max_ptys = 16`) and has `64 KiB` output ring buffer, but spawns `/bin/sh` with **no cgroup CPU/memory/PID limits (`pids.max`), no `ulimit`/rlimits, no disk quotas, and no seccomp profile**. A candidate can run `:(){ :\|:& };:`, allocate 10 GB in `/tmp` or workspace, or spawn daemonized background listeners (`nohup ... &`) that survive `kill_on_drop` and exhaust host RAM/disk/PIDs. |
| **SEC-10** | **P1 Medium** | **WebSocket PTY Busy-Poll & Unbounded Session Concurrency** | [api-http/src/lib.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/control-plane/crates/api-http/src/lib.rs) | `terminal/ws` opens an unauthenticated initial HTTP upgrade (5s token wait inside WS) and polls PTY output every `25ms` (`40 Hz` busy loop per open terminal). No global concurrent terminal cap per candidate, no multi-tab session kick when logging in from another browser/IP, and no audit log of executed shell commands. |
| **SEC-11** | **P2 Medium** | **AI Prompt Injection & Substring-Only Path Exclusion** | [services/ai-gateway/src/lib.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/ai-gateway/src/lib.rs) | `is_hidden_or_restricted_path` checks naive substring matches (`.hidden`, `grading/`, `hidden_tests`, `hidden-tests`, `secrets`, `.env`). Symlinks/hardlinks or misnamed grading artifacts are not caught if outside canonical hidden vault isolation; prompt guard (`<UNTRUSTED_REPOSITORY_DATA>`) protects prompt framing, but no output DLP filter checks model responses. |

---

## 4. Functional Gaps (Product, AI Modes, Recruiter Controls & IDE UX)

### 4.1 Configurable AI Policy Modes (Critical Missing Product Feature)
The platform goal requires recruiters to select **three explicit AI modes** per assessment/invite:
1. **No AI (`disabled`)**
2. **Read-Only AI (`read_only`)** — inspects allowed code and public test logs, suggests fixes conceptually without modifying files or executing tools
3. **AI with Code Editing (`write_code`)** — policy-controlled assistant that proposes structured diffs / patches and writes **only** to unlocked editable files (never locked files, hidden suites, or grading configs), with full prompt + diff audit log

**Current gaps observed in code:**
- `AiPolicyMode` in [services/ai-gateway/src/lib.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/ai-gateway/src/lib.rs) **only** has `Disabled` and `ReadOnly` (`available_tools: Vec::new()`). There is no `WriteCode` variant, diff-patch proposal schema, or apply-patch permission gate.
- `LightweightOnDemandRuntime::ask_ai` ([runtime.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/control-plane/crates/bootstrap/src/runtime.rs#L1226)) hardcodes `&AssessmentAiPolicy::default()`, ignoring `candidate_invites.monitoring_policy` (`ai_assistant_enabled` or per-assessment limits).
- `ReadOnlyDiagnosticLlm` is a mock heuristic responder in `runtime.rs` rather than a real configurable LLM provider adapter (OpenAI / Gemini / Anthropic / Bedrock) with streaming SSE tokens, per-candidate/per-assessment token caps, latency timeouts, and fallback handling.
- `CandidateUsage` and `audit_log` are stored strictly in-memory inside `AiGatewayService`, meaning recruiters cannot inspect candidate AI chat transcripts after a session or across server restarts.

### 4.2 Recruiter Controls & Complete Per-Candidate Overview
Current Recruiter Console ([apps/recruiter-console/src/App.tsx](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/apps/recruiter-console/src/App.tsx)) supports creating assessments, analyzing templates/GitHub/ZIPs, publishing versions, creating invites with `MonitoringPolicy`, viewing basic `MonitoringEvent` logs, and resetting tests. Missing production capabilities:
- **Complete Per-Candidate Dossier Page:** Recruiters have no unified per-candidate overview showing:
  - Code diff against starter snapshot (`git diff` across every modified file) and full read-only snapshot browser / ZIP download
  - Timeline playback of save/test/preview/proctoring/AI events
  - AI prompt & response transcript + token usage + which files AI touched/suggested
  - Terminal command / session activity summary
  - Detailed test breakdown (both **public cases** AND **hidden test case breakdown with stderr/duration**, persisted in Postgres)
  - Session forensics: client IP address, country/ASN, User-Agent, concurrent device/IP change flags
- **Server-Side Proctoring Enforcement:**
  - `max_tab_switches` is logged as telemetry, not enforced on backend (should support configurable auto-warning, workspace freeze, or auto-submit on violation threshold).
  - Missing configurable clipboard rules (`track_copy_paste` exists only as a toggle; no block-external-paste / watermark / audit-payload size limit), devtools/window-blur policies, optional webcam/screen periodic snapshot consent pipeline (stored in MinIO/S3 with retention TTL), and single-active-session enforcement (invalidate stale session cookie/token if a second device logs in).
- **Custom Assessment Authoring UX:**
  - No rich recruiter editor for problem statement Markdown, starter file overrides, **custom locked-file globs** (currently hardcoded inside `runtime.rs::is_locked_workspace_file`), **custom public vs hidden test upload**, configurable pass threshold / partial-credit weights, or multi-question/multi-step assessments within a single invite.
  - Missing bulk CSV invite import, scheduled invite expiration windows (`expires_at` / `opens_at`), candidate email dispatch (SMTP/SES webhook), and CSV/JSON score export.

### 4.3 Multi-Language Runtime & Real Per-Workspace Databases
- `LightweightOnDemandRuntime::run_tests` and `start_preview` are hardcoded to `node --no-warnings --test` and `server.js` / `src/server.js`. Assessments in **Python (`pytest`), Go (`go test`), Rust (`cargo test`), Java/Maven, React/Vite multi-process dev servers, or Docker Compose topologies** cannot run on `bootstrap`.
- `RegionalDatabaseProvider` ([crates/database-provider/src/lib.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/crates/database-provider/src/lib.rs)) supports `Postgres`, `MongoDb`, `Redis`, `Sqlite` interfaces conceptually, **but is an in-memory mock** unused by `bootstrap`. Candidates currently only get file-based SQLite or in-memory JS data, not an isolated per-workspace PostgreSQL schema/role or Redis ACL namespace.

### 4.4 Candidate IDE & Submission Durability Gaps
- **Submission Durability Bug:** `SubmissionAndGradingService` ([services/grading-worker/src/lib.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/grading-worker/src/lib.rs)) holds `submissions`, `submission_idem`, and `evaluations` exclusively in `Mutex<HashMap<...>>`. A control-plane restart erases all submission manifests, code digests, idempotency records, and per-case hidden grading outputs; only the summary string `candidate_invites.submission_score` survives in PostgreSQL.
- **IDE Capabilities:**
  - `LspDapManager` ([agents/workspace-agent/src/lsp_dap.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/agents/workspace-agent/src/lsp_dap.rs)) is completely unwired in `bootstrap` (IDE diagnostics exist only in browser Monaco for JS/TS/HTML/CSS/JSON; no real Python/Go/Rust language server or DAP step-debugger).
  - Workspace preload in [candidate-portal/src/App.tsx](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/apps/candidate-portal/src/App.tsx#L636) only fetches the first `25` files up front; large repos (> 25 files) lack backend full-text search (`grep`/ripgrep endpoint), binary image/PDF viewer, and interactive Git status/diff panel.
  - Candidate frontend production build emits a ~3.9 MB bundle without lazy code-splitting for Monaco Editor + `xterm.js` chunks.

---

## 5. Non-Functional Gaps (Scalability, Multi-Node, Cost & Observability)

### 5.1 Single-Node State & Zero Horizontal Scalability
| Component | Current Bottleneck | Impact on Scale |
|---|---|---|
| **Control Plane Runtime** | `workspaces`, `repos`, `last_test_run` in local `Mutex<HashMap>` + `.platform-data` local filesystem | Cannot scale beyond 1 instance; sticky routing impossible; pod restart loses running previews, PTYs, and unsaved runtime metadata. |
| **Edge Gateway** | `PreviewRouteRegistry` uses local `Mutex<HashMap>`; hardcoded to `127.0.0.1:8090` | Cannot run multiple stateless gateway replicas behind a load balancer without shared Redis/control-plane routing table. |
| **Redis, NATS, MinIO** | Provisioned in [docker-compose.yml](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/deploy/local/docker-compose.yml) and parsed in [crates/config/src/lib.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/crates/config/src/lib.rs), **never connected at runtime** | No distributed leases/heartbeats, no rate-limit store, no `outbox_events` publisher relay (Postgres table `outbox_events` accumulates unpublished rows), no durable S3 snapshots or repo archives. |
| **Build Pipeline & Hidden Grader** | `InMemoryBuildCache` + `LocalBuildSandbox` (only checks `node --version`) | No OCI image caching, no BuildKit/Kaniko rootless builds, no dependency vendoring/registry proxy (`Verdaccio`/PyPI mirror) for air-gapped sandboxes. |
| **Workspace Controller & Host Agent** | `KubernetesExecutionProvider` (`k8s_adapter.rs`) and `HostAgent` (`host-agent/src/lib.rs`) are **in-memory stubs** | Control plane cannot schedule ephemeral sandboxes across worker VM/node pools or drain overloaded nodes. |
| **Postgres Migrations & Queries** | `list_invites` has no `LIMIT`/`OFFSET` pagination; missing indexes/schema for `submissions`, `evaluations`, `ai_audit_logs`, `proctoring_media` | High-volume hiring campaigns (10k+ candidates per assessment) will slow down monitoring polling (`4s` interval per recruiter tab) and fill tables without retention/partitioning. |

### 5.2 Infrastructure Cost Optimization Analysis (Low-Cost Architecture)
Running a full heavyweight VS Code container per candidate continuously is cost-prohibitive at scale. The existing split (browser Monaco + lightweight Workspace Agent) is the **right foundation for low infra cost**, provided the following execution tiers replace host-process spawning:
1. **Tier 0 — Idle / Editing Candidates (Zero Compute Sandbox Needed):** Serve file reads/writes, AI read-only/patch assistance, and search via stateless API + S3/Postgres-backed hot cache or lightweight shared-host micro-agent (~10–30 MB RAM instead of 1.5 GB full IDE container).
2. **Tier 1 — Ephemeral Test & Grading Workers (Short-Lived Warm Pool):** Spin up isolated Firecracker microVMs / gVisor Kata pods / hardened rootless containers **only when `Run Tests` or `Submit` is clicked** (typical run: 2–15s), mount the candidate snapshot read-only + hidden suite read-only (grading only), capture structured JSON results, and destroy/recycle immediately to warm pool.
3. **Tier 2 — On-Demand Preview & Terminal Leases (Auto-Sleep TTL):** Allocate a sandboxed workspace runtime only when Terminal or Preview is actively opened; enforce idle reaper TTL (e.g., 10–15 min inactivity sleep), checkpoint dirty files to MinIO/S3, and tear down idle preview processes automatically.

### 5.3 Observability, Reliability & SLO Gaps
- **Empty SLO Baselines:** [docs/slo/workspace-experience-slos.md](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/docs/slo/workspace-experience-slos.md) leaves all numeric latency/availability targets (`P95`, `P99`) unpopulated (`Pending empirical cluster benchmark per P15`).
- **Metrics Not Exported:** `PlatformMetrics` ([crates/telemetry/src/lib.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/crates/telemetry/src/lib.rs)) counts metrics in RAM only; there is no `/metrics` Prometheus endpoint, no OpenTelemetry trace propagation across `edge-gateway` → `api-http` → `sandbox` → `ai-gateway`, and no alerting rules.
- **No Reaper / TTL Garbage Collection:** `.platform-data/workspaces/*` directories, dead preview ports, and stale `ACTIVE` sessions accumulate indefinitely with no background sweeper.
- **Graceful Shutdown & Idempotency:** No SIGTERM connection-draining that snapshots active workspace buffers, stops child process trees cleanly (`setpgid` process group kill), and updates Postgres state atomically.

---

## 6. Module-by-Module Production Inventory

| Crate / App | Location | Current State | Required for Production |
|---|---|---|---|
| **Control Plane Bootstrap** | [services/control-plane/crates/bootstrap](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/control-plane/crates/bootstrap/src/main.rs) | Wires `BearerScaffoldAuthenticator` & host-process `LightweightOnDemandRuntime` | Replace auth with JWKS/JWT + HMAC session cookies; replace local runtime with remote `HostAgent` / K8s Sandbox RPCs; start outbox relay, reaper, & Redis/S3 clients. |
| **API HTTP** | [services/control-plane/crates/api-http](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/control-plane/crates/api-http/src/lib.rs) | Functional endpoints; permissive CORS; no rate limits; no backend policy/timer enforcement | Add `tower-governor` / Redis rate limits; restrict CORS origins; enforce `MonitoringPolicy` & `expires_at` on server; paginate `invites` & `events`. |
| **Migrations & Postgres Adapter** | [migrations](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/control-plane/migrations/0002_invites_and_monitoring.sql) | Stores assessments, versions, workspaces, invites, monitoring events, empty outbox | Add `submissions`, `evaluations`, `ai_audit_logs`, `workspace_snapshots`, `ai_mode` enum (`disabled`/`read_only`/`write_code`), `locked_globs`, and session IP/device tracking. |
| **Workspace Controller** | [services/workspace-controller](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/workspace-controller/src/k8s_adapter.rs) | Hardened pod spec model (`non_root`, `drop_all`, `host_network: false`) backed by in-memory mock | Implement real `kube-rs` / Firecracker microVM driver with gVisor `RuntimeClass`, NetworkPolicy (`egress: deny` except package proxy), CPU/RAM/PID cgroups, and read-only hidden mounts. |
| **Host Agent & Workspace Agent** | [agents/host-agent](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/agents/host-agent/src/lib.rs), [agents/workspace-agent](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/agents/workspace-agent/src/lib.rs) | Unconnected to control plane; `PtyManager` lacks cgroups/user-isolation; `LspDapManager` unused | Run `workspace-agent` **inside** each sandbox as unprivileged UID (`1000`); lock read-only files via root-owned/read-only bind mounts or `0444` immutable permissions; wire streaming PTY & LSP. |
| **Environment Builder** | [services/environment-builder](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/environment-builder/src/builder.rs) | Safe zip unpacker limits exist, but `BuildPipeline` & `LocalBuildSandbox` are stubs | Implement rootless BuildKit/Kaniko build worker, dependency caching through air-gapped registry proxies, Trivy/Syft vulnerability scan, and push versioned images to OCI registry. |
| **Grading Worker** | [services/grading-worker](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/grading-worker/src/lib.rs) | In-memory `submissions` / `evaluations` maps; no S3 upload; host execution | Consume grading jobs asynchronously from NATS JetStream; restore candidate S3 snapshot + sealed hidden suite inside ephemeral grading microVM; persist JSON report + rubric score to Postgres. |
| **AI Gateway** | [services/ai-gateway](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/ai-gateway/src/lib.rs) | `Disabled \| ReadOnly` only; `available_tools` empty; in-memory audit; heuristic mock LLM | Add `WriteCode` mode with locked-path guard + structured patch/diff tools; integrate real LLM providers via streaming SSE; persist prompts, diffs, & token budgets in Postgres/Redis. |
| **Edge Gateway** | [services/edge-gateway](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/services/edge-gateway/src/lib.rs) | Single-node RAM route registry; unauthenticated `/internal/*`; single-origin `/preview/{token}` | Authenticate internal route APIs (mTLS/HMAC); sync routes via Redis pub/sub; isolate previews to wildcard subdomains (`{token}.preview.domain`) with strict CSP/CORS. |
| **Database Provider** | [crates/database-provider](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/crates/database-provider/src/lib.rs) | Pure in-memory shard registry | Provision isolated ephemeral DB schemas/roles (`CREATE ROLE ...` with row/storage/statement timeouts) or sidecar containers injected into sandbox env cleanly. |
| **Frontend Portals** | [recruiter-console](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/apps/recruiter-console/src/App.tsx), [candidate-portal](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/apps/candidate-portal/src/App.tsx) | Solid HackerRank UI/UX; hardcoded recruiter token; ~3.9 MB bundle; lacks candidate dossier & AI diff accept UI | Add Recruiter OAuth/SSO login, complete Per-Candidate Overview (code diff, AI logs, hidden test results, proctoring timeline), AI Write-Code diff review UI, and Vite manual chunk splitting. |

---

## 7. Target Production Architecture & Phased Remediation Roadmap

```mermaid
flowchart TB
  Browser["Candidate & Recruiter Browsers"] -->|TLS| Edge["Edge Gateway Pool (Stateless)\nAuth + Rate Limit + Wildcard Subdomain Preview"]
  Edge -->|JWT / Session| CP["Control Plane API Pool\n(Stateless Rust + Axum)"]
  CP -->|SQL| PG[("PostgreSQL Primary + Replica\nAssessments, Invites, Submissions,\nGrades, AI & Proctoring Audits")]
  CP -->|Leases / Routes / RL| Redis[("Redis Cluster")]
  CP -->|Events / Grading Jobs| NATS[("NATS JetStream\nOutbox Relay + Workers")]
  CP -->|Snapshots & Repos| S3[("MinIO / S3\nStarter & Candidate Zips,\nSealed Hidden Suites")]
  NATS --> Build["Environment Builder Worker\nRootless BuildKit + Air-Gapped Proxy"]
  NATS --> Grade["Ephemeral Grading MicroVM Pool\nMounts S3 Code (RO) + Hidden Tests (RO)"]
  CP -->|"gRPC/WS via mTLS"| K8s["Kubernetes / Firecracker MicroVM Pool\n(gVisor + NetworkPolicy Deny + cgroups)\nRunning workspace-agent as non-root"]
```

### Phase 0 — Security & Integrity Hardening (Must Complete Before Any External User)
1. **Isolate Execution:** Replace host `tokio::process::Command` in `runtime.rs` with isolated ephemeral containers/microVMs (gVisor `runsc` or Firecracker via `HostAgent` / `KubernetesExecutionProvider`), `network_mode: none` (or internal package proxy only), read-only rootfs except `/workspace`, `pids.max`, memory/CPU cgroups, and dedicated non-root UID.
2. **Protect Hidden Suites Physically:** Remove `.platform-data/hidden-suites/` from workspace host access entirely; store sealed hidden suites in S3/MinIO encrypted buckets accessible **only** to `grading-worker`.
3. **Real Authentication & Gateway Security:** Replace `BearerScaffoldAuthenticator` with signed OIDC/JWT (recruiters) and cryptographically random `>= 128-bit` invite session tokens + `HttpOnly; Secure; SameSite=Lax` cookies; add mTLS/HMAC auth to `/internal/*` edge routes; disable `allow_unauthenticated_local_preview` outside dev flag; restrict CORS origins; rate-limit `/v1/candidate/login` & `/v1/candidate/invite-info`.
4. **Enforce Locked Files & Policy on Backend:** Enforce `MonitoringPolicy` (`ai_mode`, `terminal_enabled`, `preview_enabled`, `max_tab_switches`) and server-side timer (`started_at + duration_minutes`) inside `api-http` & `workspace-agent`, and enforce locked-file immutability at OS/filesystem level inside the sandbox (`root:root 0444` or separate read-only bind mount) so terminal commands cannot mutate locked files.

### Phase 1 — Durability, AI Modes & Multi-Node Foundations
1. **Persist Submissions, Grades & AI Audits in Postgres + S3:** Migrate `submissions` and `evaluations` (along with proposed `submission_case_results`, `ai_audit_logs`, and `workspace_snapshots` tables in a new Postgres migration) and upload frozen code snapshots to MinIO/S3.
2. **Implement Three-Mode AI Engine:** Extend `AiPolicyMode` to include code-editing (`Disabled | ReadOnly | WriteCode`), integrate a real LLM streaming gateway with configurable model/token caps, and implement structured tool/patch application in `WriteCode` mode restricted strictly to unlocked paths and persisted to the AI audit log.
3. **Wire Redis, NATS & Outbox Relay:** Move `PreviewRouteRegistry`, rate limits, and distributed workspace leases to Redis; implement a background `outbox_events` publisher to NATS JetStream and make `grading-worker` consume submission jobs idempotently.

### Phase 2 — Recruiter Complete Control, Multi-Language & Database Isolation
1. **Recruiter Per-Candidate Dossier & Authoring UI:** Build candidate inspection view (full code diff vs starter, file history, hidden + public test results, terminal activity, AI prompt/response/diff transcript, proctoring timeline & device/IP log), custom locked-file glob + test editor, bulk CSV invites, and server auto-finalize on timer/violation threshold.
2. **Multi-Language Toolchains & Real DB Provisioning:** Ship versioned base runtime images (Node, Python/pytest, Go, Rust, Java) built by `environment-builder` and wire `RegionalDatabaseProvider` to provision real isolated PostgreSQL schemas/roles or ephemeral DB sidecars per workspace.
3. **Idle Reaper & Checkpoint Snapshots:** Implement background lease TTL reaper that auto-sleeps idle terminal/preview runtimes after inactivity while checkpointing workspace state to S3 (maximizing low-cost density).

### Phase 3 — Production Scale, Wildcard Subdomains, Observability & Chaos Gates
1. **Wildcard Subdomain Previews:** Route previews via `{ws-token}.preview.<domain>` behind TLS ingress with strict `Content-Security-Policy` and `frame-ancestors` header.
2. **Observability & SLO Benchmarking:** Expose `/metrics` (Prometheus), trace propagation (`traceparent`) across gateway → control plane → sandbox → AI gateway, configure dashboards/alerts, and run load tests (k6 / Rust `e2e-tests`) to lock concrete numeric P95/P99 SLOs in [workspace-experience-slos.md](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/docs/slo/workspace-experience-slos.md).
3. **Bundle Optimization & Frontend Hardening:** Enable Vite manual chunk splitting for Monaco & `xterm.js`, lazy-load >25 file trees with backend search (`rg`), and add multi-tab/IP concurrency detection.
