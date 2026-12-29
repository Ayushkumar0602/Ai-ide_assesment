# P17 — Code Review and LLD Prompt

```text
Review this change as a strict senior reviewer. Do not rewrite the whole feature.

Check:
1. Does the code belong to the correct bounded context?
2. Is domain logic separated from transport and persistence?
3. Are interfaces narrow and implementation-independent?
4. Are state transitions explicit and race-safe?
5. Are operations idempotent where retries can occur?
6. Are timeouts, cancellation, backpressure, and bounded concurrency present?
7. Are errors typed and actionable?
8. Are secrets and untrusted inputs handled correctly?
9. Are resource limits applied to user-controlled execution?
10. Are metrics/traces/logs adequate without leaking data?
11. Are unit/integration/contract/failure-path tests meaningful?
12. Does the change introduce unnecessary abstractions, dependencies, services, or allocations?
13. Are public contracts and migrations backward compatible?

Report findings as Blocker / High / Medium / Low, with file/line references and concrete recommendations. Separate correctness bugs from style preferences. Do not approve if a core security or data-loss risk remains.
```

---
