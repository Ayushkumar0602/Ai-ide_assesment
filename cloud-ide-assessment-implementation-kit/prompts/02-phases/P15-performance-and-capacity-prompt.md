# P15 — Performance and Capacity Prompt

```text
Do not claim million-session support. Build a repeatable workload model and benchmark suite.

Create workload profiles:
1. Idle IDE.
2. IDE + terminal.
3. IDE + one LSP.
4. IDE + backend process.
5. IDE + frontend/HMR/preview.
6. IDE + database.
7. IDE + simultaneous test/build.
8. Full-stack mixed workload.

For each profile record CPU, RSS, memory pressure, file watchers, file descriptors, storage IOPS, network throughput, startup time, reconnect time, and p95/p99 interaction latency.

Load phases: 1, 10, 50, 100, 500, 1,000 and progressively larger tiers based on safe capacity. Test both steady state and synchronized assessment-start spikes. Run soak tests and failure injection.

Calculate fleet needs from measured per-profile consumption, host allocatable capacity, and explicit safety headroom. Include all bottlenecks: CPU, RAM, disk, IOPS, network, IPs, file descriptors, database connections, gateway connections, control-plane DB, and object storage.

Add admission control and controlled queue behavior. A system under overload must reject/queue new work safely rather than destabilize existing candidates.

Deliver a benchmark report with reproducible scripts, workload mix, hardware details, p50/p95/p99, saturation points, and cost estimates. Distinguish measured facts from projections.
```

---
