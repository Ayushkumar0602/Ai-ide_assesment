# P16 — Security Review Prompt

```text
Act as an independent application and infrastructure security reviewer. Do not implement fixes before reporting findings.

Threat-model recruiter, candidate, uploaded repository, package dependencies, build scripts, extensions, preview app, database service, AI context, workspace agent, host agent, control plane, and other tenants.

Review:
- authentication, authorization, session binding, workspace ownership;
- archive extraction, path traversal, symlink attacks;
- container privileges, mounts, capabilities, namespaces, host sockets;
- cloud metadata/control-plane network access;
- egress, DNS, SSRF, DNS rebinding, preview proxy;
- WebSocket origin/token replay and cross-workspace routing;
- process/CPU/memory/disk/IOPS/FD/pid exhaustion;
- secret exposure in image, env, logs, traces, AI prompts;
- dependency supply chain and malicious install scripts;
- database cross-tenant access and noisy neighbor;
- hidden tests and grading isolation;
- AI prompt injection and unauthorized tools;
- snapshot/data retention and deletion.

Rank findings by severity and exploitability. For each finding include attack path, impact, evidence, affected files, and a minimal remediation proposal. Do not claim security without tests. Prioritize cross-tenant and host-escape risks.
```

---
