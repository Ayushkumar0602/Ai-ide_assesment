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
