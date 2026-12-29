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
