# P12 — AI Gateway Prompt

```text
Implement the policy-controlled AI assistance path for coding assessments.

Default assessment mode is read-only analysis.

The AI service may receive:
- candidate-authorized repository files;
- selected files chosen by context retrieval;
- allowed build/test logs;
- assessment problem description that is safe to disclose;
- language/framework metadata.

It must not receive:
- hidden tests or expected outputs;
- grading secrets;
- other candidates' source or logs;
- control-plane credentials;
- unrestricted database secrets.

It must not have tools to write files, run terminal commands, modify the repository, submit, or access other workspaces in read-only mode.

Implement:
- per-assessment policy evaluation;
- per-candidate request and token limits;
- request cancellation and streaming;
- context retrieval and size budgets;
- model/provider abstraction;
- prompt-injection treatment for repository content as untrusted data;
- audit metadata with sensitive payload minimization;
- provider timeout/fallback behavior.

Tests must prove that write/execute tools are unavailable, hidden grading files are excluded, cross-workspace access is denied, quota is enforced, and AI outage does not affect IDE availability.
```

---
