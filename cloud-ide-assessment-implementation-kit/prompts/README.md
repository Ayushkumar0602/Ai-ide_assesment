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



## Recommended repository placement

- Copy root `AGENTS.md` to the implementation repository root.
- Keep the production plan under `docs/architecture/production-plan.md`.
- Use one phase prompt at a time. Run review prompts before merging.
- The full combined prompt pack is `prompt-pack-full.md`.
