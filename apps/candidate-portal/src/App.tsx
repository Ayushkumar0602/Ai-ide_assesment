import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import Editor, { loader } from "@monaco-editor/react";
import * as monaco from "monaco-editor";
import editorWorker from "monaco-editor/esm/vs/editor/editor.worker?worker";
import jsonWorker from "monaco-editor/esm/vs/language/json/json.worker?worker";
import cssWorker from "monaco-editor/esm/vs/language/css/css.worker?worker";
import htmlWorker from "monaco-editor/esm/vs/language/html/html.worker?worker";
import tsWorker from "monaco-editor/esm/vs/language/typescript/ts.worker?worker";
import {
  ApiHttpError,
  PlatformApiClient,
  type AiAgentStepDto,
  type AiHistoryTurn,
  type AiProposedEditDto,
  type AiQuestionResponse,
  type AiStreamChunk,
  type CandidateConclusionSummary,
  type CandidateInvite,
  type DemoBootstrapResponse,
  type HiddenEvaluationResponse,
  type MonitoringPolicy,
  type TestRunOutput,
  type WorkspaceFileContent,
  type WorkspaceFileEntry,
  type WorkspaceLifecycleState,
  type WorkspaceRuntimeInfo,
  type WorkspaceSearchMatch,
  type WorkspaceTestCaseView,
  type WorkspaceTestCasesResponse,
} from "@platform/api-client";
import { TerminalDrawer } from "./TerminalDrawer";

// Bundle Monaco workers locally (no external CDN requests).
(
  self as unknown as {
    MonacoEnvironment?: { getWorker: (moduleId: unknown, label: string) => Worker };
  }
).MonacoEnvironment = {
  getWorker(_moduleId: unknown, label: string) {
    if (label === "json") return new jsonWorker();
    if (label === "css" || label === "scss" || label === "less") return new cssWorker();
    if (label === "html" || label === "handlebars" || label === "razor") return new htmlWorker();
    if (label === "typescript" || label === "javascript") return new tsWorker();
    return new editorWorker();
  },
};
loader.config({ monaco });

const API_BASE = "http://127.0.0.1:8080";
const client = new PlatformApiClient(API_BASE);

export interface CandidateShellProps {
  workspaceId?: string;
  workspaceState?: WorkspaceLifecycleState;
}

interface FileBuffer {
  content: string;
  savedContent: string;
  initialContent: string;
  revision: number;
  sha256: string;
  readonly?: boolean;
}

interface ChatMessage {
  id: string;
  role: "user" | "assistant";
  text: string;
  model?: string;
  totalTokens?: number;
  contextFiles?: string[];
  appliedEdits?: AiProposedEditDto[];
  agentSteps?: AiAgentStepDto[];
}

interface LiveAgentStepItem {
  step: number;
  tool: string;
  target: string;
  summary?: string;
  status: "running" | "done" | "error";
  edit?: AiProposedEditDto | null;
}

interface SubmissionResult {
  submission: {
    submission_id: string;
    content_digest: string;
    final_high_water_mark: number;
  };
  evaluation: {
    passed_tests: number;
    total_tests: number;
    duration_ms: number;
    candidate_visible_summary: string;
  };
}

function languageForPath(path: string | null): string {
  if (!path) return "plaintext";
  if (path.endsWith(".js") || path.endsWith(".mjs") || path.endsWith(".jsx")) return "javascript";
  if (path.endsWith(".ts") || path.endsWith(".tsx")) return "typescript";
  if (path.endsWith(".json")) return "json";
  if (path.endsWith(".md")) return "markdown";
  if (path.endsWith(".html")) return "html";
  if (path.endsWith(".css")) return "css";
  if (path.endsWith(".sql")) return "sql";
  if (path.endsWith(".py")) return "python";
  if (path.endsWith(".cpp") || path.endsWith(".cc") || path.endsWith(".h") || path.endsWith(".hpp")) {
    return "cpp";
  }
  if (path.endsWith(".java")) return "java";
  if (path.endsWith(".sh")) return "shell";
  if (path.endsWith(".xml")) return "xml";
  if (path.endsWith(".yml") || path.endsWith(".yaml")) return "yaml";
  if (path.endsWith(".ini")) return "ini";
  if (path.endsWith(".rs")) return "rust";
  return "plaintext";
}

function FileTypeBadge({ path }: { path: string }) {
  if (path.endsWith(".py")) {
    return (
      <span
        style={{
          fontSize: "9px",
          fontWeight: 800,
          color: "#4ade80",
          fontFamily: "monospace",
          flexShrink: 0,
        }}
      >
        PY
      </span>
    );
  }
  if (path.endsWith(".cpp") || path.endsWith(".cc") || path.endsWith(".h") || path.endsWith(".hpp")) {
    return (
      <span
        style={{
          fontSize: "8.5px",
          fontWeight: 800,
          color: "#60a5fa",
          fontFamily: "monospace",
          flexShrink: 0,
        }}
      >
        C++
      </span>
    );
  }
  if (path.endsWith(".java")) {
    return (
      <span
        style={{
          fontSize: "8.5px",
          fontWeight: 800,
          color: "#fb923c",
          fontFamily: "monospace",
          flexShrink: 0,
        }}
      >
        JAVA
      </span>
    );
  }
  if (path.endsWith(".sh")) {
    return (
      <span
        style={{
          fontSize: "9px",
          fontWeight: 800,
          color: "#a3e635",
          fontFamily: "monospace",
          flexShrink: 0,
        }}
      >
        SH
      </span>
    );
  }
  if (path.endsWith(".sql")) {
    return (
      <span
        style={{
          fontSize: "9px",
          fontWeight: 800,
          color: "#38bdf8",
          fontFamily: "monospace",
          flexShrink: 0,
        }}
      >
        SQL
      </span>
    );
  }
  if (path.endsWith(".js") || path.endsWith(".jsx")) {
    return (
      <span
        style={{
          fontSize: "9.5px",
          fontWeight: 800,
          color: "#f7df1e",
          fontFamily: "monospace",
          flexShrink: 0,
        }}
      >
        JS
      </span>
    );
  }
  if (path.endsWith(".ts") || path.endsWith(".tsx")) {
    return (
      <span
        style={{
          fontSize: "9.5px",
          fontWeight: 800,
          color: "#3178c6",
          fontFamily: "monospace",
          flexShrink: 0,
        }}
      >
        TS
      </span>
    );
  }
  if (path.endsWith(".json")) {
    return (
      <span
        style={{
          fontSize: "10px",
          fontWeight: 800,
          color: "#e2a832",
          fontFamily: "monospace",
          flexShrink: 0,
        }}
      >
        {"{}"}
      </span>
    );
  }
  if (path.endsWith(".md")) {
    return (
      <span
        style={{
          width: "13px",
          height: "13px",
          borderRadius: "50%",
          background: "#388bfd",
          color: "#090b10",
          display: "inline-grid",
          placeItems: "center",
          fontSize: "9px",
          fontWeight: 800,
          flexShrink: 0,
        }}
      >
        i
      </span>
    );
  }
  if (path.endsWith(".css")) {
    return (
      <span style={{ fontSize: "10.5px", fontWeight: 800, color: "#58a6ff", flexShrink: 0 }}>
        #
      </span>
    );
  }
  if (path.endsWith(".html")) {
    return (
      <span style={{ fontSize: "9.5px", fontWeight: 800, color: "#e34c26", flexShrink: 0 }}>
        &lt;&gt;
      </span>
    );
  }
  return <span style={{ fontSize: "10px", color: "#8b949e", flexShrink: 0 }}>•</span>;
}

function fileBasename(path: string): string {
  const parts = path.split("/");
  return parts[parts.length - 1] ?? path;
}

function formatTimer(seconds: number): string {
  const hrs = Math.floor(seconds / 3600);
  const mins = Math.floor((seconds % 3600) / 60);
  const secs = seconds % 60;
  if (hrs > 0) {
    return `${String(hrs).padStart(2, "0")}:${String(mins).padStart(2, "0")}:${String(secs).padStart(2, "0")}`;
  }
  return `${String(mins).padStart(2, "0")}:${String(secs).padStart(2, "0")}`;
}

function renderInlineCode(text: string) {
  const parts = text.split(/(`[^`]+`|\*\*[^*]+\*\*)/g);
  return parts.map((part, idx) => {
    if (part.startsWith("`") && part.endsWith("`")) {
      return <code key={idx}>{part.slice(1, -1)}</code>;
    }
    if (part.startsWith("**") && part.endsWith("**")) {
      return (
        <strong key={idx} style={{ color: "#f0f6fc" }}>
          {part.slice(2, -2)}
        </strong>
      );
    }
    return <span key={idx}>{part}</span>;
  });
}

function DescriptionContent({ markdown }: { markdown: string }) {
  const blocks = markdown.split("\n");
  return (
    <div className="desc-markdown">
      {blocks.map((line, i) => {
        const trimmed = line.trim();
        if (!trimmed) return <div key={i} style={{ height: "5px" }} />;
        if (trimmed.startsWith("# ")) return <h1 key={i}>{renderInlineCode(trimmed.slice(2))}</h1>;
        if (trimmed.startsWith("## ")) return <h2 key={i}>{renderInlineCode(trimmed.slice(3))}</h2>;
        if (trimmed.startsWith("### ")) return <h3 key={i}>{renderInlineCode(trimmed.slice(4))}</h3>;
        if (trimmed.startsWith("- ") || /^\d+\.\s/.test(trimmed)) {
          const isNumbered = /^\d+\.\s/.test(trimmed);
          const prefix = isNumbered ? trimmed.match(/^(\d+\.)/)?.[1] ?? "•" : "•";
          const rest = trimmed.replace(/^(-\s|\d+\.\s)/, "");
          return (
            <div
              key={i}
              style={{
                display: "flex",
                gap: "7px",
                marginBottom: "5px",
                fontSize: "12.5px",
                lineHeight: 1.55,
                color: "#c2cbd6",
              }}
            >
              <span style={{ color: isNumbered ? "#e6edf3" : "#8b949e", fontWeight: 600 }}>
                {prefix}
              </span>
              <span>{renderInlineCode(rest)}</span>
            </div>
          );
        }
        return (
          <p key={i} style={{ margin: "0 0 6px" }}>
            {renderInlineCode(trimmed)}
          </p>
        );
      })}

      {/* Highlighted Expected Response Card */}
      <div
        style={{
          marginTop: "10px",
          padding: "8px 10px",
          borderRadius: "6px",
          background: "#151922",
          border: "1px solid #242a38",
          fontFamily: '"JetBrains Mono", Menlo, monospace',
          fontSize: "11px",
          overflowX: "auto",
        }}
      >
        <span style={{ color: "#e2a832" }}>{"{ "}</span>
        <span style={{ color: "#79c0ff" }}>message</span>
        <span style={{ color: "#e6edf3" }}>: </span>
        <span style={{ color: "#ff9b71" }}>
          &quot;You are not allowed to rate this product without purchasing it&quot;
        </span>
        <span style={{ color: "#e2a832" }}>{" }"}</span>
      </div>
    </div>
  );
}

function AssistantMessageBody({
  text,
  onOpenFile,
}: {
  text: string;
  onOpenFile: (path: string) => void;
}) {
  const segments = text.split(/(```[\s\S]*?```)/g);
  return (
    <div style={{ display: "flex", flexDirection: "column", gap: "8px", fontSize: "12.5px", lineHeight: 1.55 }}>
      {segments.map((seg, i) => {
        if (seg.startsWith("```") && seg.endsWith("```")) {
          const inner = seg.slice(3, -3);
          const firstNl = inner.indexOf("\n");
          const code = firstNl >= 0 ? inner.slice(firstNl + 1).trimEnd() : inner.trim();
          return (
            <div
              key={i}
              style={{
                border: "1px solid #252b38",
                borderRadius: "7px",
                overflow: "hidden",
                background: "#090b10",
              }}
            >
              <div
                style={{
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  padding: "5px 10px",
                  background: "#131720",
                  borderBottom: "1px solid #212633",
                  fontSize: "11px",
                  color: "#8b949e",
                }}
              >
                <span style={{ display: "flex", alignItems: "center", gap: "6px" }}>
                  <FileTypeBadge path="server.js" />
                  <span style={{ color: "#d0d7de", fontWeight: 600 }}>Suggested Code</span>
                </span>
                <div style={{ display: "flex", gap: "6px" }}>
                  <button
                    type="button"
                    onClick={() => onOpenFile("src/server.js")}
                    style={{
                      background: "transparent",
                      border: "1px solid #2c3549",
                      color: "#8b949e",
                      borderRadius: "4px",
                      padding: "1px 7px",
                      fontSize: "10.5px",
                      cursor: "pointer",
                    }}
                  >
                    Open File
                  </button>
                  <button
                    type="button"
                    onClick={() => void navigator.clipboard?.writeText(code)}
                    style={{
                      background: "transparent",
                      border: "1px solid #2c3549",
                      color: "#79c0ff",
                      borderRadius: "4px",
                      padding: "1px 7px",
                      fontSize: "10.5px",
                      cursor: "pointer",
                    }}
                  >
                    Copy
                  </button>
                </div>
              </div>
              <pre
                style={{
                  margin: 0,
                  padding: "10px",
                  overflowX: "auto",
                  fontFamily: '"JetBrains Mono", Menlo, Monaco, Consolas, monospace',
                  fontSize: "11.5px",
                  color: "#b4f1c4",
                }}
              >
                {code}
              </pre>
            </div>
          );
        }
        return (
          <div key={i} className="desc-markdown">
            {seg.split("\n").map((ln, idx) =>
              ln.trim().startsWith("### ") ? (
                <h3 key={idx} style={{ margin: "6px 0 4px", fontSize: "12.5px", color: "#f0f6fc" }}>
                  {renderInlineCode(ln.trim().slice(4))}
                </h3>
              ) : ln.trim() ? (
                <p key={idx} style={{ margin: "0 0 4px", color: "#c9d1d9" }}>
                  {renderInlineCode(ln.trim())}
                </p>
              ) : null,
            )}
          </div>
        );
      })}
    </div>
  );
}

type DragTarget = "left" | "right" | "terminal" | null;

type PortalStage = "login" | "lobby" | "ide" | "completed";

interface PreLoginInviteInfo {
  invite_code: string;
  assessment_title: string;
  duration_minutes: number;
  status: string;
  monitoring_policy: MonitoringPolicy;
}

const DEFAULT_POLICY: MonitoringPolicy = {
  track_tab_switches: true,
  track_copy_paste: true,
  max_tab_switches: 5,
  ai_assistant_enabled: true,
  ai_mode: "read_only",
  terminal_enabled: true,
  preview_enabled: true,
  require_honor_code: true,
  auto_lock_on_tab_limit: true,
  enforce_timer_expiry: true,
};

function resolveAiMode(policy: MonitoringPolicy): "disabled" | "read_only" | "write_code" {
  if (!policy.ai_assistant_enabled || policy.ai_mode === "disabled") return "disabled";
  if (policy.ai_mode === "write_code" || policy.ai_mode === "write-code") return "write_code";
  return "read_only";
}

function computeRemainingSeconds(inv: CandidateInvite | null): number {
  if (!inv) return 3600;
  const total = Math.max(1, inv.duration_minutes || 60) * 60;
  if (!inv.started_at) return total;
  const startedMs = new Date(inv.started_at).getTime();
  if (Number.isNaN(startedMs)) return total;
  const elapsed = Math.floor((Date.now() - startedMs) / 1000);
  return Math.max(0, total - Math.max(0, elapsed));
}

export function CandidateShell(_props: CandidateShellProps) {
  const [stage, setStage] = useState<PortalStage>("login");
  const [inviteCodeInput, setInviteCodeInput] = useState("");
  const [emailInput, setEmailInput] = useState("");
  const [preLoginInfo, setPreLoginInfo] = useState<PreLoginInviteInfo | null>(null);
  const [invite, setInvite] = useState<CandidateInvite | null>(null);
  const [honorCodeAccepted, setHonorCodeAccepted] = useState(false);
  const [monitoringNotice, setMonitoringNotice] = useState<string | null>(null);

  const [workspaceId, setWorkspaceId] = useState<string | null>(null);
  const [token, setToken] = useState<string | null>(null);
  const [workspaceState, setWorkspaceState] = useState<WorkspaceLifecycleState>("REQUESTED");
  const [runtime, setRuntime] = useState<WorkspaceRuntimeInfo | null>(null);
  const [files, setFiles] = useState<WorkspaceFileEntry[]>([]);
  const [openTabs, setOpenTabs] = useState<string[]>([]);
  const [activeFile, setActiveFile] = useState<string | null>(null);
  const [buffers, setBuffers] = useState<Record<string, FileBuffer>>({});
  const [cursorPos, setCursorPos] = useState<{ line: number; col: number }>({ line: 1, col: 1 });

  // Resizable panel dimensions
  const [leftWidth, setLeftWidth] = useState(280);
  const [rightWidth, setRightWidth] = useState(390);
  const [terminalHeight, setTerminalHeight] = useState(215);
  const [dragging, setDragging] = useState<DragTarget>(null);
  const dragStartRef = useRef<{ x: number; y: number; initial: number }>({
    x: 0,
    y: 0,
    initial: 0,
  });

  const [leftTab, setLeftTab] = useState<"description" | "files" | "search" | "changes">(
    "description",
  );
  const [sidebarOpen, setSidebarOpen] = useState(true);
  const [collapsedDirs, setCollapsedDirs] = useState<Record<string, boolean>>({});
  const [rightTab, setRightTab] = useState<"ai" | "preview" | "tests">("ai");
  const [terminalOpen, setTerminalOpen] = useState(false);
  const [runMenuOpen, setRunMenuOpen] = useState(false);
  const [contextPickerOpen, setContextPickerOpen] = useState(false);
  const [topSearch, setTopSearch] = useState("");
  const [contentSearchQuery, setContentSearchQuery] = useState("");

  const [secondsLeft, setSecondsLeft] = useState(3600);
  const [loading, setLoading] = useState(false);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saveNotice, setSaveNotice] = useState<string | null>(null);

  const [testCases, setTestCases] = useState<WorkspaceTestCaseView[]>([]);
  const [selectedCaseId, setSelectedCaseId] = useState<string | null>(null);
  const [hiddenTestCount, setHiddenTestCount] = useState(10);
  const [lastRunOutput, setLastRunOutput] = useState<TestRunOutput | null>(null);
  const [previewKey, setPreviewKey] = useState(0);

  const [aiQuestion, setAiQuestion] = useState("");
  const [contextFiles, setContextFiles] = useState<string[]>(["src/server.js"]);
  const [chatMessages, setChatMessages] = useState<ChatMessage[]>([
    {
      id: "starter-task",
      role: "assistant",
      text: "### Your Task\nFocus on fixing the bugs across **Frontend (`public/app.js`)**, **Backend (`src/server.js`)**, and **Database (`src/db.js`)**. Ask questions or attach `@file` context below—I inspect your workspace and guide you in read-only mode.",
    },
  ]);
  const [aiRunning, setAiRunning] = useState(false);
  const [aiLiveStatus, setAiLiveStatus] = useState<string | null>(null);
  const [aiLiveSteps, setAiLiveSteps] = useState<LiveAgentStepItem[]>([]);
  const [revertedEditKeys, setRevertedEditKeys] = useState<Record<string, boolean>>({});
  const [expandedDiffKey, setExpandedDiffKey] = useState<string | null>(null);
  const [conclusion, setConclusion] = useState<CandidateConclusionSummary | null>(null);
  const aiSocketRef = useRef<WebSocket | null>(null);
  const aiChatEndRef = useRef<HTMLDivElement | null>(null);

  const [submission, setSubmission] = useState<SubmissionResult | null>(null);
  const [hiddenCheck, setHiddenCheck] = useState<HiddenEvaluationResponse["evaluation"] | null>(
    null,
  );
  const [remoteSearchMatches, setRemoteSearchMatches] = useState<WorkspaceSearchMatch[]>([]);
  const buffersRef = useRef(buffers);
  buffersRef.current = buffers;
  const lastBlurAtRef = useRef<number>(0);
  const autoSaveTimersRef = useRef<Record<string, ReturnType<typeof setTimeout>>>({});
  const tokenRef = useRef<string | null>(token);
  tokenRef.current = token;
  const workspaceIdRef = useRef<string | null>(workspaceId);
  workspaceIdRef.current = workspaceId;

  const policy = invite?.monitoring_policy ?? DEFAULT_POLICY;

  useEffect(() => {
    if (stage !== "ide") return;
    if (invite?.started_at) {
      setSecondsLeft(computeRemainingSeconds(invite));
      const timer = setInterval(() => {
        setSecondsLeft(computeRemainingSeconds(invite));
      }, 1000);
      return () => clearInterval(timer);
    }
    const timer = setInterval(() => {
      setSecondsLeft((prev) => (prev > 0 ? prev - 1 : 0));
    }, 1000);
    return () => clearInterval(timer);
  }, [stage, invite]);

  // Monitoring & Proctoring Hooks while test IDE session is active
  const sendMonitoringEvent = useCallback(
    async (eventType: string, detail: string) => {
      if (!invite || !token) return;
      try {
        await client.request(`/v1/candidate/invites/${invite.invite_id}/event`, {
          method: "POST",
          token,
          body: JSON.stringify({ event_type: eventType, detail }),
        });
      } catch {
        // non-blocking monitoring telemetry
      }
    },
    [invite, token],
  );

  useEffect(() => {
    if (!policy.ai_assistant_enabled && rightTab === "ai") setRightTab("tests");
    if (!policy.preview_enabled && rightTab === "preview") setRightTab("tests");
    if (!policy.terminal_enabled && terminalOpen) setTerminalOpen(false);
  }, [policy.ai_assistant_enabled, policy.preview_enabled, policy.terminal_enabled, rightTab, terminalOpen]);

  useEffect(() => {
    if (stage !== "ide" || !invite || !token) return;

    const handleVisibility = () => {
      if (document.hidden && policy.track_tab_switches) {
        const now = Date.now();
        if (now - lastBlurAtRef.current < 2000) return;
        lastBlurAtRef.current = now;
        void sendMonitoringEvent("tab_blur", "Candidate switched away from assessment tab");
        setMonitoringNotice("Tab switch detected and logged to session monitoring.");
        setTimeout(() => setMonitoringNotice(null), 4000);
      }
    };

    const handlePaste = (ev: ClipboardEvent) => {
      if (policy.track_copy_paste) {
        const len = ev.clipboardData?.getData("text")?.length ?? 0;
        if (len > 0) {
          void sendMonitoringEvent("paste", `Pasted ${len} characters into assessment IDE`);
        }
      }
    };

    document.addEventListener("visibilitychange", handleVisibility);
    window.addEventListener("paste", handlePaste);
    const hb = setInterval(() => {
      void sendMonitoringEvent("heartbeat", "Candidate session active");
    }, 15000);

    return () => {
      document.removeEventListener("visibilitychange", handleVisibility);
      window.removeEventListener("paste", handlePaste);
      clearInterval(hb);
    };
  }, [stage, invite, token, policy.track_tab_switches, policy.track_copy_paste, sendMonitoringEvent]);

  // Global pointer drag resize listeners
  useEffect(() => {
    if (!dragging) return;
    const onMove = (e: MouseEvent) => {
      const { x, y, initial } = dragStartRef.current;
      if (dragging === "left") {
        setLeftWidth(Math.max(200, Math.min(540, initial + (e.clientX - x))));
      } else if (dragging === "right") {
        setRightWidth(Math.max(260, Math.min(680, initial - (e.clientX - x))));
      } else if (dragging === "terminal") {
        setTerminalHeight(Math.max(120, Math.min(520, initial - (e.clientY - y))));
      }
    };
    const onUp = () => setDragging(null);
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
    return () => {
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
  }, [dragging]);

  const openOrFocusFile = useCallback(
    async (relPath: string, wsIdOverride?: string, tokenOverride?: string) => {
      const ws = wsIdOverride ?? workspaceId;
      const tok = tokenOverride ?? token;
      if (!ws || !tok) return;

      setOpenTabs((prev) => (prev.includes(relPath) ? prev : [...prev, relPath]));
      setActiveFile(relPath);

      if (buffersRef.current[relPath]) return;
      try {
        const fileRes = await client.request<WorkspaceFileContent>(
          `/v1/workspaces/${ws}/files/read?path=${encodeURIComponent(relPath)}`,
          { token: tok },
        );
        setBuffers((prev) => ({
          ...prev,
          [relPath]: {
            content: fileRes.content,
            savedContent: fileRes.content,
            initialContent: fileRes.content,
            revision: fileRes.revision,
            sha256: fileRes.sha256,
            readonly: fileRes.readonly,
          },
        }));
      } catch (e) {
        setError((e as Error).message);
      }
    },
    [token, workspaceId],
  );

  const loadWorkspaceData = useCallback(async (wsId: string, bearer: string) => {
    setLoading(true);
    setError(null);
    try {
      const [wsRes, fileList, tcRes] = await Promise.all([
        client.request<{
          workspace: { state: WorkspaceLifecycleState };
          runtime: WorkspaceRuntimeInfo;
        }>(`/v1/workspaces/${wsId}`, { token: bearer }),
        client.request<WorkspaceFileEntry[]>(`/v1/workspaces/${wsId}/files`, { token: bearer }),
        client.request<WorkspaceTestCasesResponse>(`/v1/workspaces/${wsId}/test-cases`, {
          token: bearer,
        }),
      ]);
      setWorkspaceId(wsId);
      setToken(bearer);
      setWorkspaceState(wsRes.workspace.state === "REQUESTED" ? "ACTIVE" : wsRes.workspace.state);
      setRuntime(wsRes.runtime);
      setFiles(fileList);
      setTestCases(tcRes.public_cases);
      setSelectedCaseId(tcRes.public_cases[0]?.id ?? null);
      setHiddenTestCount(tcRes.hidden_test_count);
      sessionStorage.setItem("candidate_ws", JSON.stringify({ wsId, bearer }));

      const preloadPaths = fileList.slice(0, 25).map((f) => f.relative_path);
      const firstMutableSource = fileList.find(
        (f) => !f.readonly && !f.relative_path.endsWith(".md") && !f.relative_path.endsWith(".json"),
      )?.relative_path;
      const preferredTabs = [
        "README.md",
        "src/server.js",
        "src/db.js",
        "db/schema.sql",
        "public/app.js",
        "server.js",
        "test/public.test.js",
        firstMutableSource ?? "",
      ].filter((p) => p && fileList.some((f) => f.relative_path === p));
      const initialTabs = Array.from(
        new Set(
          preferredTabs.length > 0
            ? preferredTabs
            : fileList.slice(0, 4).map((f) => f.relative_path),
        ),
      );
      setOpenTabs(initialTabs);

      await Promise.allSettled(
        preloadPaths.map(async (p) => {
          const fileRes = await client.request<WorkspaceFileContent>(
            `/v1/workspaces/${wsId}/files/read?path=${encodeURIComponent(p)}`,
            { token: bearer },
          );
          setBuffers((prev) => ({
            ...prev,
            [p]: {
              content: fileRes.content,
              savedContent: fileRes.content,
              initialContent: fileRes.content,
              revision: fileRes.revision,
              sha256: fileRes.sha256,
              readonly: fileRes.readonly,
            },
          }));
        }),
      );

      const primary = initialTabs.includes("src/server.js")
        ? "src/server.js"
        : firstMutableSource && initialTabs.includes(firstMutableSource)
          ? firstMutableSource
          : initialTabs.includes("server.js")
            ? "server.js"
            : (initialTabs[0] ?? null);
      setActiveFile(primary);

      const defaultCtx = fileList.some((f) => f.relative_path === "src/server.js")
        ? ["src/server.js", "src/db.js"]
        : [primary ?? "README.md"];
      setContextFiles(defaultCtx);

      const starterMsg: ChatMessage = fileList.some((f) => f.relative_path === "src/db.js")
        ? {
            id: "starter-task",
            role: "assistant",
            text: "### Your Task\nFocus on fixing the **ShopSphere Full-Stack Storefront, API & Database** bugs:\n1. Inspect `src/server.js` (`GET /api/health` and verified-purchaser validation in `POST /api/products/:id/reviews`).\n2. Inspect `src/db.js` (`listProducts` filters & atomic `createOrder` stock + `SAVE20` coupon discount).\n3. Inspect `public/app.js` (5-star rating bar).\n\nWould you like help pinpointing any specific route handler or query?",
          }
        : {
            id: "starter-task",
            role: "assistant",
            text: "### Your Task\nInspect the failing endpoints and public tests in your workspace. Attach any `@file` below to ask questions or request fix snippets.",
          };

      let restoredTurns: ChatMessage[] = [];
      try {
        const hist = await client.request<AiHistoryTurn[]>(
          `/v1/workspaces/${wsId}/ai/history`,
          { token: bearer },
        );
        if (Array.isArray(hist) && hist.length > 0) {
          restoredTurns = hist.flatMap((turn) => [
            {
              id: `hist-u-${turn.audit_id}`,
              role: "user" as const,
              text: turn.question,
            },
            {
              id: `hist-a-${turn.audit_id}`,
              role: "assistant" as const,
              text: turn.answer,
              model: turn.model,
              totalTokens: turn.total_tokens,
              appliedEdits: turn.proposed_edits ?? [],
              agentSteps: turn.agent_steps ?? [],
            },
          ]);
        }
      } catch {
        // History is optional for stateless/demo sessions.
      }
      setChatMessages([starterMsg, ...restoredTurns]);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    const params = new URLSearchParams(window.location.search);
    const qInvite = params.get("invite");
    const qEmail = params.get("email");
    const qPracticeAttemptId = params.get("practice_attempt_id");
    const qReturnUrl = params.get("return_url");
    if (qPracticeAttemptId || qReturnUrl) {
      sessionStorage.setItem(
        "practice_context",
        JSON.stringify({
          attemptId: qPracticeAttemptId ?? "",
          returnUrl: qReturnUrl ?? "http://127.0.0.1:5175",
        }),
      );
    }

    const savedConclusion = sessionStorage.getItem("candidate_conclusion");
    if (savedConclusion) {
      try {
        const parsedConc = JSON.parse(savedConclusion) as CandidateConclusionSummary;
        const matchesQuery =
          !qInvite ||
          parsedConc.invite_code.toUpperCase() === qInvite.trim().toUpperCase();
        if (matchesQuery) {
          setConclusion(parsedConc);
          setStage("completed");
          if (parsedConc.candidate_email && parsedConc.invite_code) {
            void client
              .request<{ conclusion: CandidateConclusionSummary }>(
                "/v1/candidate/conclusion",
                {
                  method: "POST",
                  body: JSON.stringify({
                    invite_code: parsedConc.invite_code,
                    email: parsedConc.candidate_email,
                  }),
                },
              )
              .then((fresh) => {
                setConclusion(fresh.conclusion);
                sessionStorage.setItem(
                  "candidate_conclusion",
                  JSON.stringify(fresh.conclusion),
                );
              })
              .catch(() => {
                // Keep cached conclusion snapshot if invite was reset or unavailable.
              });
          }
          return;
        }
      } catch {
        sessionStorage.removeItem("candidate_conclusion");
      }
    }

    const saved = sessionStorage.getItem("candidate_session");
    if (saved) {
      try {
        const parsed = JSON.parse(saved) as {
          bearer_token: string;
          invite: CandidateInvite;
        };
        const matchesQuery =
          !qInvite ||
          parsed.invite.invite_code.toUpperCase() === qInvite.trim().toUpperCase();
        if (
          matchesQuery &&
          (parsed.invite.status === "SUBMITTED" || parsed.invite.status === "LOCKED")
        ) {
          sessionStorage.removeItem("candidate_session");
          sessionStorage.removeItem("candidate_ws");
        } else if (matchesQuery && parsed.invite.workspace_id) {
          setInvite(parsed.invite);
          setSecondsLeft(computeRemainingSeconds(parsed.invite));
          setStage(parsed.invite.status === "STARTED" ? "ide" : "lobby");
          void loadWorkspaceData(parsed.invite.workspace_id, parsed.bearer_token).catch(() => {
            sessionStorage.removeItem("candidate_session");
            setStage("login");
          });
          return;
        }
      } catch {
        sessionStorage.removeItem("candidate_session");
      }
    }

    if (qInvite && qEmail) {
      setInviteCodeInput(qInvite.toUpperCase());
      setEmailInput(qEmail);
      setLoading(true);
      void client
        .request<{
          bearer_token: string;
          invite: CandidateInvite;
          runtime: WorkspaceRuntimeInfo;
        }>("/v1/candidate/login", {
          method: "POST",
          body: JSON.stringify({
            invite_code: qInvite.trim().toUpperCase(),
            email: qEmail.trim(),
          }),
        })
        .then(async (res) => {
          sessionStorage.removeItem("candidate_conclusion");
          setConclusion(null);
          setInvite(res.invite);
          setSecondsLeft(computeRemainingSeconds(res.invite));
          sessionStorage.setItem(
            "candidate_session",
            JSON.stringify({ bearer_token: res.bearer_token, invite: res.invite }),
          );
          if (res.invite.workspace_id) {
            await loadWorkspaceData(res.invite.workspace_id, res.bearer_token);
          }
          setStage(res.invite.status === "STARTED" || !res.invite.monitoring_policy.require_honor_code ? "ide" : "lobby");
        })
        .catch((e) => {
          const msg = (e as Error).message;
          setError(msg);
          setLoading(false);
        });
      return;
    }

    if (qInvite) {
      setInviteCodeInput(qInvite.toUpperCase());
      void client
        .request<PreLoginInviteInfo>(
          `/v1/candidate/invite-info?invite=${encodeURIComponent(qInvite)}`,
        )
        .then(setPreLoginInfo)
        .catch((e) => setError((e as Error).message));
      return;
    }

    const qWs = params.get("workspace_id");
    const qTok = params.get("token");
    if (qWs && qTok) {
      setStage("ide");
      void loadWorkspaceData(qWs, qTok);
    }
  }, [loadWorkspaceData]);

  const handleCandidateLogin = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!inviteCodeInput.trim() || !emailInput.trim()) {
      setError("Enter both your Invite Code and invited Email address.");
      return;
    }
    setLoading(true);
    setError(null);
    setSubmission(null);
    setHiddenCheck(null);
    setBuffers({});
    try {
      const res = await client.request<{
        bearer_token: string;
        invite: CandidateInvite;
        runtime: WorkspaceRuntimeInfo;
      }>("/v1/candidate/login", {
        method: "POST",
        body: JSON.stringify({
          invite_code: inviteCodeInput.trim().toUpperCase(),
          email: emailInput.trim(),
        }),
      });
      sessionStorage.removeItem("candidate_conclusion");
      setConclusion(null);
      setInvite(res.invite);
      setSecondsLeft(computeRemainingSeconds(res.invite));
      sessionStorage.setItem(
        "candidate_session",
        JSON.stringify({ bearer_token: res.bearer_token, invite: res.invite }),
      );
      if (res.invite.workspace_id) {
        await loadWorkspaceData(res.invite.workspace_id, res.bearer_token);
      }
      setStage(res.invite.status === "STARTED" ? "ide" : "lobby");
    } catch (err) {
      if (
        err instanceof ApiHttpError &&
        (err.code === "ASSESSMENT_SUBMITTED" || err.code === "ASSESSMENT_LOCKED") &&
        err.details?.conclusion
      ) {
        const conc = err.details.conclusion as CandidateConclusionSummary;
        sessionStorage.removeItem("candidate_session");
        sessionStorage.removeItem("candidate_ws");
        sessionStorage.setItem("candidate_conclusion", JSON.stringify(conc));
        setConclusion(conc);
        setStage("completed");
        setLoading(false);
        return;
      }
      setError((err as Error).message);
      setLoading(false);
    }
  };

  const handleStartTestSession = async () => {
    if (!invite || !token) return;
    if (policy.require_honor_code && !honorCodeAccepted) {
      setError("Please accept the assessment honor code before starting.");
      return;
    }
    setLoading(true);
    setError(null);
    try {
      const updated = await client.request<CandidateInvite>(
        `/v1/candidate/invites/${invite.invite_id}/start`,
        { method: "POST", token },
      );
      setInvite(updated);
      setSecondsLeft(computeRemainingSeconds(updated));
      sessionStorage.setItem(
        "candidate_session",
        JSON.stringify({ bearer_token: token, invite: updated }),
      );
      setStage("ide");
    } catch (err) {
      setError((err as Error).message);
    } finally {
      setLoading(false);
    }
  };

  const startDemoAssessment = async (
    templateId: "shopsphere-fullstack-sqlite" | "node-todo-debug" = "shopsphere-fullstack-sqlite",
  ) => {
    setLoading(true);
    setError(null);
    setSubmission(null);
    setBuffers({});
    try {
      const demo = await client.request<DemoBootstrapResponse>("/v1/demo/bootstrap", {
        method: "POST",
        body: JSON.stringify({
          template_id: templateId,
          candidate_email: emailInput.trim() || "candidate@demo.dev",
          candidate_name: "Demo Candidate",
        }),
      });
      await loadWorkspaceData(demo.workspace_id, demo.bearer_token);
      setStage("ide");
    } catch (e) {
      setError((e as Error).message);
      setLoading(false);
    }
  };

  const handleResetWorkspaceCode = async () => {
    if (!workspaceId || !token) return;
    if (!window.confirm("Reset all editable code files back to the original starter snapshot?")) {
      return;
    }
    setRunMenuOpen(false);
    setBusyAction("Resetting workspace code...");
    setError(null);
    try {
      await client.request<WorkspaceRuntimeInfo>(
        `/v1/workspaces/${workspaceId}/reset-code`,
        { method: "POST", token },
      );
      setBuffers({});
      await loadWorkspaceData(workspaceId, token);
      setSaveNotice("Code reset to starter");
      setTimeout(() => setSaveNotice(null), 2000);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusyAction(null);
    }
  };

  const handleSignOut = () => {
    sessionStorage.removeItem("candidate_session");
    sessionStorage.removeItem("candidate_ws");
    setTerminalOpen(false);
    setInvite(null);
    setToken(null);
    setWorkspaceId(null);
    setRuntime(null);
    setBuffers({});
    setStage("login");
  };

  const saveFileBuffer = useCallback(
    async (relPath: string) => {
      if (!workspaceId || !token) return;
      const buf = buffersRef.current[relPath];
      if (!buf || buf.content === buf.savedContent) return;

      const updated = await client.request<WorkspaceFileContent>(
        `/v1/workspaces/${workspaceId}/files/write`,
        {
          method: "PUT",
          token,
          body: JSON.stringify({
            relative_path: relPath,
            content: buf.content,
            expected_revision: buf.revision,
          }),
        },
      );
      setBuffers((prev) => ({
        ...prev,
        [relPath]: {
          content: prev[relPath]?.content ?? updated.content,
          savedContent: updated.content,
          initialContent: prev[relPath]?.initialContent ?? updated.content,
          revision: updated.revision,
          sha256: updated.sha256,
          readonly: prev[relPath]?.readonly ?? updated.readonly,
        },
      }));
      setFiles((prev) =>
        prev.map((f) =>
          f.relative_path === relPath
            ? { ...f, revision: updated.revision, sha256: updated.sha256 }
            : f,
        ),
      );
      setSaveNotice("Saved");
      setTimeout(() => setSaveNotice(null), 1400);
    },
    [token, workspaceId],
  );

  const scheduleAutoSave = useCallback(
    (relPath: string) => {
      const existingTimer = autoSaveTimersRef.current[relPath];
      if (existingTimer) clearTimeout(existingTimer);
      setSaveNotice("Saving...");
      autoSaveTimersRef.current[relPath] = setTimeout(() => {
        void saveFileBuffer(relPath).catch((e) => setError((e as Error).message));
      }, 700);
    },
    [saveFileBuffer],
  );

  // Flush dirty buffers reliably on tab refresh or navigation away
  useEffect(() => {
    const flushKeepalive = () => {
      const ws = workspaceIdRef.current;
      const tok = tokenRef.current;
      if (!ws || !tok) return;
      for (const [relPath, buf] of Object.entries(buffersRef.current)) {
        if (buf.content !== buf.savedContent && !buf.readonly) {
          void fetch(`${API_BASE}/v1/workspaces/${ws}/files/write`, {
            method: "PUT",
            keepalive: true,
            headers: {
              "Content-Type": "application/json",
              Authorization: `Bearer ${tok}`,
            },
            body: JSON.stringify({
              relative_path: relPath,
              content: buf.content,
              expected_revision: buf.revision,
            }),
          });
        }
      }
    };
    window.addEventListener("pagehide", flushKeepalive);
    window.addEventListener("beforeunload", flushKeepalive);
    return () => {
      window.removeEventListener("pagehide", flushKeepalive);
      window.removeEventListener("beforeunload", flushKeepalive);
    };
  }, []);

  // Backend workspace search for large repositories
  useEffect(() => {
    const q = contentSearchQuery.trim();
    if (!q || !workspaceId || !token || leftTab !== "search") {
      setRemoteSearchMatches([]);
      return;
    }
    const timer = setTimeout(() => {
      void client
        .request<WorkspaceSearchMatch[]>(
          `/v1/workspaces/${workspaceId}/search?q=${encodeURIComponent(q)}`,
          { token },
        )
        .then(setRemoteSearchMatches)
        .catch(() => {});
    }, 250);
    return () => clearTimeout(timer);
  }, [contentSearchQuery, leftTab, token, workspaceId]);

  const flushAllDirtyFiles = useCallback(async () => {
    const entries = Object.entries(buffersRef.current);
    for (const [path, buf] of entries) {
      if (buf.content !== buf.savedContent) {
        await saveFileBuffer(path);
      }
    }
  }, [saveFileBuffer]);

  useEffect(() => {
    const handleKeyDown = (ev: KeyboardEvent) => {
      if ((ev.metaKey || ev.ctrlKey) && ev.key.toLowerCase() === "s") {
        ev.preventDefault();
        if (activeFile) {
          void saveFileBuffer(activeFile).catch((e) => setError((e as Error).message));
        }
      }
    };
    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [activeFile, saveFileBuffer]);

  const handleRunTests = async () => {
    if (!workspaceId || !token) return;
    setBusyAction("Running tests...");
    setError(null);
    try {
      await flushAllDirtyFiles();
      const out = await client.request<TestRunOutput>(`/v1/workspaces/${workspaceId}/run-tests`, {
        method: "POST",
        token,
      });
      setLastRunOutput(out);
      if (out.cases) {
        setTestCases(out.cases);
        setSelectedCaseId((prev) => prev ?? out.cases?.[0]?.id ?? null);
      }
      setRightTab("tests");
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusyAction(null);
    }
  };

  const handleStartPreview = async () => {
    if (!workspaceId || !token) return;
    setRunMenuOpen(false);
    setBusyAction("Starting app...");
    setError(null);
    try {
      await flushAllDirtyFiles();
      const rt = await client.request<WorkspaceRuntimeInfo>(
        `/v1/workspaces/${workspaceId}/preview/start`,
        { method: "POST", token },
      );
      setRuntime(rt);
      setPreviewKey((k) => k + 1);
      setRightTab("preview");
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusyAction(null);
    }
  };

  const handleStopPreview = async () => {
    if (!workspaceId || !token) return;
    setRunMenuOpen(false);
    setBusyAction("Stopping app...");
    try {
      const rt = await client.request<WorkspaceRuntimeInfo>(
        `/v1/workspaces/${workspaceId}/preview/stop`,
        { method: "POST", token },
      );
      setRuntime(rt);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusyAction(null);
    }
  };

  const handleRestartPreview = async () => {
    if (!workspaceId || !token) return;
    setRunMenuOpen(false);
    setBusyAction("Restarting app...");
    setError(null);
    try {
      await flushAllDirtyFiles();
      await client.request<WorkspaceRuntimeInfo>(
        `/v1/workspaces/${workspaceId}/preview/stop`,
        { method: "POST", token },
      );
      const rt = await client.request<WorkspaceRuntimeInfo>(
        `/v1/workspaces/${workspaceId}/preview/start`,
        { method: "POST", token },
      );
      setRuntime(rt);
      setPreviewKey((k) => k + 1);
      setRightTab("preview");
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusyAction(null);
    }
  };

  const syncEditedFilesFromServer = async (edits?: AiProposedEditDto[]) => {
    if (!workspaceId || !token || !edits || edits.length === 0) return;
    const appliedPaths = edits.filter((ed) => ed.applied).map((ed) => ed.relative_path);
    if (appliedPaths.length === 0) return;
    await Promise.allSettled(
      appliedPaths.map(async (relPath) => {
        const reloaded = await client.request<WorkspaceFileContent>(
          `/v1/workspaces/${workspaceId}/files/read?path=${encodeURIComponent(relPath)}`,
          { token },
        );
        setBuffers((prev) => ({
          ...prev,
          [relPath]: {
            content: reloaded.content,
            savedContent: reloaded.content,
            initialContent: prev[relPath]?.initialContent ?? reloaded.content,
            revision: reloaded.revision,
            sha256: reloaded.sha256,
            readonly: reloaded.readonly,
          },
        }));
      }),
    );
  };

  const handleRevertAiEdit = async (msgId: string, edit: AiProposedEditDto) => {
    if (!workspaceId || !token || typeof edit.previous_content !== "string") return;
    const key = `${msgId}:${edit.relative_path}`;
    setBusyAction(`Reverting ${edit.relative_path}...`);
    setError(null);
    try {
      const restored = await client.request<WorkspaceFileContent>(
        `/v1/workspaces/${workspaceId}/files/write`,
        {
          method: "PUT",
          token,
          body: JSON.stringify({
            relative_path: edit.relative_path,
            content: edit.previous_content,
          }),
        },
      );
      setBuffers((prev) => ({
        ...prev,
        [edit.relative_path]: {
          content: restored.content,
          savedContent: restored.content,
          initialContent: prev[edit.relative_path]?.initialContent ?? restored.content,
          revision: restored.revision,
          sha256: restored.sha256,
          readonly: restored.readonly,
        },
      }));
      setRevertedEditKeys((prev) => ({ ...prev, [key]: true }));
      setSaveNotice(`Reverted ${fileBasename(edit.relative_path)}`);
      setTimeout(() => setSaveNotice(null), 2000);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusyAction(null);
    }
  };

  const handleRevertAllTurnEdits = async (msgId: string, edits: AiProposedEditDto[]) => {
    const revertible = edits.filter(
      (ed) =>
        ed.applied &&
        typeof ed.previous_content === "string" &&
        !revertedEditKeys[`${msgId}:${ed.relative_path}`],
    );
    for (const ed of revertible) {
      await handleRevertAiEdit(msgId, ed);
    }
  };

  const handleStopAi = () => {
    if (aiSocketRef.current) {
      aiSocketRef.current.close();
      aiSocketRef.current = null;
    }
    setAiRunning(false);
    setAiLiveStatus(null);
    setBusyAction(null);
  };

  const handleAskAi = async (promptOverride?: string) => {
    if (!workspaceId || !token || aiRunning) return;
    const questionText = (promptOverride ?? aiQuestion).trim();
    if (!questionText) return;

    setContextPickerOpen(false);
    await flushAllDirtyFiles();
    const userMsg: ChatMessage = {
      id: `u-${Date.now()}`,
      role: "user",
      text: questionText,
      contextFiles: [...contextFiles],
    };
    setChatMessages((prev) => [...prev, userMsg]);
    if (!promptOverride) setAiQuestion("");
    setRightTab("ai");
    setAiRunning(true);
    setAiLiveStatus("Connecting to autonomous agent...");
    setAiLiveSteps([]);
    setError(null);

    const runHttpFallback = async () => {
      const res = await client.request<AiQuestionResponse>(`/v1/workspaces/${workspaceId}/ai`, {
        method: "POST",
        token,
        body: JSON.stringify({
          question: questionText,
          active_file: activeFile,
          context_files: contextFiles,
        }),
      });
      await syncEditedFilesFromServer(res.proposed_edits);
      setChatMessages((prev) => [
        ...prev,
        {
          id: `a-${Date.now()}`,
          role: "assistant",
          text: res.answer,
          model: res.model,
          totalTokens: res.total_tokens,
          appliedEdits: res.proposed_edits,
          agentSteps: res.agent_steps,
        },
      ]);
    };

    try {
      const wsBase = API_BASE.replace(/^http/, "ws");
      await new Promise<void>((resolve, reject) => {
        let receivedAnyFrame = false;
        let finished = false;
        const ws = new WebSocket(`${wsBase}/v1/workspaces/${workspaceId}/ai/ws`);
        aiSocketRef.current = ws;

        ws.onopen = () => {
          setAiLiveStatus("Starting Gemini agent loop...");
          ws.send(
            JSON.stringify({
              type: "ask",
              token,
              question: questionText,
              active_file: activeFile,
              context_files: contextFiles,
            }),
          );
        };

        ws.onmessage = (event) => {
          receivedAnyFrame = true;
          try {
            const chunk = JSON.parse(String(event.data)) as AiStreamChunk;
            if (chunk.type === "status") {
              setAiLiveStatus(chunk.message);
            } else if (chunk.type === "tool_start") {
              setAiLiveSteps((prev) => [
                ...prev,
                {
                  step: chunk.step,
                  tool: chunk.tool,
                  target: chunk.target,
                  status: "running",
                },
              ]);
            } else if (chunk.type === "tool_result") {
              setAiLiveSteps((prev) =>
                prev.map((st) =>
                  st.step === chunk.step
                    ? {
                        ...st,
                        summary: chunk.summary,
                        status: chunk.ok ? "done" : "error",
                        edit: chunk.edit ?? null,
                      }
                    : st,
                ),
              );
              if (chunk.edit?.applied) {
                void syncEditedFilesFromServer([chunk.edit]);
              }
            } else if (chunk.type === "done") {
              finished = true;
              const res = chunk.response;
              void syncEditedFilesFromServer(res.proposed_edits).finally(() => {
                setChatMessages((prev) => [
                  ...prev,
                  {
                    id: `a-${Date.now()}`,
                    role: "assistant",
                    text: res.answer,
                    model: res.model,
                    totalTokens: res.total_tokens,
                    appliedEdits: res.proposed_edits,
                    agentSteps: res.agent_steps,
                  },
                ]);
                ws.close();
                resolve();
              });
            } else if (chunk.type === "error") {
              finished = true;
              ws.close();
              reject(new Error(chunk.message));
            }
          } catch {
            // Ignore malformed chunk frame.
          }
        };

        ws.onerror = () => {
          if (!receivedAnyFrame && !finished) {
            runHttpFallback().then(resolve).catch(reject);
          } else if (!finished) {
            reject(new Error("WebSocket connection dropped while streaming AI response"));
          }
        };

        ws.onclose = () => {
          if (aiSocketRef.current === ws) {
            aiSocketRef.current = null;
          }
          if (!finished) resolve();
        };
      });
    } catch (e) {
      setError((e as Error).message);
    } finally {
      aiSocketRef.current = null;
      setAiRunning(false);
      setAiLiveStatus(null);
      setAiLiveSteps([]);
      setTimeout(() => aiChatEndRef.current?.scrollIntoView({ behavior: "smooth" }), 50);
    }
  };

  const handleCheckHiddenTests = async () => {
    if (!workspaceId || !token) return;
    setBusyAction("Running hidden test cases...");
    setError(null);
    try {
      await flushAllDirtyFiles();
      const res = await client.request<HiddenEvaluationResponse>(
        `/v1/workspaces/${workspaceId}/evaluate`,
        { method: "POST", token },
      );
      setHiddenCheck(res.evaluation);
      setRightTab("tests");
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusyAction(null);
    }
  };

  const handleFinalSubmit = async () => {
    if (!workspaceId || !token) return;
    if (
      !window.confirm(
        "Finish Test will permanently submit your code, close your IDE window, and lock re-entry. Continue?",
      )
    ) {
      return;
    }
    setBusyAction("Closing & evaluating final submission...");
    setError(null);
    try {
      await flushAllDirtyFiles();
      setTerminalOpen(false);
      const res = await client.request<
        SubmissionResult & { conclusion?: CandidateConclusionSummary }
      >(`/v1/workspaces/${workspaceId}/finalize`, {
        method: "POST",
        token,
        headers: { "Idempotency-Key": `submit-${workspaceId}-${Date.now()}` },
      });
      const conc: CandidateConclusionSummary = res.conclusion ?? {
        invite_id: invite?.invite_id ?? "",
        invite_code: invite?.invite_code ?? "DEMO",
        assessment_title:
          invite?.assessment_title ?? runtime?.assessment_title ?? "Coding Assessment",
        candidate_name: invite?.candidate_name ?? "Candidate",
        candidate_email: invite?.candidate_email ?? emailInput.trim(),
        status: "SUBMITTED",
        started_at: invite?.started_at ?? null,
        submitted_at: new Date().toISOString(),
        duration_minutes: invite?.duration_minutes ?? 90,
        submission_score: `${res.evaluation.passed_tests}/${res.evaluation.total_tests}`,
        last_test_passed: res.evaluation.passed_tests,
        last_test_total: res.evaluation.total_tests,
        tab_switch_count: invite?.tab_switch_count ?? 0,
        paste_event_count: invite?.paste_event_count ?? 0,
        ai_turns_count: chatMessages.filter((m) => m.role === "user").length,
        total_ai_tokens: chatMessages.reduce((acc, m) => acc + (m.totalTokens ?? 0), 0),
        last_submission_summary: res.evaluation.candidate_visible_summary,
      };
      sessionStorage.removeItem("candidate_session");
      sessionStorage.removeItem("candidate_ws");
      sessionStorage.setItem("candidate_conclusion", JSON.stringify(conc));
      setConclusion(conc);
      setSubmission(res);
      setWorkspaceState("FROZEN");
      setWorkspaceId(null);
      setToken(null);
      setRuntime(null);
      setBuffers({});
      setStage("completed");
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusyAction(null);
    }
  };

  const filteredFiles = useMemo(() => {
    const q = topSearch.trim().toLowerCase();
    return q ? files.filter((f) => f.relative_path.toLowerCase().includes(q)) : files;
  }, [files, topSearch]);

  // Build hierarchical folder tree for Explorer
  const fileTree = useMemo(() => {
    const folders = new Map<string, WorkspaceFileEntry[]>();
    const rootFiles: WorkspaceFileEntry[] = [];
    for (const f of filteredFiles) {
      const slashIdx = f.relative_path.indexOf("/");
      if (slashIdx === -1) {
        rootFiles.push(f);
      } else {
        const dir = f.relative_path.slice(0, slashIdx);
        const existing = folders.get(dir) ?? [];
        existing.push(f);
        folders.set(dir, existing);
      }
    }
    return {
      folders: Array.from(folders.entries()).sort(([a], [b]) => a.localeCompare(b)),
      rootFiles,
    };
  }, [filteredFiles]);

  const contentSearchMatches = useMemo(() => {
    const q = contentSearchQuery.trim().toLowerCase();
    if (!q) return [];
    const results: Array<{ path: string; line: number; text: string }> = [];
    const seen = new Set<string>();
    for (const [path, buf] of Object.entries(buffers)) {
      const lines = buf.content.split("\n");
      lines.forEach((ln, idx) => {
        if (ln.toLowerCase().includes(q) && results.length < 60) {
          const k = `${path}:${idx + 1}`;
          seen.add(k);
          results.push({ path, line: idx + 1, text: ln.trim() });
        }
      });
    }
    for (const r of remoteSearchMatches) {
      if (results.length >= 60) break;
      const k = `${r.path}:${r.line}`;
      if (!seen.has(k)) {
        seen.add(k);
        results.push(r);
      }
    }
    return results;
  }, [buffers, contentSearchQuery, remoteSearchMatches]);

  const changedFiles = useMemo(() => {
    return Object.entries(buffers)
      .filter(([, b]) => b.content !== b.initialContent || b.content !== b.savedContent)
      .map(([path, b]) => ({
        path,
        unsaved: b.content !== b.savedContent,
      }));
  }, [buffers]);

  const activeBuffer = activeFile ? buffers[activeFile] : undefined;
  const isDirty = (path: string) => {
    const b = buffers[path];
    return Boolean(b && b.content !== b.savedContent);
  };
  const selectedCase = testCases.find((t) => t.id === selectedCaseId) ?? testCases[0] ?? null;

  if (stage === "completed") {
    const isLocked = conclusion?.status === "LOCKED";
    return (
      <div
        data-testid="candidate-portal"
        style={{
          minHeight: "100vh",
          height: "100%",
          overflowY: "auto",
          display: "grid",
          placeItems: "center",
          background: "radial-gradient(circle at top, #121826 0%, #080a0e 65%)",
          padding: "24px",
        }}
      >
        <div
          data-testid="assessment-conclusion"
          style={{
            maxWidth: "660px",
            width: "100%",
            background: "#0e1117",
            border: `1px solid ${isLocked ? "rgba(244,93,93,0.45)" : "rgba(30,169,82,0.45)"}`,
            borderRadius: "14px",
            padding: "30px",
            boxShadow: "0 20px 54px rgba(0,0,0,0.5)",
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: "14px", marginBottom: "16px" }}>
            <div
              style={{
                width: "44px",
                height: "44px",
                borderRadius: "12px",
                background: isLocked ? "rgba(244,93,93,0.16)" : "rgba(30,169,82,0.18)",
                border: `1px solid ${isLocked ? "#f45d5d" : "#1ea952"}`,
                color: isLocked ? "#ff8585" : "#27d96b",
                display: "grid",
                placeItems: "center",
                fontSize: "22px",
                fontWeight: 900,
                flexShrink: 0,
              }}
            >
              {isLocked ? "!" : "✓"}
            </div>
            <div>
              <div
                style={{
                  fontSize: "11px",
                  fontWeight: 800,
                  letterSpacing: "0.08em",
                  color: isLocked ? "#ff8585" : "#27d96b",
                }}
              >
                {isLocked ? "SESSION LOCKED BY PROCTORING POLICY" : "ASSESSMENT SUBMITTED & CLOSED"}
              </div>
              <h1 style={{ margin: "3px 0 0", fontSize: "1.35rem", color: "#f4f7fb" }}>
                {conclusion?.assessment_title ?? "Technical Assessment Completed"}
              </h1>
            </div>
          </div>

          <p style={{ margin: "0 0 18px", color: "#9aa4b2", fontSize: "0.9rem", lineHeight: 1.6 }}>
            {isLocked
              ? "Your assessment window has been locked and cannot be reopened. All recorded metrics and code snapshots have been preserved for your recruiter."
              : "Thank you for completing your assessment. Your workspace, editor, terminal, and preview environment have been permanently frozen and closed. You can no longer re-enter the assessment IDE window."}
          </p>

          <div
            style={{
              display: "grid",
              gridTemplateColumns: "repeat(auto-fit, minmax(175px, 1fr))",
              gap: "10px",
              marginBottom: "18px",
            }}
          >
            <ConclusionMetric
              label="Candidate"
              value={conclusion?.candidate_name || conclusion?.candidate_email || "Submitted"}
              sub={conclusion?.candidate_email}
            />
            <ConclusionMetric
              label="Final Evaluation"
              value={conclusion?.submission_score ? `${conclusion.submission_score} passed` : "Recorded"}
              accent="#27d96b"
              sub={conclusion?.last_submission_summary ?? undefined}
            />
            <ConclusionMetric
              label="AI Assistant Usage"
              value={`${conclusion?.ai_turns_count ?? 0} turns`}
              accent="#79c0ff"
              sub={`${(conclusion?.total_ai_tokens ?? 0).toLocaleString()} tokens audited`}
            />
            <ConclusionMetric
              label="Proctoring Telemetry"
              value={`${conclusion?.tab_switch_count ?? 0} tab • ${conclusion?.paste_event_count ?? 0} paste`}
              sub={
                conclusion?.submitted_at
                  ? `Closed ${new Date(conclusion.submitted_at).toLocaleString()}`
                  : undefined
              }
            />
          </div>

          <div
            style={{
              background: "#131823",
              border: "1px solid #222a3a",
              borderRadius: "8px",
              padding: "12px 14px",
              fontSize: "12px",
              color: "#9aa4b2",
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
              flexWrap: "wrap",
              gap: "10px",
            }}
          >
            <span>
              Invite Reference:{" "}
              <code style={{ color: "#e6edf3" }}>{conclusion?.invite_code ?? "DEMO"}</code>
            </span>
            <div style={{ display: "flex", gap: "8px", flexWrap: "wrap", alignItems: "center" }}>
              {(() => {
                try {
                  const raw = sessionStorage.getItem("practice_context");
                  if (!raw) return null;
                  const parsed = JSON.parse(raw) as { attemptId?: string; returnUrl?: string };
                  if (!parsed.attemptId && !parsed.returnUrl) return null;
                  const base = parsed.returnUrl || "http://127.0.0.1:5175";
                  const dest = parsed.attemptId
                    ? `${base}?attempt_id=${encodeURIComponent(parsed.attemptId)}`
                    : base;
                  return (
                    <a
                      href={dest}
                      className="ide-btn primary"
                      style={{
                        textDecoration: "none",
                        display: "inline-flex",
                        alignItems: "center",
                        gap: "6px",
                      }}
                    >
                      Analyze Results & View Official Solution →
                    </a>
                  );
                } catch {
                  return null;
                }
              })()}
              <button
                type="button"
                className="ide-btn"
                onClick={() => {
                  sessionStorage.removeItem("candidate_conclusion");
                  sessionStorage.removeItem("candidate_session");
                  sessionStorage.removeItem("candidate_ws");
                  sessionStorage.removeItem("practice_context");
                  setConclusion(null);
                  setInvite(null);
                  setStage("login");
                }}
              >
                Return to Sign-In
              </button>
            </div>
          </div>
        </div>
      </div>
    );
  }

  if (stage === "login" || !workspaceId || !runtime) {
    return (
      <div
        data-testid="candidate-portal"
        style={{
          minHeight: "100vh",
          display: "grid",
          placeItems: "center",
          background: "#080a0e",
          padding: "24px",
        }}
      >
        <div
          style={{
            maxWidth: "460px",
            width: "100%",
            background: "#0e1117",
            border: "1px solid #202532",
            borderRadius: "12px",
            padding: "28px",
            boxShadow: "0 18px 48px rgba(0,0,0,0.45)",
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: "10px", marginBottom: "14px" }}>
            <span
              style={{
                width: "28px",
                height: "28px",
                borderRadius: "6px",
                background: "#1ea952",
                color: "#080a0e",
                display: "grid",
                placeItems: "center",
                fontWeight: 900,
              }}
            >
              H
            </span>
            <div>
              <h1 style={{ margin: 0, fontSize: "1.2rem" }}>
                {preLoginInfo?.assessment_title ?? "Candidate Assessment Sign-In"}
              </h1>
              {preLoginInfo && (
                <div style={{ fontSize: "12px", color: "#8b949e", marginTop: "2px" }}>
                  Duration: {preLoginInfo.duration_minutes} mins • Status: {preLoginInfo.status}
                </div>
              )}
            </div>
          </div>

          <p style={{ color: "#8b949e", lineHeight: 1.55, marginTop: 0, fontSize: "0.88rem" }}>
            Enter your HackerRank invite code and the exact email address registered by your recruiter.
          </p>

          {error && (
            <div
              style={{
                background: "#2d1619",
                border: "1px solid #f45d5d",
                color: "#ffb4a9",
                padding: "10px 12px",
                borderRadius: "8px",
                marginBottom: "14px",
                fontSize: "0.85rem",
              }}
            >
              {error}
            </div>
          )}

          <form
            onSubmit={(e) => void handleCandidateLogin(e)}
            style={{ display: "flex", flexDirection: "column", gap: "12px" }}
          >
            <div>
              <label style={{ display: "block", fontSize: "12px", color: "#c9d1d9", marginBottom: "5px" }}>
                Invitation Code
              </label>
              <input
                value={inviteCodeInput}
                onChange={(e) => setInviteCodeInput(e.target.value)}
                placeholder="HR-XXXXXXXX"
                style={loginInputStyle}
              />
            </div>

            <div>
              <label style={{ display: "block", fontSize: "12px", color: "#c9d1d9", marginBottom: "5px" }}>
                Invited Candidate Email
              </label>
              <input
                type="email"
                value={emailInput}
                onChange={(e) => setEmailInput(e.target.value)}
                placeholder="you@example.com"
                style={loginInputStyle}
              />
            </div>

            <button
              type="submit"
              className="ide-btn ide-btn-primary"
              disabled={loading}
              style={{ padding: "10px 16px", fontSize: "13px", justifyContent: "center" }}
            >
              {loading ? "Verifying Invitation..." : "Sign In & Continue →"}
            </button>
          </form>

          <div
            style={{
              marginTop: "18px",
              paddingTop: "14px",
              borderTop: "1px solid #202532",
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
              gap: "8px",
              flexWrap: "wrap",
            }}
          >
            <span style={{ fontSize: "11.5px", color: "#8b949e" }}>Quick Sandbox Trial:</span>
            <button
              type="button"
              className="ide-btn"
              disabled={loading}
              onClick={() => void startDemoAssessment("shopsphere-fullstack-sqlite")}
              style={{ fontSize: "11.5px", padding: "5px 10px" }}
            >
              Launch Demo Without Invite
            </button>
          </div>
        </div>
      </div>
    );
  }

  if (stage === "lobby" && invite) {
    return (
      <div
        data-testid="candidate-portal"
        style={{
          minHeight: "100vh",
          display: "grid",
          placeItems: "center",
          background: "#080a0e",
          padding: "24px",
        }}
      >
        <div
          style={{
            maxWidth: "620px",
            width: "100%",
            background: "#0e1117",
            border: "1px solid #202532",
            borderRadius: "12px",
            padding: "28px",
          }}
        >
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "flex-start", gap: "12px" }}>
            <div>
              <div style={{ fontSize: "11.5px", color: "#27d96b", fontWeight: 700 }}>
                VERIFIED CANDIDATE SESSION
              </div>
              <h1 style={{ margin: "4px 0 4px", fontSize: "1.35rem" }}>{invite.assessment_title}</h1>
              <div style={{ fontSize: "12.5px", color: "#8b949e" }}>
                Signed in as <strong style={{ color: "#e6edf3" }}>{invite.candidate_name}</strong> (
                {invite.candidate_email}) • Duration: <strong>{invite.duration_minutes} minutes</strong>
              </div>
            </div>
            <button type="button" className="ide-btn" onClick={handleSignOut}>
              Sign Out
            </button>
          </div>

          <div
            style={{
              marginTop: "18px",
              padding: "14px",
              background: "#131720",
              border: "1px solid #222836",
              borderRadius: "8px",
              fontSize: "12.5px",
              lineHeight: 1.6,
            }}
          >
            <strong style={{ display: "block", marginBottom: "8px", color: "#f0f6fc" }}>
              Assessment Rules &amp; Proctoring Policy
            </strong>
            <ul style={{ margin: 0, paddingLeft: "18px", color: "#c2cbd6" }}>
              <li>
                Locked files (<code>README.md</code>, <code>db/schema.sql</code>, <code>test/*</code>)
                are read-only and enforced by the platform.
              </li>
              <li>
                Tab-Switch Monitoring:{" "}
                <strong>
                  {policy.track_tab_switches
                    ? `Enabled (max ${policy.max_tab_switches} alerts)`
                    : "Disabled"}
                </strong>
              </li>
              <li>
                Copy / Paste Audit:{" "}
                <strong>{policy.track_copy_paste ? "Enabled" : "Disabled"}</strong>
              </li>
              <li>
                AI Assistant:{" "}
                <strong>
                  {resolveAiMode(policy) === "disabled"
                    ? "Disabled by recruiter"
                    : resolveAiMode(policy) === "write_code"
                      ? "Enabled (AI Agent can edit unlocked source files)"
                      : "Enabled (Read-Only guidance, cannot edit code)"}
                </strong>
              </li>
              <li>
                Terminal &amp; Preview:{" "}
                <strong>
                  Terminal {policy.terminal_enabled ? "On" : "Off"} • Live Preview{" "}
                  {policy.preview_enabled ? "On" : "Off"}
                </strong>
              </li>
            </ul>
          </div>

          {error && (
            <div
              style={{
                marginTop: "12px",
                background: "#2d1619",
                border: "1px solid #f45d5d",
                color: "#ffb4a9",
                padding: "9px 12px",
                borderRadius: "7px",
                fontSize: "12px",
              }}
            >
              {error}
            </div>
          )}

          {policy.require_honor_code && (
            <label
              style={{
                display: "flex",
                alignItems: "center",
                gap: "10px",
                marginTop: "16px",
                fontSize: "12.5px",
                color: "#c9d1d9",
                cursor: "pointer",
              }}
            >
              <input
                type="checkbox"
                checked={honorCodeAccepted}
                onChange={(e) => setHonorCodeAccepted(e.target.checked)}
              />
              <span>
                I confirm I am {invite.candidate_name} ({invite.candidate_email}) and agree to complete
                this assessment honestly without external assistance.
              </span>
            </label>
          )}

          <div style={{ marginTop: "20px", display: "flex", gap: "10px" }}>
            <button
              type="button"
              className="ide-btn ide-btn-primary"
              disabled={loading || (policy.require_honor_code && !honorCodeAccepted)}
              onClick={() => void handleStartTestSession()}
              style={{ padding: "10px 18px", fontSize: "13px" }}
            >
              {loading ? "Starting Session..." : "Agree & Start Test →"}
            </button>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div
      data-testid="candidate-portal"
      style={{
        height: "100vh",
        display: "flex",
        flexDirection: "column",
        background: "var(--bg-root)",
        userSelect: dragging ? "none" : "auto",
      }}
    >
      {/* Overlay during pane drag resize so Monaco/iframe do not swallow mousemove */}
      {dragging && (
        <div
          style={{
            position: "fixed",
            inset: 0,
            zIndex: 999,
            cursor: dragging === "terminal" ? "row-resize" : "col-resize",
          }}
        />
      )}

      {/* Top Navigation Bar matching HackerRank reference */}
      <header
        style={{
          height: "40px",
          padding: "0 12px",
          borderBottom: "1px solid var(--border)",
          background: "var(--bg-topbar)",
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          gap: "12px",
          flexShrink: 0,
        }}
      >
        {/* Top-Left Brand + Project Name */}
        <div style={{ display: "flex", alignItems: "center", gap: "8px", minWidth: 0 }}>
          <div
            style={{
              position: "relative",
              width: "22px",
              height: "22px",
              borderRadius: "4px",
              background: "#12151e",
              border: "1px solid #262b38",
              color: "#ffffff",
              display: "grid",
              placeItems: "center",
              fontWeight: 900,
              fontSize: "12px",
              flexShrink: 0,
            }}
          >
            H
            <span
              style={{
                position: "absolute",
                right: "3px",
                bottom: "3px",
                width: "5px",
                height: "5px",
                background: "#1ea952",
                borderRadius: "1px",
              }}
            />
          </div>
          <span
            style={{
              width: "18px",
              height: "18px",
              borderRadius: "4px",
              background: "#183324",
              color: "#27d96b",
              fontSize: "10px",
              fontWeight: 800,
              display: "grid",
              placeItems: "center",
              flexShrink: 0,
            }}
          >
            JS
          </span>
          <span
            title={runtime.assessment_title ?? "Assessment Workspace"}
            style={{
              fontWeight: 600,
              fontSize: "12.5px",
              color: "#e6edf3",
              maxWidth: "240px",
              whiteSpace: "nowrap",
              overflow: "hidden",
              textOverflow: "ellipsis",
            }}
          >
            {runtime.assessment_title ?? "Full-Stack Assessment"}
          </span>
          <span style={{ color: "#6e7681", fontSize: "11px" }}>▾</span>
        </div>

        {/* Center Search Box */}
        <div style={{ flex: "0 1 320px", position: "relative", display: "flex", alignItems: "center" }}>
          <svg
            width="13"
            height="13"
            viewBox="0 0 16 16"
            fill="none"
            style={{ position: "absolute", left: "10px", color: "#6e7681" }}
          >
            <circle cx="7" cy="7" r="5" stroke="currentColor" strokeWidth="1.5" />
            <path d="M11 11L14.5 14.5" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
          </svg>
          <input
            value={topSearch}
            onChange={(e) => {
              setTopSearch(e.target.value);
              if (e.target.value.trim()) {
                setSidebarOpen(true);
                setLeftTab("files");
              }
            }}
            placeholder="Search"
            style={{
              width: "100%",
              height: "26px",
              background: "#12151e",
              color: "#e6edf3",
              border: "1px solid #222734",
              borderRadius: "5px",
              padding: "0 10px 0 28px",
              fontSize: "12px",
              outline: "none",
            }}
          />
        </div>

        {/* Right Controls: Run ▾ | Run Tests | Submit | Timer */}
        <div style={{ display: "flex", alignItems: "center", gap: "8px", flexShrink: 0, position: "relative" }}>
          {saveNotice && (
            <span style={{ fontSize: "11px", color: "#27d96b" }}>{saveNotice}</span>
          )}

          {/* Run ▾ */}
          <div style={{ position: "relative", display: "inline-flex" }}>
            <button
              type="button"
              className="hr-topbar-btn"
              disabled={Boolean(busyAction)}
              onClick={() => (runtime.preview_active ? setRightTab("preview") : void handleStartPreview())}
            >
              <span style={{ color: "#27d96b", fontSize: "10px" }}>▶</span>
              <span>{runtime.preview_active ? "Running" : "Run"}</span>
            </button>
            <button
              type="button"
              className="hr-topbar-btn"
              style={{ marginLeft: "-1px", padding: "0 6px" }}
              onClick={() => setRunMenuOpen((v) => !v)}
              title="Run options"
            >
              ▾
            </button>
            {runMenuOpen && (
              <div
                style={{
                  position: "absolute",
                  top: "30px",
                  right: 0,
                  zIndex: 50,
                  width: "190px",
                  background: "#141821",
                  border: "1px solid #2a3142",
                  borderRadius: "6px",
                  padding: "4px",
                  boxShadow: "0 10px 24px rgba(0,0,0,0.45)",
                }}
              >
                <button
                  type="button"
                  disabled={!policy.preview_enabled}
                  onClick={handleStartPreview}
                  style={menuItemStyle}
                >
                  ▶ Start App Preview
                </button>
                {runtime.preview_active && (
                  <button
                    type="button"
                    onClick={handleStopPreview}
                    style={{ ...menuItemStyle, color: "#ff8585" }}
                  >
                    ■ Stop App Preview
                  </button>
                )}
                <button
                  type="button"
                  disabled={!policy.terminal_enabled}
                  onClick={() => {
                    setRunMenuOpen(false);
                    setTerminalOpen((v) => !v);
                  }}
                  style={menuItemStyle}
                >
                  &gt;_ {terminalOpen ? "Hide Terminal" : "Open Terminal"}
                </button>
                <button
                  type="button"
                  disabled={workspaceState === "FROZEN"}
                  onClick={() => void handleResetWorkspaceCode()}
                  style={{ ...menuItemStyle, color: "#fbbf24" }}
                >
                  ↺ Reset Code to Starter
                </button>
                <button
                  type="button"
                  onClick={handleSignOut}
                  style={{ ...menuItemStyle, color: "#8b949e" }}
                >
                  Sign Out
                </button>
              </div>
            )}
          </div>

          <button
            type="button"
            className="hr-run-tests-btn"
            disabled={Boolean(busyAction)}
            onClick={handleRunTests}
          >
            <span>▶</span>
            <span>Run Tests</span>
          </button>

          <button
            type="button"
            className="ide-btn ide-btn-blue"
            style={{ height: "26px", padding: "0 11px" }}
            disabled={Boolean(busyAction) || workspaceState === "FROZEN"}
            onClick={() => void handleCheckHiddenTests()}
            title="Test your code against all hidden test cases without closing the test"
          >
            Submit
          </button>

          <button
            type="button"
            className="ide-btn"
            style={{
              height: "26px",
              padding: "0 10px",
              borderColor: "rgba(30,169,82,0.55)",
              color: "#3fb950",
            }}
            disabled={Boolean(busyAction) || workspaceState === "FROZEN"}
            onClick={() => void handleFinalSubmit()}
            title="Permanently finalize and close your assessment"
          >
            Finish Test
          </button>

          <span
            style={{
              fontFamily: '"JetBrains Mono", monospace',
              fontSize: "12px",
              color: secondsLeft < 300 ? "#f45d5d" : "#9aa4b2",
              paddingLeft: "4px",
            }}
            title="Time Remaining"
          >
            {formatTimer(secondsLeft)}
          </span>
        </div>
      </header>

      {/* Monitoring Alert / Error / Final Submission Banners */}
      {monitoringNotice && (
        <div
          style={{
            padding: "5px 14px",
            background: "rgba(226,168,50,0.16)",
            borderBottom: "1px solid #9e6a03",
            color: "#fbbf24",
            fontSize: "12px",
          }}
        >
          ⚠ {monitoringNotice}
        </div>
      )}

      {error && (
        <div
          style={{
            padding: "6px 14px",
            background: "#2d1619",
            borderBottom: "1px solid #f45d5d",
            color: "#ffb4a9",
            fontSize: "12px",
            display: "flex",
            justifyContent: "space-between",
          }}
        >
          <span>{error}</span>
          <button
            type="button"
            onClick={() => setError(null)}
            style={{ background: "none", border: "none", color: "#ffb4a9", cursor: "pointer" }}
          >
            Dismiss
          </button>
        </div>
      )}

      {hiddenCheck && !submission && (
        <div
          style={{
            padding: "7px 14px",
            background:
              hiddenCheck.passed_tests === hiddenCheck.total_tests
                ? "rgba(30,169,82,0.16)"
                : "rgba(79,156,249,0.14)",
            borderBottom: "1px solid var(--border)",
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            fontSize: "12px",
          }}
        >
          <span>
            <strong>Hidden Test Check:</strong>{" "}
            {hiddenCheck.passed_tests}/{hiddenCheck.total_tests} hidden tests passed (
            {hiddenCheck.duration_ms}ms) — {hiddenCheck.candidate_visible_summary}{" "}
            <span style={{ color: "#9aa4b2" }}>
              Assessment remains open; click <strong>Finish Test</strong> when ready to close.
            </span>
          </span>
          <button
            type="button"
            onClick={() => setHiddenCheck(null)}
            style={{ background: "none", border: "none", color: "#9aa4b2", cursor: "pointer" }}
          >
            Dismiss
          </button>
        </div>
      )}

      {submission && (
        <div
          style={{
            padding: "7px 14px",
            background:
              submission.evaluation.passed_tests === submission.evaluation.total_tests
                ? "rgba(30,169,82,0.16)"
                : "rgba(226,168,50,0.14)",
            borderBottom: "1px solid var(--border)",
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            fontSize: "12px",
          }}
        >
          <span>
            <strong>Submitted:</strong>{" "}
            {submission.evaluation.passed_tests}/{submission.evaluation.total_tests} grading checks passed —{" "}
            {submission.evaluation.candidate_visible_summary}
          </span>
          <span style={{ fontSize: "11px", color: "#8b949e", fontFamily: "monospace" }}>
            {submission.submission.submission_id.slice(0, 12)}
          </span>
        </div>
      )}

      {/* Main 3-Pane Resizable IDE Workbench */}
      <div style={{ flex: 1, minHeight: 0, display: "flex", overflow: "hidden" }}>
        {/* Slim Left Activity Rail (Crisp SVGs matching HackerRank IDE) */}
        <aside
          style={{
            width: "40px",
            borderRight: "1px solid var(--border)",
            background: "var(--bg-topbar)",
            display: "flex",
            flexDirection: "column",
            alignItems: "center",
            padding: "8px 0",
            gap: "6px",
            flexShrink: 0,
          }}
        >
          <ActivityIconBtn
            active={sidebarOpen && leftTab === "description"}
            title="Question Description"
            onClick={() => {
              if (leftTab === "description" && sidebarOpen) setSidebarOpen(false);
              else {
                setLeftTab("description");
                setSidebarOpen(true);
              }
            }}
          >
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none">
              <rect x="2.5" y="2" width="11" height="12" rx="1.5" stroke="currentColor" strokeWidth="1.3" />
              <path d="M5 5.5H11M5 8H11M5 10.5H8.5" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" />
            </svg>
          </ActivityIconBtn>

          <ActivityIconBtn
            active={sidebarOpen && leftTab === "files"}
            title="Explorer"
            onClick={() => {
              if (leftTab === "files" && sidebarOpen) setSidebarOpen(false);
              else {
                setLeftTab("files");
                setSidebarOpen(true);
              }
            }}
          >
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none">
              <path d="M3 3.5C3 2.67 3.67 2 4.5 2H8.5L11.5 5V12.5C11.5 13.33 10.83 14 10 14H4.5C3.67 14 3 13.33 3 12.5V3.5Z" stroke="currentColor" strokeWidth="1.3" />
              <path d="M8 2V5.5H11.5" stroke="currentColor" strokeWidth="1.3" />
            </svg>
          </ActivityIconBtn>

          <ActivityIconBtn
            active={sidebarOpen && leftTab === "search"}
            title="Search in Files"
            onClick={() => {
              if (leftTab === "search" && sidebarOpen) setSidebarOpen(false);
              else {
                setLeftTab("search");
                setSidebarOpen(true);
              }
            }}
          >
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none">
              <circle cx="7" cy="7" r="4.5" stroke="currentColor" strokeWidth="1.3" />
              <path d="M10.5 10.5L14 14" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" />
            </svg>
          </ActivityIconBtn>

          <ActivityIconBtn
            active={sidebarOpen && leftTab === "changes"}
            title="Source Changes"
            onClick={() => {
              if (leftTab === "changes" && sidebarOpen) setSidebarOpen(false);
              else {
                setLeftTab("changes");
                setSidebarOpen(true);
              }
            }}
          >
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none">
              <circle cx="5" cy="4" r="1.5" stroke="currentColor" strokeWidth="1.3" />
              <circle cx="5" cy="12" r="1.5" stroke="currentColor" strokeWidth="1.3" />
              <circle cx="11" cy="6" r="1.5" stroke="currentColor" strokeWidth="1.3" />
              <path d="M5 5.5V10.5M11 7.5C11 9.5 7 9.5 5 10.5" stroke="currentColor" strokeWidth="1.3" />
            </svg>
          </ActivityIconBtn>

          <div style={{ flex: 1 }} />

          <ActivityIconBtn
            active={terminalOpen}
            title="Toggle Terminal"
            onClick={() => setTerminalOpen((v) => !v)}
          >
            <svg width="16" height="16" viewBox="0 0 16 16" fill="none">
              <rect x="2" y="3" width="12" height="10" rx="1.5" stroke="currentColor" strokeWidth="1.3" />
              <path d="M4.5 6.5L6.5 8.5L4.5 10.5M8 10.5H11" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" strokeLinejoin="round" />
            </svg>
          </ActivityIconBtn>
        </aside>

        {/* Resizable Left Sidebar */}
        {sidebarOpen && (
          <>
            <aside
              style={{
                width: `${leftWidth}px`,
                background: "var(--bg-panel)",
                display: "flex",
                flexDirection: "column",
                minHeight: 0,
                flexShrink: 0,
              }}
            >
              <div
                style={{
                  height: "34px",
                  padding: "0 12px",
                  borderBottom: "1px solid var(--border)",
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  fontSize: "10.5px",
                  fontWeight: 700,
                  letterSpacing: "0.05em",
                  color: "#8b949e",
                }}
              >
                <span>
                  {leftTab === "description"
                    ? "QUESTION DESCRIPTION"
                    : leftTab === "files"
                      ? "EXPLORER"
                      : leftTab === "search"
                        ? "SEARCH"
                        : "CHANGES"}
                </span>
                {leftTab === "files" && workspaceId && token && (
                  <button
                    type="button"
                    onClick={() => void loadWorkspaceData(workspaceId, token)}
                    title="Sync files with workspace disk"
                    style={{
                      background: "none",
                      border: "none",
                      color: "#8b949e",
                      cursor: "pointer",
                      fontSize: "12px",
                    }}
                  >
                    ↻
                  </button>
                )}
              </div>

              {leftTab === "description" && (
                <div
                  style={{
                    height: "30px",
                    padding: "0 12px",
                    borderBottom: "1px solid var(--border)",
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                    fontSize: "11.5px",
                    color: "#c9d1d9",
                    flexShrink: 0,
                  }}
                >
                  <span>Task: 1/1</span>
                  <span style={{ color: "#8b949e" }}>View all ▾</span>
                </div>
              )}

              <div style={{ flex: 1, overflowY: "auto", padding: leftTab === "files" ? "8px 6px" : "12px" }}>
                {leftTab === "description" && <DescriptionContent markdown={runtime.instructions} />}

                {leftTab === "files" && (
                  <div style={{ display: "flex", flexDirection: "column", gap: "1px" }}>
                    {fileTree.folders.map(([dir, items]) => {
                      const collapsed = Boolean(collapsedDirs[dir]);
                      return (
                        <div key={dir}>
                          <button
                            type="button"
                            className="tree-row"
                            onClick={() =>
                              setCollapsedDirs((prev) => ({ ...prev, [dir]: !collapsed }))
                            }
                            style={{ fontWeight: 600, color: "#9aa4b2" }}
                          >
                            <span style={{ fontSize: "10px", width: "10px" }}>
                              {collapsed ? "▸" : "▾"}
                            </span>
                            <span>{dir}</span>
                          </button>
                          {!collapsed &&
                            items.map((f) => {
                              const selected = f.relative_path === activeFile;
                              const dirty = isDirty(f.relative_path);
                              return (
                                <button
                                  key={f.relative_path}
                                  type="button"
                                  className={`tree-row ${selected ? "selected" : ""}`}
                                  style={{ paddingLeft: "24px", justifyContent: "space-between" }}
                                  onClick={() => void openOrFocusFile(f.relative_path)}
                                >
                                  <span style={{ display: "flex", alignItems: "center", gap: "6px", minWidth: 0 }}>
                                    <FileTypeBadge path={f.relative_path} />
                                    <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>
                                      {fileBasename(f.relative_path)}
                                    </span>
                                  </span>
                                  <span style={{ display: "flex", alignItems: "center", gap: "4px" }}>
                                    {f.readonly && (
                                      <span title="Locked read-only" style={{ fontSize: "9.5px", color: "#6e7681" }}>
                                        🔒
                                      </span>
                                    )}
                                    {dirty && <span style={{ color: "#e2a832", fontSize: "9px" }}>●</span>}
                                  </span>
                                </button>
                              );
                            })}
                        </div>
                      );
                    })}

                    {fileTree.rootFiles.map((f) => {
                      const selected = f.relative_path === activeFile;
                      const dirty = isDirty(f.relative_path);
                      return (
                        <button
                          key={f.relative_path}
                          type="button"
                          className={`tree-row ${selected ? "selected" : ""}`}
                          style={{ paddingLeft: "18px", justifyContent: "space-between" }}
                          onClick={() => void openOrFocusFile(f.relative_path)}
                        >
                          <span style={{ display: "flex", alignItems: "center", gap: "6px", minWidth: 0 }}>
                            <FileTypeBadge path={f.relative_path} />
                            <span style={{ overflow: "hidden", textOverflow: "ellipsis" }}>
                              {f.relative_path}
                            </span>
                          </span>
                          <span style={{ display: "flex", alignItems: "center", gap: "4px" }}>
                            {f.readonly && (
                              <span title="Locked read-only" style={{ fontSize: "9.5px", color: "#6e7681" }}>
                                🔒
                              </span>
                            )}
                            {dirty && <span style={{ color: "#e2a832", fontSize: "9px" }}>●</span>}
                          </span>
                        </button>
                      );
                    })}
                  </div>
                )}

                {leftTab === "search" && (
                  <div style={{ display: "flex", flexDirection: "column", gap: "10px" }}>
                    <input
                      value={contentSearchQuery}
                      onChange={(e) => setContentSearchQuery(e.target.value)}
                      placeholder="Search text across files..."
                      style={{
                        width: "100%",
                        background: "#151922",
                        color: "#e6edf3",
                        border: "1px solid var(--border)",
                        borderRadius: "5px",
                        padding: "6px 9px",
                        fontSize: "12px",
                        outline: "none",
                      }}
                    />
                    {contentSearchMatches.map((m, idx) => (
                      <button
                        key={`${m.path}-${m.line}-${idx}`}
                        type="button"
                        onClick={() => void openOrFocusFile(m.path)}
                        style={{
                          textAlign: "left",
                          padding: "6px 8px",
                          borderRadius: "5px",
                          border: "1px solid var(--border)",
                          background: "#131720",
                          color: "#c9d1d9",
                          cursor: "pointer",
                          fontSize: "11.5px",
                        }}
                      >
                        <div style={{ color: "#4f9cf9", fontWeight: 600 }}>
                          {m.path}:{m.line}
                        </div>
                        <div
                          style={{
                            fontFamily: "monospace",
                            fontSize: "11px",
                            color: "#8b949e",
                            overflow: "hidden",
                            textOverflow: "ellipsis",
                            whiteSpace: "nowrap",
                          }}
                        >
                          {m.text}
                        </div>
                      </button>
                    ))}
                  </div>
                )}

                {leftTab === "changes" && (
                  <div style={{ display: "flex", flexDirection: "column", gap: "6px" }}>
                    {changedFiles.length === 0 ? (
                      <div style={{ fontSize: "12px", color: "#8b949e" }}>No modified files yet.</div>
                    ) : (
                      changedFiles.map((cf) => (
                        <button
                          key={cf.path}
                          type="button"
                          className="tree-row"
                          style={{ justifyContent: "space-between" }}
                          onClick={() => void openOrFocusFile(cf.path)}
                        >
                          <span style={{ display: "flex", alignItems: "center", gap: "6px" }}>
                            <FileTypeBadge path={cf.path} />
                            <span>{cf.path}</span>
                          </span>
                          <span style={{ color: cf.unsaved ? "#e2a832" : "#27d96b", fontSize: "11px" }}>
                            M
                          </span>
                        </button>
                      ))
                    )}
                  </div>
                )}
              </div>
            </aside>

            {/* Draggable Left Splitter */}
            <div
              className={`split-handle-v ${dragging === "left" ? "active" : ""}`}
              onMouseDown={(e) => {
                dragStartRef.current = { x: e.clientX, y: e.clientY, initial: leftWidth };
                setDragging("left");
              }}
            />
          </>
        )}

        {/* Center Workbench: Multi-Tab Monaco Editor + Resizable Terminal Drawer */}
        <main
          style={{
            flex: 1,
            minWidth: 0,
            minHeight: 0,
            display: "flex",
            flexDirection: "column",
            background: "var(--bg-root)",
          }}
        >
          {/* Editor Tabs Bar */}
          <div
            style={{
              height: "34px",
              borderBottom: "1px solid var(--border)",
              background: "var(--bg-topbar)",
              display: "flex",
              alignItems: "center",
              overflowX: "auto",
              flexShrink: 0,
            }}
          >
            {openTabs.map((tabPath) => {
              const active = tabPath === activeFile;
              const dirty = isDirty(tabPath);
              return (
                <div
                  key={tabPath}
                  onClick={() => void openOrFocusFile(tabPath)}
                  style={{
                    height: "100%",
                    display: "flex",
                    alignItems: "center",
                    gap: "7px",
                    padding: "0 10px",
                    borderRight: "1px solid var(--border)",
                    borderBottom: active ? "2px solid #4f9cf9" : "2px solid transparent",
                    background: active ? "var(--bg-root)" : "var(--bg-topbar)",
                    color: active ? "#ffffff" : "#8b949e",
                    fontSize: "12px",
                    cursor: "pointer",
                    whiteSpace: "nowrap",
                  }}
                >
                  <FileTypeBadge path={tabPath} />
                  <span>{fileBasename(tabPath)}</span>
                  {(buffers[tabPath]?.readonly || files.find((f) => f.relative_path === tabPath)?.readonly) && (
                    <span title="Locked read-only" style={{ fontSize: "9.5px", opacity: 0.7 }}>
                      🔒
                    </span>
                  )}
                  {dirty && <span style={{ color: "#e2a832", fontSize: "9px" }}>●</span>}
                  {openTabs.length > 1 && (
                    <button
                      type="button"
                      onClick={(ev) => {
                        ev.stopPropagation();
                        setOpenTabs((prev) => {
                          const next = prev.filter((p) => p !== tabPath);
                          if (activeFile === tabPath) {
                            setActiveFile(next[0] ?? null);
                          }
                          return next;
                        });
                      }}
                      style={{
                        background: "none",
                        border: "none",
                        color: "#6e7681",
                        cursor: "pointer",
                        fontSize: "13px",
                        padding: "0 2px",
                      }}
                    >
                      ×
                    </button>
                  )}
                </div>
              );
            })}
            <div style={{ flex: 1 }} />
            {(activeBuffer?.readonly || files.find((f) => f.relative_path === activeFile)?.readonly) && (
              <span
                style={{
                  marginRight: "8px",
                  fontSize: "10.5px",
                  color: "#9aa4b2",
                  background: "#161a24",
                  border: "1px solid #252b38",
                  borderRadius: "4px",
                  padding: "2px 7px",
                }}
              >
                🔒 Read-Only
              </span>
            )}
            {activeFile && isDirty(activeFile) && (
              <button
                type="button"
                className="ide-btn"
                style={{ marginRight: "8px", padding: "2px 8px", fontSize: "11px" }}
                onClick={() => void saveFileBuffer(activeFile)}
              >
                Save (⌘S)
              </button>
            )}
          </div>

          {/* Monaco Code Editor */}
          <div style={{ flex: 1, minHeight: 0, position: "relative" }}>
            {activeFile && activeBuffer ? (
              <Editor
                height="100%"
                path={activeFile}
                language={languageForPath(activeFile)}
                theme="vs-dark"
                value={activeBuffer.content}
                onChange={(val) => {
                  const targetPath = activeFile;
                  const existing = buffersRef.current[targetPath];
                  const locked = Boolean(
                    existing?.readonly ||
                      files.find((f) => f.relative_path === targetPath)?.readonly,
                  );
                  if (locked) return;
                  const next = val ?? "";
                  if (existing && existing.content === next) return;
                  setBuffers((prev) => {
                    const curr = prev[targetPath];
                    if (!curr || curr.content === next) return prev;
                    return { ...prev, [targetPath]: { ...curr, content: next } };
                  });
                  scheduleAutoSave(targetPath);
                }}
                onMount={(editor) => {
                  editor.onDidChangeCursorPosition((e) => {
                    setCursorPos({ line: e.position.lineNumber, col: e.position.column });
                  });
                }}
                options={{
                  fontSize: 13,
                  lineHeight: 20,
                  tabSize: 2,
                  minimap: { enabled: false },
                  automaticLayout: true,
                  readOnly:
                    workspaceState === "FROZEN" ||
                    Boolean(
                      activeBuffer.readonly ||
                        files.find((f) => f.relative_path === activeFile)?.readonly,
                    ),
                  scrollBeyondLastLine: false,
                  padding: { top: 8 },
                  renderLineHighlight: "line",
                }}
              />
            ) : (
              <div style={{ padding: "24px", color: "#8b949e", fontSize: "13px" }}>
                Select a file from Explorer to open it.
              </div>
            )}
          </div>

          {/* Resizable Terminal Drawer */}
          {terminalOpen && token && (
            <>
              <div
                className={`split-handle-h ${dragging === "terminal" ? "active" : ""}`}
                onMouseDown={(e) => {
                  dragStartRef.current = { x: e.clientX, y: e.clientY, initial: terminalHeight };
                  setDragging("terminal");
                }}
              />
              <TerminalDrawer
                apiBase={API_BASE}
                workspaceId={workspaceId}
                token={token}
                height={terminalHeight}
                onClose={() => setTerminalOpen(false)}
              />
            </>
          )}

          {/* Clean Editor Bottom Status Bar (matches screenshot bottom bar) */}
          <div
            style={{
              height: "23px",
              padding: "0 12px",
              borderTop: "1px solid var(--border)",
              background: "var(--bg-topbar)",
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              fontSize: "11px",
              color: "#8b949e",
              flexShrink: 0,
            }}
          >
            <div style={{ display: "flex", alignItems: "center", gap: "12px" }}>
              <button
                type="button"
                onClick={() => setTerminalOpen((v) => !v)}
                style={{
                  background: "none",
                  border: "none",
                  padding: 0,
                  color: terminalOpen ? "#27d96b" : "#8b949e",
                  cursor: "pointer",
                  fontSize: "11px",
                  fontWeight: 600,
                }}
              >
                {terminalOpen ? "× Terminal" : ">_ Terminal"}
              </button>
              {busyAction && <span style={{ color: "#e2a832" }}>{busyAction}</span>}
            </div>
            <div style={{ display: "flex", alignItems: "center", gap: "14px" }}>
              <span>
                Ln {cursorPos.line}, Col {cursorPos.col}
              </span>
              <span>Tab Size: 2</span>
              <span>UTF-8</span>
              <span>LF</span>
              <span style={{ textTransform: "capitalize" }}>{languageForPath(activeFile)}</span>
            </div>
          </div>
        </main>

        {/* Draggable Right Splitter */}
        <div
          className={`split-handle-v ${dragging === "right" ? "active" : ""}`}
          onMouseDown={(e) => {
            dragStartRef.current = { x: e.clientX, y: e.clientY, initial: rightWidth };
            setDragging("right");
          }}
        />

        {/* Resizable Right 3-Tab Panel: AI Assistant | Preview | Test Cases */}
        <aside
          style={{
            width: `${rightWidth}px`,
            background: "var(--bg-panel)",
            display: "flex",
            flexDirection: "column",
            minHeight: 0,
            flexShrink: 0,
          }}
        >
          {/* Right Header Tabs (exact ref layout + right controls) */}
          <div
            style={{
              height: "34px",
              padding: "0 10px",
              borderBottom: "1px solid var(--border)",
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              background: "var(--bg-topbar)",
              flexShrink: 0,
            }}
          >
            <div style={{ display: "flex", alignItems: "center", height: "100%", gap: "4px" }}>
              {(
                [
                  ...(policy.ai_assistant_enabled
                    ? ([{ id: "ai", label: "AI Assistant" }] as const)
                    : []),
                  ...(policy.preview_enabled
                    ? ([{ id: "preview", label: runtime.preview_active ? "Preview ●" : "Preview" }] as const)
                    : []),
                  {
                    id: "tests",
                    label:
                      testCases.length > 0
                        ? `Test Cases (${testCases.filter((t) => t.status === "passed").length}/${testCases.length})`
                        : "Test Cases",
                  },
                ] as const
              ).map((tab) => {
                const active = rightTab === tab.id;
                return (
                  <button
                    key={tab.id}
                    type="button"
                    onClick={() => setRightTab(tab.id)}
                    style={{
                      height: "100%",
                      padding: "0 9px",
                      background: "transparent",
                      border: "none",
                      borderBottom: active ? "2px solid #ffffff" : "2px solid transparent",
                      color: active ? "#ffffff" : "#8b949e",
                      fontSize: "12px",
                      fontWeight: active ? 600 : 500,
                      cursor: "pointer",
                    }}
                  >
                    {tab.label}
                  </button>
                );
              })}
            </div>

            {rightTab === "ai" && (
              <button
                type="button"
                title="New chat"
                onClick={() => setChatMessages((prev) => prev.slice(0, 1))}
                style={{
                  background: "none",
                  border: "none",
                  color: "#8b949e",
                  cursor: "pointer",
                  fontSize: "16px",
                }}
              >
                +
              </button>
            )}
          </div>

          {/* Tab 1: Antigravity-Style Autonomous Coding Agent */}
          {rightTab === "ai" && (
            <div style={{ flex: 1, minHeight: 0, display: "flex", flexDirection: "column" }}>
              <div
                style={{
                  padding: "7px 12px",
                  borderBottom: "1px solid var(--border)",
                  background: "#0b0e15",
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  fontSize: "11px",
                }}
              >
                <span style={{ display: "inline-flex", alignItems: "center", gap: "6px", color: "#c9d1d9" }}>
                  <span
                    className={aiRunning ? "ai-pulse-dot" : ""}
                    style={
                      aiRunning
                        ? undefined
                        : {
                            width: "7px",
                            height: "7px",
                            borderRadius: "50%",
                            background: resolveAiMode(policy) === "write_code" ? "#27d96b" : "#60a5fa",
                            display: "inline-block",
                          }
                    }
                  />
                  <strong>Gemini Agent</strong>
                  <span style={{ color: "#6e7681" }}>•</span>
                  <span style={{ color: "#8b949e" }}>
                    {resolveAiMode(policy) === "write_code" ? "Read + Edit + Test" : "Read-Only Inspector"}
                  </span>
                </span>
                <span style={{ color: "#6e7681", fontFamily: "monospace", fontSize: "10.5px" }}>
                  {policy.ai_model ?? "gemini-3.5-flash-lite"}
                </span>
              </div>

              <div
                style={{
                  flex: 1,
                  overflowY: "auto",
                  padding: "14px 12px",
                  display: "flex",
                  flexDirection: "column",
                  gap: "12px",
                }}
              >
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
                      style={{
                        background: msg.role === "user" ? "#161b26" : "transparent",
                        border: msg.role === "user" ? "1px solid #262e3e" : "none",
                        borderRadius: "9px",
                        padding: msg.role === "user" ? "10px 12px" : "2px 0",
                      }}
                    >
                      {msg.role === "user" && msg.contextFiles && msg.contextFiles.length > 0 && (
                        <div style={{ display: "flex", gap: "5px", flexWrap: "wrap", marginBottom: "6px" }}>
                          {msg.contextFiles.map((cf) => (
                            <span
                              key={cf}
                              style={{
                                fontSize: "10.5px",
                                padding: "1px 6px",
                                borderRadius: "4px",
                                background: "#10131b",
                                color: "#8b949e",
                                border: "1px solid #252b38",
                              }}
                            >
                              @{fileBasename(cf)}
                            </span>
                          ))}
                        </div>
                      )}

                      {msg.role === "assistant" ? (
                        <div>
                          {msg.agentSteps && msg.agentSteps.length > 0 && (
                            <div className="ai-timeline-card">
                              <div
                                style={{
                                  display: "flex",
                                  justifyContent: "space-between",
                                  alignItems: "center",
                                  marginBottom: "6px",
                                  fontSize: "11px",
                                  color: "#8b949e",
                                  fontWeight: 700,
                                }}
                              >
                                <span>Agent Tasks Completed ({msg.agentSteps.length})</span>
                                {msg.totalTokens ? (
                                  <span style={{ fontWeight: 500, fontFamily: "monospace", fontSize: "10px" }}>
                                    {msg.totalTokens.toLocaleString()} tok
                                  </span>
                                ) : null}
                              </div>
                              <div style={{ display: "flex", flexDirection: "column", gap: "4px" }}>
                                {msg.agentSteps.map((st) => (
                                  <div key={`${st.step}-${st.tool}-${st.target}`} className="ai-step-row">
                                    <span style={{ display: "inline-flex", alignItems: "center", gap: "6px", minWidth: 0 }}>
                                      <ToolTaskPill tool={st.tool} />
                                      <span
                                        style={{
                                          color: "#c9d1d9",
                                          overflow: "hidden",
                                          textOverflow: "ellipsis",
                                          whiteSpace: "nowrap",
                                        }}
                                        title={`${st.tool}(${st.target}): ${st.summary}`}
                                      >
                                        {st.summary}
                                      </span>
                                    </span>
                                    <span
                                      style={{
                                        fontWeight: 800,
                                        color: st.ok ? "#3fb950" : "#f97583",
                                        flexShrink: 0,
                                      }}
                                    >
                                      {st.ok ? "✓" : "✕"}
                                    </span>
                                  </div>
                                ))}
                              </div>
                            </div>
                          )}

                          <AssistantMessageBody
                            text={msg.text}
                            onOpenFile={(p) => void openOrFocusFile(p)}
                          />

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
                                <span style={{ color: "#3fb950", fontWeight: 700, fontSize: "11.5px" }}>
                                  {appliedEdits.length} file(s) modified
                                </span>
                                {revertibleCount > 1 && (
                                  <button
                                    type="button"
                                    className="ide-btn"
                                    style={{ padding: "2px 8px", fontSize: "10.5px", color: "#fbbf24" }}
                                    onClick={() => void handleRevertAllTurnEdits(msg.id, msg.appliedEdits ?? [])}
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

                                  return (
                                    <div
                                      key={ed.relative_path}
                                      style={{
                                        background: "#151b27",
                                        border: "1px solid #252f42",
                                        borderRadius: "6px",
                                        padding: "6px 8px",
                                      }}
                                    >
                                      <div
                                        style={{
                                          display: "flex",
                                          alignItems: "center",
                                          justifyContent: "space-between",
                                          gap: "6px",
                                          fontSize: "11px",
                                        }}
                                      >
                                        <button
                                          type="button"
                                          onClick={() => void openOrFocusFile(ed.relative_path)}
                                          style={{
                                            display: "flex",
                                            alignItems: "center",
                                            gap: "6px",
                                            background: "none",
                                            border: "none",
                                            color: "#e6edf3",
                                            cursor: "pointer",
                                            padding: 0,
                                            fontSize: "11.5px",
                                            fontWeight: 600,
                                          }}
                                        >
                                          <FileTypeBadge path={ed.relative_path} />
                                          <span>{ed.relative_path}</span>
                                        </button>

                                        <div style={{ display: "flex", alignItems: "center", gap: "5px" }}>
                                          {typeof ed.previous_content === "string" && (
                                            <button
                                              type="button"
                                              className="ide-btn"
                                              style={{ padding: "2px 6px", fontSize: "10px" }}
                                              onClick={() =>
                                                setExpandedDiffKey(isDiffOpen ? null : editKey)
                                              }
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
                                              onClick={() => void handleRevertAiEdit(msg.id, ed)}
                                            >
                                              ↺ Revert
                                            </button>
                                          ) : (
                                            <span
                                              style={{
                                                color: isReverted
                                                  ? "#fbbf24"
                                                  : ed.applied
                                                    ? "#3fb950"
                                                    : "#8b949e",
                                                fontSize: "10.5px",
                                                fontWeight: 700,
                                              }}
                                            >
                                              {isReverted ? "Reverted" : ed.applied ? "Applied" : "Skipped"}
                                            </span>
                                          )}
                                        </div>
                                      </div>

                                      {isDiffOpen && typeof ed.previous_content === "string" && (
                                        <div
                                          style={{
                                            marginTop: "6px",
                                            display: "grid",
                                            gridTemplateColumns: "1fr 1fr",
                                            gap: "6px",
                                            fontSize: "10px",
                                          }}
                                        >
                                          <pre
                                            style={{
                                              margin: 0,
                                              padding: "6px",
                                              borderRadius: "4px",
                                              background: "rgba(244,93,93,0.08)",
                                              border: "1px solid rgba(244,93,93,0.28)",
                                              maxHeight: "140px",
                                              overflow: "auto",
                                              color: "#fca5a5",
                                            }}
                                          >
                                            {ed.previous_content}
                                          </pre>
                                          <pre
                                            style={{
                                              margin: 0,
                                              padding: "6px",
                                              borderRadius: "4px",
                                              background: "rgba(30,169,82,0.08)",
                                              border: "1px solid rgba(30,169,82,0.28)",
                                              maxHeight: "140px",
                                              overflow: "auto",
                                              color: "#86efac",
                                            }}
                                          >
                                            {ed.updated_content ?? ""}
                                          </pre>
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
                        <div>
                          <div style={{ fontSize: "12.5px", lineHeight: 1.5, color: "#e6edf3" }}>
                            {msg.text}
                          </div>
                          {activeFile && (
                            <div style={{ display: "flex", justifyContent: "flex-end", marginTop: "6px" }}>
                              <span
                                style={{
                                  display: "inline-flex",
                                  alignItems: "center",
                                  gap: "5px",
                                  fontSize: "10.5px",
                                  padding: "2px 7px",
                                  borderRadius: "4px",
                                  background: "#10131b",
                                  border: "1px solid #252b38",
                                  color: "#c9d1d9",
                                }}
                              >
                                <FileTypeBadge path={activeFile} />
                                {fileBasename(activeFile)}
                              </span>
                            </div>
                          )}
                        </div>
                      )}
                    </div>
                  );
                })}

                {aiRunning && (
                  <div className="ai-timeline-card" data-testid="ai-live-activity">
                    <div
                      style={{
                        display: "flex",
                        justifyContent: "space-between",
                        alignItems: "center",
                        marginBottom: aiLiveSteps.length > 0 ? "7px" : 0,
                      }}
                    >
                      <span style={{ display: "inline-flex", alignItems: "center", gap: "8px", fontSize: "11.5px", fontWeight: 700, color: "#93c5fd" }}>
                        <span className="ai-spinner" />
                        <span>{aiLiveStatus ?? "Working on task..."}</span>
                      </span>
                      <button
                        type="button"
                        className="ide-btn ide-btn-danger"
                        style={{ padding: "2px 7px", fontSize: "10.5px" }}
                        onClick={handleStopAi}
                      >
                        Stop
                      </button>
                    </div>

                    {aiLiveSteps.length > 0 && (
                      <div style={{ display: "flex", flexDirection: "column", gap: "4px" }}>
                        {aiLiveSteps.map((st) => (
                          <div key={`${st.step}-${st.tool}-${st.target}`} className="ai-step-row">
                            <span style={{ display: "inline-flex", alignItems: "center", gap: "6px", minWidth: 0 }}>
                              <ToolTaskPill tool={st.tool} />
                              <span
                                style={{
                                  color: st.status === "running" ? "#e6edf3" : "#b7c0cd",
                                  overflow: "hidden",
                                  textOverflow: "ellipsis",
                                  whiteSpace: "nowrap",
                                }}
                              >
                                {st.status === "running"
                                  ? `${friendlyToolVerb(st.tool)} ${st.target}...`
                                  : st.summary ?? st.target}
                              </span>
                            </span>
                            {st.status === "running" ? (
                              <span className="ai-spinner" />
                            ) : (
                              <span style={{ color: st.status === "done" ? "#3fb950" : "#f97583", fontWeight: 800 }}>
                                {st.status === "done" ? "✓" : "✕"}
                              </span>
                            )}
                          </div>
                        ))}
                      </div>
                    )}
                  </div>
                )}
                <div ref={aiChatEndRef} />
              </div>

              {/* Bottom Composer Card */}
              <div
                style={{
                  margin: "0 10px 10px",
                  border: "1px solid #252b38",
                  borderRadius: "9px",
                  background: "#141821",
                  padding: "8px 10px",
                  display: "flex",
                  flexDirection: "column",
                  gap: "7px",
                  position: "relative",
                }}
              >
                {contextPickerOpen && (
                  <div
                    style={{
                      position: "absolute",
                      bottom: "100%",
                      left: 0,
                      marginBottom: "6px",
                      width: "240px",
                      maxHeight: "220px",
                      overflowY: "auto",
                      background: "#141821",
                      border: "1px solid #2a3142",
                      borderRadius: "7px",
                      padding: "4px",
                      boxShadow: "0 10px 24px rgba(0,0,0,0.45)",
                      zIndex: 30,
                    }}
                  >
                    {files.map((f) => {
                      const included = contextFiles.includes(f.relative_path);
                      return (
                        <button
                          key={f.relative_path}
                          type="button"
                          onClick={() => {
                            setContextFiles((prev) =>
                              included
                                ? prev.filter((p) => p !== f.relative_path)
                                : [...prev, f.relative_path],
                            );
                          }}
                          style={{
                            ...menuItemStyle,
                            justifyContent: "space-between",
                            color: included ? "#79c0ff" : "#c9d1d9",
                          }}
                        >
                          <span style={{ display: "flex", alignItems: "center", gap: "6px" }}>
                            <FileTypeBadge path={f.relative_path} />
                            {f.relative_path}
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
                    onClick={() => setContextPickerOpen((v) => !v)}
                    style={{
                      fontSize: "11px",
                      padding: "2px 8px",
                      borderRadius: "5px",
                      border: "1px solid #272d3d",
                      background: "#1a1f2b",
                      color: "#c9d1d9",
                      cursor: "pointer",
                    }}
                  >
                    Add Context...
                  </button>
                  {contextFiles.map((cf) => (
                    <span
                      key={cf}
                      style={{
                        display: "inline-flex",
                        alignItems: "center",
                        gap: "5px",
                        fontSize: "11px",
                        padding: "2px 7px",
                        borderRadius: "5px",
                        background: "#1c2230",
                        border: "1px solid #2c3549",
                        color: "#e6edf3",
                      }}
                    >
                      <FileTypeBadge path={cf} />
                      {fileBasename(cf)}
                      <button
                        type="button"
                        onClick={() => setContextFiles((prev) => prev.filter((p) => p !== cf))}
                        style={{
                          background: "none",
                          border: "none",
                          color: "#8b949e",
                          cursor: "pointer",
                          padding: 0,
                          fontSize: "11px",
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
                    setAiQuestion(val);
                    if (val.endsWith("@")) setContextPickerOpen(true);
                  }}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && !e.shiftKey) {
                      e.preventDefault();
                      void handleAskAi();
                    }
                  }}
                  placeholder="@ to add context"
                  style={{
                    width: "100%",
                    resize: "none",
                    background: "transparent",
                    color: "#e6edf3",
                    border: "none",
                    padding: "2px 0",
                    fontSize: "12.5px",
                    outline: "none",
                  }}
                />

                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                  <span style={{ fontSize: "11px", color: "#8b949e" }}>
                    {resolveAiMode(policy) === "write_code"
                      ? "∞ Agent (Write Code Allowed)"
                      : "∞ Agent (Read-Only)"}
                  </span>
                  {aiRunning ? (
                    <button
                      type="button"
                      className="ide-btn ide-btn-danger"
                      style={{ padding: "3px 10px", fontSize: "11.5px" }}
                      onClick={handleStopAi}
                    >
                      ■ Stop
                    </button>
                  ) : (
                    <button
                      type="button"
                      className="ide-btn ide-btn-blue"
                      style={{ padding: "3px 9px", fontSize: "11.5px" }}
                      disabled={Boolean(busyAction) || !aiQuestion.trim()}
                      onClick={() => void handleAskAi()}
                    >
                      ↑
                    </button>
                  )}
                </div>
              </div>
            </div>
          )}

          {/* Tab 2: Preview */}
          {rightTab === "preview" && (
            <div style={{ flex: 1, minHeight: 0, display: "flex", flexDirection: "column" }}>
              <div
                style={{
                  padding: "8px 12px",
                  borderBottom: "1px solid var(--border)",
                  background: "#121620",
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: "8px",
                }}
              >
                <span style={{ fontSize: "12px", fontWeight: 600, color: runtime.preview_active ? "#27d96b" : "#c9d1d9" }}>
                  {runtime.preview_active ? "App Running" : "Application Preview"}
                </span>
                <div style={{ display: "flex", gap: "6px" }}>
                  {runtime.preview_active && runtime.preview_url ? (
                    <>
                      <button
                        type="button"
                        className="ide-btn"
                        disabled={Boolean(busyAction)}
                        onClick={() => void handleRestartPreview()}
                        title="Save files and restart server"
                      >
                        ↻ Restart Server
                      </button>
                      <button
                        type="button"
                        className="ide-btn"
                        onClick={() => setPreviewKey((k) => k + 1)}
                      >
                        Reload
                      </button>
                      <button
                        type="button"
                        className="ide-btn ide-btn-danger"
                        disabled={Boolean(busyAction)}
                        onClick={handleStopPreview}
                      >
                        Stop
                      </button>
                    </>
                  ) : (
                    <button
                      type="button"
                      className="ide-btn ide-btn-primary"
                      disabled={Boolean(busyAction) || workspaceState === "FROZEN"}
                      onClick={handleStartPreview}
                    >
                      ▶ Start Preview
                    </button>
                  )}
                </div>
              </div>

              {runtime.preview_active && runtime.preview_url ? (
                <div style={{ flex: 1, minHeight: 0, display: "flex", flexDirection: "column" }}>
                  <div
                    style={{
                      padding: "5px 10px",
                      borderBottom: "1px solid var(--border)",
                      fontSize: "11px",
                      color: "#8b949e",
                      display: "flex",
                      justifyContent: "space-between",
                      alignItems: "center",
                    }}
                  >
                    <span style={{ fontFamily: "monospace", overflow: "hidden", textOverflow: "ellipsis" }}>
                      {runtime.preview_url}
                    </span>
                    <div style={{ display: "flex", gap: "10px", alignItems: "center" }}>
                      <button
                        type="button"
                        onClick={() => {
                          if (workspaceId && token) {
                            void client
                              .request<{ runtime: WorkspaceRuntimeInfo }>(`/v1/workspaces/${workspaceId}`, { token })
                              .then((res) => setRuntime(res.runtime))
                              .catch(() => {});
                          }
                        }}
                        style={{
                          background: "none",
                          border: "none",
                          color: "#8b949e",
                          cursor: "pointer",
                          fontSize: "11px",
                          padding: 0,
                        }}
                      >
                        Refresh Logs
                      </button>
                      <a
                        href={runtime.preview_url}
                        target="_blank"
                        rel="noreferrer"
                        style={{ color: "#4f9cf9", textDecoration: "none", flexShrink: 0 }}
                      >
                        Open ↗
                      </a>
                    </div>
                  </div>
                  <iframe
                    key={previewKey}
                    title="Application Preview"
                    src={runtime.preview_url}
                    style={{ flex: 1, border: "none", width: "100%", background: "#ffffff" }}
                  />
                  {runtime.preview_logs && (
                    <div
                      style={{
                        borderTop: "1px solid var(--border)",
                        background: "#0d1117",
                        maxHeight: "130px",
                        overflow: "auto",
                        padding: "6px 10px",
                      }}
                    >
                      <div style={{ fontSize: "10.5px", fontWeight: 700, color: "#8b949e", marginBottom: "4px" }}>
                        PREVIEW SERVER LOGS
                      </div>
                      <pre
                        style={{
                          margin: 0,
                          fontSize: "11px",
                          color: runtime.preview_logs.includes("Error") ? "#f97583" : "#9aa4b2",
                          whiteSpace: "pre-wrap",
                        }}
                      >
                        {runtime.preview_logs}
                      </pre>
                    </div>
                  )}
                </div>
              ) : (
                <div style={{ flex: 1, display: "grid", placeItems: "center", padding: "24px", textAlign: "center" }}>
                  <div style={{ maxWidth: "480px", width: "100%" }}>
                    <p style={{ margin: "0 0 12px", color: "#9aa4b2", fontSize: "12.5px" }}>
                      Start the application server to inspect your storefront &amp; API live.
                    </p>
                    <button
                      type="button"
                      className="ide-btn ide-btn-primary"
                      disabled={Boolean(busyAction) || workspaceState === "FROZEN"}
                      onClick={handleStartPreview}
                    >
                      ▶ Start Preview
                    </button>
                    {runtime.preview_logs && (
                      <pre
                        style={{
                          marginTop: "12px",
                          textAlign: "left",
                          background: "#0d1117",
                          border: "1px solid #30363d",
                          borderRadius: "6px",
                          padding: "8px 10px",
                          maxHeight: "180px",
                          overflow: "auto",
                          fontSize: "11px",
                          color: "#f97583",
                          whiteSpace: "pre-wrap",
                        }}
                      >
                        {runtime.preview_logs}
                      </pre>
                    )}
                  </div>
                </div>
              )}
            </div>
          )}

          {/* Tab 3: Test Cases */}
          {rightTab === "tests" && (
            <div
              style={{
                flex: 1,
                overflowY: "auto",
                padding: "12px",
                display: "flex",
                flexDirection: "column",
                gap: "10px",
              }}
            >
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <strong style={{ fontSize: "12.5px" }}>Public Test Cases</strong>
                <button
                  type="button"
                  className="hr-run-tests-btn"
                  disabled={Boolean(busyAction)}
                  onClick={handleRunTests}
                >
                  ▶ Run Tests
                </button>
              </div>

              <div style={{ display: "flex", flexDirection: "column", gap: "6px" }}>
                {testCases.map((tc) => {
                  const selected = selectedCase?.id === tc.id;
                  return (
                    <button
                      key={tc.id}
                      type="button"
                      onClick={() => setSelectedCaseId(tc.id)}
                      style={{
                        textAlign: "left",
                        background: selected ? "#171c28" : "#12151e",
                        border: `1px solid ${
                          tc.status === "passed"
                            ? "#1ea952"
                            : tc.status === "failed"
                              ? "#f45d5d"
                              : selected
                                ? "#3b82f6"
                                : "#202532"
                        }`,
                        borderRadius: "6px",
                        padding: "8px 10px",
                        cursor: "pointer",
                        color: "var(--text-main)",
                      }}
                    >
                      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: "8px" }}>
                        <span style={{ fontSize: "12px", fontWeight: 600 }}>{tc.name}</span>
                        <span
                          style={{
                            fontSize: "10px",
                            fontWeight: 700,
                            padding: "2px 6px",
                            borderRadius: "4px",
                            textTransform: "uppercase",
                            background:
                              tc.status === "passed"
                                ? "rgba(30,169,82,0.18)"
                                : tc.status === "failed"
                                  ? "rgba(244,93,93,0.18)"
                                  : "#1d222e",
                            color:
                              tc.status === "passed"
                                ? "#27d96b"
                                : tc.status === "failed"
                                  ? "#ff8585"
                                  : "#8b949e",
                          }}
                        >
                          {tc.status}
                        </span>
                      </div>
                      {tc.output && (
                        <div
                          style={{
                            marginTop: "5px",
                            fontFamily: "monospace",
                            fontSize: "11px",
                            color: tc.status === "failed" ? "#ffb4a9" : "#93c5fd",
                          }}
                        >
                          {tc.output}
                        </div>
                      )}
                    </button>
                  );
                })}
              </div>

              <div
                style={{
                  background: "#12151e",
                  border: "1px dashed #293042",
                  borderRadius: "6px",
                  padding: "9px 11px",
                }}
              >
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: "8px" }}>
                  <span style={{ fontSize: "12px", fontWeight: 600, color: "#d2a8ff" }}>
                    🔒 Hidden Test Cases ({hiddenTestCount})
                  </span>
                  <button
                    type="button"
                    className="ide-btn ide-btn-blue"
                    style={{ padding: "2px 8px", fontSize: "11px" }}
                    disabled={Boolean(busyAction) || workspaceState === "FROZEN"}
                    onClick={() => void handleCheckHiddenTests()}
                  >
                    Test Hidden Cases
                  </button>
                </div>
                {hiddenCheck && (
                  <div
                    style={{
                      marginTop: "6px",
                      fontSize: "11.5px",
                      color:
                        hiddenCheck.passed_tests === hiddenCheck.total_tests
                          ? "#27d96b"
                          : "#fbbf24",
                    }}
                  >
                    Last check: {hiddenCheck.passed_tests}/{hiddenCheck.total_tests} hidden tests passed ({hiddenCheck.duration_ms}ms)
                  </div>
                )}
              </div>

              {lastRunOutput && (
                <pre
                  style={{
                    margin: 0,
                    padding: "10px",
                    borderRadius: "6px",
                    background: "#080a0e",
                    border: "1px solid var(--border)",
                    fontSize: "11px",
                    fontFamily: "monospace",
                    overflowX: "auto",
                    maxHeight: "200px",
                    color: lastRunOutput.exit_code === 0 ? "#a5f3fc" : "#ffb4a9",
                  }}
                >
                  {lastRunOutput.stdout || lastRunOutput.stderr || "(no output)"}
                </pre>
              )}
            </div>
          )}
        </aside>
      </div>
    </div>
  );
}

function friendlyToolVerb(tool: string): string {
  switch (tool) {
    case "list_files":
      return "Listing workspace";
    case "read_file":
      return "Reading";
    case "search_code":
      return "Searching";
    case "run_public_tests":
      return "Running";
    case "edit_file":
      return "Editing";
    default:
      return "Running";
  }
}

function ToolTaskPill({ tool }: { tool: string }) {
  const palette: Record<string, { label: string; bg: string; color: string }> = {
    list_files: { label: "LS", bg: "rgba(139,148,158,0.16)", color: "#c9d1d9" },
    read_file: { label: "READ", bg: "rgba(56,139,253,0.16)", color: "#79c0ff" },
    search_code: { label: "GREP", bg: "rgba(163,113,247,0.18)", color: "#d2a8ff" },
    run_public_tests: { label: "TEST", bg: "rgba(226,168,50,0.18)", color: "#fbbf24" },
    edit_file: { label: "EDIT", bg: "rgba(30,169,82,0.18)", color: "#3fb950" },
  };
  const cfg = palette[tool] ?? { label: "CMD", bg: "#1c2230", color: "#93c5fd" };
  return (
    <span
      style={{
        fontSize: "9.5px",
        fontWeight: 800,
        fontFamily: "monospace",
        padding: "1px 5px",
        borderRadius: "4px",
        background: cfg.bg,
        color: cfg.color,
        flexShrink: 0,
      }}
    >
      {cfg.label}
    </span>
  );
}

function ConclusionMetric({
  label,
  value,
  sub,
  accent,
}: {
  label: string;
  value: string;
  sub?: string;
  accent?: string;
}) {
  return (
    <div
      style={{
        background: "#131722",
        border: "1px solid #222a3a",
        borderRadius: "9px",
        padding: "12px 14px",
      }}
    >
      <div style={{ fontSize: "10.5px", color: "#8b949e", marginBottom: "4px", textTransform: "uppercase", letterSpacing: "0.04em" }}>
        {label}
      </div>
      <div style={{ fontSize: "15px", fontWeight: 700, color: accent ?? "#f0f6fc" }}>{value}</div>
      {sub && (
        <div style={{ fontSize: "11px", color: "#8b949e", marginTop: "4px", wordBreak: "break-word" }}>
          {sub}
        </div>
      )}
    </div>
  );
}

function ActivityIconBtn({
  active,
  title,
  onClick,
  children,
}: {
  active: boolean;
  title: string;
  onClick: () => void;
  children: React.ReactNode;
}) {
  return (
    <button
      type="button"
      title={title}
      onClick={onClick}
      style={{
        width: "28px",
        height: "28px",
        borderRadius: "5px",
        border: active ? "1px solid #2b3242" : "1px solid transparent",
        background: active ? "#181d27" : "transparent",
        color: active ? "#ffffff" : "#6e7681",
        cursor: "pointer",
        display: "grid",
        placeItems: "center",
      }}
    >
      {children}
    </button>
  );
}

const loginInputStyle: React.CSSProperties = {
  width: "100%",
  background: "#141821",
  color: "#e6edf3",
  border: "1px solid #262c3a",
  borderRadius: "6px",
  padding: "9px 11px",
  fontSize: "13px",
  outline: "none",
};

const menuItemStyle: React.CSSProperties = {
  width: "100%",
  textAlign: "left",
  background: "transparent",
  border: "none",
  borderRadius: "5px",
  color: "#e6edf3",
  padding: "6px 8px",
  fontSize: "11.5px",
  cursor: "pointer",
  display: "flex",
  alignItems: "center",
  gap: "6px",
};
