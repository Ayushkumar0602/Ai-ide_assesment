# ADR-007: Asynchronous Messaging, Transactional Outbox, and Idempotency (`EventPublisher`)

- **Status:** Proposed
- **Date:** 2026-12-28
- **Owners:** Platform Architecture & Distributed Systems
- **Related decisions:** ADR-004, ADR-005, ADR-008, ADR-009

## Context
The platform executes durable asynchronous workflows—repository analysis, environment image builds, workspace lifecycle orchestration/cleanup, hidden grading jobs, and audit fan-out—while also serving ultra-low-latency interactive streams (editor keystrokes, file sync, PTY I/O, LSP/DAP, and HTTP/WS preview). Using one mechanism for both, or using PostgreSQL polling alone without durable event streams, introduces either high latency or race conditions between DB state mutations and job dispatch.

## Decision drivers
- Single durable message broker (avoid running Kafka and NATS together without documented justification).
- Reliable DB-to-event consistency via transactional outbox.
- Safe at-least-once delivery with idempotent consumers and deduplication keys.
- Zero broker involvement on the interactive editor/terminal/preview critical path.

## Options considered

### Option A: NATS JetStream for async lifecycle/build/grading jobs + Transactional Outbox in PostgreSQL; direct WebSocket/gRPC for interactive traffic
- **Benefits:** Lightweight Rust-native operational footprint (`async-nats`), durable JetStream streams, consumer groups, replay, and explicit ack/nack/backoff. Transactional outbox in PostgreSQL guarantees no lost events between state transitions and message publication. Interactive traffic bypasses the broker completely.
- **Drawbacks:** At-least-once delivery semantics require explicit idempotency keys and inbox/dedup tracking on every consumer.
- **Failure modes:** Consumer crash mid-job causes redelivery; outbox relay lag delays async job pickup.

### Option B: PostgreSQL `SKIP LOCKED` job tables only (no message broker)
- **Benefits:** Zero extra infrastructure component in Phase 1–2.
- **Drawbacks:** Couples build/grading workers and cross-component event fan-out to direct PostgreSQL polling; lacks native stream fan-out and subject-based routing per cell.
- **Failure modes:** High polling load on primary PostgreSQL as worker fleet scales.

### Option C: Apache Kafka + NATS together
- **Benefits:** Separate log vs. RPC capabilities.
- **Drawbacks:** Unnecessary operational complexity and explicitly prohibited by `AGENTS.md` / `production-plan.md` without a proven requirement.

## Decision
1. **Use NATS JetStream as the single durable event bus** for asynchronous workflows:
   - `environment.analyze.*`
   - `environment.build.*`
   - `workspace.lifecycle.*` (provisioning/checkpoint/cleanup/drain)
   - `submission.evaluate.*`
   - `audit.events.*`
2. **Keep interactive IDE, file sync, PTY, LSP/DAP, and preview traffic completely off NATS JetStream**, using direct authenticated WebSocket and gRPC connections via `edge-gateway`.
3. **Implement the Transactional Outbox + Idempotent Consumer pattern:**
   - Control-plane use cases write domain state + an `outbox_events` row (`event_id`, `event_type`, `schema_version`, `idempotency_key`, `payload`) in the **same PostgreSQL transaction**.
   - An outbox relay publishes to JetStream with `Nats-Msg-Id = event_id` for broker-window deduplication.
   - Consumers track processed `(consumer_name, idempotency_key)` in an inbox/state check and enforce optimistic state-version transitions so duplicate deliveries are harmless no-ops.
4. **Wrap publication behind a narrow `EventPublisher` port** so unit/domain tests stay decoupled from NATS clients.

## Consequences
- **Positive:** Atomic consistency between PostgreSQL mutations and async jobs, clean replay/backoff semantics, and minimal operational footprint compared to JVM/Kafka stacks.
- **Negative:** Requires running an outbox relay and enforcing idempotency tests across every consumer.
- **Neutral:** All event payloads must be explicitly versioned (`v1`) and exclude secrets or raw candidate source code.

## Security and privacy implications
- NATS client connections use mTLS/NKey or scoped JWT credentials; candidate workspaces have **zero** access to NATS JetStream.
- Events carry references (`artifact_digest`, `snapshot_ref`, `workspace_id`, `submission_id`), never raw credentials or hidden test payloads.

## Operations and observability
- Monitor outbox table lag/oldest unpublished age, JetStream stream lag, consumer redelivery/NAK counts, and dead-letter stream depth.
- Alert if outbox lag or DLQ count exceeds threshold.

## Validation / benchmark plan
**Benchmark requirement:** Measure outbox-to-consumer end-to-end dispatch latency (`p50`/`p95`/`p99`) and sustained job throughput under duplicate-delivery, broker-restart, and consumer-kill chaos tests.

## Revisit trigger
- Sustained async event throughput or multi-month stream retention requirements exceed NATS JetStream operational envelope, or regional cell autonomy requires cell-local NATS clusters with explicit cross-cell federation.
