# P3 — Control Plane Domain Prompt

```text
Implement the first control-plane domain slice: Assessment, AssessmentVersion, CandidateSession, and Workspace reference metadata.

Do not implement runtime provisioning in this task.

Requirements:
- Domain entities use typed IDs and explicit invariants.
- Assessment lifecycle: DRAFT -> ANALYZING -> BUILDING -> VALIDATING -> READY -> PUBLISHED -> ARCHIVED.
- Session lifecycle and workspace lifecycle must be separate.
- Assessment versions are immutable after publish.
- Session creation is idempotent.
- Authorization is organization/assessment/candidate scoped.
- Use application commands/queries and repository ports.
- Postgres adapter owns persistence; HTTP layer only maps requests to use cases.
- Use optimistic concurrency/version columns where state transitions may race.
- Add migrations, unit tests, repository integration tests, authorization tests, and API contract tests.

Include concurrent duplicate-start tests and stale-version update tests. Do not add unrelated entities or a generic repository framework.
```

---
