# ADR-012: Low-Cost Copy-on-Write Workspaces & On-Demand Ephemeral Compute

- **Status:** Accepted
- **Date:** 2026-12-29
- **Owners:** Platform Architecture & Cost Engineering
- **Related decisions:** ADR-001, ADR-002, ADR-005, ADR-010

## Context
In typical IDE assessments, candidates spend 70–85% of their time reading problem statements, browsing repository files, editing code, and consulting the read-only AI assistant—and only 15–30% actively running tests, using an interactive shell, or previewing a full-stack app. Keeping a dedicated stateful container + IDE server alive continuously per candidate wastes the majority of infrastructure spend.

## Decision drivers
- Minimize server RAM, CPU, and disk per concurrent candidate.
- Instant workspace readiness (no multi-second container cold start before candidate can read/edit files).
- Scale-to-zero compute when candidates are reading/editing/chatting with AI.
- Strict isolation during execution (`Run Tests`, `Terminal`, `Preview`).

## Options considered

### Option A: Always-on dedicated container per candidate from session start to submit
- **Drawbacks:** Pays 100% compute cost during reading, thinking, editing, and AI chat; duplicates starter repo + dependency trees per candidate.

### Option B: Copy-on-Write Workspace Storage + Lazy On-Demand Execution Sandboxes
- **Benefits:**
  - **Shared read-only base repository layer:** Starter repository files and immutable dependency trees (`node_modules`, `.venv`, Maven cache) are stored once per `AssessmentVersion`. Per-candidate storage holds only mutated/created delta files.
  - **Zero container at open:** Opening the workspace loads the file tree, instructions, and Monaco editor immediately from storage/API.
  - **On-demand Terminal PTY:** Allocated only when the candidate opens the terminal drawer; reclaimed after idle inactivity while preserving workspace files.
  - **On-demand App Preview:** Started only when the candidate clicks **Start Preview** (and only enabled for web/full-stack manifests); stopped automatically on idle/stop/submit.
  - **Ephemeral/Pooled Test Execution:** `Run` / `Run Tests` runs inside a bounded sandbox against the workspace snapshot/mount and exits immediately when tests finish.

## Decision
1. **Use Copy-on-Write / Overlay Workspace Delta Storage** for candidate workspaces so untouched starter files and read-only dependency directories are never duplicated unnecessarily.
2. **Allocate Terminal PTYs, Preview app processes, and Test runners strictly on demand** with explicit idle TTLs (`terminal_idle_ttl`, `preview_idle_ttl`), never on initial workspace open.
3. **Model both architectures in `crates/capacity-model`** so fleet sizing explicitly reflects idle vs. active execution concurrency rather than assuming 1:1 always-on containers.

## Consequences
- **Positive:** Massive reduction in idle RAM/CPU and disk amplification; near-instant assessment start time.
- **Negative:** First `Open Terminal` or `Start Preview` action incurs sandbox attach/start latency (must stay bounded and fast).

## Security and privacy implications
- Candidate workspaces remain strictly scoped to `(organization_id, candidate_id, workspace_id)`.
- Hidden test suites remain outside candidate workspace storage and are only attached inside `grading-worker`.

## Operations and observability
- Track `workspace_idle_vs_active_compute_ratio`, `on_demand_terminal_start_ms`, `on_demand_preview_start_ms`, and `idle_reclaimed_total`.

## Validation / benchmark plan
**Benchmark requirement:** Measure total server RAM/CPU/disk across `1,000` concurrent browser sessions where 80% are editing/reading/AI-chatting and 20% are running tests, terminal, or preview simultaneously.

## Revisit trigger
- Assessments requiring persistent background daemons across long idle periods show unacceptable cold-start latency on reconnect.
