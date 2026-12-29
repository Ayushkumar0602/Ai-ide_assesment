# Cloud IDE Assessment Platform — Implementation Kit

This kit is the starting blueprint for a secure, configurable browser-based VS Code-like assessment workspace platform. It is designed for project debugging and general software engineering assessments, not a LeetCode-style coding UI.

## Read in this order

1. `AGENTS.md` — coding-agent and repository engineering rules.
2. `docs/architecture/production-plan.md` — product model, architecture, data, security, scaling, delivery roadmap, and acceptance gates.
3. `docs/adr/ADR_TEMPLATE.md` — record decisions before locking infrastructure choices.
4. `prompts/README.md` and `prompts/00-master/` — establish coding-agent behavior.
5. `prompts/01-architecture/` — create ADRs/contracts after repository inspection.
6. `prompts/02-phases/` — implement one vertical slice at a time.
7. `prompts/03-reviews/` — run security, LLD, and release reviews.
8. `environments/examples/` — example environment definition.

## First vertical slice

Implement one recruiter-uploaded Node.js repository with one candidate workspace: browser IDE, persistent files, terminal, backend process, authenticated preview, reconnect, and final snapshot. Then add a second candidate and prove tenant isolation. Add optional databases and other language profiles after this path works.

## Critical caveat

One million concurrent candidates is a capacity objective, not a proven capacity. Benchmark the chosen IDE process, workspace agent, LSP, storage, terminal, preview, database, and mixed workload. Deploy multiple bounded cells and use admission control. Do not assume one million heavyweight IDE servers or one million Pods in one Kubernetes cluster will be efficient.

## Documents

- `docs/architecture/production-plan.docx` — editable Word production plan.
- `prompts/prompt-pack.docx` — editable Word prompt pack.
- `diagrams/production-architecture.png` — logical architecture diagram.
