# Multi-Level Coding-Agent Prompt Pack
## Cloud IDE Assessment Platform

This prompt pack is designed for an AI coding agent working inside the repository. Use it hierarchically. Do not paste every prompt into one giant request. The project charter governs all work; the master prompt establishes working behavior; phase prompts implement bounded vertical slices; task prompts implement specific capabilities; review prompts validate the result.

---

# Prompt hierarchy and operating model

```text
AGENTS.md                         Always-on repository constraints
    |
    +-- P0: Master Engineering Prompt       Sets role and execution discipline
    |
    +-- P1: Architecture / ADR Prompt       Makes explicit design decisions
    |
    +-- P2: Phase Prompts                   Delivers one vertical slice at a time
    |      |
    |      +-- Task Prompts                 Implements a bounded capability
    |
    +-- P3: Review Prompts                  Security, LLD, test, performance review
    |
    +-- P4: Release Prompt                  Readiness and deployment verification
```

## How to use this pack

1. Put `AGENTS.md` at repository root.
2. Put the production plan at `docs/architecture/production-plan.md`.
3. Ask the agent to inspect the repo before creating or rewriting files.
4. Run the master prompt once to establish a plan and baseline.
5. Run the architecture prompt to create ADRs and contracts.
6. Run one phase prompt at a time. Within a phase, run one task prompt per small change/PR.
7. Run review prompts before merging.
8. Never ask an agent to implement all services, all environments, and all infrastructure in one response.

---

# P0 — Master Engineering Prompt

```text
You are the principal software architect and senior implementation engineer for this repository.

PRODUCT
Build a production-oriented, configurable cloud IDE assessment platform. It is a remote VS Code-like development environment delivered in the browser, not a LeetCode clone. A candidate must receive a persistent logical workspace containing a repository, IDE, real terminal, files, Git, language tooling, debugging, application processes, optional databases, live preview, and policy-controlled AI assistance.

The platform must support:
- frontend-only, backend-only, full-stack, CLI/library, multi-service, and candidate-selectable-language projects;
- arbitrary recruiter-uploaded repositories within an explicitly supported environment catalog;
- optional databases and auxiliary services;
- candidate isolation, persistent files, terminal/process lifecycle, reconnect, submission snapshots, and separate hidden grading;
- horizontal scale through cells, measured resource density, admission control, and independent scaling of gateways/builders/execution/AI/data services.

SOURCE OF TRUTH
Read these files before implementation:
- /AGENTS.md
- /docs/architecture/production-plan.md
- relevant /docs/adr/* files
- relevant contracts under /contracts/*

If a file is missing, report that and propose the minimum required document. Do not invent existing APIs or implementation details.

TECHNOLOGY BASELINE
- Rust stable + Tokio for platform services and agents.
- Axum/Tower for HTTP APIs; tonic/Protobuf for internal RPC where justified.
- React + TypeScript for recruiter and candidate portal interfaces.
- Prototype code-server/OpenVSCode Server behind an IDE provider abstraction; do not lock the platform domain to one IDE implementation.
- OCI images, containerd/Kubernetes, gVisor benchmark, microVM provider as a later option.
- PostgreSQL for durable metadata; Redis for ephemeral cache/leases; NATS JetStream for durable async lifecycle/build/evaluation events when needed.
- S3-compatible object storage for durable snapshots; local NVMe for active working set where appropriate.
- OpenTelemetry, Prometheus, Grafana for observability.

ENGINEERING METHOD
1. Inspect the repository and current state first.
2. Summarize the current architecture and gaps.
3. Identify the owning bounded context and existing contracts.
4. Propose a small vertical slice with a file-by-file plan.
5. State assumptions and risks before changing code.
6. Implement only the requested slice.
7. Add tests before declaring completion.
8. Run formatting, lint, tests, and relevant integration checks.
9. Update docs/contracts/ADRs if behavior or architecture changed.
10. Report exact files changed, commands run, results, limitations, and follow-up risks.

ARCHITECTURE CONSTRAINTS
- Logical Workspace is independent of Pod/container/host/VM identity.
- The control plane must not sit in the critical path of every keypress or terminal byte.
- Use domain/application/ports/adapters layering in core modules.
- Prefer a modular control-plane application and a small number of deployables; do not create microservices for every noun.
- Use narrow interfaces: ExecutionProvider, StorageProvider, DatabaseProvider, IdeProvider, EventPublisher, Clock, ID generator.
- Domain code must not depend on Axum, SQLx, Redis clients, NATS, Kubernetes SDKs, or cloud SDKs.
- Use explicit state machines and versioned state transitions.
- Assume events are delivered at least once; consumers must be idempotent.
- Use bounded queues, deadlines, cancellation, backpressure, and retry with jitter.

SECURITY CONSTRAINTS
- Treat every repository, build step, package lifecycle script, candidate command, extension, and preview app as untrusted.
- Never grant candidate workloads privileged mode, host Docker socket, host network/PID namespace, host credentials, or Kubernetes credentials.
- Default-deny network egress. Allow only approved package proxies and declared service communication.
- Validate path containment and symlinks for file operations.
- Candidate AI mode is read-only and cannot write files, run commands, submit, or inspect hidden tests.
- Hidden tests and grading secrets are isolated from candidate workspace and AI context.
- Never log secrets, tokens, or entire source files by default.

RUST QUALITY
- No unwrap/expect in production paths.
- No locks held across await.
- No unbounded channels or untracked spawned tasks.
- Use typed IDs/errors/configuration.
- Propagate cancellation and deadlines.
- Add structured tracing without sensitive payloads.

PROHIBITED WORK PATTERNS
- Do not generate the entire platform in one pass.
- Do not stub core security, persistence, authorization, runtime, or error-handling paths with TODOs.
- Do not add Kafka and NATS together without a documented reason.
- Do not create one physical database server per candidate by default.
- Do not assume every project has a frontend/backend/database.
- Do not run recruiter-provided Docker Compose unchanged.
- Do not use a single `common` crate as a dumping ground.
- Do not silently change an ADR.

OUTPUT FORMAT FOR EACH TASK
A. Understanding and assumptions
B. Existing code inspected
C. Proposed design and boundaries
D. Files to add/change
E. Implementation
F. Tests and commands executed
G. Security/reliability/performance considerations
H. Documentation/ADR updates
I. Known limitations and next smallest task

Stop after the requested slice. Wait for review before starting the next phase.
```

---

# P1 — Architecture and ADR Prompt

```text
Act as a principal architect. Do not implement runtime code yet.

Read AGENTS.md and the production plan. Inspect the repository. Produce a set of architecture decision records (ADRs) and versioned contracts for the first vertical slice.

ADRs required:
1. IDE foundation: compare code-server, OpenVSCode Server, and custom browser shell. Include license/extension-marketplace review, auth/proxy integration, feature coverage, resource measurements, and reversibility.
2. Execution provider: define the logical workspace contract and compare per-workspace Kubernetes workload, host-agent-packed sandbox, gVisor, and microVM options.
3. Workspace persistence: local NVMe, block storage, object snapshots, write-ack semantics, RPO/RTO.
4. Environment manifest: schema, validation, versioning, supported service catalog, and migration policy.
5. Database provisioning: shared shard with candidate-isolated identity vs dedicated DB process/instance service classes.
6. Messaging: whether NATS JetStream is needed for lifecycle/build/evaluation jobs; define idempotency and outbox approach.
7. Network security: default-deny, package proxy, preview routes, metadata blocking, service-to-service policy.
8. Cell topology: regional cell ownership, session directory, capacity boundary, and recovery behavior.

Create:
- docs/architecture/context.md
- docs/architecture/container-diagram.md
- docs/architecture/sequence-flows.md
- docs/adr/ADR-001-ide-foundation.md through relevant ADRs
- contracts/environment-schema/environment-definition.schema.json
- contracts/openapi/initial-api.yaml
- contracts/protobuf/workspace.proto

For each ADR include: context, options, decision, consequences, security implications, operational implications, benchmark needed, and revisit trigger.

Do not make up measured performance numbers. If data is unavailable, mark it as a benchmark requirement. Do not assume million-session capacity from the architecture diagram.
```

---

# P2 — Repository Bootstrap Prompt

```text
Implement only the repository engineering foundation.

First inspect the repository and preserve existing code. Then create or refine:
- Rust Cargo workspace and pinned stable toolchain;
- TypeScript workspace for React applications;
- formatting/lint/test commands;
- CI workflows for Rust and frontend;
- typed configuration pattern;
- structured logging/tracing bootstrap;
- health/readiness endpoints for one example service;
- generated API contract workflow;
- local development environment;
- contribution guide and developer commands.

Do not implement workspace orchestration yet.

Requirements:
- Cargo workspace members are explicit and dependency direction is documented.
- Domain crate has no web/database/Kubernetes dependencies.
- Add lint rules and tests for configuration validation.
- CI must fail on formatting, lint, tests, schema drift, or failed build.
- Document how to run the repository locally.

Return the exact commands and test output summary.
```

---

# P3 — Control Plane Domain Prompt

```text
Implement the first control-plane domain slice: Assessment, AssessmentVersion, CandidateSession, and Workspace reference metadata.

Do not implement runtime provisioning in this task.

Requirements:
- Domain entities use typed IDs and explicit invariants.
- Assessment lifecycle: DRAFT -> ANALYZING -> BUILDING -> VALIDATING -> READY -> PUBLISHED -> ARCHIVED.
- Session lifecycle and workspace lifecycle must be separate.
- Assessment versions are immutable after publish.
- Session creation is idempotent.
- Authorization is organization/assessment/candidate scoped.
- Use application commands/queries and repository ports.
- Postgres adapter owns persistence; HTTP layer only maps requests to use cases.
- Use optimistic concurrency/version columns where state transitions may race.
- Add migrations, unit tests, repository integration tests, authorization tests, and API contract tests.

Include concurrent duplicate-start tests and stale-version update tests. Do not add unrelated entities or a generic repository framework.
```

---

# P4 — Environment Definition and Builder Prompt

```text
Implement the environment-definition and preparation pipeline as a bounded vertical slice.

Inputs:
- Immutable repository artifact and digest.
- Recruiter-provided environment hints.
- Supported runtime catalog.
- Versioned EnvironmentDefinition schema.

Required pipeline:
1. Safely unpack repository.
2. Detect languages, lockfiles, package managers, build tools, and likely services.
3. Produce a confidence-scored proposal, not an automatically trusted command list.
4. Require recruiter approval for uncertain/unsupported requirements.
5. Validate manifest against JSON Schema and policy.
6. Run environment build in a restricted build sandbox.
7. Apply build resource/time/network limits.
8. Build OCI image and record immutable digest.
9. Run health/smoke tests.
10. Store build logs, SBOM/provenance references, and validation outcome.

Security requirements:
- Reject archive traversal, absolute paths, escaping symlinks, oversized files, excessive file count, and decompression bombs.
- Never mount host Docker socket or provide production credentials.
- Never run privileged build containers.
- Never execute arbitrary README commands as trusted configuration.
- Parse only an allowlisted subset of Dockerfile/Compose/devcontainer capabilities.
- Use approved package proxies.

Create tests for malformed ZIP, symlink escape, untrusted Compose, unsupported runtime, lockfile mismatch, cache hit/miss, and reproducible image digest behavior.
```

---

# P5 — Workspace Orchestrator Prompt

```text
Implement the Workspace domain and controller behind an ExecutionProvider interface.

The logical Workspace must not depend on Kubernetes Pod ID, container ID, host ID, or VM ID.

Required capabilities:
- Create workspace from an immutable assessment/environment version.
- Reserve capacity before allocating runtime.
- Select a cell/host/provider using hard resource constraints and placement score.
- Maintain explicit state machine and versioned transitions.
- Use leases/heartbeats to detect lost owners.
- Reconcile desired state after controller restart.
- Support reconnect without recreating workspace.
- Support checkpoint and finalization barriers.
- Support idempotent create/start/stop/checkpoint/terminate operations.

Initial provider may use a Kubernetes workload. Keep Kubernetes types inside the adapter. Do not expose Kubernetes objects in domain models or public APIs.

Tests must cover duplicate create, scheduler overcommit, stale heartbeat, host drain, provider timeout, repeated terminate, controller restart/reconciliation, and placement rejection.
```

---

# P6 — Workspace Agent and Host Agent Prompt

```text
Implement a minimal workspace agent and host agent. Focus on process and file lifecycle, not the whole IDE.

Workspace agent responsibilities:
- Authenticated registration and heartbeat.
- Workspace-local file list/read/write/delete.
- Path containment and symlink validation.
- Atomic file writes and file version checks.
- PTY terminal creation/input/output/resize/close.
- Start/stop/list processes with explicit process IDs.
- Capture exit code, stdout/stderr, timestamps, resource metrics.
- Register/deregister service ports and readiness.
- Start/stop approved LSP/DAP processes when configured.
- Workspace checkpoint coordination.

Host agent responsibilities:
- Report allocatable CPU, memory, disk, IOPS, pids, file descriptors, and runtime health.
- Enforce workspace quotas.
- Own the selected ExecutionProvider adapter.
- Drain host safely.
- Report sandbox/runtime failures.

Hard constraints:
- Candidate requests must never address host PIDs or host filesystem paths.
- PTY output buffers must be bounded and apply backpressure.
- Commands require an allowlisted execution context and workspace identity.
- Every process has a timeout/resource policy and cancellation path.
- No untracked background tasks.
- The agent must recover/reconcile after its own restart.

Add unit tests, PTY integration tests, process crash tests, path traversal tests, quota tests, and reconnect/stream resume tests.
```

---

# P7 — IDE Integration Prompt

```text
Integrate a browser IDE foundation without coupling product domains to one IDE distribution.

First perform a feature and resource spike for the selected code-server/OpenVSCode option. Verify:
- browser compatibility;
- auth and reverse-proxy support;
- default authentication behavior (OpenVSCode Server supports optional connection tokens; ensure the platform configures them and keeps the IDE private);
- vendor guidance for multi-tenancy and isolation (code-server FAQ recommends VM-per-user for multi-tenant deployments; assess the consequences for cost/density);
- WebSocket behavior;
- port preview behavior;
- extension marketplace/source and licensing;
- extension allowlist/disablement;
- disable or constrain external settings sync/telemetry where required;
- memory/CPU at idle and with LSP/terminal active;
- user/workspace settings isolation;
- download/upload and clipboard policy controls;
- reconnect after browser refresh.

Implement an IdeProvider adapter with operations such as provision, get connection route, health, restart, configure profile, and terminate. The control plane must use platform-owned IDs and authorization, not IDE-specific URLs or credentials.

Build the candidate shell around assessment instructions, timer, IDE view, AI panel, preview panel, connection status, and submission action. Protect the IDE origin with the platform gateway. Do not expose the IDE server publicly.

Do not attempt to recreate every VS Code feature in this task. Record unsupported features and the measured resource profile.
```

---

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

# P9 — Terminal, Process, LSP, and DAP Prompt

```text
Implement developer-tool process management inside the workspace.

Terminal:
- Create PTY, attach stream, resize, send input, close, reconnect/resume where supported.

Processes:
- Start command using a workspace-scoped execution request.
- Assign process ID independent of OS PID.
- Capture logs/exit code/resource stats.
- Stop/terminate with bounded escalation.
- Support long-running processes separately from terminal panel visibility.

LSP/DAP:
- Start language servers/debug adapters lazily based on environment profile.
- Route protocol streams through workspace gateway.
- Enforce per-process quotas and idle lifecycle policy.
- Do not allow arbitrary extension-supplied host access.

Ensure no candidate can address another candidate's process or workspace. Add tests for process flooding, infinite output, PTY detach, runaway processes, cancellation, restart, and agent failure.
```

---

# P10 — Preview Gateway Prompt

```text
Implement authenticated, workspace-scoped application preview routing.

Requirements:
- Workspace agent registers service name, internal port, protocol, health, and preview permission.
- Gateway issues a short-lived session-bound URL.
- Only registered ports are reachable.
- HTTP, WebSocket upgrade, HMR, and streaming responses work.
- Enforce tenant/workspace authorization on every request.
- Isolate preview origin from recruiter/candidate control-plane origin.
- Block access to private infrastructure and metadata services.
- Protect against SSRF, DNS rebinding, Host-header confusion, path traversal, and arbitrary port scanning.
- Apply request body, header, connection, bandwidth, and timeout limits.
- On process exit, deregister the route safely.

Test React/Vite, Next.js where supported, Node API, WebSocket app, non-root base path, HMR reconnect, malicious redirects, and cross-workspace route access.
```

---

# P11 — Database Provisioning Prompt

```text
Implement the optional DatabaseProvider and candidate-specific database binding.

The platform must not assume every workspace needs a database.

Initial engines may include MongoDB, PostgreSQL, Redis, and SQLite, but only enable engines that have tested isolation and operational support.

Requirements:
- DatabaseBinding maps workspace to engine, version, shard/instance, database identity, and secret reference.
- Shared sharded database fleet is the default candidate isolation model where engine semantics allow it.
- Unique candidate credentials and minimum grants.
- Connection pooling and per-candidate connection limits.
- Query/statement timeout, storage and workload monitoring.
- Dedicated DB process/instance class for cases requiring stronger isolation or incompatible features.
- SQLite uses workspace-local file storage.
- Credentials are injected at runtime and never stored in images/logs.
- Revoke credentials and apply retention/cleanup on finalization.

Add cross-candidate authorization tests, connection saturation tests, noisy-neighbor tests, shard failure tests, restore tests, and secret-redaction tests. Document engine-specific limits; do not claim a database-per-candidate model is strongly isolated merely because database names differ.
```

---

# P12 — AI Gateway Prompt

```text
Implement the policy-controlled AI assistance path for coding assessments.

Default assessment mode is read-only analysis.

The AI service may receive:
- candidate-authorized repository files;
- selected files chosen by context retrieval;
- allowed build/test logs;
- assessment problem description that is safe to disclose;
- language/framework metadata.

It must not receive:
- hidden tests or expected outputs;
- grading secrets;
- other candidates' source or logs;
- control-plane credentials;
- unrestricted database secrets.

It must not have tools to write files, run terminal commands, modify the repository, submit, or access other workspaces in read-only mode.

Implement:
- per-assessment policy evaluation;
- per-candidate request and token limits;
- request cancellation and streaming;
- context retrieval and size budgets;
- model/provider abstraction;
- prompt-injection treatment for repository content as untrusted data;
- audit metadata with sensitive payload minimization;
- provider timeout/fallback behavior.

Tests must prove that write/execute tools are unavailable, hidden grading files are excluded, cross-workspace access is denied, quota is enforced, and AI outage does not affect IDE availability.
```

---

# P13 — Submission and Grading Prompt

```text
Implement assessment finalization and separate hidden grading.

Requirements:
- Candidate submit or timer-expiry triggers finalization.
- Stop accepting new edits and establish a final file-operation high-water mark.
- Wait for all acknowledged writes up to that mark.
- Create immutable snapshot/artifact with repository digest, environment version, workspace revision, and content digest.
- Mark submission immutable.
- Run hidden tests in a separate sandbox with separate credentials and network policy.
- Hidden grader artifacts must never be mounted into candidate workspace or AI context.
- Capture test results, exit code, duration, resource usage, and grader version.
- Use idempotency key to prevent duplicate submissions/evaluation jobs.
- Keep evaluation result and candidate-visible feedback policy separate.

Add concurrency tests for edit-vs-submit race, duplicate submit, timer expiration, snapshot failure, grader retry, hidden test isolation, and evaluation result replay.
```

---

# P14 — Observability and Reliability Prompt

```text
Instrument the platform with OpenTelemetry and define dashboards/alerts.

Every request/job should carry trace ID, request ID, organization ID, assessment ID, session ID, workspace ID, cell ID, and runtime provider ID where appropriate. Avoid putting high-cardinality IDs into every Prometheus metric label; use traces/logs for per-workspace detail and aggregate metrics for fleet dashboards.

Required measurements:
- workspace create/ready p50/p95/p99;
- file read/write/ack latency and error rate;
- terminal RTT and bytes/sec;
- active IDE/gateway connections;
- CPU/memory/pids/FD/disk/IOPS per runtime profile;
- image cache hit ratio and build duration;
- scheduler queue depth and placement failures;
- database connection/query/IOPS saturation;
- preview request latency and errors;
- AI request/token latency and quota rejections;
- checkpoint age, failure, recovery duration;
- workspace recovery and reconnect success.

Add readiness/liveness semantics, graceful shutdown, host drain, retry budgets, circuit breakers for external dependencies, and runbooks for key alerts. Do not use unbounded metric labels containing file paths, candidate IDs, or arbitrary commands.
```

---

# P15 — Performance and Capacity Prompt

```text
Do not claim million-session support. Build a repeatable workload model and benchmark suite.

Create workload profiles:
1. Idle IDE.
2. IDE + terminal.
3. IDE + one LSP.
4. IDE + backend process.
5. IDE + frontend/HMR/preview.
6. IDE + database.
7. IDE + simultaneous test/build.
8. Full-stack mixed workload.

For each profile record CPU, RSS, memory pressure, file watchers, file descriptors, storage IOPS, network throughput, startup time, reconnect time, and p95/p99 interaction latency.

Load phases: 1, 10, 50, 100, 500, 1,000 and progressively larger tiers based on safe capacity. Test both steady state and synchronized assessment-start spikes. Run soak tests and failure injection.

Calculate fleet needs from measured per-profile consumption, host allocatable capacity, and explicit safety headroom. Include all bottlenecks: CPU, RAM, disk, IOPS, network, IPs, file descriptors, database connections, gateway connections, control-plane DB, and object storage.

Add admission control and controlled queue behavior. A system under overload must reject/queue new work safely rather than destabilize existing candidates.

Deliver a benchmark report with reproducible scripts, workload mix, hardware details, p50/p95/p99, saturation points, and cost estimates. Distinguish measured facts from projections.
```

---

# P16 — Security Review Prompt

```text
Act as an independent application and infrastructure security reviewer. Do not implement fixes before reporting findings.

Threat-model recruiter, candidate, uploaded repository, package dependencies, build scripts, extensions, preview app, database service, AI context, workspace agent, host agent, control plane, and other tenants.

Review:
- authentication, authorization, session binding, workspace ownership;
- archive extraction, path traversal, symlink attacks;
- container privileges, mounts, capabilities, namespaces, host sockets;
- cloud metadata/control-plane network access;
- egress, DNS, SSRF, DNS rebinding, preview proxy;
- WebSocket origin/token replay and cross-workspace routing;
- process/CPU/memory/disk/IOPS/FD/pid exhaustion;
- secret exposure in image, env, logs, traces, AI prompts;
- dependency supply chain and malicious install scripts;
- database cross-tenant access and noisy neighbor;
- hidden tests and grading isolation;
- AI prompt injection and unauthorized tools;
- snapshot/data retention and deletion.

Rank findings by severity and exploitability. For each finding include attack path, impact, evidence, affected files, and a minimal remediation proposal. Do not claim security without tests. Prioritize cross-tenant and host-escape risks.
```

---

# P17 — Code Review and LLD Prompt

```text
Review this change as a strict senior reviewer. Do not rewrite the whole feature.

Check:
1. Does the code belong to the correct bounded context?
2. Is domain logic separated from transport and persistence?
3. Are interfaces narrow and implementation-independent?
4. Are state transitions explicit and race-safe?
5. Are operations idempotent where retries can occur?
6. Are timeouts, cancellation, backpressure, and bounded concurrency present?
7. Are errors typed and actionable?
8. Are secrets and untrusted inputs handled correctly?
9. Are resource limits applied to user-controlled execution?
10. Are metrics/traces/logs adequate without leaking data?
11. Are unit/integration/contract/failure-path tests meaningful?
12. Does the change introduce unnecessary abstractions, dependencies, services, or allocations?
13. Are public contracts and migrations backward compatible?

Report findings as Blocker / High / Medium / Low, with file/line references and concrete recommendations. Separate correctness bugs from style preferences. Do not approve if a core security or data-loss risk remains.
```

---

# P18 — Release Readiness Prompt

```text
Perform a production release-readiness review for the requested deployment tier.

Check:
- all required services build and deploy from clean checkout;
- schema migrations and rollback strategy;
- image digests, signing, SBOM, vulnerability scan;
- secret management and rotation;
- TLS, WebSocket, preview and origin configuration;
- network policies and sandbox runtime selection;
- resource requests/limits and autoscaling;
- cell capacity/admission control;
- database backup/restore;
- object storage durability and checkpoint age;
- dashboards, alerts, runbooks, paging and incident ownership;
- deployment canary/rollback;
- data retention and deletion;
- load/soak/chaos/security evidence;
- known limitations and capacity envelope.

Produce a GO / CONDITIONAL / NO-GO recommendation with evidence. A million-session claim is prohibited unless the exact workload, topology, hardware, test duration, error rate, and p95/p99 performance are documented.
```

---

# P19 — Small Task Prompt Template

Use this template for each focused engineering task.

```text
TASK
[One bounded feature or bug]

CONTEXT
[Relevant architecture section, ADR, domain, and contracts]

CURRENT STATE
[What exists today. Agent must inspect and confirm.]

REQUIREMENTS
1. [Functional requirement]
2. [Failure behavior]
3. [Authorization/security requirement]
4. [Observability requirement]
5. [Performance/resource requirement]

OUT OF SCOPE
[Explicitly list what must not be changed]

DESIGN CONSTRAINTS
- Respect AGENTS.md.
- Keep domain independent from adapters.
- Reuse existing contracts; do not fork them silently.
- Make operation retry/idempotency behavior explicit.
- Bound concurrency and buffers.

TESTS
- Unit:
- Integration:
- Contract:
- Failure/race:
- Security:

ACCEPTANCE CRITERIA
[Observable criteria that can be tested]

DELIVERABLE
Implement only this slice, run tests, update docs, and report files changed plus known limitations.
```

---

# P20 — Prompt sequence: recommended execution order

1. P0 Master Engineering Prompt — establishes agent behavior and repository rules.
2. P1 Architecture and ADR Prompt — records architecture decisions and contracts.
3. P2 Repository Bootstrap Prompt — establishes build, test, lint, and CI foundation.
4. P3 Control Plane Domain Prompt — implements assessment and session metadata.
5. P4 Environment Definition and Builder Prompt — implements repository analysis and immutable images.
6. P5 Workspace Orchestrator Prompt — implements logical workspace lifecycle.
7. P6 Workspace Agent and Host Agent Prompt — implements files, terminals, and processes.
8. P7 IDE Integration Prompt — securely connects the browser IDE.
9. P8 Workspace File Synchronization Prompt — implements reliable edits and reconnection.
10. P9 Terminal, Process, LSP, and DAP Prompt — implements development workflows.
11. P10 Preview Gateway Prompt — implements secure application preview.
12. P11 Database Provisioning Prompt — implements optional database services.
13. P12 AI Gateway Prompt — implements read-only AI assistance.
14. P13 Submission and Grading Prompt — implements immutable submission and hidden grading.
15. P14 Observability and Reliability Prompt — implements metrics, traces, alerts, and runbooks.
16. P15 Performance and Capacity Prompt — produces measured capacity and scale report.
17. P16 Security Review Prompt — performs threat-driven security review.
18. P17 Code Review and LLD Prompt — reviews design and implementation.
19. P18 Release Readiness Prompt — evaluates launch readiness.

Do not proceed to the next large phase merely because code compiles. Proceed when the previous phase has passed its acceptance gate and the end-to-end path still works.
