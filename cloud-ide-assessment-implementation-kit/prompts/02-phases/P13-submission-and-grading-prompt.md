# P13 — Submission and Grading Prompt

```text
Implement assessment finalization and separate hidden grading.

Requirements:
- Candidate submit or timer-expiry triggers finalization.
- Stop accepting new edits and establish a final file-operation high-water mark.
- Wait for all acknowledged writes up to that mark.
- Create immutable snapshot/artifact with repository digest, environment version, workspace revision, and content digest.
- Mark submission immutable.
- Run hidden tests in a separate sandbox with separate credentials and network policy.
- Hidden grader artifacts must never be mounted into candidate workspace or AI context.
- Capture test results, exit code, duration, resource usage, and grader version.
- Use idempotency key to prevent duplicate submissions/evaluation jobs.
- Keep evaluation result and candidate-visible feedback policy separate.

Add concurrency tests for edit-vs-submit race, duplicate submit, timer expiration, snapshot failure, grader retry, hidden test isolation, and evaluation result replay.
```

---
