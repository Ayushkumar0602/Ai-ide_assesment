# P1 — Architecture and ADR Prompt

```text
Act as a principal architect. Do not implement runtime code yet.

Read AGENTS.md and the production plan. Inspect the repository. Produce a set of architecture decision records (ADRs) and versioned contracts for the first vertical slice.

ADRs required:
1. IDE foundation: compare code-server, OpenVSCode Server, and custom browser shell. Include license/extension-marketplace review, auth/proxy integration, feature coverage, resource measurements, and reversibility.
2. Execution provider: define the logical workspace contract and compare per-workspace Kubernetes workload, host-agent-packed sandbox, gVisor, and microVM options.
3. Workspace persistence: local NVMe, block storage, object snapshots, write-ack semantics, RPO/RTO.
4. Environment manifest: schema, validation, versioning, supported service catalog, and migration policy.
5. Database provisioning: shared shard with candidate-isolated identity vs dedicated DB process/instance service classes.
6. Messaging: whether NATS JetStream is needed for lifecycle/build/evaluation jobs; define idempotency and outbox approach.
7. Network security: default-deny, package proxy, preview routes, metadata blocking, service-to-service policy.
8. Cell topology: regional cell ownership, session directory, capacity boundary, and recovery behavior.

Create:
- docs/architecture/context.md
- docs/architecture/container-diagram.md
- docs/architecture/sequence-flows.md
- docs/adr/ADR-001-ide-foundation.md through relevant ADRs
- contracts/environment-schema/environment-definition.schema.json
- contracts/openapi/initial-api.yaml
- contracts/protobuf/workspace.proto

For each ADR include: context, options, decision, consequences, security implications, operational implications, benchmark needed, and revisit trigger.

Do not make up measured performance numbers. If data is unavailable, mark it as a benchmark requirement. Do not assume million-session capacity from the architecture diagram.
```

---
