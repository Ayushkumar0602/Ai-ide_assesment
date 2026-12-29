# Contributing Guide

## Engineering Discipline
1. Read `AGENTS.md` and `docs/architecture/production-plan.md` before changing code.
2. Respect bounded contexts and dependency direction:
   - Domain crates must never import HTTP, SQLx, Redis, NATS, Kubernetes, or cloud SDKs.
   - No cross-module direct SQL writes.
3. No `unwrap()`, `expect()`, `panic!()`, `todo!()`, or `dbg!()` in production paths (enforced by workspace Clippy lints).
4. Keep async operations bounded with explicit timeouts, cancellation, and bounded channels; never hold locks across `.await`.
5. Never log secrets, tokens, raw candidate source code, or full environment variables.

## Required Checks Before Merge
Run:
```bash
make check
```
This verifies:
- `cargo fmt --all -- --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- Domain crate dependency boundary check (`cargo tree`)
- `cargo test --workspace`
- Contract/schema validation and OpenAPI-to-TS drift check
- Frontend typecheck, test, and build (`pnpm -r check`)
