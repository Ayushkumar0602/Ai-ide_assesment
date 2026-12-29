# P20 — Prompt sequence: recommended execution order

1. P0 Master Engineering Prompt — establishes agent behavior and repository rules.
2. P1 Architecture and ADR Prompt — records architecture decisions and contracts.
3. P2 Repository Bootstrap Prompt — establishes build, test, lint, and CI foundation.
4. P3 Control Plane Domain Prompt — implements assessment and session metadata.
5. P4 Environment Definition and Builder Prompt — implements repository analysis and immutable images.
6. P5 Workspace Orchestrator Prompt — implements logical workspace lifecycle.
7. P6 Workspace Agent and Host Agent Prompt — implements files, terminals, and processes.
8. P7 IDE Integration Prompt — securely connects the browser IDE.
9. P8 Workspace File Synchronization Prompt — implements reliable edits and reconnection.
10. P9 Terminal, Process, LSP, and DAP Prompt — implements development workflows.
11. P10 Preview Gateway Prompt — implements secure application preview.
12. P11 Database Provisioning Prompt — implements optional database services.
13. P12 AI Gateway Prompt — implements read-only AI assistance.
14. P13 Submission and Grading Prompt — implements immutable submission and hidden grading.
15. P14 Observability and Reliability Prompt — implements metrics, traces, alerts, and runbooks.
16. P15 Performance and Capacity Prompt — produces measured capacity and scale report.
17. P16 Security Review Prompt — performs threat-driven security review.
18. P17 Code Review and LLD Prompt — reviews design and implementation.
19. P18 Release Readiness Prompt — evaluates launch readiness.

Do not proceed to the next large phase merely because code compiles. Proceed when the previous phase has passed its acceptance gate and the end-to-end path still works.
