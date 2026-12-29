# ADR-001: Browser IDE Foundation (`IdeProvider` — Thin Browser Shell vs. Server IDE)

- **Status:** Accepted (Updated 2026-12-29: Revisit triggered by infrastructure cost objective)
- **Date:** 2026-12-28 (Revised 2026-12-29)
- **Owners:** Platform Architecture & IDE Experience
- **Related decisions:** ADR-002, ADR-003, ADR-010, ADR-012

## Context
The primary product goal is a highly scalable, minimal-infrastructure-cost IDE-based assessment platform where candidates debug multi-file repositories with view of public test cases, hidden server-side test cases, a helpful read-only AI debugging agent, on-demand terminal access, and on-demand application preview.

Running one full `code-server` or `OpenVSCode Server` Node.js server + extension host per candidate imposes roughly 1 GB RAM / 2 vCPU baseline guidance per active candidate—even while the candidate is simply reading the problem statement, editing code, or chatting with the AI assistant. That architecture forces expensive always-on per-candidate containers.

## Decision drivers
- **Minimal infrastructure cost per candidate-minute** (target ~0 MB server compute while reading, editing, and using AI).
- Familiar VS Code editor UX (Monaco editor, multi-tab files, file explorer, search, syntax/type IntelliSense, dark theme).
- On-demand-only allocation for terminal PTYs, test runs, and full-stack app previews.
- Clean separation of public test cases (viewable) from hidden test cases (isolated grading domain).

## Options considered

### Option A: `code-server` / `OpenVSCode Server` per candidate container
- **Benefits:** Out-of-the-box full VS Code server.
- **Drawbacks:** Heavy server-side Node.js + extension-host memory/CPU footprint per candidate even when idle; always-on container cost destroys unit economics at scale.

### Option B: Thin Browser IDE Shell (React + Monaco Editor + File Tree + On-Demand `xterm.js` Terminal + Tabbed AI/Preview/Test Cases)
- **Benefits:** Editor, syntax highlighting, client-side JS/TS/JSON/HTML/CSS language workers, file search, and UI run 100% in the candidate's browser (**zero server-side IDE RAM/CPU**). Server-side compute is only consumed on demand when the candidate clicks **Run**, **Run Tests**, **Open Terminal**, or **Start Preview** (and idles down automatically).
- **Drawbacks:** Arbitrary third-party VS Code extensions are not run; server-side LSP/DAP is only attached on demand for compiled/heavy languages when needed.

## Decision
1. **Adopt Option B (Thin Browser IDE Shell with Monaco + On-Demand `xterm.js`)** as the primary IDE foundation behind the platform's workspace/IDE contract.
2. **Eliminate per-candidate `code-server` containers** from the default workspace path.
3. **Keep `IdeProvider` trait intact** so specialized enterprise assessments requiring a remote VS Code extension host can still opt in as an explicit higher-cost profile if ever needed.

## Consequences
- **Positive:** Eliminates ~1 GB/candidate idle IDE server RAM tax; enables orders-of-magnitude higher concurrency per host and instant (<50ms) workspace open without waiting for container boot.
- **Negative:** Custom React shell owns explorer, tabs, search, Monaco integration, and terminal drawer (mitigated by leveraging `monaco-editor` and `@xterm/xterm`).

## Security and privacy implications
- All file operations pass through `workspace-agent::FileSyncStore` with canonical path containment, symlink rejection, and revision checks.
- Hidden test cases never enter the workspace filesystem or browser state.
- AI assistant runs in strict read-only mode (agentic guidance without file-edit or shell-exec tools).

## Operations and observability
- Track active Monaco sessions separately from on-demand execution sandboxes (terminal PTYs, test runs, preview processes).
- Alert if idle terminal/preview processes fail idle-reclamation TTL.

## Validation / benchmark plan
**Benchmark requirement:** Compare server RSS/CPU at idle, during editing + AI chat, and during burst `Run Tests` / `Preview` across `100` and `1,000` concurrent browser sessions.

## Revisit trigger
- Assessments require full proprietary desktop VS Code extension APIs that cannot run in Monaco or on-demand LSP.
