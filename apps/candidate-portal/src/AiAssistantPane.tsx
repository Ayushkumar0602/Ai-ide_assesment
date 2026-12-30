import { useState, type RefObject } from "react";

import type { AiProposedEditDto } from "@platform/api-client";
import { MarkdownProse } from "./MarkdownProse";

export interface UiAgentStep {
  step: number;
  tool: string;
  target: string;
  summary: string;
  ok: boolean;
  detail?: string | null;
}

export interface UiLiveAgentStep {
  step: number;
  tool: string;
  target: string;
  status: "running" | "done" | "error";
  summary?: string;
  detail?: string | null;
}

export interface UiChatMessage {
  id: string;
  role: "user" | "assistant";
  text: string;
  model?: string;
  totalTokens?: number;
  contextFiles?: string[];
  appliedEdits?: AiProposedEditDto[];
  agentSteps?: UiAgentStep[];
  isPartial?: boolean;
  isError?: boolean;
  retryPrompt?: string;
}

export interface AiModelOption {
  id: string;
  label: string;
}

export const AI_MODEL_OPTIONS: AiModelOption[] = [
  { id: "gemini-3-flash-preview", label: "Gemini 3 Flash Preview" },
  { id: "nvidia/nemotron-3.5-super-vl-120b-a12b", label: "Nemotron 3.5 Super 120B" },
  { id: "gemini-3.5-flash-lite", label: "Gemini 3.5 Flash Lite" },
  { id: "gemini-3.1-pro-preview", label: "Gemini 3.1 Pro Preview" },
  { id: "gemini-flash-latest", label: "Gemini Flash Latest" },
  { id: "gemini-pro-latest", label: "Gemini Pro Latest" },
];

export interface AiAssistantPaneProps {
  mode: "disabled" | "read_only" | "write_code";
  modelName: string;
  onSelectModel: (model: string) => void;
  workspaceState: string;
  busyAction: string | null;
  chatMessages: UiChatMessage[];
  aiRunning: boolean;
  aiLiveStatus: string | null;
  aiLiveSteps: UiLiveAgentStep[];
  aiQuestion: string;
  onChangeQuestion: (value: string) => void;
  contextFiles: string[];
  onToggleContextFile: (relPath: string) => void;
  contextPickerOpen: boolean;
  onToggleContextPicker: (open?: boolean) => void;
  availablePaths: string[];
  activeFile: string | null;
  revertedEditKeys: Record<string, boolean>;
  expandedDiffKey: string | null;
  onToggleDiffKey: (key: string | null) => void;
  onOpenFile: (path: string) => void;
  onAskAi: (promptOverride?: string) => void;
  onStopAi: () => void;
  onResetChat: () => void;
  onRevertEdit: (msgId: string, edit: AiProposedEditDto) => void;
  onRevertAllTurnEdits: (msgId: string, edits: AiProposedEditDto[]) => void;
  chatEndRef: RefObject<HTMLDivElement | null>;
  renderFileBadge: (path: string) => React.ReactNode;
}

function fileBasename(path: string): string {
  const parts = path.split("/");
  return parts[parts.length - 1] ?? path;
}

function toolMeta(tool: string): { badge: string; verb: string; bg: string; color: string } {
  switch (tool) {
    case "list_files":
      return { badge: "LS", verb: "Mapping files", bg: "rgba(148,163,184,0.14)", color: "#cbd5e1" };
    case "read_file":
      return { badge: "READ", verb: "Reading", bg: "rgba(56,189,248,0.15)", color: "#7dd3fc" };
    case "search_code":
      return { badge: "GREP", verb: "Searching", bg: "rgba(192,132,252,0.16)", color: "#d8b4fe" };
    case "run_public_tests":
      return { badge: "TEST", verb: "Running", bg: "rgba(251,191,36,0.16)", color: "#fcd34d" };
    case "edit_file":
      return { badge: "EDIT", verb: "Patching", bg: "rgba(74,222,128,0.16)", color: "#86efac" };
    case "write_file":
      return { badge: "WRITE", verb: "Writing", bg: "rgba(74,222,128,0.16)", color: "#86efac" };
    case "run_command":
      return { badge: "CMD", verb: "Running", bg: "rgba(249,115,22,0.18)", color: "#fdba74" };
    default:
      return { badge: "CMD", verb: "Running", bg: "#1c2230", color: "#93c5fd" };
  }
}

interface DiffLine {
  kind: "ctx" | "add" | "del" | "skip";
  text: string;
  oldLn?: number;
  newLn?: number;
}

function computeUnifiedDiff(before: string, after: string): DiffLine[] {
  const a = before.split("\n");
  const b = after.split("\n");
  // Trim common prefix/suffix lines first for speed + tight hunks
  let prefix = 0;
  while (prefix < a.length && prefix < b.length && a[prefix] === b[prefix]) {
    prefix += 1;
  }
  let suffix = 0;
  while (
    suffix < a.length - prefix &&
    suffix < b.length - prefix &&
    a[a.length - 1 - suffix] === b[b.length - 1 - suffix]
  ) {
    suffix += 1;
  }

  const out: DiffLine[] = [];
  const ctxStart = Math.max(0, prefix - 2);
  if (ctxStart > 0) {
    out.push({ kind: "skip", text: `... ${ctxStart} unchanged line(s) ...` });
  }
  for (let i = ctxStart; i < prefix; i += 1) {
    out.push({ kind: "ctx", text: a[i] ?? "", oldLn: i + 1, newLn: i + 1 });
  }
  for (let i = prefix; i < a.length - suffix; i += 1) {
    out.push({ kind: "del", text: a[i] ?? "", oldLn: i + 1 });
  }
  for (let j = prefix; j < b.length - suffix; j += 1) {
    out.push({ kind: "add", text: b[j] ?? "", newLn: j + 1 });
  }
  const afterStart = b.length - suffix;
  const ctxEnd = Math.min(b.length, afterStart + 2);
  for (let k = afterStart; k < ctxEnd; k += 1) {
    const offset = k - afterStart;
    out.push({
      kind: "ctx",
      text: b[k] ?? "",
      oldLn: a.length - suffix + offset + 1,
      newLn: k + 1,
    });
  }
  if (ctxEnd < b.length) {
    out.push({ kind: "skip", text: `... ${b.length - ctxEnd} unchanged line(s) ...` });
  }
  return out;
}

function StepTimeline({
  steps,
  tokens,
}: {
  steps: UiAgentStep[];
  tokens?: number;
}) {
  const [expanded, setExpanded] = useState(true);
  const [openDetails, setOpenDetails] = useState<Record<number, boolean>>({});

  return (
    <div className="ai-thought-box">
      <button
        type="button"
        className="ai-thought-trigger"
        onClick={() => setExpanded((v) => !v)}
      >
        <span style={{ display: "inline-flex", alignItems: "center", gap: "7px" }}>
          <span className="ai-thought-chevron">{expanded ? "▾" : "▸"}</span>
          <span>
            Agent Activity ({steps.length} step{steps.length === 1 ? "" : "s"})
          </span>
        </span>
        {tokens ? (
          <span className="ai-token-pill">{tokens.toLocaleString()} tok</span>
        ) : null}
      </button>

      {expanded && (
        <div className="ai-thought-list">
          {steps.map((st) => {
            const meta = toolMeta(st.tool);
            const hasDetail = Boolean(st.detail && st.detail.trim());
            const isDetailOpen =
              openDetails[st.step] ?? (st.tool === "run_command" || st.tool === "run_public_tests");
            return (
              <div key={`${st.step}-${st.tool}-${st.target}`} style={{ display: "flex", flexDirection: "column", gap: "4px" }}>
                <div className="ai-step-row">
                  <span style={{ display: "inline-flex", alignItems: "center", gap: "6px", minWidth: 0 }}>
                    <span
                      style={{
                        fontSize: "9px",
                        fontWeight: 800,
                        fontFamily: "monospace",
                        padding: "1px 5px",
                        borderRadius: "4px",
                        background: meta.bg,
                        color: meta.color,
                        flexShrink: 0,
                      }}
                    >
                      {meta.badge}
                    </span>
                    <span
                      style={{
                        color: "#cbd5e1",
                        overflow: "hidden",
                        textOverflow: "ellipsis",
                        whiteSpace: "nowrap",
                      }}
                      title={`${st.tool}(${st.target}): ${st.summary}`}
                    >
                      {st.summary}
                    </span>
                  </span>
                  <span style={{ display: "inline-flex", alignItems: "center", gap: "6px", flexShrink: 0 }}>
                    {hasDetail && (
                      <button
                        type="button"
                        className="md-code-btn"
                        style={{ padding: "0 5px", fontSize: "9.5px" }}
                        onClick={() =>
                          setOpenDetails((prev) => ({ ...prev, [st.step]: !isDetailOpen }))
                        }
                      >
                        {isDetailOpen ? "Hide" : "Output"}
                      </button>
                    )}
                    <span
                      style={{
                        fontWeight: 800,
                        color: st.ok ? "#4ade80" : "#f87171",
                      }}
                    >
                      {st.ok ? "✓" : "✕"}
                    </span>
                  </span>
                </div>
                {hasDetail && isDetailOpen && (
                  <pre className="ai-step-detail-pre">{st.detail}</pre>
                )}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}

export function AiAssistantPane({
  mode,
  modelName,
  onSelectModel,
  workspaceState,
  busyAction,
  chatMessages,
  aiRunning,
  aiLiveStatus,
  aiLiveSteps,
  aiQuestion,
  onChangeQuestion,
  contextFiles,
  onToggleContextFile,
  contextPickerOpen,
  onToggleContextPicker,
  availablePaths,
  activeFile,
  revertedEditKeys,
  expandedDiffKey,
  onToggleDiffKey,
  onOpenFile,
  onAskAi,
  onStopAi,
  onResetChat,
  onRevertEdit,
  onRevertAllTurnEdits,
  chatEndRef,
  renderFileBadge,
}: AiAssistantPaneProps) {
  const sessionTokens = chatMessages.reduce((acc, m) => acc + (m.totalTokens ?? 0), 0);
  const hasUserPrompts = chatMessages.some((m) => m.role === "user");

  const quickPrompts =
    mode === "write_code"
      ? [
          "Run tests and fix the root cause in the failing modules",
          activeFile
            ? `Inspect ${fileBasename(activeFile)} against the README and patch bugs`
            : "List key modules and diagnose failing assertions",
          "Summarize remaining test failures cleanly",
        ]
      : [
          "Run tests and pinpoint the exact failing lines & causes",
          activeFile
            ? `Review ${fileBasename(activeFile)} for discrepancies against the README`
            : "Help me locate where the main business logic bugs are",
          "Explain why the failing test assertions differ from expected output",
        ];

  return (
    <div className="ai-pane-root">
      <div className="ai-pane-header">
        <div style={{ display: "flex", alignItems: "center", gap: "8px", minWidth: 0 }}>
          <span
            className={aiRunning ? "ai-pulse-dot" : ""}
            style={
              aiRunning
                ? undefined
                : {
                    width: "7px",
                    height: "7px",
                    borderRadius: "50%",
                    background: mode === "write_code" ? "#22c55e" : "#38bdf8",
                    flexShrink: 0,
                  }
            }
          />
          <span style={{ fontWeight: 700, fontSize: "12px", color: "#f1f5f9" }}>
            {modelName.toLowerCase().includes("nemotron") || modelName.startsWith("nvidia/")
              ? "Nemotron Agent"
              : "Gemini Agent"}
          </span>
          <span className={`ai-mode-pill ${mode === "write_code" ? "edit" : "ro"}`}>
            {mode === "write_code" ? "Read + Edit" : "Read-Only"}
          </span>
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: "7px" }}>
          <span className="ai-token-pill" title={`Model: ${modelName}`}>
            {sessionTokens > 0 ? `${sessionTokens.toLocaleString()} tok` : modelName}
          </span>
          <button
            type="button"
            className="ide-btn"
            style={{ padding: "2px 7px", fontSize: "10.5px" }}
            onClick={onResetChat}
            title="Clear chat messages"
          >
            New Chat
          </button>
        </div>
      </div>

      <div className="ai-chat-feed">
        {chatMessages.map((msg) => {
          const appliedEdits = (msg.appliedEdits ?? []).filter((e) => e.applied);
          const revertibleCount = appliedEdits.filter(
            (ed) =>
              typeof ed.previous_content === "string" &&
              !revertedEditKeys[`${msg.id}:${ed.relative_path}`],
          ).length;

          return (
            <div
              key={msg.id}
              className={msg.role === "user" ? "ai-msg-user" : "ai-msg-assistant"}
            >
              {msg.role === "user" && msg.contextFiles && msg.contextFiles.length > 0 && (
                <div style={{ display: "flex", gap: "5px", flexWrap: "wrap", marginBottom: "6px" }}>
                  {msg.contextFiles.map((cf) => (
                    <span key={cf} className="ai-attach-chip">
                      {renderFileBadge(cf)}
                      <span>{fileBasename(cf)}</span>
                    </span>
                  ))}
                </div>
              )}

              {msg.role === "assistant" ? (
                <div
                  className={
                    msg.isError
                      ? "ai-callout ai-callout-error"
                      : msg.isPartial
                        ? "ai-callout ai-callout-warn"
                        : undefined
                  }
                >
                  {msg.agentSteps && msg.agentSteps.length > 0 && (
                    <StepTimeline steps={msg.agentSteps} tokens={msg.totalTokens} />
                  )}

                  <MarkdownProse
                    markdown={msg.text}
                    availablePaths={availablePaths}
                    onOpenFile={onOpenFile}
                    compact
                  />

                  {msg.retryPrompt && !aiRunning && (
                    <div style={{ display: "flex", alignItems: "center", gap: "8px", marginTop: "8px" }}>
                      <button
                        type="button"
                        className="ide-btn ide-btn-blue"
                        style={{ padding: "3px 10px", fontSize: "11px" }}
                        onClick={() => onAskAi(msg.retryPrompt)}
                      >
                        {msg.isPartial ? "▶ Continue" : "↻ Retry"}
                      </button>
                    </div>
                  )}

                  {msg.appliedEdits && msg.appliedEdits.length > 0 && (
                    <div className="ai-edit-card">
                      <div
                        style={{
                          display: "flex",
                          justifyContent: "space-between",
                          alignItems: "center",
                          marginBottom: "6px",
                          gap: "8px",
                        }}
                      >
                        <span style={{ color: "#4ade80", fontWeight: 700, fontSize: "11.5px" }}>
                          {appliedEdits.length} file(s) updated
                        </span>
                        {revertibleCount > 1 && (
                          <button
                            type="button"
                            className="ide-btn"
                            style={{ padding: "2px 8px", fontSize: "10.5px", color: "#fbbf24" }}
                            onClick={() => onRevertAllTurnEdits(msg.id, msg.appliedEdits ?? [])}
                          >
                            ↺ Revert All
                          </button>
                        )}
                      </div>

                      <div style={{ display: "flex", flexDirection: "column", gap: "6px" }}>
                        {msg.appliedEdits.map((ed) => {
                          const editKey = `${msg.id}:${ed.relative_path}`;
                          const isReverted = Boolean(revertedEditKeys[editKey]);
                          const isDiffOpen = expandedDiffKey === editKey;
                          const canRevert =
                            ed.applied && typeof ed.previous_content === "string" && !isReverted;

                          const diffLines =
                            isDiffOpen &&
                            typeof ed.previous_content === "string" &&
                            typeof ed.updated_content === "string"
                              ? computeUnifiedDiff(ed.previous_content, ed.updated_content)
                              : [];

                          return (
                            <div key={ed.relative_path} className="ai-edit-file-row">
                              <div
                                style={{
                                  display: "flex",
                                  alignItems: "center",
                                  justifyContent: "space-between",
                                  gap: "6px",
                                }}
                              >
                                <button
                                  type="button"
                                  className="ai-edit-file-link"
                                  onClick={() => onOpenFile(ed.relative_path)}
                                >
                                  {renderFileBadge(ed.relative_path)}
                                  <span>{ed.relative_path}</span>
                                </button>

                                <div style={{ display: "flex", alignItems: "center", gap: "5px" }}>
                                  {typeof ed.previous_content === "string" && (
                                    <button
                                      type="button"
                                      className="ide-btn"
                                      style={{ padding: "2px 7px", fontSize: "10px" }}
                                      onClick={() => onToggleDiffKey(isDiffOpen ? null : editKey)}
                                    >
                                      {isDiffOpen ? "Hide Diff" : "Diff"}
                                    </button>
                                  )}
                                  {canRevert ? (
                                    <button
                                      type="button"
                                      className="ide-btn"
                                      style={{
                                        padding: "2px 7px",
                                        fontSize: "10px",
                                        borderColor: "rgba(251,191,36,0.45)",
                                        color: "#fbbf24",
                                      }}
                                      onClick={() => onRevertEdit(msg.id, ed)}
                                    >
                                      ↺ Revert
                                    </button>
                                  ) : (
                                    <span
                                      style={{
                                        color: isReverted
                                          ? "#fbbf24"
                                          : ed.applied
                                            ? "#4ade80"
                                            : "#8b949e",
                                        fontSize: "10.5px",
                                        fontWeight: 700,
                                      }}
                                    >
                                      {isReverted ? "Reverted" : ed.applied ? "Applied" : "Blocked"}
                                    </span>
                                  )}
                                </div>
                              </div>

                              {isDiffOpen && diffLines.length > 0 && (
                                <div className="ai-unified-diff">
                                  {diffLines.map((ln, idx) => (
                                    <div key={idx} className={`ai-diff-line ${ln.kind}`}>
                                      <span className="ai-diff-gutter">
                                        {ln.kind === "skip"
                                          ? "…"
                                          : ln.kind === "del"
                                            ? "-"
                                            : ln.kind === "add"
                                              ? "+"
                                              : " "}
                                      </span>
                                      <span className="ai-diff-text">{ln.text || " "}</span>
                                    </div>
                                  ))}
                                </div>
                              )}
                            </div>
                          );
                        })}
                      </div>
                    </div>
                  )}
                </div>
              ) : (
                <div style={{ fontSize: "12.5px", lineHeight: 1.5, color: "#f1f5f9" }}>
                  {msg.text}
                </div>
              )}
            </div>
          );
        })}

        {!hasUserPrompts && !aiRunning && (
          <div className="ai-starter-chips">
            {quickPrompts.map((qp) => (
              <button
                key={qp}
                type="button"
                className="ai-starter-chip"
                onClick={() => onAskAi(qp)}
              >
                {qp}
              </button>
            ))}
          </div>
        )}

        {aiRunning && (
          <div className="ai-timeline-card" data-testid="ai-live-activity">
            <div
              style={{
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                marginBottom: aiLiveSteps.length > 0 ? "8px" : 0,
              }}
            >
              <span
                style={{
                  display: "inline-flex",
                  alignItems: "center",
                  gap: "8px",
                  fontSize: "11.5px",
                  fontWeight: 700,
                  color: "#7dd3fc",
                }}
              >
                <span className="ai-spinner" />
                <span>{aiLiveStatus ?? "Inspecting workspace..."}</span>
              </span>
              <button
                type="button"
                className="ide-btn ide-btn-danger"
                style={{ padding: "2px 8px", fontSize: "10.5px" }}
                onClick={onStopAi}
              >
                Stop
              </button>
            </div>

            {aiLiveSteps.length > 0 && (
              <div style={{ display: "flex", flexDirection: "column", gap: "5px" }}>
                {aiLiveSteps.map((st) => {
                  const meta = toolMeta(st.tool);
                  return (
                    <div key={`${st.step}-${st.tool}-${st.target}`} style={{ display: "flex", flexDirection: "column", gap: "4px" }}>
                      <div className="ai-step-row">
                        <span
                          style={{ display: "inline-flex", alignItems: "center", gap: "6px", minWidth: 0 }}
                        >
                          <span
                            style={{
                              fontSize: "9px",
                              fontWeight: 800,
                              fontFamily: "monospace",
                              padding: "1px 5px",
                              borderRadius: "4px",
                              background: meta.bg,
                              color: meta.color,
                              flexShrink: 0,
                            }}
                          >
                            {meta.badge}
                          </span>
                          <span
                            style={{
                              color: st.status === "running" ? "#f1f5f9" : "#b7c0cd",
                              overflow: "hidden",
                              textOverflow: "ellipsis",
                              whiteSpace: "nowrap",
                            }}
                          >
                            {st.status === "running"
                              ? `${meta.verb} ${st.target}...`
                              : st.summary ?? st.target}
                          </span>
                        </span>
                        {st.status === "running" ? (
                          <span className="ai-spinner" />
                        ) : (
                          <span
                            style={{
                              color: st.status === "done" ? "#4ade80" : "#f87171",
                              fontWeight: 800,
                            }}
                          >
                            {st.status === "done" ? "✓" : "✕"}
                          </span>
                        )}
                      </div>
                      {st.detail && (
                        <pre className="ai-step-detail-pre">{st.detail}</pre>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        )}
        <div ref={chatEndRef} />
      </div>

      {/* Composer */}
      <div className="ai-composer-card">
        {contextPickerOpen && (
          <div className="ai-context-popover">
            {availablePaths.map((relPath) => {
              const included = contextFiles.includes(relPath);
              return (
                <button
                  key={relPath}
                  type="button"
                  className="ai-context-option"
                  style={{ color: included ? "#7dd3fc" : "#c9d1d9" }}
                  onClick={() => onToggleContextFile(relPath)}
                >
                  <span style={{ display: "flex", alignItems: "center", gap: "6px", minWidth: 0 }}>
                    {renderFileBadge(relPath)}
                    <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>{relPath}</span>
                  </span>
                  <span>{included ? "✓" : ""}</span>
                </button>
              );
            })}
          </div>
        )}

        <div style={{ display: "flex", alignItems: "center", gap: "5px", flexWrap: "wrap" }}>
          <button
            type="button"
            className="ai-add-context-btn"
            onClick={() => onToggleContextPicker()}
          >
            Add Context...
          </button>
          {contextFiles.map((cf) => (
            <span key={cf} className="ai-attach-chip">
              {renderFileBadge(cf)}
              <span>{fileBasename(cf)}</span>
              <button
                type="button"
                aria-label={`Remove ${cf}`}
                onClick={() => onToggleContextFile(cf)}
                style={{
                  background: "none",
                  border: "none",
                  color: "#8b949e",
                  cursor: "pointer",
                  padding: 0,
                  fontSize: "12px",
                  lineHeight: 1,
                }}
              >
                ×
              </button>
            </span>
          ))}
        </div>

        <textarea
          rows={2}
          value={aiQuestion}
          onChange={(e) => {
            const val = e.target.value;
            onChangeQuestion(val);
            if (val.endsWith("@")) onToggleContextPicker(true);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.shiftKey) {
              e.preventDefault();
              onAskAi();
            }
          }}
          placeholder="Ask about failing tests, trace a function, or @ to attach files..."
          className="ai-textarea"
        />

        <div
          style={{
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            gap: "8px",
            paddingTop: "4px",
            borderTop: "1px solid rgba(148, 163, 184, 0.1)",
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: "6px", minWidth: 0, overflow: "hidden" }}>
            <select
              aria-label="AI Model"
              className="ai-model-select"
              value={modelName}
              disabled={aiRunning}
              onChange={(e) => onSelectModel(e.target.value)}
              title={`Select AI model (${modelName})`}
            >
              {AI_MODEL_OPTIONS.map((opt) => (
                <option key={opt.id} value={opt.id}>
                  {opt.label}
                </option>
              ))}
            </select>
            <span
              style={{
                fontSize: "10px",
                color: "#64748b",
                overflow: "hidden",
                textOverflow: "ellipsis",
                whiteSpace: "nowrap",
              }}
              title={mode === "write_code" ? "Agent (Write Code + Test)" : "Agent (Read-Only Inspector)"}
            >
              {mode === "write_code"
                ? "Agent (Write Code + Test)"
                : "Agent (Read-Only Inspector)"}
            </span>
          </div>
          {aiRunning ? (
            <button
              type="button"
              className="ide-btn ide-btn-danger"
              style={{ padding: "4px 11px", fontSize: "11px", flexShrink: 0 }}
              onClick={onStopAi}
            >
              ■ Stop
            </button>
          ) : (
            <button
              type="button"
              className="ide-btn ide-btn-blue"
              style={{ padding: "4px 12px", fontSize: "11px", flexShrink: 0 }}
              disabled={Boolean(busyAction) || !aiQuestion.trim() || workspaceState === "FROZEN"}
              onClick={() => onAskAi()}
            >
              Send ↑
            </button>
          )}
        </div>
      </div>
    </div>
  );
}
