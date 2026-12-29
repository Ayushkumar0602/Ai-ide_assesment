# P14 — Observability and Reliability Prompt

```text
Instrument the platform with OpenTelemetry and define dashboards/alerts.

Every request/job should carry trace ID, request ID, organization ID, assessment ID, session ID, workspace ID, cell ID, and runtime provider ID where appropriate. Avoid putting high-cardinality IDs into every Prometheus metric label; use traces/logs for per-workspace detail and aggregate metrics for fleet dashboards.

Required measurements:
- workspace create/ready p50/p95/p99;
- file read/write/ack latency and error rate;
- terminal RTT and bytes/sec;
- active IDE/gateway connections;
- CPU/memory/pids/FD/disk/IOPS per runtime profile;
- image cache hit ratio and build duration;
- scheduler queue depth and placement failures;
- database connection/query/IOPS saturation;
- preview request latency and errors;
- AI request/token latency and quota rejections;
- checkpoint age, failure, recovery duration;
- workspace recovery and reconnect success.

Add readiness/liveness semantics, graceful shutdown, host drain, retry budgets, circuit breakers for external dependencies, and runbooks for key alerts. Do not use unbounded metric labels containing file paths, candidate IDs, or arbitrary commands.
```

---
