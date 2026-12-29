# ADR-013: Per-Assessment Registry Base Images & On-Demand Docker Sandboxes

- **Status:** Accepted
- **Date:** 2026-12-29
- **Owners:** Platform Architecture & Security Engineering
- **Related decisions:** ADR-002, ADR-003, ADR-010, ADR-012

## Context
Running workspace tests, interactive shells, AI commands, preview servers, or hidden grading directly on the host machine breaks tenant isolation and risks host filesystem/toolchain pollution. Conversely, keeping a heavyweight `code-server` container running while candidates only read files wastes infrastructure compute.

## Decision
1. **Per-Assessment Registry Base Image Preparation (`build_and_validate`):**
   - During assessment preparation (before any candidate starts), `DockerBuildSandbox` resolves the manifest runtime (`node:22-alpine`, `node:22-bookworm-slim` for MongoDB stacks, `python:3.12-slim`, `alpine:3.21` + `g++`, `maven:3.9-eclipse-temurin-17/21-alpine`), pulls the registry base image according to `DOCKER_PULL_POLICY`, bakes offline dependencies (`/opt/venv`, `/opt/deps/node_modules`, `/opt/mongo-cache`, `/opt/m2`) into a shared immutable image `cloud-ide-env:<stack>-<dep_hash>`, smoke-tests the container under `--network=none`, and persists its digest.
2. **Zero Always-On Containers While Editing:**
   - Candidate workspace files use CoW directory storage while reading/editing in the browser Monaco shell (ADR-012).
3. **On-Demand Hardened Docker Execution:**
   - `run_tests`, `open_terminal` PTYs (`PtyShellTarget::DockerContainer`), AI `run_command`, and `IsolatedHiddenGrader` execute inside hardened Docker containers (`--network=none`, `--cap-drop=ALL`, `--security-opt=no-new-privileges`, `--pids-limit`, `--memory`, `--cpus`) mounting only `/workspace`.
   - `start_preview` runs an isolated detached container with loopback port publishing `-p 127.0.0.1:<port>:<port>`, health-checked in-container and proxied through `edge-gateway`.
   - Zero workspace code executes directly on the host unless `DOCKER_EXECUTION_ENABLED=false` is explicitly set for restricted CI environments without a Docker daemon.

## Consequences
- **Security:** Candidate code cannot escape into host tools, host `.env`, or hidden test directories.
- **Cost & Speed:** Registry pulls and `npm`/`pip`/`mvn` installs happen once at assessment build time; runtime containers start in sub-second time on demand with offline caches baked in.
