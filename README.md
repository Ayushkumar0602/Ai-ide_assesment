# Cloud IDE Assessment Platform

A secure, configurable, browser-based VS Code-like development workspace platform for online assessments.

## Architecture & Source of Truth

- [Engineering Rules](AGENTS.md)
- [Production Architecture Plan](docs/architecture/production-plan.md)
- [System Context](docs/architecture/context.md), [Container Diagram](docs/architecture/container-diagram.md), [Sequence Flows](docs/architecture/sequence-flows.md)
- [ADRs](docs/adr/)
- [Contracts](contracts/)

## Dependency Direction

Inside `services/control-plane`:
- `control-plane-domain`: Pure Rust invariants and entities. Zero web, database, NATS, Redis, or Kubernetes dependencies.
- `control-plane-ports`: Narrow async traits (`Repository`, `Clock`, `IdGenerator`, `EventPublisher`, `ExecutionProvider`, etc.).
- `control-plane-application`: Use cases orchestrating domain entities and ports.
- `control-plane-api-http` / adapters: Transport and persistence implementations mapping into application use cases.
- `control-plane-bootstrap`: Configuration loading, telemetry initialization, dependency wiring, and server lifecycle.

Shared workspace crates (`crates/`) are narrow and purposeful (`platform-types`, `config`, `telemetry`, `security`) rather than a generic `common` crate.

## Local Development

### Prerequisites
- Rust `1.100.1` (`rust-toolchain.toml`)
- Node.js `>= 22` and `pnpm`
- Docker / Docker Compose (for local PostgreSQL, Redis, NATS JetStream, MinIO)

### Quick Commands
```bash
# Start backing infrastructure (Postgres, Redis, NATS, MinIO)
docker compose -f deploy/local/docker-compose.yml up -d

# Run Rust format, clippy, dependency boundary check, and tests
make check-rust

# Install frontend deps and run typecheck, lint, build, and contract drift check
pnpm install
make check-ts

# Run the control-plane HTTP service locally (exposes /healthz and /readyz)
cp .env.example .env
cargo run -p control-plane-bootstrap
```
