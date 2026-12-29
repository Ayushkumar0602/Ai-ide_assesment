# P18 — Release Readiness Prompt

```text
Perform a production release-readiness review for the requested deployment tier.

Check:
- all required services build and deploy from clean checkout;
- schema migrations and rollback strategy;
- image digests, signing, SBOM, vulnerability scan;
- secret management and rotation;
- TLS, WebSocket, preview and origin configuration;
- network policies and sandbox runtime selection;
- resource requests/limits and autoscaling;
- cell capacity/admission control;
- database backup/restore;
- object storage durability and checkpoint age;
- dashboards, alerts, runbooks, paging and incident ownership;
- deployment canary/rollback;
- data retention and deletion;
- load/soak/chaos/security evidence;
- known limitations and capacity envelope.

Produce a GO / CONDITIONAL / NO-GO recommendation with evidence. A million-session claim is prohibited unless the exact workload, topology, hardware, test duration, error rate, and p95/p99 performance are documented.
```

---
