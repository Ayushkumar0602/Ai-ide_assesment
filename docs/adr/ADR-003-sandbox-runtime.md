# ADR-003: Workspace Sandbox Isolation (gVisor vs. Standard OCI vs. MicroVM)

- **Status:** Proposed (pending compatibility and density benchmark)
- **Date:** 2026-12-28
- **Owners:** Security & Runtime Infrastructure
- **Related decisions:** ADR-002, ADR-010

## Context
Candidate code, uploaded repositories, package `postinstall` scripts, build tools, language servers, and terminal commands are all untrusted. Standard `runc` containers share the host Linux kernel syscall surface, creating an unacceptable kernel-exploit and container-escape risk in a multi-tenant assessment environment.

## Decision drivers
- Strong isolation of untrusted candidate workloads against host kernel escapes.
- Compatibility with supported toolchains (Node.js, Python, Java, C++, Go, Rust, Vite/HMR, MongoDB/PostgreSQL clients, PTYs, debuggers like `gdb`/`ptrace` where configured).
- Compatibility with Kubernetes `RuntimeClass` and cloud node pools (without requiring bare-metal everywhere on day one).
- Measured CPU, syscall, filesystem I/O, and memory overhead.

## Options considered

### Option A: Hardened `runc` only (non-root, seccomp, AppArmor, dropped capabilities)
- **Benefits:** Lowest runtime overhead and widest syscall compatibility.
- **Drawbacks:** Shared host Linux kernel remains exposed to kernel CVEs and complex syscall attack surfaces from arbitrary candidate binaries.
- **Failure modes:** Kernel vulnerability enables cross-tenant or host compromise.

### Option B: `gVisor` (`runsc`) via Kubernetes `RuntimeClass` (benchmark first)
- **Benefits:** Intercepts syscalls in a userspace Go application kernel (`Sentry`), dramatically reducing host kernel exposure; integrates cleanly with `containerd` and Kubernetes without requiring nested virtualization.
- **Drawbacks:** Documented syscall/filesystem/networking performance overhead and specific compatibility caveats (e.g., certain `io_uring`, `ptrace`, or low-level Linux features).
- **Failure modes:** Unexpected workload incompatibility (e.g., specific compiler/bundler/debugger syscalls) or I/O slowdown under heavy `npm install` / build workloads.

### Option C: MicroVM (`Firecracker` / Kata Containers)
- **Benefits:** Hardware-virtualized guest kernel isolation via KVM; strong multi-tenant security boundary and broad Linux syscall compatibility.
- **Drawbacks:** Requires bare-metal or nested-virtualization-enabled hosts; adds guest OS memory, boot, block-device/virtiofs, and snapshot complexity.
- **Failure modes:** Higher per-workspace memory tax and operational complexity in early cloud deployments.

## Decision
1. **Never run candidate workloads in un-sandboxed privileged or host-namespace containers.**
2. **Adopt `gVisor` (`runsc`) as the primary candidate sandbox target**, gated by a mandatory compatibility and performance benchmark across the supported runtime catalog (Node.js full-stack + Vite HMR + PTY + LSP/DAP first).
3. **Require hardened container baselines unconditionally** (non-root UID, all capabilities dropped, `seccomp`, `allowPrivilegeEscalation: false`, read-only root filesystem where compatible, cgroup `cpu`/`memory`/`pids`/`ephemeral-storage` limits, no mounted kube service-account token).
4. **Keep a microVM `ExecutionProvider` option on the roadmap** for high-assurance assessment tiers or toolchains that fail gVisor compatibility.

*Note on evidence:* No local gVisor vs. microVM benchmark numbers exist in this repository yet; syscall compatibility and I/O overhead are explicit benchmark requirements.

## Consequences
- **Positive:** Substantially stronger kernel isolation than `runc` while remaining deployable on standard Kubernetes nodes.
- **Negative:** Potential syscall or filesystem I/O penalties under heavy package/build workloads; DAP/debugging (`ptrace`) must be verified explicitly under gVisor.
- **Neutral:** `environment-builder` and `grading-worker` sandboxes must also apply sandboxed execution rather than trusting `runc` alone.

## Security and privacy implications
- Reduces kernel-escape blast radius from candidate terminals, build scripts, and malicious npm/PyPI lifecycle scripts.
- Must verify gVisor network stack (`netstack`) and Kubernetes CNI `NetworkPolicy` enforcement together so egress blocks and metadata-IP blocks hold under gVisor.

## Operations and observability
- Track sandbox startup time, syscall/I/O latency on `npm test` / builds, OOM kills, `pids` exhaustion events, and sandbox-level security denials.

## Validation / benchmark plan
**Benchmark requirement:** Run the Node.js full-stack profile (`node-fullstack.example.yaml`), Python, Java, C++ (`gdb`), and Rust workloads under `runc` vs. `gVisor` measuring:
- Compatibility pass/fail for PTYs, Vite HMR, `npm test`, `git`, LSP, and DAP;
- Filesystem read/write/stat throughput (`npm install`, `cargo check`/build);
- Per-sandbox memory overhead and startup latency (`p50`/`p95`/`p99`).

## Revisit trigger
- Required language runtimes, debuggers, or build tools fail compatibility under gVisor; or
- gVisor filesystem/CPU overhead exceeds acceptable latency/density thresholds, prompting evaluation of a Firecracker microVM provider on bare-metal nodes.
