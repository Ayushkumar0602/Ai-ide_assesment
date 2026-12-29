# P7 — IDE Integration Prompt

```text
Integrate a browser IDE foundation without coupling product domains to one IDE distribution.

First perform a feature and resource spike for the selected code-server/OpenVSCode option. Verify:
- browser compatibility;
- auth and reverse-proxy support;
- default authentication behavior (OpenVSCode Server supports optional connection tokens; ensure the platform configures them and keeps the IDE private);
- vendor guidance for multi-tenancy and isolation (code-server FAQ recommends VM-per-user for multi-tenant deployments; assess the consequences for cost/density);
- WebSocket behavior;
- port preview behavior;
- extension marketplace/source and licensing;
- extension allowlist/disablement;
- disable or constrain external settings sync/telemetry where required;
- memory/CPU at idle and with LSP/terminal active;
- user/workspace settings isolation;
- download/upload and clipboard policy controls;
- reconnect after browser refresh.

Implement an IdeProvider adapter with operations such as provision, get connection route, health, restart, configure profile, and terminate. The control plane must use platform-owned IDs and authorization, not IDE-specific URLs or credentials.

Build the candidate shell around assessment instructions, timer, IDE view, AI panel, preview panel, connection status, and submission action. Protect the IDE origin with the platform gateway. Do not expose the IDE server publicly.

Do not attempt to recreate every VS Code feature in this task. Record unsupported features and the measured resource profile.
```

---
