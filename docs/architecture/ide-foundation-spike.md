# IDE Foundation Evaluation Spike (Phase 0 / P7)

- **Related ADR:** [ADR-001-ide-foundation.md](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/docs/adr/ADR-001-ide-foundation.md)
- **Implementation:** [ide/provider-api/src/lib.rs](file:///Users/ayushjaiswal/Desktop/ai-assesment-ide-service/ide/provider-api/src/lib.rs)

## Verified Baseline Characteristics

| Criterion | `code-server` | `OpenVSCode Server` | Platform Mitigation |
| :--- | :--- | :--- | :--- |
| License & extension source | MIT; Open VSX / pre-packaged VSIX | MIT; Open VSX / pre-packaged VSIX | Pre-install allowlisted profile into `/opt/ide-profiles/<profile>`; `allow_candidate_extensions = false`. |
| Default authentication | Password/proxy auth; docs warn public unauthenticated exposure grants terminal access | Optional `--connection-token`; accessible unauthenticated if omitted | Bind privately (`127.0.0.1`), always configure `--connection-token` on OpenVSCode, terminate TLS & auth at `edge-gateway`. |
| Multi-tenancy guidance | FAQ recommends VM-per-user or KubeVirt/Sysbox | Runs per-workspace container/sandbox | Isolated via `ExecutionProvider` (gVisor benchmark / optional microVM per ADR-003). |
| Telemetry & settings sync | `--disable-telemetry` | `--disable-telemetry` | Enforced in `IdeSecurityProfile` validation before launch. |
| Reversibility | Wrapped behind `IdeProvider` | Wrapped behind `IdeProvider` | Switching IDE distribution requires zero control-plane domain changes. |

## Empirical Benchmark Requirements (Pending Cluster Run)
- Measure idle RSS, active RSS + TypeScript LSP, startup latency (`p50`/`p95`/`p99`), WebSocket reconnect duration, and `inotify` FD count across `1`, `10`, `100`, `500`, and `1,000` workspaces.
