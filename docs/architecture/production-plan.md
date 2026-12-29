# Cloud IDE Assessment Platform
## Production Architecture, Delivery Plan, and Engineering Standards

**Document type:** Technical production plan  
**Version:** 1.0  
**Prepared:** 28 December 2026  
**Target product:** A secure, configurable, browser-based VS Code-like development environment for online assessments  
**Primary implementation language:** Rust for platform services and agents; TypeScript/React for web interfaces  
**Scale objective:** Architect for horizontal growth toward very large assessment events; validate every scale tier empirically

---

## 0. Executive summary

Build a **remote development environment platform** first and an assessment workflow around it second. The primary product is a complete VS Code-like IDE in the browser. Each candidate receives a logically isolated, persistent development workspace containing a repository, source-control tools, language tooling, a real terminal, processes, optional databases, application preview, debugging support, and a policy-controlled AI assistant.

The platform must support several workspace shapes without changing the candidate's IDE:

- A backend-only repository.
- A frontend-only repository.
- A full-stack repository with one or more databases.
- A command-line or library repository.
- A candidate-selectable-language task such as implementing a rate limiter.
- A repository with multiple services, package managers, build tools, or unusual startup commands.

The same browser IDE and workspace API serve all of these. The environment manifest determines which toolchains and services are attached. The platform should not provision a frontend, backend, database, preview route, or test service unless the assessment needs it.

### Recommended architectural direction

1. Use an existing browser IDE foundation for the first vertical slice. Prototype `code-server` and OpenVSCode Server; evaluate UI/extension compatibility, licensing, authentication integration, resource footprint, and reverse-proxy behavior before selecting one. Do not assume one IDE server per candidate is affordable at million-session scale.
2. Define a **logical Workspace API** that is independent of the concrete execution backend.
3. Start with one isolated workspace runtime per candidate, using an OCI image and a hardened runtime. Benchmark gVisor for compatibility, security, and density. Retain a provider interface so a host-managed sandbox or microVM backend can be introduced later.
4. Build immutable environment artifacts ahead of the assessment. At join time, allocate the workspace and attach a candidate-specific writable filesystem. Never rebuild the base image on every edit or test run.
5. Keep control-plane services separate from workspace data-plane traffic. Keystrokes, terminal streams, file operations, and preview traffic must not synchronously pass through a central global control-plane database.
6. Use regional cells and admission control. One million concurrent candidates is a capacity objective, not a benchmark result. It cannot be achieved by simply creating one giant Kubernetes cluster or by assigning every session a heavyweight VM.
7. Apply default-deny network controls, per-candidate identities, resource quotas, durable workspace checkpoints, idempotent lifecycle operations, and explicit recovery semantics from the beginning.

### Non-negotiable product invariant

> A candidate's browser connection, assessment session, logical workspace, runtime placement, and individual processes are different lifecycles. A browser disconnect must not destroy a workspace. A process restart must not erase files. A host replacement must not change the workspace identity.

---

## 1. Goals, non-goals, and assumptions

### 1.1 Goals

- Deliver a browser-based IDE with a familiar VS Code-style experience.
- Support real files, folders, tabs, search, Git, terminal, language intelligence, debugging, application execution, and preview.
- Support repository-based debugging and candidate-selected programming tasks.
- Allow optional frontend, backend, database, cache, and auxiliary services.
- Allow recruiters to upload repositories, README/instructions, environment hints, public tests, and assessment policies.
- Detect likely environment requirements and ask the recruiter to confirm uncertain detection.
- Build reusable, versioned runtime images and dependency artifacts.
- Isolate every candidate's files, processes, credentials, network, database access, and resource usage.
- Preserve acknowledged workspace changes across browser disconnects and recoverable infrastructure failures.
- Support scheduled assessment spikes using reservations, prewarming, admission control, and horizontal scaling.
- Keep the platform configurable, extensible, testable, and loosely coupled.

### 1.2 Non-goals for the first production increment

- Reimplement every feature of desktop VS Code.
- Guarantee support for every programming language, operating system, package manager, framework, database, extension, or hardware device on day one.
- Execute arbitrary recruiter-provided Docker Compose files without validation.
- Provide unrestricted outbound internet to candidate processes.
- Run one physical database server per candidate by default.
- Build a global active-active database before regional workload and consistency requirements are understood.
- Build an elaborate microservice for every module. Deployment boundaries should follow independent scaling, security, ownership, and failure requirements.
- Promise one million simultaneous full IDE workspaces before measuring the resource profile of the selected IDE/runtime stack.

### 1.3 Explicit assumptions

- Candidate code and uploaded repositories are untrusted.
- Recruiters may upload ZIP archives or connect source-control repositories.
- A workspace remains logically persistent for the assessment duration. After browser disconnect, the workspace normally remains allocated for a configured grace interval and is recoverable according to policy.
- A final submission is an immutable snapshot of acknowledged candidate changes.
- Runtime profiles, supported stacks, service types, and extension policies are explicit and versioned.
- The platform may run in multiple cloud regions and may use multiple Kubernetes clusters per region.
- MongoDB, PostgreSQL, Redis, SQLite, and additional database engines are optional service capabilities, not mandatory components of every workspace.

### 1.4 Definition of scale

Do not describe scale using one number alone. Track these independently:

- Connected browser sessions.
- Active logical workspaces.
- Running IDE server processes.
- Running application processes.
- Running test/build processes.
- Active preview routes.
- Active database connections and logical databases.
- WebSocket messages/bytes per second.
- Workspace file operations per second.
- Concurrent environment builds.
- AI requests and tokens per second.

A million connected users does not imply a million active compilers. Capacity must be modeled by workload distribution and peak behavior, not by a single assumed utilization percentage.

---

## 2. Product model and principal workflows

### 2.1 Actors

- **Recruiter:** creates assessment, uploads repository, defines time, environment policy, AI policy, test policy, and candidate cohort.
- **Candidate:** opens assessment, connects to IDE, edits files, uses tools, runs applications, asks allowed AI questions, and submits.
- **Platform operator:** manages image catalog, cells, capacity, incidents, security policies, and retention.
- **Automated system:** inspects repositories, builds environments, provisions workspaces, monitors processes, captures snapshots, and evaluates submissions.

### 2.2 Assessment types

- **CLI/library project:** IDE, terminal, compiler/interpreter, and tests. Do not provision preview, database, or backend services unless requested.
- **Backend repository:** IDE, terminal, runtime, and API tests. Do not provision a frontend unless requested.
- **Frontend repository:** IDE, Node/toolchain, browser preview. Do not provision database or backend unless requested.
- **Full-stack repository:** IDE, frontend, backend, optional database, and preview. Do not provision unused database engines.
- **Multi-service repository:** Multiple declared services and internal network. Reject unapproved host networking.
- **Candidate-selected language:** Toolchain profile per candidate, starter repository, and tests. Do not install all other language stacks.
- **Data/ML project:** Python/tooling/datasets; optional GPU. Do not allocate GPU unless explicitly required.

### 2.3 Recruiter workflow

1. Create assessment draft.
2. Upload repository or select starter template.
3. Upload README, instructions, public tests, and grading configuration.
4. Select fixed stack or candidate-selectable stack.
5. Run repository/environment analysis.
6. Review detected languages, package managers, service graph, commands, ports, databases, and resource profile.
7. Resolve uncertainty manually.
8. Build in a restricted preparation sandbox.
9. Run smoke tests and validate services.
10. Publish an immutable assessment version.
11. Schedule candidate cohort and expected concurrency.
12. View live session health and final evaluation reports.

### 2.4 Candidate workflow

1. Authenticate and validate assessment eligibility.
2. Read instructions and accept assessment policies.
3. Select a permitted language/profile if the assessment allows it.
4. Request workspace; see provisioning status.
5. Enter the IDE after readiness checks pass.
6. Open files, search, edit, use Git, run terminal commands, install allowed dependencies, start services, debug, and preview.
7. Use read-only AI assistance if permitted.
8. Run tests repeatedly without rebuilding the base image.
9. Disconnect/reconnect without changing workspace identity.
10. Submit; platform freezes acknowledged file state and creates immutable submission snapshot.
11. Hidden evaluation runs in a separate sandbox.
12. Workspace compute is released according to retention policy.

### 2.5 Operator workflow

- Prewarm capacity for scheduled assessments.
- Check image distribution, cell saturation, resource headroom, database health, gateway capacity, and package-proxy cache health.
- Throttle or queue new allocations before the fleet becomes unstable.
- Drain unhealthy hosts and recover affected workspaces.
- Publish new environment images without mutating already-running assessment versions.
- Review cost per active workspace-minute and cost per completed assessment.

---

## 3. Recommended architecture

### 3.1 Logical architecture

![Logical platform architecture](architecture.png)


### 3.2 Plane responsibilities

**Control plane**

- Assessment configuration and immutable versions.
- Candidate/session authorization.
- Environment definitions and build status.
- Workspace placement and lifecycle commands.
- Admission control and quota decisions.
- Submission metadata and evaluation orchestration.
- Operator APIs and audit records.

**Workspace/data plane**

- Browser IDE connection.
- Terminal PTY streams.
- File reads, writes, watch events, and synchronization.
- LSP/DAP routing.
- Process execution and logs.
- Port/service discovery and preview routing.
- Workspace-agent heartbeat and runtime telemetry.

**Environment build plane**

- Repository inspection.
- Dependency resolution.
- Image build and validation.
- Runtime catalog maintenance.
- Dependency/package caching.
- SBOM and image scanning.

**AI plane**

- Authentication and per-assessment policy enforcement.
- Context retrieval from candidate-readable files and approved logs.
- Model routing, token quotas, cancellation, and audit.
- No write or shell-execution authority in read-only assessment mode.

**Data plane / persistence**

- Candidate workspace files and snapshots.
- Assessment metadata and submission artifacts.
- Optional per-candidate database binding.
- Event records and audit retention.

### 3.3 Logical workspace versus physical runtime

A Workspace is a durable logical identity and contract. It must not be hard-coded to mean “one Kubernetes Pod,” “one Docker container,” or “one VM.”

Define an execution provider interface:

Keep the provider contract narrow: `create(spec) → runtime`, `execute(runtime, request) → handle`, `checkpoint(runtime) → checkpoint reference`, and `terminate(runtime)`. Use typed IDs/errors and make each operation's timeout, cancellation, idempotency, and failure semantics explicit.

The first provider can use a per-workspace Kubernetes workload. A later provider may use a host agent that packs multiple isolated sandboxes per machine. A high-isolation provider may use microVMs. These are deployment choices behind the same logical workspace contract.

### 3.4 Cell-based deployment

Use multiple independent regional cells. Each cell owns a bounded share of sessions and has its own execution fleet, gateways, metadata partition/replica strategy, cache, database pool, and observability boundary.

A global directory maps session/workspace IDs to cells. Existing terminal/file/preview traffic is routed directly to the owning cell. The global control plane must not be required for every keystroke or terminal byte.

Do not place one million workspace Pods in one cluster. Current Kubernetes large-cluster guidance for v1.38 describes a design target up to 5,000 nodes and 150,000 Pods per cluster, with no more than 110 Pods per node in the stated configuration. The platform must use multiple cells/clusters and measured cell limits; those Kubernetes limits are not a promise that a cluster can sustain that workload economically. See [Kubernetes large-cluster guidance](https://kubernetes.io/docs/setup/best-practices/cluster-large/).

### 3.5 Recommended deployable boundaries

Start with a small number of deployables:

1. `control-plane`: modular Rust application for assessments, sessions, environment metadata, policy, submissions, and admin APIs.
2. `workspace-controller`: workspace placement/lifecycle controller and scheduler.
3. `edge-gateway`: authenticated WebSocket routing, IDE route, terminal transport, and preview routing.
4. `environment-builder`: asynchronous isolated build workers and image promotion.
5. `workspace-agent` plus `host-agent`: host/workspace process, file, terminal, and health management.
6. `ai-gateway`: policy-aware, read-only AI context and inference mediation.
7. `grading-worker`: isolated hidden-test execution and result reporting.

Do not split every domain module into its own network service before independent scaling or security boundaries justify it. Keep domain modules independent inside the control-plane codebase.

---

## 4. IDE foundation decision

The user-facing requirement is a real VS Code-like IDE, not a minimal coding widget. Reimplementing an IDE from Monaco alone would require substantial work: explorer, tabs, command palette, keybindings, search, SCM, extensions, terminal, LSP, DAP, settings, workspace state, and accessibility.

### 4.1 Phase-zero prototype

Compare:

- **code-server:** browser-accessible VS Code experience. Its current docs summarize a Linux host requirement of 1 GB RAM and 2 vCPUs. Its FAQ also says that for multi-tenant code-server deployments it recommends a VM per user, or KubeVirt/Sysbox for Kubernetes. These are important design signals: measure the actual footprint and isolation model before treating one server per candidate as a high-density architecture. See [requirements](https://coder.com/docs/code-server/requirements), [security/proxy guide](https://coder.com/docs/code-server/guide), and [multi-tenancy FAQ](https://coder.com/docs/code-server/FAQ).
- **OpenVSCode Server:** browser-based remote VS Code distribution. Its repository documents connection-token support but says the web UI can be accessed without authentication when no token is configured. It therefore requires a platform-owned authenticated gateway and private network exposure. Evaluate project status, extension support, licensing, and integration behavior. See [OpenVSCode Server repository](https://github.com/gitpod-io/openvscode-server).
- **Custom browser shell:** React/TypeScript + Monaco, plus xterm.js, file explorer, LSP/DAP clients and custom gateway. This gives more control over density and assessment UI but has a significantly larger engineering scope.

### 4.2 Recommended decision

Build two small prototypes: one using code-server and one using OpenVSCode Server. Put both behind the same `IdeProvider` interface and platform-owned session gateway. Measure idle/active memory, CPU, language-server overhead, extension-host behavior, startup, reconnect, WebSocket/proxy compatibility, and per-workspace density. Decide whether the production IDE remains a full server instance per workspace or evolves into a thinner browser client backed by a workspace agent and on-demand language services. Do not decide from feature checklists alone.

Do not expose an IDE server directly to the public Internet. code-server warns that unauthenticated and unencrypted public exposure can give an attacker terminal-level control of the machine. OpenVSCode Server documents optional connection-token protection; configure it and still put the service on a private network behind the platform gateway. Terminate TLS, authenticate at the platform gateway, use short-lived session-scoped credentials, and enforce workspace ownership on every route.

### 4.3 IDE features and adapters

- Editor: VS Code-based distribution or Monaco.
- Terminal: PTY service with WebSocket transport.
- File explorer: workspace filesystem API.
- Language intelligence: Language Server Protocol adapters and lifecycle manager.
- Debugger: Debug Adapter Protocol adapters.
- Git: workspace-local Git, with carefully controlled remotes/credentials.
- Preview: platform-owned reverse proxy and port registry.
- AI: platform panel/extension connected to AI Gateway.
- Extension model: allowlisted, pre-approved extensions; no arbitrary extension installation by candidates in the initial release.

### 4.4 Benchmark gate

Measure IDE server CPU, memory, file watchers, extension host memory, idle and active workspace consumption, startup time, connection count, and behavior with 100/500/1,000 concurrent workspaces. Do not extrapolate million-session capacity from a few developer laptops or one container benchmark.

---

## 5. Environment definition and repository preparation

### 5.1 Environment manifest is authoritative

Repository detection is assistive. A generated manifest must be reviewed by the recruiter when confidence is low. The runtime must be created from a validated manifest, not by executing arbitrary README commands or unreviewed Compose files.

Manifest capabilities:

- Runtime family and version.
- Base image digest.
- Build steps and dependency lockfiles.
- Startup processes.
- Health checks and readiness checks.
- Optional services (MongoDB, PostgreSQL, Redis, MySQL, etc.).
- Internal service dependencies and network aliases.
- Exposed preview ports.
- Test commands and timeouts.
- Resource requests, hard limits, and process limits.
- Egress policy and allowed package proxies.
- Persistence and snapshot policy.
- Toolchain, LSP, debugger, and extension profile.

Example:

```yaml
apiVersion: platform.example/v1
kind: EnvironmentDefinition
metadata: { name: node-fullstack-debug, version: 3 }
runtimes:
  - { name: node, version: "22" }
services:
  - name: backend
    type: process
    command: ["npm", "run", "dev"]
    internalPort: 3000
  - name: frontend
    type: process
    command: ["npm", "run", "dev"]
    internalPort: 5173
    preview: true
  - name: database
    type: managed-database
    engine: mongodb
    optional: true
network: { defaultEgress: deny, packageProxy: enabled }
```

This is an illustrative schema, not yet a committed API contract. Define JSON Schema and strict validation before implementation.

### 5.2 Repository analyzer pipeline

1. Receive repository upload or approved Git URL.
2. Store original artifact immutably and calculate digest.
3. Safely unpack (reject path traversal, symlinks escaping root, oversized archive, decompression bomb, excessive file count).
4. Detect `package.json`, lockfiles, `pom.xml`, Gradle files, `Cargo.toml`, `go.mod`, `pyproject.toml`, `requirements.txt`, `CMakeLists.txt`, `Dockerfile`, devcontainer files, Compose files, and known framework markers.
5. Build a dependency/service graph.
6. Extract candidate build/start/test commands as suggestions, not trusted commands.
7. Produce confidence scores and recruiter questions.
8. Build in a restricted preparation sandbox.
9. Run health checks and smoke tests.
10. Create SBOM, scan image/dependencies, sign and promote immutable image digest.
11. Store assessment-to-environment version mapping.

### 5.3 Build security

- Build jobs run separately from candidate workspaces.
- No production secrets or metadata credentials are available in build sandboxes.
- No privileged container, host networking, host mounts, or Docker socket.
- Build network uses approved package proxies and explicit allowlists.
- Build steps have CPU, memory, disk, process, and time limits.
- Support reproducible builds and pinned dependency digests.
- Scan images and packages; record SBOM and provenance.
- Review custom Dockerfiles/Compose and translate only an allowed subset into platform-managed service definitions.

### 5.4 Cache design

- OCI registry layers: immutable and content-addressed.
- Package proxy: npm, Maven/Gradle, PyPI, Cargo, apt, and approved registries.
- Build cache: keyed by build definition, lockfile digests, base image digest, and toolchain digest.
- Local node cache: performance optimization only; never the only copy of durable artifacts.
- Candidate writable dependency directories remain private to that candidate.

Never share a writable `node_modules`, Maven local repository, Python virtual environment, or build output directory between candidates. Share immutable package artifacts only.

---

## 6. Workspace runtime and IDE operations

### 6.1 Workspace contract

A workspace includes:

- Workspace ID and owner/session binding.
- Assessment/environment version.
- Runtime provider and runtime ID.
- Durable filesystem identity and revision.
- Process/service registry.
- Network identity and policy.
- Resource quota and usage counters.
- Last checkpoint and recovery metadata.
- IDE provider/connection reference.
- Lifecycle state and lease expiry.

### 6.2 Workspace lifecycle state machine

Primary path: **REQUESTED → RESERVED → PROVISIONING → READY → ACTIVE**.

Recovery paths: **ACTIVE → DISCONNECTED → ACTIVE** after authenticated reconnect; **ACTIVE → DEGRADED → RECOVERING → READY/ACTIVE** after a runtime/host failure.

Finalization path: **ACTIVE → FINALIZING → FROZEN → TERMINATING → TERMINATED**. Provisioning may also transition to **FAILED** with a typed failure reason.

Transitions must be explicit, persisted, versioned, and idempotent. Use a lease/heartbeat model; do not make browser presence the source of truth for workspace existence.

### 6.3 Separate lifecycles

- **Browser connection:** may disconnect and reconnect repeatedly.
- **Assessment session:** controlled by assessment start, deadline, pause/extension policy, and submission.
- **Workspace:** persistent logical resource for the session.
- **IDE process:** may restart without changing workspace identity.
- **Terminal PTY:** independent process with its own lifecycle.
- **Application processes:** backend/frontend services, independently monitored.
- **Build/test processes:** bounded and cancellable jobs.
- **Database:** optional attached service with independent health and persistence.

### 6.4 Workspace agent responsibilities

- Maintain authenticated control channel to host/control plane.
- Expose file operations through a narrow API.
- Manage terminal PTYs.
- Start/stop/inspect workspace processes.
- Capture stdout/stderr and exit codes.
- Manage port registration and service health.
- Start/stop LSP and DAP processes.
- Enforce workspace-local limits and report metrics.
- Coordinate filesystem checkpoints.
- Reconcile desired process state after agent restart.

### 6.5 File synchronization

Use server-authoritative file versions and monotonically increasing sequence numbers.

- Browser can edit optimistically.
- Each mutation includes workspace ID, path, operation, sequence/version, size, and checksum.
- Agent validates path containment and authorization.
- Writes use atomic temp-file + rename where applicable.
- Gateway acknowledges only after the configured durability level is reached.
- Conflicting writes return an explicit version conflict; do not silently overwrite.
- File watch events are coalesced and bounded.
- Large file uploads use chunking and resumable upload tokens.

Do not write every keypress as a database record. Sync edits in controlled batches while preserving a clear acknowledgement contract. Use periodic durable checkpoints and a bounded recovery point objective.

### 6.6 Terminal and process management

- Allocate PTY on demand.
- Enforce process count, file descriptor, CPU, memory, and wall-clock budgets.
- Separate terminal session from the lifetime of child processes when the IDE semantics require it.
- Provide explicit process IDs and safe termination signals.
- Bound output buffers and apply backpressure.
- Support stream resumption from a sequence cursor where practical.
- Never let a client supply an arbitrary host PID or host path.

### 6.7 Language services and debugger

Use LSP for language intelligence and DAP for debugging. Start language servers lazily when a relevant language is detected or the user opens a project. Apply CPU/memory caps and idle termination policies to language servers, but preserve editor correctness. Keep extension installation under an assessment-controlled allowlist.

### 6.8 Preview routing

- Workspace agent reports ports and service identities.
- Preview gateway issues session-scoped, short-lived routes.
- Route only registered ports.
- Support HTTP, WebSocket upgrades, HMR, and framework-specific base path behavior.
- Never expose arbitrary internal host ports.
- Apply request/body/connection/time limits.
- Enforce CSP and origin isolation.
- Treat preview application responses as untrusted content; isolate origins from the assessment portal and control plane.

---

## 7. Optional service and database model

### 7.1 Service catalog

A workspace may attach zero or more service types:

- Application process.
- Frontend development server.
- Backend development server.
- MongoDB.
- PostgreSQL.
- MySQL.
- Redis.
- SQLite file.
- Message broker or other approved service.
- Dataset/object fixture.

Service definitions specify image digest, command, readiness check, resources, internal DNS name, port, persistence policy, and network rules.

### 7.2 Database isolation

“Database per candidate” should mean an independently authorized and isolated database identity by default, not necessarily one database server process per candidate.

Baseline design:

- Shared regional database fleet split into bounded shards.
- Separate logical database/schema/namespace per candidate where supported.
- Unique credentials and strict grants.
- Per-candidate connection limits and statement/query timeouts.
- Database placement directory mapping workspace to shard/database.
- Connection pooling; do not create one idle server connection per candidate.
- Resource/noisy-neighbor monitoring and shard admission limits.
- Separate database processes/instances for workloads requiring incompatible versions, extensions, stronger resource isolation, or special assessment behavior.
- SQLite uses candidate-local durable files and does not require a server.

A shared database cluster is not automatically strong isolation. Validate engine-specific authorization, quotas, resource behavior, backup/restore, and noisy-neighbor controls. For MongoDB, verify database-level access controls and operational quota strategy; if resource guarantees cannot be met, dedicate database process pools by assessment/workload class.

### 7.3 Database lifecycle

1. Assessment definition declares database requirement and version.
2. Provisioner selects database pool/shard or dedicated service.
3. Creates candidate database identity and credentials.
4. Injects credentials through an in-memory secret channel, not image layers or logs.
5. Restricts access to the candidate workspace network identity.
6. Applies quota/connection policy.
7. Captures backup/snapshot if required.
8. Revokes credentials and cleans data according to retention policy.

---

## 8. Security and trust boundaries

Treat repositories, build scripts, candidate commands, language servers, extensions, application processes, and preview content as untrusted.

### 8.1 Minimum execution isolation

- No privileged containers.
- No host PID/IPC/network namespace sharing.
- No host filesystem mounts except narrowly controlled read-only runtime assets.
- No Docker/containerd socket in candidate workspace.
- No Kubernetes service-account token mounted in candidate workspace.
- Drop Linux capabilities; use seccomp/AppArmor/SELinux where appropriate.
- Non-root user and read-only base image where compatible.
- Per-workspace cgroup CPU, memory, pids, and I/O limits.
- Default-deny network policy with explicit service communication.
- Block cloud metadata endpoints and control-plane networks at host/network layers.
- Separate candidate, build, grader, preview, and AI trust boundaries.

Evaluate gVisor as an OCI runtime sandbox. gVisor uses a userspace application kernel and integrates with Docker and Kubernetes; it also documents compatibility limitations, so test real workloads before enabling it as the universal runtime. See [gVisor documentation](https://gvisor.dev/docs/) and [compatibility guidance](https://gvisor.dev/docs/user_guide/compatibility/).

For stronger isolation or workloads with higher risk, benchmark microVMs such as Firecracker as a later execution provider. Do not assume microVMs are automatically cheaper or faster; include guest memory, boot, networking, storage, snapshot, and operations costs in the benchmark.

### 8.2 Network model

- Default deny egress.
- Candidate-to-candidate traffic denied.
- Workspace-to-control-plane traffic limited to authenticated agent endpoints.
- Workspace-to-database traffic only to its assigned service identity.
- Package traffic routed through approved package proxy.
- Preview ingress is gateway-mediated only.
- DNS rebinding and private-address resolution are blocked at egress/preview layers.
- Metadata IPs, internal admin endpoints, kube-apiserver, host services, and cloud control services are inaccessible.
- Recruiter-specified external dependencies require explicit review and allowlisting.

### 8.3 AI policy

- AI context service can read only candidate-authorized files and approved execution logs.
- Read-only assessment mode has no file-write, terminal, submission, or hidden-test access.
- Repository content is untrusted prompt input; delimit and label it as data.
- Hidden tests and grading secrets are in a separate trust domain.
- Per-candidate request/token budgets and per-assessment concurrency limits.
- Log policy decision, model, token counts, latency, and request metadata without indiscriminately retaining secrets or unnecessary source content.

### 8.4 Secrets

- Never bake secrets into images.
- Never place secrets in environment definitions committed to repositories.
- Use short-lived per-session/per-service credentials.
- Redact secrets from terminal output, logs, traces, and AI context where feasible.
- Revoke credentials on workspace finalization.

### 8.5 Multi-tenant authorization

Every request must be bound to organization, assessment, candidate, session, and workspace identity. Never trust a workspace ID supplied by the browser without checking ownership. Use policy checks at gateway and service boundaries. Use opaque IDs, but do not confuse unguessable IDs with authorization.

---

## 9. Data model and persistence

### 9.1 Core entities

- `Organization`
- `RecruiterUser`
- `Assessment`
- `AssessmentVersion`
- `RepositoryArtifact`
- `EnvironmentDefinition`
- `EnvironmentBuild`
- `EnvironmentImage`
- `Candidate`
- `AssessmentSession`
- `Workspace`
- `WorkspaceRuntime`
- `WorkspaceProcess`
- `WorkspaceService`
- `WorkspaceSnapshot`
- `DatabaseBinding`
- `Submission`
- `EvaluationRun`
- `AuditEvent`
- `ResourceUsageSample`

### 9.2 Data ownership

- **Assessments and sessions:** PostgreSQL; durable metadata and state transitions.
- **Workspace routing:** PostgreSQL plus rebuildable cache.
- **Active presence:** Redis or gateway memory; ephemeral lease/connection state.
- **Workspace files:** Workspace filesystem plus object snapshots; snapshot/version references in metadata.
- **Runtime images:** OCI registry; immutable digest-addressed artifacts.
- **Build/job events:** NATS JetStream or equivalent; consumers must be idempotent.
- **Metrics:** Prometheus-compatible store; time-series, not source of truth.
- **Logs and traces:** Central observability backend with tiered retention.
- **AI usage audit:** Durable audit store with sensitive payload minimization.
- **Candidate database:** Database fleet or workspace-local database, bound through `DatabaseBinding`.

### 9.3 PostgreSQL strategy

Start with PostgreSQL for control-plane metadata. Use migrations, explicit indexes, tenant-scoped queries, optimistic version columns, and connection pooling. Avoid premature database sharding. Add partitioning by time/tenant where measured query volume requires it. If regional cells need independent metadata availability, define ownership and replication semantics before deployment.

Never use Redis as the only record of assessment or workspace lifecycle. Redis may hold ephemeral leases, rate-limit counters, and routing caches; durable state belongs in PostgreSQL or the appropriate durable store.

### 9.4 Messaging

Use a message broker for lifecycle jobs and durable asynchronous events, not for every editor keystroke or terminal byte.

NATS JetStream is a reasonable candidate for environment build jobs, workspace lifecycle events, evaluation jobs, and audit/event fan-out. Its documentation describes persistence, replay, and at-least-once delivery; therefore consumers must be idempotent and deduplicate events. See [NATS JetStream concepts](https://docs.nats.io/concepts/jetstream).

Use direct WebSocket/gRPC pathways for interactive file, terminal, and preview traffic. Do not introduce Kafka and NATS together at the start unless a demonstrated requirement justifies both.

### 9.5 Snapshot and submission model

- Candidate writes are versioned.
- Durable checkpoints are periodic and event-triggered.
- Snapshot references include workspace ID, source revision, sequence high-water mark, manifest digest, and content digest.
- Submission freezes a high-water mark and creates an immutable artifact.
- Grading operates on that artifact in a separate sandbox.
- Retention and deletion policies are explicit and auditable.

---

## 10. API and protocol design

### 10.1 External APIs

REST/JSON for recruiter and candidate control operations:

- Assessment creation/version/publish.
- Candidate enrollment and session start.
- Workspace status and reconnection.
- Submission/finalization.
- Admin and operator workflows.

### 10.2 Internal APIs

- gRPC/protobuf for service-to-service control operations where typed contracts and streaming are useful.
- WebSocket for terminal streams, interactive IDE channels, and file-sync events.
- HTTP for file transfer, metadata, and preview content.
- Signed internal service identity (mTLS/workload identity) rather than trusting source IP.

### 10.3 Contract rules

- Version public and internal contracts.
- Use request IDs and correlation IDs.
- Use idempotency keys for create/start/finalize operations.
- Include deadlines and cancellation semantics.
- Define error codes, retryability, and user-safe error messages.
- Bound request sizes and stream buffers.
- Reject unknown dangerous manifest fields; allow forward-compatible optional metadata only where intended.
- Generate clients from OpenAPI/Protobuf where practical.

### 10.4 Example endpoints

```text
POST   /v1/assessments
POST   /v1/assessments/{id}/versions
POST   /v1/assessments/{id}/validate
POST   /v1/assessments/{id}/publish
POST   /v1/sessions
GET    /v1/sessions/{id}
POST   /v1/workspaces
GET    /v1/workspaces/{id}
POST   /v1/workspaces/{id}/reconnect
POST   /v1/workspaces/{id}/finalize
GET    /v1/submissions/{id}
```

Workspace-agent internal operations should not be exposed as unrestricted public APIs.

---

## 11. Scaling and capacity engineering

### 11.1 Do not size using a single per-candidate number

A documented code-server requirements summary currently states a Linux host with WebSockets, 1 GB RAM, and 2 vCPUs. This is a product documentation baseline, not a measured per-candidate production footprint or a guarantee that every session needs those resources. However, if an implementation were to reserve that baseline for every one of 1,000,000 sessions, the arithmetic would be roughly 1 PB RAM and 2,000,000 vCPUs before databases, builds, gateways, storage, and headroom. This is why the IDE foundation must be benchmarked and why a full server process per candidate cannot be assumed to be the final high-density design. See the [code-server requirements](https://coder.com/docs/code-server).

Model each workload class independently:

- IDE service idle/active memory and CPU.
- Workspace agent overhead.
- LSP and extension host cost.
- Candidate application processes.
- Test/build burst distribution.
- Optional database memory/connections/IOPS.
- WebSocket connection and bandwidth.
- File-sync throughput and snapshot write amplification.
- Preview throughput.

For resource `r`, use:

`required_r = sum(workspaces_by_profile[p] * measured_resource_r[p]) + platform_overhead_r + safety_headroom_r`

Host count is then:

`hosts = ceil(required_r / measured_allocatable_r_per_host)`

Calculate CPU, memory, local storage, IOPS, network, file descriptors, IPs, and gateway connection capacity independently. The bottleneck is the first saturated resource, not necessarily CPU.

### 11.2 Benchmark profile matrix

Benchmark at least:

- Bare IDE open, no project processes.
- IDE with one language server.
- IDE plus terminal.
- IDE plus backend process.
- IDE plus frontend process and HMR.
- IDE plus database service.
- IDE plus active test/build job.
- Full-stack with preview, database, backend, frontend, and tests.

For each profile capture p50/p95/p99 CPU, RSS, startup time, file watcher count, FDs, disk IOPS, network throughput, and failure rate.

### 11.3 Admission control

Before creating a workspace, check:

- Cell capacity and reserved headroom.
- Runtime image availability.
- Memory/CPU/disk quota.
- Database pool capacity if required.
- Gateway capacity.
- Regional health and placement policy.

If capacity is exhausted, return a controlled queue/availability state. Do not allow unlimited provisioning requests to overload the control plane or node fleet.

### 11.4 Prewarming

For scheduled events:

- Build and validate images before the event.
- Pre-pull runtime layers to selected worker pools.
- Warm gateway capacity and connection pools.
- Reserve host and database capacity.
- Verify image digests and environment versions.
- Run synthetic workspace creation/terminal/preview checks.
- Open admission in a controlled manner.

### 11.5 Autoscaling

Independent scaling loops:

- API/control-plane replicas: request rate, latency, CPU, queue depth.
- Gateways: active connections, event-loop/CPU, bytes/sec, reconnect rate.
- Build workers: queued jobs, build latency, cache hit ratio.
- Execution hosts: allocatable CPU/memory, workspace queue, placement failures.
- Database fleet: CPU, connections, IOPS, storage, query latency, shard saturation.
- AI gateway: request queue, tokens/sec, latency, provider quota.
- Preview gateways: active routes, concurrent streams, request rate.

Use Kubernetes HPA for stateless services and a node provisioner/cluster autoscaler for hosts. Use KEDA or a purpose-built controller for queue-based workloads where appropriate. Predictive scaling is required for scheduled assessment spikes; autoscaling alone is not instantaneous.

### 11.6 Kubernetes and cells

Kubernetes is the fleet orchestrator, not the candidate's IDE and not the only security boundary. Use multiple clusters/cells. Kubernetes large-cluster guidance gives explicit pod/node limits for a supported configuration; design below those limits and confirm cloud/provider quotas. See [Kubernetes large-cluster guidance](https://kubernetes.io/docs/setup/best-practices/cluster-large/).

A logical workspace must be schedulable through a provider abstraction so the platform can move from a Pod-per-workspace implementation to denser host-agent sandboxes if benchmarking justifies it.

### 11.7 Cost attribution

Track cost by organization, assessment, environment profile, workspace-minute, build minute, database-minute, AI tokens, storage GB-day, and network egress. Provide recruiter-level quotas and platform-level kill switches. Cost per completed assessment is a key product metric.

---

## 12. Reliability and failure handling

### 12.1 Failure matrix

- **Browser disconnect:** Gateway heartbeat detects loss; keep workspace alive and permit authenticated reconnect.
- **Gateway failure:** Health checks detect failure; reconnect through another gateway and route using workspace directory.
- **Workspace agent crash:** Heartbeat/process health detects failure; restart agent and reconcile desired state.
- **Execution host failure:** Node heartbeat detects failure; mark affected workspaces degraded and restore files/processes on another host.
- **IDE process crash:** Process monitor restarts IDE process without changing workspace identity.
- **Terminal process exits:** Record exit code and terminal metadata; allow a new terminal.
- **Application crash:** Health checks/logs identify failure; keep workspace active so candidate can restart/debug.
- **Database shard failure:** Database health/replica status triggers failover where supported; preserve binding and credential policy.
- **Package proxy failure:** Use a healthy regional cache/registry or report controlled dependency failure.
- **AI provider failure:** Timeout/error budget trips; IDE continues while AI is independently degraded.
- **Snapshot failure:** Checkpoint monitor retains prior durable checkpoint, surfaces degraded durability, and retries.
- **Region/cell outage:** Cell health triggers failover/recovery according to data locality and the declared recovery contract.

### 12.2 Recovery semantics

Define explicit targets after benchmarks:

- RPO: maximum acknowledged file-change loss in a failure scenario.
- RTO: time to restore workspace usability.
- Reconnect time after gateway restart.
- Database recovery point and recovery time.
- Assessment timer behavior during platform incidents.

Never claim process-level recovery when only filesystem recovery is implemented. A restored filesystem may require application, terminal, language-server, and debugger processes to restart.

### 12.3 Idempotency and reconciliation

The controller should reconcile desired and observed state. `CreateWorkspace`, `StartProcess`, `RegisterPort`, `Checkpoint`, and `FinalizeSubmission` must tolerate duplicate requests. Use operation IDs, state versions, leases, and idempotent adapters.

### 12.4 Graceful degradation

- AI unavailable: IDE and execution continue.
- Preview unavailable: terminal and editor continue; show preview degraded.
- LSP unavailable: editing remains possible; show language intelligence degraded.
- Database pool degraded: existing process can continue within policy; new database-backed workspaces may be queued.
- Build system degraded: existing workspaces remain available; new environment builds are queued.

---

## 13. Observability, SLOs, and operational controls

### 13.1 Telemetry stack

- OpenTelemetry instrumentation in Rust and TypeScript.
- Prometheus-compatible metrics and Grafana dashboards.
- Structured JSON logs with correlation/session/workspace IDs.
- Distributed traces for control-plane workflows.
- Separate high-volume terminal/application logs from platform logs.
- Sampling and retention tiers for noisy data.

### 13.2 Key metrics

**User experience**
- Assessment start-to-IDE-ready p50/p95/p99.
- File open and save acknowledgment latency.
- Terminal input/output latency.
- Preview first-byte and route error rate.
- Reconnect success and duration.
- Candidate-visible workspace errors.

**Fleet**
- Workspaces per host and cell.
- Resource allocation versus actual usage.
- CPU throttling, memory pressure, OOM kills.
- Disk usage, IOPS, inode/file watcher/FD usage.
- Host and agent heartbeats.
- Scheduler queue depth and placement failures.
- Image cache hit ratio and pull time.

**Build and services**
- Environment build duration/failure rate.
- Dependency cache hit ratio.
- Service readiness duration.
- Process restart rate.
- Test/build queue duration and timeout rate.
- Database connection saturation and p95 query latency.

**Security**
- Denied network attempts.
- Cross-tenant authorization failures.
- Sandbox policy violations.
- Abnormal process/file/network usage.
- Secret scanning and image scan outcomes.

### 13.3 Suggested SLO framework

Do not publish exact SLOs until measurement. Start with target categories and set numeric targets after the first load-test cycle:

- IDE ready time.
- File-save durability/latency.
- Terminal responsiveness.
- Preview availability/latency.
- Workspace recovery time.
- Submission durability.
- Control-plane availability.
- Regional capacity admission success.

Use p95 and p99, not only averages. Define separate SLOs for control plane, IDE data plane, preview, AI, and grading.

---

## 14. Technology stack and rationale

- **Recruiter/candidate portal — React + TypeScript:** product UI, timers, session pages, and assessment flows.
- **IDE — code-server/OpenVSCode prototype:** retain an IDE-provider abstraction; consider a custom shell only after benchmark and licensing/extension review.
- **Terminal — PTY + WebSocket:** real shell inside the workspace.
- **Platform services — Rust stable + Tokio + Axum:** async control-plane services and host/workspace agents.
- **Internal RPC — gRPC + Protobuf:** typed service contracts and streaming where justified; use REST externally.
- **API contracts — OpenAPI + Protobuf + JSON Schema:** versioned contracts and generated clients.
- **Metadata database — PostgreSQL:** durable state and transactional metadata.
- **Cache/leases — Redis:** ephemeral state, rate limits, and routing cache only.
- **Event bus — NATS JetStream:** durable asynchronous lifecycle/build/evaluation jobs; consumers must be idempotent.
- **OCI build/runtime — BuildKit + containerd/OCI:** immutable images and pluggable runtime provider.
- **Orchestration — Kubernetes:** regional cells and supporting service orchestration.
- **Sandbox — gVisor benchmark; microVM provider later:** treat candidate code as hostile.
- **Edge/proxy — Envoy or equivalent:** authenticated WebSocket and preview routing.
- **Storage — S3-compatible object store + local NVMe:** durable snapshots and active working set.
- **Observability — OpenTelemetry + Prometheus + Grafana:** metrics, traces, and logs.
- **Deployment/IaC — Helm + Terraform:** repeatable environment deployment.
- **Testing — Rust test stack, Playwright, contract tests, k6/Locust:** unit through large-scale load validation.

### Technology rules

- One source of truth for dependencies and versions; commit lockfiles.
- Pin base images by digest for production builds.
- Avoid unbounded semver ranges in environment images.
- Do not introduce multiple overlapping messaging systems without an ADR.
- Do not put every service behind a service mesh on day one; add it only when mTLS, policy, retries, or traffic management justify it.
- Do not build a custom scheduler before the placement requirements are measured; use Kubernetes scheduler primitives first, then add a controller for domain-specific admission and placement.

---

## 15. Repository structure: monorepo, modular, loosely coupled

Use a monorepo with explicit deployment boundaries and shared versioned contracts. Keep the number of independently deployed services small at the beginning. Rust components should be Cargo workspace members with dependency direction enforced.

```text
cloud-ide-assessment/
├── README.md
├── AGENTS.md
├── CONTRIBUTING.md
├── SECURITY.md
├── LICENSE
├── .editorconfig
├── .gitignore
├── rust-toolchain.toml
├── Cargo.toml                    # Rust workspace
├── package.json                  # JS workspace tooling, if used
├── pnpm-workspace.yaml
│
├── apps/
│   ├── recruiter-console/        # Assessment authoring and operator-facing UI
│   ├── candidate-portal/         # Auth, instructions, timer, submission shell
│   └── platform-admin/           # Feature flags, catalog, cell health
│
├── ide/
│   ├── provider-api/             # IDE provider contract and integration
│   ├── code-server-adapter/      # Prototype/selected adapter
│   ├── openvscode-adapter/       # Evaluation adapter
│   └── extensions/               # Approved platform extension(s)
│
├── services/
│   ├── control-plane/            # Modular Rust application
│   │   ├── crates/
│   │   │   ├── domain/           # Pure domain entities/value objects
│   │   │   ├── application/      # Use cases and orchestration
│   │   │   ├── ports/             # Traits/interfaces
│   │   │   ├── adapter-postgres/
│   │   │   ├── adapter-redis/
│   │   │   ├── adapter-messaging/
│   │   │   ├── api-http/
│   │   │   └── bootstrap/
│   │   └── migrations/
│   ├── workspace-controller/     # Placement, leases, reconciliation
│   ├── edge-gateway/             # Authenticated IDE/terminal/file/preview routing
│   ├── environment-builder/      # Restricted preparation workers
│   ├── ai-gateway/               # Read-only context and model policy
│   └── grading-worker/           # Separate hidden-test execution
│
├── agents/
│   ├── host-agent/               # Host capacity, sandbox provider, local telemetry
│   └── workspace-agent/          # Files, PTY, process, LSP/DAP, ports, health
│
├── crates/
│   ├── platform-types/           # IDs and small stable shared primitives
│   ├── contracts/                # Generated Protobuf/OpenAPI types
│   ├── config/                   # Typed config loading/validation
│   ├── telemetry/                # Tracing/metrics setup
│   ├── security/                 # Auth context, policy types, redaction
│   ├── storage/                  # Object store abstractions/adapters
│   └── test-support/             # Fixtures and test builders
│
├── contracts/
│   ├── openapi/
│   ├── protobuf/
│   ├── environment-schema/
│   └── events/
│
├── environments/
│   ├── base-images/
│   ├── languages/
│   │   ├── java/
│   │   ├── cpp/
│   │   ├── nodejs/
│   │   ├── python/
│   │   ├── go/
│   │   └── rust/
│   ├── databases/
│   │   ├── mongodb/
│   │   ├── postgres/
│   │   ├── mysql/
│   │   └── redis/
│   ├── templates/
│   │   ├── backend-only/
│   │   ├── frontend-only/
│   │   └── fullstack/
│   └── policies/
│
├── deploy/
│   ├── local/
│   ├── docker/
│   ├── helm/
│   ├── terraform/
│   ├── policies/
│   └── cells/
│
├── tests/
│   ├── unit/
│   ├── integration/
│   ├── contract/
│   ├── end-to-end/
│   ├── load/
│   ├── chaos/
│   ├── security/
│   └── fixtures/
│
├── docs/
│   ├── architecture/
│   ├── adr/
│   ├── api/
│   ├── runbooks/
│   ├── threat-model/
│   ├── data-retention/
│   ├── slo/
│   └── decisions/
│
└── prompts/
    ├── 00-project-charter.md
    ├── 01-master-engineering-prompt.md
    ├── 02-architecture-and-adrs.md
    ├── phases/
    ├── tasks/
    └── reviews/
```

### Dependency direction

- `domain` depends on no infrastructure or web framework.
- `application` depends on `domain` and `ports`.
- `ports` define what application use cases need.
- `adapters` implement ports using PostgreSQL, Redis, NATS, object storage, Kubernetes, etc.
- `api` translates transport inputs to application commands and outputs to transport responses.
- Agents communicate through versioned contracts and narrow APIs.
- Frontend code consumes generated API clients and must not duplicate authorization/business rules.

Avoid a `common` crate that becomes a dumping ground. Shared crates should contain stable, genuinely shared abstractions only.

---

## 16. LLD and code-design principles

### 16.1 Domain-driven boundaries

Use bounded contexts:

- Identity and authorization.
- Assessment authoring/versioning.
- Environment catalog and builds.
- Candidate session.
- Workspace lifecycle.
- Execution/process management.
- Storage/snapshots.
- Database bindings.
- Preview routing.
- AI assistance policy.
- Submission and evaluation.
- Telemetry/audit.

Each context owns its invariants and state transitions. Do not allow another module to mutate its database rows directly through arbitrary SQL.

### 16.2 Hexagonal/clean architecture

For each core module, separate:

- Domain model: invariants and pure logic.
- Application layer: use cases and transaction boundaries.
- Ports: repository, clock, event publisher, execution provider, storage provider.
- Adapters: Postgres, Redis, NATS, Kubernetes, S3, HTTP/gRPC.

### 16.3 SOLID, applied pragmatically

- **Single responsibility:** each module has one coherent reason to change.
- **Open/closed:** add execution/database/IDE providers through narrow interfaces, not `match` statements scattered across the entire codebase.
- **Liskov:** implementations must honor provider semantics and error behavior.
- **Interface segregation:** small interfaces such as `ProcessRunner`, `WorkspaceStore`, `PreviewRouter`, not one giant `PlatformService` trait.
- **Dependency inversion:** use cases depend on ports; concrete adapters are wired at startup.

### 16.4 Rust-specific guidelines

- Use stable Rust and pin toolchain in repository.
- Use Tokio for async runtime; Axum/Tower for HTTP middleware; tonic for gRPC where justified; SQLx for typed DB access; Serde for serialization.
- Prefer explicit `Result<T, DomainError>` and typed error categories.
- Never use `unwrap()`/`expect()` in normal service paths; tests may use them.
- Use cancellation tokens and deadlines for all externally triggered async work.
- Bound queues/channels and use semaphores for resource limits.
- Apply backpressure instead of allowing unbounded buffers.
- Avoid holding mutex/RwLock guards across `.await`.
- Use per-workspace actors/owners or serialized commands where a workspace has mutable lifecycle state.
- Keep async task ownership and shutdown behavior explicit.
- Avoid spawning untracked background tasks.
- Use structured tracing spans with request/session/workspace/cell identifiers; do not log secrets or source contents by default.
- Use newtypes for IDs, resource quantities, revisions, and identifiers.
- Keep configuration typed and validated at startup.

### 16.5 Distributed-systems rules

- At-least-once event delivery means handlers must be idempotent.
- Use transactional outbox for DB state + event publication where consistency requires it.
- Use inbox/deduplication keys for consumed events.
- Every RPC has timeout, cancellation, bounded retries, and jitter.
- Never retry non-idempotent actions without an idempotency key.
- Use leases/heartbeats for ownership, not a single process's memory.
- Reconcile desired/observed state after restarts.
- Use monotonic workspace versions/sequence numbers.
- Prefer explicit state machines over boolean status fields.
- Avoid synchronous cross-region dependencies on the interactive path.

### 16.6 Frontend design

- Feature-oriented folders: assessment, workspace, editor integration, terminal, preview, AI, submission.
- Typed API client generated from OpenAPI.
- State ownership explicit; server state and ephemeral editor state separated.
- Reconnection and command retry policies centralized.
- No auth tokens in local storage if a secure HttpOnly cookie/session arrangement is available.
- Avoid sending full file contents on every keystroke.
- Treat preview as an untrusted isolated origin.
- Accessibility and keyboard navigation are first-class IDE requirements.

### 16.7 Code quality rules

- Small cohesive modules.
- Prefer composition over inheritance.
- Avoid speculative abstractions.
- No giant service objects or god modules.
- No cross-module direct DB access.
- No business logic inside HTTP handlers or Kubernetes manifests.
- No environment-specific hardcoding.
- No secret values in code, images, fixtures, or logs.
- Every nontrivial feature needs unit, integration, and failure-path tests.
- Every new external dependency needs an ADR or documented rationale when it affects architecture/security/operations.

---

## 17. Delivery roadmap and acceptance gates

Deliver by vertical slices. Do not build all infrastructure layers in isolation and integrate at the end.

### Phase 0 — Product and architecture decisions

Deliverables:
- Product requirements and use-case matrix.
- Assessment/environment manifest schema v1.
- ADRs for IDE foundation, runtime provider, isolation, storage, database, event bus, and region/cell model.
- Threat model and data classification.
- Resource measurement plan.

Exit gate:
- One IDE option can open a remote workspace in browser.
- One candidate can edit files and use a real terminal.
- Known limitations/licensing/extension constraints documented.

### Phase 1 — Monorepo and engineering foundation

Deliverables:
- Cargo workspace and TypeScript workspace.
- Formatting/linting/test CI.
- Typed configuration and secrets pattern.
- OpenAPI/Protobuf/JSON Schema generation.
- Structured logging, metrics, tracing.
- Local development Compose stack.
- `AGENTS.md` and contribution guide.

Exit gate:
- Reproducible local build and test.
- CI checks required for every merge.
- One sample service deploys locally and to a test cluster.

### Phase 2 — One-candidate vertical slice

Deliverables:
- Recruiter creates one assessment.
- Repository upload and immutable artifact.
- Environment definition for one Node.js project.
- Workspace allocation and one isolated runtime.
- Browser IDE foundation.
- File edit/save and terminal.
- Process start and preview proxy.
- Candidate submission snapshot.

Exit gate:
- Candidate can complete a full repository debugging task end-to-end.
- Browser refresh reconnects to the same workspace.
- Candidate A cannot read Candidate B's files/processes.

### Phase 3 — Workspace runtime and developer tooling

Deliverables:
- Workspace agent, PTY, process manager.
- File synchronization protocol and versioning.
- LSP/DAP adapters.
- Port registry and preview gateway.
- Service health and process restart.
- Workspace state machine and leases.

Exit gate:
- Multiple terminals and processes work reliably.
- Test runner does not rebuild workspace image.
- Backend/frontend HMR works through authenticated preview.

### Phase 4 — Environment builder and runtime catalog

Deliverables:
- Repository analyzer.
- Environment manifest JSON Schema.
- Node, Java, C++, Python, Rust/Go profiles as selected.
- Backend-only, frontend-only, full-stack examples.
- Build sandbox, package proxy, image registry.
- Recruiter review and smoke-test flow.

Exit gate:
- Multiple different repository shapes build and start from configuration.
- Unsupported/ambiguous environment is surfaced, not silently misdetected.

### Phase 5 — Optional databases and service graph

Deliverables:
- Database provisioner interface.
- MongoDB/PostgreSQL/Redis service profiles as supported.
- Candidate-specific DB identities and credentials.
- Service dependency/readiness graph.
- Resource and connection limits.

Exit gate:
- Two candidates cannot access each other's DB data.
- DB restart/recovery and cleanup are tested.

### Phase 6 — Assessment policy, AI, submission and grading

Deliverables:
- Assessment timer and policy.
- Read-only AI gateway/context provider.
- Public test execution.
- Separate hidden grader sandbox.
- Finalization barrier and immutable submission artifact.
- Audit/event records.

Exit gate:
- AI cannot write files or execute shell in restricted mode.
- Hidden tests/secrets are inaccessible to candidate workspace and AI context.
- Submission snapshot cannot change after finalization.

### Phase 7 — Security hardening

Deliverables:
- gVisor compatibility/security benchmark.
- Network egress enforcement.
- Host metadata protection.
- Resource/process/file/FD quotas.
- Image scanning, SBOM, signing/provenance.
- Authorization testing and security assessment.

Exit gate:
- Threat model mitigations implemented and tested.
- No critical unresolved cross-tenant isolation issue.
- Penetration/sandbox review completed before public pilot.

### Phase 8 — Multi-cell reliability and scale

Deliverables:
- Cell directory and regional placement.
- Admission control.
- Prewarming and image distribution.
- Autoscaling loops.
- Workspace host failure recovery.
- Load/soak/chaos tests.
- Cost and usage attribution.

Exit gate:
- Tested capacity tier with documented workload mix and p95/p99 results.
- Controlled overload behavior.
- Verified cell isolation and failure containment.

### Phase 9 — Production readiness

Deliverables:
- SLOs/error budgets.
- Runbooks and incident procedures.
- Backup/restore drills.
- Deployment rollback and image version strategy.
- Data retention/deletion processes.
- Capacity reservations and quota process.
- On-call dashboards and alerts.

Exit gate:
- Production launch review signed off by engineering, security, and operations.

---

## 18. Testing strategy

### 18.1 Unit tests

Test pure domain invariants, manifest validation, scheduling score, lifecycle transition rules, authorization policies, resource calculations, and idempotency behavior.

### 18.2 Contract tests

- REST/OpenAPI compatibility.
- Protobuf/gRPC compatibility.
- Workspace agent protocol compatibility.
- Environment manifest compatibility.
- IDE provider adapter contract.
- Execution provider contract.

### 18.3 Integration tests

- PostgreSQL transactions and migrations.
- Redis lease/cache behavior.
- NATS duplicate delivery/replay.
- Object storage checkpoint and restore.
- Workspace create/reconnect/finalize.
- Database provisioning and revocation.
- Preview proxy and WebSocket HMR.

### 18.4 End-to-end tests

Scenarios:
- CLI task.
- Java project.
- C++ project.
- Node backend.
- React frontend.
- Full-stack + MongoDB.
- Full-stack + PostgreSQL.
- Candidate-selectable language.
- Browser refresh and network interruption.
- Host drain and recovery.
- Submission at deadline.

### 18.5 Security tests

- Cross-tenant workspace access attempts.
- Path traversal and symlink escape.
- Malicious archive/decompression bomb.
- Privileged container/host mount attempts.
- Metadata IP and internal network access.
- DNS rebinding/SSRF in preview gateway.
- Fork bomb/process exhaustion.
- Disk/inode/file descriptor exhaustion.
- Malicious package lifecycle script.
- Candidate attempting access to hidden tests/secrets.
- WebSocket origin and session token abuse.

### 18.6 Performance tests

Ramp gradually: 1, 10, 50, 100, 500, 1,000, then larger validated tiers. Measure different workload profiles separately. Run soak tests long enough to discover memory leaks, file watcher leaks, FD leaks, snapshot growth, and queue buildup. Test synchronized assessment-start spikes, not just steady-state traffic.

### 18.7 Chaos tests

Kill gateway replicas, workspace agents, nodes, database primaries, broker members, and storage endpoints in a controlled test environment. Verify idempotency, recovery, and candidate-visible behavior.

---

## 19. Production readiness checklist

### Product
- [ ] Candidate can use full IDE shell, explorer, editor, terminal, Git, preview, and permitted AI.
- [ ] Recruiter can upload repository and review environment detection.
- [ ] Fixed-stack and candidate-selectable language assessments work.
- [ ] Backend-only, frontend-only, CLI, and full-stack projects work.

### Workspace
- [ ] Logical workspace ID is independent of runtime ID and host ID.
- [ ] File sync has versions, acknowledgements, and conflict handling.
- [ ] Browser disconnect does not destroy active workspace.
- [ ] Process and terminal lifecycles are independent.
- [ ] Snapshot and restore have tested recovery points.

### Security
- [ ] Candidate code is treated as hostile.
- [ ] No privileged execution or host socket exposure.
- [ ] Default-deny network and package proxy are enforced.
- [ ] Per-candidate data/DB authorization is tested.
- [ ] Preview runs on isolated origins.
- [ ] AI read-only policy is enforced server-side.
- [ ] Hidden grader assets are in a separate trust domain.

### Operations
- [ ] Admission control prevents overload.
- [ ] Prewarming works for scheduled assessments.
- [ ] Cell capacity and failure domains are documented.
- [ ] Alerts and runbooks exist.
- [ ] Backup/restore and region recovery have been exercised.
- [ ] Cost per workspace-minute and completed assessment is measured.

### Engineering
- [ ] Domain/application/adapters are separated.
- [ ] Interfaces have contract tests.
- [ ] Async tasks are bounded and cancellable.
- [ ] No unbounded queue or retry storm.
- [ ] CI builds, tests, scans, and signs production artifacts.
- [ ] Architecture decisions are recorded as ADRs.

---

## 20. Architecture decisions to record before large-scale implementation

Create one ADR per decision. Initial recommendations are provisional and must be proven by a spike.

1. **ADR-001 — IDE foundation:** prototype code-server and OpenVSCode; keep a provider adapter; benchmark before final selection.
2. **ADR-002 — Workspace runtime:** start with a per-workspace isolated OCI runtime behind an execution-provider abstraction.
3. **ADR-003 — Sandbox:** benchmark gVisor; add a microVM provider for stronger isolation classes if required.
4. **ADR-004 — Orchestration:** Kubernetes per cell with a custom workspace controller; do not replace the scheduler initially.
5. **ADR-005 — Persistence:** local NVMe for active workspace plus durable object snapshots; validate block-storage needs.
6. **ADR-006 — Database:** shared sharded database fleet with per-candidate database identity; dedicated service class where needed.
7. **ADR-007 — Messaging:** NATS JetStream for durable lifecycle/build events; direct streams for interactive IDE traffic.
8. **ADR-008 — Control plane:** modular Rust control-plane application; split only where independent scaling or security requires it.
9. **ADR-009 — Region model:** multiple bounded regional cells and a global session directory.
10. **ADR-010 — Network policy:** default-deny with approved package proxy and registered preview ports.

## 21. Final engineering guidance

The product should be designed around a durable logical workspace and a familiar IDE, not around a specific container or cloud provider.

The first milestone is not one million users. It is one candidate completing a realistic project-debugging assessment in a remote IDE with correct file persistence, terminal behavior, application preview, database access when needed, and reliable reconnection. The second milestone is multiple isolated candidates. Then mixed workloads, then load testing and cells.

A million-session architecture is achieved through measured runtime density, immutable environment reuse, efficient gateways, bounded workloads, database sharding, admission control, regional cells, and operational discipline. It is not achieved by choosing Rust alone, by creating one Pod per candidate without limits, or by deploying every available service for every assessment.

---

## 22. Technical references

1. [Coder code-server documentation](https://coder.com/docs/code-server) — browser access and remote execution.
2. [Coder code-server requirements](https://coder.com/docs/code-server/requirements) — documented minimum host guidance of 1 GB RAM and 2 CPU cores; not a measured per-workspace benchmark.
3. [Coder code-server FAQ](https://coder.com/docs/code-server/FAQ) — current multi-tenancy guidance, including VM-per-user and KubeVirt/Sysbox options.
4. [Coder code-server security and proxy guide](https://coder.com/docs/code-server/guide) — authentication, HTTPS, WebSockets, and application-port proxying; warns against direct public exposure without authentication and encryption.
5. [OpenVSCode Server repository](https://github.com/gitpod-io/openvscode-server) — browser IDE foundation and connection-token behavior; verify project status and extension/licensing requirements during the spike.
6. [Kubernetes large-cluster guidance](https://kubernetes.io/docs/setup/best-practices/cluster-large/) — documented large-cluster limits and cloud quota considerations.
7. [gVisor documentation](https://gvisor.dev/docs/) — application-kernel sandbox architecture and OCI/Kubernetes integration.
8. [gVisor compatibility guidance](https://gvisor.dev/docs/user_guide/compatibility/) — compatibility must be validated against the supported workload catalog.
9. [NATS JetStream concepts](https://docs.nats.io/concepts/jetstream) — durable streams, replay, and at-least-once delivery semantics.
10. [Visual Studio Code Server documentation](https://code.visualstudio.com/docs/remote/vscode-server) — remote development server architecture and licensing/privacy links.

