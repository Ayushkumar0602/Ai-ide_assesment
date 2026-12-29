# ADR-010: Network Security, Default-Deny Egress, and Preview Isolation

- **Status:** Proposed
- **Date:** 2026-12-28
- **Owners:** Security & Network Engineering
- **Related decisions:** ADR-001, ADR-003, ADR-006, ADR-009

## Context
Untrusted candidate code, terminal commands, npm/PyPI lifecycle scripts, and candidate-authored preview web servers create severe network threats: SSRF against cloud metadata (`169.254.169.254`) or internal Kubernetes/control-plane endpoints, lateral movement to other candidate workspaces or shared DB admin ports, data exfiltration, arbitrary internet abuse, and XSS/cookie theft if candidate preview apps share the same browser origin as the assessment portal.

## Decision drivers
- Default-deny network posture for candidate workspaces, build sandboxes, and hidden graders.
- Safe package installation via an audited, caching regional package proxy.
- Secure preview routing for HTTP/WebSockets/HMR without SSRF, DNS rebinding, or same-origin leakage.
- Strict service-to-service identity (mTLS/workload identity) rather than trusting source IPs.

## Options considered

### Option A: Default-deny CNI `NetworkPolicy` + Metadata/RFC1918 egress block + Package Proxy + Isolated Preview Origin in `edge-gateway`
- **Benefits:** Blocks lateral workspace-to-workspace traffic, blocks cloud metadata and control-plane subnets at network layer, routes approved dependency installs through caching proxies, and serves candidate previews on an isolated wildcard origin (`*.preview.<domain>`) with strict SSRF/port-registry enforcement.
- **Drawbacks:** Requires careful configuration of allowed DNS, package proxy allowlists, and HMR/WebSocket headers on non-root/subpath preview apps.
- **Failure modes:** Overly permissive CNI fallback or DNS rebinding in preview proxy if validation is incomplete.

### Option B: Outbound NAT allow-all with host-level firewall heuristics only
- **Benefits:** Zero package-proxy setup friction.
- **Drawbacks:** Exposes platform to abuse, lateral probing, exfiltration, and malicious dependency fetching; violates `AGENTS.md` security rules.

## Decision
1. **Enforce default-deny egress** on every candidate workspace, build sandbox, and grading sandbox:
   - Candidate-to-candidate lateral traffic: **DENIED**.
   - Cloud metadata IPs (`169.254.169.254`, `fd00:ec2::254`, GKE/Azure metadata endpoints), `kube-apiserver`, internal admin services, and private RFC1918 control-plane CIDRs: **BLOCKED** at both CNI/host firewall and gateway/proxy layers.
   - Workspace egress is permitted **only** to:
     - Platform-approved package proxy endpoints (when `network.packageProxy == enabled` in `EnvironmentDefinition`);
     - The workspace's own assigned `DatabaseBinding` endpoint (if any);
     - Approved internal platform telemetry/control endpoints authenticated with workspace-scoped credentials.
2. **Enforce preview origin and routing isolation (`edge-gateway`):**
   - Serve previews from a **separate origin** (`https://<preview-token>.preview.<platform-domain>`) distinct from recruiter/candidate portal origins so candidate JS cannot access platform cookies/tokens.
   - Route **only** ports explicitly registered by `workspace-agent` (matching `network.previewPorts` / declared services) on the workspace's loopback/sandbox interface.
   - Reject arbitrary hostnames, private IP redirects, DNS rebinding, `Host`-header confusion, oversized headers/bodies, and unregistered ports.
   - Support HTTP, WebSocket upgrades, and Vite/React HMR cleanly within bounded connection/time limits.
3. **Authenticate internal service-to-service traffic** using mTLS / signed workload identity (do not trust source IP alone).
4. **Require explicit recruiter review & allowlisting** if an assessment legitimately requires any external API endpoint beyond package proxies.

## Consequences
- **Positive:** Eliminates lateral tenant probing, metadata credential theft, and cross-origin cookie hijacking from candidate preview apps.
- **Negative:** Candidates cannot `curl` arbitrary public internet URLs unless explicitly allowlisted by assessment policy; some packages with non-standard external binary postinstall downloads must be mirrored/cached in the approved package proxy.
- **Neutral:** Requires testing CNI `NetworkPolicy` enforcement together with gVisor `netstack` (`ADR-003`).

## Security and privacy implications
- Directly addresses SSRF, DNS rebinding, lateral tenant movement, metadata access, and preview XSS-to-control-plane escalation.
- Denied egress attempts are logged as security telemetry with `(cell_id, workspace_id, dest_ip_or_port)` for abuse detection.

## Operations and observability
- Monitor denied egress counts, package-proxy cache hit ratio/latency, preview 4xx/5xx/timeout rates, and active WebSocket preview connections.

## Validation / benchmark plan
**Security & benchmark requirement:** Automated security tests must prove from inside a live candidate workspace (and under gVisor):
- Reaching `169.254.169.254`, `kube-apiserver`, another candidate's Pod IP, and another candidate's DB fails;
- Requesting an unregistered port or SSRF redirect through `edge-gateway` preview fails;
- Preview origin isolation blocks access to portal cookies/storage;
- Package proxy throughput and preview HTTP/WS HMR latency (`p95`/`p99`) meet interactive targets.

## Revisit trigger
- Specific assessment families require controlled outbound internet sandboxes (e.g., an isolated egress proxy with domain-level allowlists and TLS inspection) or CNI plugin shows compatibility gaps with gVisor.
