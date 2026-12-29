# P10 — Preview Gateway Prompt

```text
Implement authenticated, workspace-scoped application preview routing.

Requirements:
- Workspace agent registers service name, internal port, protocol, health, and preview permission.
- Gateway issues a short-lived session-bound URL.
- Only registered ports are reachable.
- HTTP, WebSocket upgrade, HMR, and streaming responses work.
- Enforce tenant/workspace authorization on every request.
- Isolate preview origin from recruiter/candidate control-plane origin.
- Block access to private infrastructure and metadata services.
- Protect against SSRF, DNS rebinding, Host-header confusion, path traversal, and arbitrary port scanning.
- Apply request body, header, connection, bandwidth, and timeout limits.
- On process exit, deregister the route safely.

Test React/Vite, Next.js where supported, Node API, WebSocket app, non-root base path, HMR reconnect, malicious redirects, and cross-workspace route access.
```

---
