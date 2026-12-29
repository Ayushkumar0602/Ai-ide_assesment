# Project Engineering Instructions

## Product identity
This repository implements a secure, scalable, configurable browser-based VS Code-like development workspace platform for online assessments. It is not a LeetCode clone. The primary product is a persistent remote IDE workspace with editor, files, terminal, Git, language tooling, debugging, processes, optional databases, preview, and policy-controlled AI.

## Before changing code
1. Read `docs/architecture/production-plan.md` and relevant ADRs.
2. Inspect the existing repository and current implementation. Do not assume files or APIs exist.
3. Identify the owning bounded context and existing contracts.
4. Propose a small implementation plan and list files expected to change.
5. Preserve working behavior unless the task explicitly changes it.

## Architecture rules
- Model a logical Workspace independently of its physical runtime, Pod, container, host, or VM.
- Keep the control plane separate from interactive workspace data-plane traffic.
- Use domain/application/ports/adapters layering for core business logic.
- Domain code must not depend on HTTP frameworks, databases, Kubernetes SDKs, NATS clients, or cloud SDKs.
- Use explicit interfaces for ExecutionProvider, StorageProvider, DatabaseProvider, IdeProvider, and EventPublisher.
- Prefer a modular monolith for cohesive control-plane domains. Add deployable services only for independent scaling, security, or failure boundaries.
- Do not create a generic `common` dumping-ground crate.
- Do not hardcode cloud-provider-specific assumptions into domain logic.

## Rust rules
- Stable Rust; respect `rust-toolchain.toml`.
- Tokio for asynchronous runtime; use Axum/Tower for HTTP and tonic for gRPC only where useful.
- Use typed IDs and typed error categories.
- No `unwrap()` or `expect()` in production paths.
- Every externally triggered async operation needs cancellation, timeout/deadline, and bounded resource usage.
- Do not hold locks across `.await`.
- Use bounded channels/semaphores and explicit backpressure.
- Do not spawn untracked background tasks.
- Use structured tracing; never log secrets, tokens, raw candidate source, or full environment variables by default.

## Security rules
- Treat uploaded repositories, dependency scripts, candidate code, terminal commands, extensions, and preview content as untrusted.
- No privileged candidate containers, host sockets, host PID/network namespace, or broad host mounts.
- Never expose Kubernetes credentials, cloud metadata, host credentials, or control-plane secrets to a workspace.
- Enforce workspace ownership on every file/process/terminal/preview operation.
- Default-deny candidate network access; use approved package proxies and registered service routes.
- Candidate AI mode is read-only unless a separately approved policy explicitly says otherwise.
- Hidden tests and grading secrets must remain outside candidate and AI-readable trust domains.

## Data and distributed systems rules
- PostgreSQL is the durable source of truth for control-plane metadata.
- Redis is ephemeral/cache/lease infrastructure, never the only durable record.
- Event consumers must be idempotent; assume at-least-once delivery.
- Use idempotency keys for create/start/finalize operations.
- Use explicit state machines and state versions instead of loosely related booleans.
- A browser disconnect must not destroy a workspace.
- A process restart must not erase workspace files.
- Host/runtime IDs are not workspace identities.

## Code design rules
- Single responsibility and high cohesion; low coupling across bounded contexts.
- Composition over inheritance.
- Small traits/interfaces with explicit contracts.
- No business logic in HTTP handlers, Kubernetes manifests, or frontend components.
- No cross-module direct database writes.
- Avoid speculative abstractions and premature microservices.
- Configuration must be typed, validated, and documented.
- Version APIs, events, environment manifests, and persisted state transitions.

## Testing and definition of done
Every feature must include the appropriate unit, integration, contract, end-to-end, security, and failure-path tests. A change is not complete until:
- formatting and linting pass;
- tests pass;
- migrations and contracts are reviewed;
- observability is added for important operations;
- security implications are documented;
- failure/retry/idempotency behavior is covered;
- docs and examples are updated;
- no placeholder implementation remains on the core path.

## Change discipline
- Work in small vertical slices.
- Do not generate the entire platform in one change.
- Do not add a dependency without stating why it is needed.
- Do not change architectural decisions silently; create or update an ADR.
- If a requirement is ambiguous, state the assumption and choose the safest reversible option.
- Report what was implemented, tests executed, known limitations, and next risks.
