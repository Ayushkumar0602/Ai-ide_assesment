# Security Policy

## Trust Boundaries
- Candidate code, uploaded repositories, dependency lifecycle scripts, terminal commands, extensions, and preview applications are untrusted.
- Never run privileged candidate/build/grader containers, mount host sockets, or expose Kubernetes/cloud metadata credentials.
- Hidden grading suites and grading secrets reside outside candidate and AI trust domains.
- Candidate AI mode is strictly read-only unless separately authorized by assessment policy.

## Reporting Vulnerabilities
Do not open public issues with exploit details or credentials. Report security issues to the platform security maintainers with reproduction steps and affected component boundaries.
