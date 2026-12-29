import type {
  AiAgentStepDto,
  AiAuditLogRecord,
  AiProposedEditDto,
  CandidateDossierResponse,
  CandidateInvite,
  MonitoringPolicy,
} from "@platform/api-client";
import { useState } from "react";

interface CandidateDossierViewProps {
  dossier: CandidateDossierResponse;
  busy: boolean;
  onClose: () => void;
  onUpdatePolicy: (invite: CandidateInvite, next: MonitoringPolicy) => Promise<void>;
  onResetSession: (invite: CandidateInvite) => Promise<void>;
  onLockSession: (invite: CandidateInvite) => Promise<void>;
  onDeleteInvite: (invite: CandidateInvite) => Promise<void>;
  onRefresh: (invite: CandidateInvite) => Promise<void>;
}

function parseAiAuditPayload(log: AiAuditLogRecord): {
  edits: AiProposedEditDto[];
  steps: AiAgentStepDto[];
} {
  if (Array.isArray(log.proposed_edits_json)) {
    return { edits: log.proposed_edits_json, steps: [] };
  }
  const obj = log.proposed_edits_json ?? {};
  return {
    edits: Array.isArray(obj.edits) ? obj.edits : [],
    steps: Array.isArray(obj.agent_steps) ? obj.agent_steps : [],
  };
}

function formatDurationUsed(startedAt: string | null, submittedAt: string | null): string {
  if (!startedAt) return "Not started";
  const start = new Date(startedAt).getTime();
  const end = submittedAt ? new Date(submittedAt).getTime() : Date.now();
  if (Number.isNaN(start) || Number.isNaN(end) || end < start) return "—";
  const secs = Math.floor((end - start) / 1000);
  const mins = Math.floor(secs / 60);
  const remSecs = secs % 60;
  return `${mins}m ${remSecs}s`;
}

export function CandidateDossierView({
  dossier,
  busy,
  onClose,
  onUpdatePolicy,
  onResetSession,
  onLockSession,
  onDeleteInvite,
  onRefresh,
}: CandidateDossierViewProps) {
  const [tab, setTab] = useState<"overview" | "diff" | "ai" | "events">("overview");
  const inv = dossier.invite;
  const totalAiTokens = dossier.ai_logs.reduce((acc, item) => acc + (item.total_tokens || 0), 0);
  const chronologicalAi = [...dossier.ai_logs].reverse();
  const diffFiles =
    dossier.submissions[0]?.code_diff_json?.modified_files ??
    dossier.live_code_diff?.modified_files ??
    [];

  const aiMode =
    !inv.monitoring_policy.ai_assistant_enabled || inv.monitoring_policy.ai_mode === "disabled"
      ? "disabled"
      : inv.monitoring_policy.ai_mode === "write_code"
        ? "write_code"
        : "read_only";

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: "16px" }} data-testid="candidate-dossier">
      {/* Header Banner */}
      <section className="rc-card" style={{ padding: "16px 20px" }}>
        <div
          style={{
            display: "flex",
            justifyContent: "space-between",
            alignItems: "flex-start",
            flexWrap: "wrap",
            gap: "12px",
          }}
        >
          <div>
            <div style={{ display: "flex", alignItems: "center", gap: "8px", marginBottom: "6px" }}>
              <button
                type="button"
                className="rc-btn"
                style={{ padding: "4px 10px", fontSize: "11.5px" }}
                onClick={onClose}
              >
                ← Back to Candidates
              </button>
              <span
                className="rc-pill"
                style={{
                  background:
                    inv.status === "SUBMITTED"
                      ? "rgba(30,169,82,0.18)"
                      : inv.status === "LOCKED"
                        ? "rgba(244,93,93,0.18)"
                        : inv.status === "STARTED"
                          ? "rgba(59,130,246,0.18)"
                          : "#1c2333",
                  color:
                    inv.status === "SUBMITTED"
                      ? "#25d366"
                      : inv.status === "LOCKED"
                        ? "#f45d5d"
                        : inv.status === "STARTED"
                          ? "#60a5fa"
                          : "#c9d1d9",
                }}
              >
                {inv.status}
              </span>
              <span style={{ fontFamily: "monospace", fontSize: "12px", color: "#60a5fa" }}>
                {inv.invite_code}
              </span>
            </div>
            <h2 style={{ margin: "0 0 3px", fontSize: "17px" }}>
              {inv.candidate_name}{" "}
              <span style={{ color: "var(--text-muted)", fontWeight: 400, fontSize: "13.5px" }}>
                ({inv.candidate_email})
              </span>
            </h2>
            <div style={{ fontSize: "12px", color: "var(--text-muted)" }}>
              Assessment: <strong style={{ color: "#e6edf3" }}>{inv.assessment_title}</strong> •
              Duration Allowed: {inv.duration_minutes}m • Active Time:{" "}
              <strong>{formatDurationUsed(inv.started_at, inv.submitted_at)}</strong>
            </div>
          </div>

          <div style={{ display: "flex", gap: "8px", flexWrap: "wrap" }}>
            <button
              type="button"
              className="rc-btn"
              style={{ padding: "6px 11px", fontSize: "12px" }}
              disabled={busy}
              onClick={() => void onRefresh(inv)}
            >
              ↻ Refresh Dossier
            </button>
            <button
              type="button"
              className="rc-btn"
              style={{
                padding: "6px 11px",
                fontSize: "12px",
                borderColor: "rgba(226,168,50,0.45)",
                color: "#fbbf24",
              }}
              disabled={busy}
              onClick={() => void onResetSession(inv)}
            >
              ↺ Reset Test Session
            </button>
            {inv.status !== "LOCKED" && (
              <button
                type="button"
                className="rc-btn"
                style={{
                  padding: "6px 11px",
                  fontSize: "12px",
                  borderColor: "rgba(244,93,93,0.4)",
                  color: "#f97583",
                }}
                disabled={busy}
                onClick={() => void onLockSession(inv)}
              >
                Lock Session
              </button>
            )}
            <button
              type="button"
              className="rc-btn"
              style={{
                padding: "6px 11px",
                fontSize: "12px",
                background: "rgba(244,93,93,0.14)",
                borderColor: "rgba(244,93,93,0.45)",
                color: "#ff8585",
              }}
              disabled={busy}
              onClick={() => void onDeleteInvite(inv)}
            >
              Delete Identity &amp; Session
            </button>
          </div>
        </div>

        {/* Summary Metrics Strip */}
        <div
          style={{
            display: "grid",
            gridTemplateColumns: "repeat(auto-fit, minmax(145px, 1fr))",
            gap: "10px",
            marginTop: "14px",
          }}
        >
          <MiniMetric
            label="Hidden Score"
            value={inv.submission_score ?? "Pending"}
            accent={inv.submission_score ? "#25d366" : undefined}
          />
          <MiniMetric
            label="Public Tests"
            value={`${inv.last_test_passed}/${inv.last_test_total}`}
          />
          <MiniMetric
            label="AI Chats & Tokens"
            value={`${dossier.ai_logs.length} turns`}
            sub={`${totalAiTokens.toLocaleString()} tokens`}
            accent="#79c0ff"
          />
          <MiniMetric
            label="Code Files Changed"
            value={String(diffFiles.length)}
            accent="#fbbf24"
          />
          <MiniMetric
            label="Proctor Telemetry"
            value={`${inv.tab_switch_count}/${inv.monitoring_policy.max_tab_switches} tabs`}
            sub={`${inv.paste_event_count} paste • ${inv.reset_count} resets`}
            accent={
              inv.tab_switch_count >= inv.monitoring_policy.max_tab_switches
                ? "#f45d5d"
                : undefined
            }
          />
        </div>

        {/* Section Tabs */}
        <div style={{ display: "flex", gap: "6px", marginTop: "14px", flexWrap: "wrap" }}>
          {(
            [
              ["overview", "Overview & Policy Controls"],
              ["ai", `AI Chat & Agent Transcript (${dossier.ai_logs.length})`],
              ["diff", `Code Diffs (${diffFiles.length})`],
              ["events", `Audit Timeline (${dossier.events.length})`],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              type="button"
              className={`rc-btn ${tab === id ? "rc-btn-primary" : ""}`}
              style={{ padding: "6px 12px", fontSize: "12px" }}
              onClick={() => setTab(id)}
            >
              {label}
            </button>
          ))}
        </div>
      </section>

      {tab === "overview" && (
        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "16px" }}>
          <section className="rc-card">
            <h3 style={{ margin: "0 0 10px", fontSize: "14px" }}>
              Live Monitoring &amp; AI Policy Override
            </h3>
            <p style={{ margin: "0 0 12px", fontSize: "12px", color: "var(--text-muted)" }}>
              Changes take effect immediately on the candidate's active workspace and AI agent.
            </p>
            <div style={{ display: "flex", flexDirection: "column", gap: "9px", fontSize: "12.5px" }}>
              <label style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span>Tab-Switch Proctoring</span>
                <input
                  type="checkbox"
                  checked={inv.monitoring_policy.track_tab_switches}
                  onChange={() =>
                    void onUpdatePolicy(inv, {
                      ...inv.monitoring_policy,
                      track_tab_switches: !inv.monitoring_policy.track_tab_switches,
                    })
                  }
                />
              </label>
              <label style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span>Auto-Lock When Tab Limit Exceeded</span>
                <input
                  type="checkbox"
                  checked={inv.monitoring_policy.auto_lock_on_tab_limit ?? true}
                  onChange={() =>
                    void onUpdatePolicy(inv, {
                      ...inv.monitoring_policy,
                      auto_lock_on_tab_limit: !(inv.monitoring_policy.auto_lock_on_tab_limit ?? true),
                    })
                  }
                />
              </label>
              <label style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span>Copy / Paste Audit</span>
                <input
                  type="checkbox"
                  checked={inv.monitoring_policy.track_copy_paste}
                  onChange={() =>
                    void onUpdatePolicy(inv, {
                      ...inv.monitoring_policy,
                      track_copy_paste: !inv.monitoring_policy.track_copy_paste,
                    })
                  }
                />
              </label>
              <label style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span>Terminal Access</span>
                <input
                  type="checkbox"
                  checked={inv.monitoring_policy.terminal_enabled}
                  onChange={() =>
                    void onUpdatePolicy(inv, {
                      ...inv.monitoring_policy,
                      terminal_enabled: !inv.monitoring_policy.terminal_enabled,
                    })
                  }
                />
              </label>
              <label style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span>Live Preview</span>
                <input
                  type="checkbox"
                  checked={inv.monitoring_policy.preview_enabled}
                  onChange={() =>
                    void onUpdatePolicy(inv, {
                      ...inv.monitoring_policy,
                      preview_enabled: !inv.monitoring_policy.preview_enabled,
                    })
                  }
                />
              </label>
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: "8px" }}>
                <span>AI Mode</span>
                <select
                  className="rc-input"
                  style={{ width: "200px", padding: "5px 8px", fontSize: "12px" }}
                  value={aiMode}
                  onChange={(e) => {
                    const nextMode = e.target.value;
                    void onUpdatePolicy(inv, {
                      ...inv.monitoring_policy,
                      ai_mode: nextMode,
                      ai_assistant_enabled: nextMode !== "disabled",
                    });
                  }}
                >
                  <option value="disabled">No AI (Disabled)</option>
                  <option value="read_only">Read-Only Agent</option>
                  <option value="write_code">Autonomous Write-Code Agent</option>
                </select>
              </div>
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: "8px" }}>
                <span>AI Calibration Profile</span>
                <select
                  className="rc-input"
                  style={{ width: "200px", padding: "5px 8px", fontSize: "12px" }}
                  value={inv.monitoring_policy.ai_behavior_profile ?? "helpful"}
                  onChange={(e) =>
                    void onUpdatePolicy(inv, {
                      ...inv.monitoring_policy,
                      ai_behavior_profile: e.target.value,
                    })
                  }
                >
                  <option value="helpful">Helpful &amp; Accurate</option>
                  <option value="subtle_misdirection">Test Candidate (Subtle Misdirection)</option>
                  <option value="socratic">Socratic Tutoring</option>
                </select>
              </div>
            </div>
          </section>

          <section className="rc-card">
            <h3 style={{ margin: "0 0 10px", fontSize: "14px" }}>
              Final Submission &amp; Timing Record
            </h3>
            <div style={{ fontSize: "12px", color: "var(--text-muted)", lineHeight: 1.7, marginBottom: "10px" }}>
              <div>Invited: {new Date(inv.created_at).toLocaleString()}</div>
              <div>
                Started: {inv.started_at ? new Date(inv.started_at).toLocaleString() : "Pending"}
              </div>
              <div>
                Submitted:{" "}
                {inv.submitted_at ? new Date(inv.submitted_at).toLocaleString() : "Pending"}
              </div>
            </div>
            {dossier.submissions.length === 0 ? (
              <div style={{ padding: "14px", borderRadius: "8px", background: "#0b0f18", border: "1px solid var(--border)", fontSize: "12.5px", color: "var(--text-muted)" }}>
                No final submission persisted yet. Candidates can run intermediate hidden checks before clicking Finish Test.
              </div>
            ) : (
              <div style={{ display: "flex", flexDirection: "column", gap: "8px" }}>
                {dossier.submissions.map((sub) => (
                  <div
                    key={sub.submission_id}
                    style={{
                      background: "#0b0f18",
                      border: "1px solid var(--border)",
                      borderRadius: "8px",
                      padding: "10px 12px",
                      fontSize: "12px",
                    }}
                  >
                    <div style={{ display: "flex", justifyContent: "space-between", fontWeight: 700, marginBottom: "4px" }}>
                      <span style={{ color: "#25d366" }}>
                        {sub.passed_tests}/{sub.total_tests} Hidden Tests Passed
                      </span>
                      <span style={{ color: "var(--text-muted)", fontFamily: "monospace" }}>
                        {sub.duration_ms}ms
                      </span>
                    </div>
                    <div style={{ color: "#c9d1d9", marginBottom: "4px" }}>
                      {sub.candidate_visible_summary}
                    </div>
                    <div style={{ fontSize: "11px", color: "var(--text-muted)", fontFamily: "monospace" }}>
                      Digest: {sub.content_digest.slice(0, 18)}...
                    </div>
                  </div>
                ))}
              </div>
            )}
          </section>
        </div>
      )}

      {tab === "ai" && (
        <section className="rc-card" data-testid="dossier-ai-transcript">
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: "12px" }}>
            <div>
              <h3 style={{ margin: 0, fontSize: "14.5px" }}>
                Complete AI Session Transcript &amp; Tool Audit
              </h3>
              <div style={{ fontSize: "11.5px", color: "var(--text-muted)" }}>
                Every prompt, tool step executed by Gemini, file edits, token count, and active calibration policy
              </div>
            </div>
            <span className="rc-badge">{totalAiTokens.toLocaleString()} total tokens</span>
          </div>

          {chronologicalAi.length === 0 ? (
            <div style={{ padding: "20px", textAlign: "center", color: "var(--text-muted)", fontSize: "12.5px" }}>
              No AI conversations recorded in this session yet.
            </div>
          ) : (
            <div style={{ display: "flex", flexDirection: "column", gap: "12px" }}>
              {chronologicalAi.map((item, idx) => {
                const { edits, steps } = parseAiAuditPayload(item);
                return (
                  <div
                    key={item.audit_id}
                    style={{
                      background: "#0b0f18",
                      border: "1px solid var(--border)",
                      borderRadius: "9px",
                      padding: "12px 14px",
                      fontSize: "12.5px",
                    }}
                  >
                    <div style={{ display: "flex", justifyContent: "space-between", flexWrap: "wrap", gap: "8px", marginBottom: "8px", fontSize: "11px", color: "var(--text-muted)" }}>
                      <span style={{ display: "inline-flex", gap: "8px", alignItems: "center" }}>
                        <strong style={{ color: "#93c5fd" }}>Turn #{idx + 1}</strong>
                        <span className="rc-pill" style={{ background: "#171f31", color: "#c9d1d9" }}>
                          {item.policy_mode}
                        </span>
                        <code>{item.model}</code>
                        <span>{item.total_tokens.toLocaleString()} tokens</span>
                      </span>
                      <span>{new Date(item.created_at).toLocaleString()}</span>
                    </div>

                    <div style={{ background: "#121826", padding: "8px 10px", borderRadius: "6px", marginBottom: "8px" }}>
                      <strong style={{ color: "#60a5fa" }}>Candidate Prompt:</strong>{" "}
                      <span>{item.question}</span>
                    </div>

                    {steps.length > 0 && (
                      <div style={{ marginBottom: "8px", padding: "8px 10px", borderRadius: "6px", background: "#0e131e", border: "1px solid #1f2738" }}>
                        <div style={{ fontSize: "11px", color: "var(--text-muted)", fontWeight: 700, marginBottom: "4px" }}>
                          Agent Tool Steps ({steps.length})
                        </div>
                        <div style={{ display: "flex", flexWrap: "wrap", gap: "6px" }}>
                          {steps.map((st) => (
                            <span
                              key={`${st.step}-${st.tool}-${st.target}`}
                              style={{
                                fontSize: "11px",
                                padding: "2px 8px",
                                borderRadius: "5px",
                                background: "#141b29",
                                border: `1px solid ${st.ok ? "#243047" : "rgba(244,93,93,0.45)"}`,
                                color: st.ok ? "#c9d1d9" : "#fca5a5",
                              }}
                            >
                              <code>{st.tool}</code>: {st.summary}
                            </span>
                          ))}
                        </div>
                      </div>
                    )}

                    {edits.length > 0 && (
                      <div style={{ marginBottom: "8px", fontSize: "11.5px", color: "#3fb950" }}>
                        Files touched:{" "}
                        {edits.map((e) => (
                          <code key={e.relative_path} style={{ marginRight: "6px" }}>
                            {e.relative_path} ({e.applied ? "applied" : "skipped"})
                          </code>
                        ))}
                      </div>
                    )}

                    <div style={{ color: "#d0d7de", whiteSpace: "pre-wrap", lineHeight: 1.55 }}>
                      <strong style={{ color: "#25d366" }}>Assistant Answer:</strong>{" "}
                      {item.answer}
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </section>
      )}

      {tab === "diff" && (
        <section className="rc-card">
          <h3 style={{ margin: "0 0 12px", fontSize: "14.5px" }}>
            Candidate Code Diffs vs Starter Repository
          </h3>
          {diffFiles.length === 0 ? (
            <div style={{ color: "var(--text-muted)", fontSize: "12.5px" }}>
              No code changes detected relative to starter repository yet.
            </div>
          ) : (
            <div style={{ display: "flex", flexDirection: "column", gap: "12px" }}>
              {diffFiles.map((diff) => (
                <div
                  key={diff.relative_path}
                  style={{
                    background: "#0b0f18",
                    border: "1px solid var(--border)",
                    borderRadius: "8px",
                    padding: "10px",
                  }}
                >
                  <div style={{ fontWeight: 700, fontSize: "12.5px", marginBottom: "8px" }}>
                    <code>{diff.relative_path}</code>{" "}
                    <span style={{ color: "#fbbf24", fontSize: "11px" }}>[{diff.status}]</span>
                  </div>
                  <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "8px" }}>
                    <div>
                      <div style={{ fontSize: "11px", color: "var(--text-muted)", marginBottom: "4px" }}>
                        Starter
                      </div>
                      <pre style={{ margin: 0, maxHeight: "220px", overflow: "auto", fontSize: "11px", background: "#070a10", padding: "8px", borderRadius: "6px" }}>
                        {diff.starter_content}
                      </pre>
                    </div>
                    <div>
                      <div style={{ fontSize: "11px", color: "#3fb950", marginBottom: "4px" }}>
                        Candidate Code
                      </div>
                      <pre style={{ margin: 0, maxHeight: "220px", overflow: "auto", fontSize: "11px", background: "#070a10", padding: "8px", borderRadius: "6px" }}>
                        {diff.current_content}
                      </pre>
                    </div>
                  </div>
                </div>
              ))}
            </div>
          )}
        </section>
      )}

      {tab === "events" && (
        <section className="rc-card">
          <h3 style={{ margin: "0 0 12px", fontSize: "14.5px" }}>
            Proctoring &amp; Session Audit Log ({dossier.events.length})
          </h3>
          {dossier.events.length === 0 ? (
            <div style={{ color: "var(--text-muted)", fontSize: "12.5px" }}>No events recorded yet.</div>
          ) : (
            <div style={{ display: "flex", flexDirection: "column", gap: "6px", maxHeight: "420px", overflowY: "auto" }}>
              {dossier.events.map((ev) => (
                <div
                  key={ev.event_id}
                  style={{
                    display: "flex",
                    justifyContent: "space-between",
                    padding: "7px 10px",
                    background: "#0b0f18",
                    border: "1px solid var(--border)",
                    borderRadius: "6px",
                    fontSize: "12px",
                  }}
                >
                  <span>
                    <strong style={{ color: ev.event_type === "tab_blur" ? "#f45d5d" : "#60a5fa" }}>
                      [{ev.event_type}]
                    </strong>{" "}
                    {ev.detail}
                  </span>
                  <span style={{ color: "var(--text-muted)", fontFamily: "monospace", fontSize: "11px" }}>
                    {new Date(ev.created_at).toLocaleString()}
                  </span>
                </div>
              ))}
            </div>
          )}
        </section>
      )}
    </div>
  );
}

function MiniMetric({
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
    <div style={{ background: "#0b0f18", border: "1px solid var(--border)", borderRadius: "8px", padding: "9px 11px" }}>
      <div style={{ fontSize: "10.5px", color: "var(--text-muted)", marginBottom: "2px" }}>{label}</div>
      <div style={{ fontSize: "14.5px", fontWeight: 700, color: accent ?? "#f0f6fc" }}>{value}</div>
      {sub && <div style={{ fontSize: "10.5px", color: "var(--text-muted)", marginTop: "2px" }}>{sub}</div>}
    </div>
  );
}
