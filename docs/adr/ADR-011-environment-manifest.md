# ADR-011: Environment Definition Manifest, Validation, Catalog, and Migration Policy

- **Status:** Proposed
- **Date:** 2026-12-28
- **Owners:** Platform Architecture & Environment Build Plane
- **Related decisions:** ADR-001, ADR-002, ADR-006, ADR-010

## Context
The platform must support diverse repository shapes—CLI/library, backend-only, frontend-only, full-stack, multi-service, and candidate-selectable-language tasks—without provisioning unnecessary databases/previews and without blindly executing untrusted `README.md`, `package.json`, or `docker-compose.yml` commands supplied in uploaded repositories.

## Decision drivers
- Single authoritative, versioned, declarative `EnvironmentDefinition` contract (`contracts/environment-schema/environment-definition.schema.json`).
- Strict separation between *assistive repository detection* (confidence-scored proposal) and *validated execution configuration*.
- Prevent arbitrary/privileged Docker Compose or Dockerfile directives from entering candidate or build sandboxes.
- Forward-compatible schema evolution without breaking published immutable `AssessmentVersion` records.

## Options considered

### Option A: Strict versioned `EnvironmentDefinition` JSON Schema (`platform.example/v1`) + curated runtime/service catalog + recruiter confirmation gate
- **Benefits:** Validates every runtime, service type, port, resource limit, network policy, and persistence policy against explicit allowlists before build execution. Supports heterogeneous assessment shapes uniformly (zero services for CLI tasks, `process` + `managed-database` for full-stack). Guarantees published `AssessmentVersion` immutability via pinned image digests and schema versions.
- **Drawbacks:** Unusual stacks outside the supported runtime catalog cannot auto-run without adding an approved base image profile.
- **Failure modes:** Overly rigid schema rejecting valid multi-service patterns; mitigated by versioned schema evolution and explicit extension fields where safe.

### Option B: Execute recruiter-uploaded `Dockerfile` / `docker-compose.yml` directly
- **Benefits:** High superficial flexibility.
- **Drawbacks:** Severe security risk (privileged flags, host mounts, arbitrary base images, host networking, secret leaks, unpinned latest tags) and unpredictable runtime resource profiles. Explicitly prohibited by `AGENTS.md` and `production-plan.md`.

## Decision
1. **Make the validated `EnvironmentDefinition` manifest the sole authoritative runtime specification**, formalized in [environment-definition.schema.json](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/contracts/environment-schema/environment-definition.schema.json) (`apiVersion: platform.example/v1`, `kind: EnvironmentDefinition`).
2. **Enforce strict `additionalProperties: false` on security-critical sections** (`network`, `resources`, `services`, `runtimes`, `ide`, `persistence`, `execution`) so unknown dangerous fields are rejected immediately.
3. **Treat repository analysis as assistive only:**
   - The analyzer inspects lockfiles, manifests, and an allowlisted subset of Dockerfile/Compose/devcontainer hints to generate a *confidence-scored draft* `EnvironmentDefinition` plus explicit recruiter confirmation prompts when confidence is below threshold or capabilities are unsupported.
   - Arbitrary `README.md` commands are never promoted automatically to trusted startup/build commands.
4. **Supported initial catalog (`v1`):**
   - **Runtimes:** `node`, `python`, `java`, `cpp`, `go`, `rust` (with Phase 2 vertical slice starting with `node`).
   - **Service types:** `process` (CLI, backend, frontend, auxiliary worker), `managed-database` (`mongodb`, `postgres`, `mysql`, `redis`, `sqlite`), `fixture` (read-only dataset/mock).
   - **IDE profiles:** `vscode-web` (`code-server` / `openvscode` adapter behind `IdeProvider`) with allowlisted `extensionsProfile`.
5. **Versioning & migration policy:**
   - Published `AssessmentVersion` records pin both the validated `EnvironmentDefinition` snapshot and the resulting immutable `sha256` OCI image digest.
   - Non-breaking additions use additive optional fields or new catalog entries within `v1`; breaking schema changes increment `apiVersion` (`v2`) while keeping `v1` validators operational for active/published assessments until retired.

## Consequences
- **Positive:** Eliminates "one-size-fits-all fullstack" bloat and blocks untrusted Compose/Dockerfile privilege escalations at validation time.
- **Negative:** Adding a new language runtime or service type requires an explicit catalog + base-image update rather than ad-hoc scripts.
- **Neutral:** Example manifests such as [node-fullstack.example.yaml](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/environments/examples/node-fullstack.example.yaml) must validate continuously in CI against the JSON Schema.

## Security and privacy implications
- Rejects privileged flags, host network/PID/IPC modes, host bind mounts, unpinned `:latest` tags in production builds, and secrets inside manifest environment variables.
- Ensures `source.revision` references an immutable SHA-256 digest of the safely unpacked repository artifact.

## Operations and observability
- Track schema validation failure reasons, analyzer low-confidence rate, recruiter override rate, and build pass/fail rates per runtime family.

## Validation / benchmark plan
**Validation & benchmark requirement:**
- CI must validate all example manifests (CLI-only, backend-only, frontend-only, full-stack + DB, candidate-selectable-language) against `environment-definition.schema.json`.
- Benchmark clean build vs. lockfile-cached build duration (`p50`/`p95`) for each supported runtime family in the restricted build sandbox.

## Revisit trigger
- Recruiter demand for safe multi-container custom sidecars (e.g., Kafka/RabbitMQ) requires expanding the `services[].type` catalog or adding a restricted Compose-subset translator in `v2`.
