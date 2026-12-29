import { useState } from "react";

import { buildCandidateIdeLaunchUrl } from "./api";
import type { AttemptAnalysisReport } from "./types";

interface Props {
  report: AttemptAnalysisReport;
  onRefresh: () => void;
  onRunCoach: () => void;
  coachBusy: boolean;
  onBack: () => void;
}

function fmtDuration(sec: number): string {
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  return `${m}m ${s}s`;
}

export function AttemptAnalysisView({
  report,
  onRefresh,
  onRunCoach,
  coachBusy,
  onBack,
}: Props) {
  const [subTab, setSubTab] = useState<"coach" | "diffs" | "ai" | "solution" | "prompt">("coach");
  const { attempt, challenge, metrics } = report;
  const isCompleted = report.solution_unlocked;

  return (
    <div>
      <div
        className="pp-card"
        style={{
          marginBottom: "16px",
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          flexWrap: "wrap",
          gap: "12px",
        }}
      >
        <div>
          <div style={{ display: "flex", alignItems: "center", gap: "8px", marginBottom: "4px" }}>
            <button type="button" className="pp-btn" onClick={onBack}>
              ← Back to Attempts
            </button>
            <span className="pp-badge">{challenge.stack}</span>
            <span
              className="pp-badge"
              style={{
                color: isCompleted ? "#4ade80" : "#fbbf24",
                borderColor: isCompleted ? "rgba(74,222,128,0.4)" : "rgba(251,191,36,0.4)",
              }}
            >
              {attempt.status}
            </span>
          </div>
          <h2 style={{ margin: "6px 0 2px", fontSize: "20px" }}>{challenge.title}</h2>
          <div style={{ fontSize: "12px", color: "#8b98ab" }}>
            Attempt <code>{attempt.attempt_id.slice(0, 8)}</code> • AI Mode:{" "}
            <code>{attempt.ai_mode}</code> • Started{" "}
            {new Date(attempt.started_at).toLocaleString()}
          </div>
        </div>

        <div style={{ display: "flex", gap: "8px", flexWrap: "wrap" }}>
          {!isCompleted && (
            <a
              href={buildCandidateIdeLaunchUrl(attempt)}
              className="pp-btn primary"
              target="_blank"
              rel="noreferrer"
            >
              Resume Active IDE ↗
            </a>
          )}
          <button type="button" className="pp-btn" onClick={onRefresh}>
            Refresh Telemetry
          </button>
          <button
            type="button"
            className="pp-btn success"
            disabled={!isCompleted || coachBusy}
            onClick={onRunCoach}
            title={
              isCompleted
                ? "Generate personalized Gemini engineering coaching debrief"
                : "Submit your assessment in the IDE first to unlock AI Coach & Official Solution"
            }
          >
            {coachBusy
              ? "Analyzing with Gemini..."
              : report.ai_coach_review
                ? "Regenerate AI Debrief"
                : "Run AI Coaching Debrief"}
          </button>
        </div>
      </div>

      {!isCompleted && (
        <div
          className="pp-card"
          style={{
            marginBottom: "16px",
            borderColor: "rgba(245, 158, 11, 0.45)",
            background: "rgba(245, 158, 11, 0.08)",
          }}
        >
          <strong>Attempt still ACTIVE — Official Solution & Post-Test AI Coach are locked.</strong>{" "}
          Finish and submit inside the Candidate IDE window, then click <em>Refresh Telemetry</em>{" "}
          above to unlock your score breakdown, official <code>SOLUTION.md</code>, and Gemini debrief.
        </div>
      )}

      <div className="pp-grid-kpi">
        <div className="pp-card">
          <div className="pp-kpi-label">Test Pass Rate</div>
          <div
            className="pp-kpi-val"
            style={{ color: metrics.score_pct === 100 ? "#4ade80" : "#38bdf8" }}
          >
            {metrics.score_pct}%
          </div>
          <div className="pp-kpi-sub">
            {attempt.passed_tests} / {attempt.total_tests} tests passed
          </div>
        </div>

        <div className="pp-card">
          <div className="pp-kpi-label">Time Used vs Budget</div>
          <div className="pp-kpi-val">{fmtDuration(metrics.time_used_seconds)}</div>
          <div className="pp-kpi-sub">
            Budget {fmtDuration(metrics.time_budget_seconds)} • ~{fmtDuration(metrics.pace_per_test_seconds)}/test
          </div>
        </div>

        <div className="pp-card">
          <div className="pp-kpi-label">AI Self-Reliance</div>
          <div className="pp-kpi-val" style={{ color: "#a78bfa" }}>
            {metrics.ai_self_reliance_pct}%
          </div>
          <div className="pp-kpi-sub">
            {metrics.ai_turns_count} AI turns • {metrics.ai_total_tokens.toLocaleString()} tokens
          </div>
        </div>

        <div className="pp-card">
          <div className="pp-kpi-label">Workspace Activity</div>
          <div className="pp-kpi-val">{metrics.modified_files_count} files</div>
          <div className="pp-kpi-sub">
            {metrics.tab_switch_count} tab switches • {metrics.paste_event_count} paste events
          </div>
        </div>
      </div>

      <div className="pp-nav" style={{ marginBottom: "14px" }}>
        <button
          type="button"
          className={`pp-tab ${subTab === "coach" ? "active" : ""}`}
          onClick={() => setSubTab("coach")}
        >
          Post-Test AI Coach
        </button>
        <button
          type="button"
          className={`pp-tab ${subTab === "solution" ? "active" : ""}`}
          onClick={() => setSubTab("solution")}
        >
          {isCompleted ? "Official Solution ✓" : "Official Solution (Locked)"}
        </button>
        <button
          type="button"
          className={`pp-tab ${subTab === "diffs" ? "active" : ""}`}
          onClick={() => setSubTab("diffs")}
        >
          Code Changes ({report.code_diffs.length})
        </button>
        <button
          type="button"
          className={`pp-tab ${subTab === "ai" ? "active" : ""}`}
          onClick={() => setSubTab("ai")}
        >
          AI Conversation Audit ({report.ai_transcript.length})
        </button>
        <button
          type="button"
          className={`pp-tab ${subTab === "prompt" ? "active" : ""}`}
          onClick={() => setSubTab("prompt")}
        >
          Challenge Spec & Rules
        </button>
      </div>

      {subTab === "coach" && (
        <div className="pp-card">
          {!isCompleted ? (
            <p style={{ color: "#8b98ab", margin: 0 }}>
              Submit your test first to unlock automated Gemini code review & post-test coaching.
            </p>
          ) : !report.ai_coach_review ? (
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: "12px", flexWrap: "wrap" }}>
              <div>
                <h3 style={{ margin: "0 0 4px" }}>Ready for Post-Test Debrief</h3>
                <p style={{ margin: 0, color: "#8b98ab", fontSize: "13px" }}>
                  Compare your edits, test score, and AI prompts directly against the official solution.
                </p>
              </div>
              <button
                type="button"
                className="pp-btn primary"
                disabled={coachBusy}
                onClick={onRunCoach}
              >
                {coachBusy ? "Generating Review..." : "Generate AI Coaching Debrief"}
              </button>
            </div>
          ) : (
            <div style={{ display: "grid", gap: "14px" }}>
              <div>
                <div className="pp-badge" style={{ marginBottom: "8px" }}>
                  Model: {report.ai_coach_review.model}
                </div>
                <h3 style={{ margin: "4px 0 8px", fontSize: "16px" }}>
                  {report.ai_coach_review.verdict_summary}
                </h3>
                <p style={{ margin: 0, color: "#cbd5e1", lineHeight: 1.6 }}>
                  {report.ai_coach_review.ai_coaching_feedback}
                </p>
              </div>

              <div className="pp-split">
                <div className="pp-card" style={{ background: "#090d14" }}>
                  <h4 style={{ margin: "0 0 8px", color: "#4ade80" }}>What Went Well</h4>
                  <ul style={{ margin: 0, paddingLeft: "18px", lineHeight: 1.6 }}>
                    {report.ai_coach_review.strengths.map((s, idx) => (
                      <li key={idx}>{s}</li>
                    ))}
                  </ul>
                </div>

                <div className="pp-card" style={{ background: "#090d14" }}>
                  <h4 style={{ margin: "0 0 8px", color: "#fbbf24" }}>Gaps & Fixes Needed</h4>
                  <ul style={{ margin: 0, paddingLeft: "18px", lineHeight: 1.6 }}>
                    {report.ai_coach_review.mistakes.map((m, idx) => (
                      <li key={idx}>{m}</li>
                    ))}
                  </ul>
                </div>
              </div>

              <div className="pp-card" style={{ background: "#090d14" }}>
                <h4 style={{ margin: "0 0 8px", color: "#38bdf8" }}>Recommended Next Steps</h4>
                <ul style={{ margin: 0, paddingLeft: "18px", lineHeight: 1.6 }}>
                  {report.ai_coach_review.next_steps.map((n, idx) => (
                    <li key={idx}>{n}</li>
                  ))}
                </ul>
              </div>
            </div>
          )}
        </div>
      )}

      {subTab === "solution" && (
        <div className="pp-card">
          {!isCompleted || !report.official_solution_markdown ? (
            <div style={{ color: "#fbbf24", fontSize: "14px" }}>
              Official reference solutions remain strictly hidden on the server until this attempt
              is marked SUBMITTED or LOCKED.
            </div>
          ) : (
            <pre className="pp-code">{report.official_solution_markdown}</pre>
          )}
        </div>
      )}

      {subTab === "diffs" && (
        <div style={{ display: "grid", gap: "12px" }}>
          {report.code_diffs.length === 0 ? (
            <div className="pp-card" style={{ color: "#8b98ab" }}>
              No candidate file modifications recorded yet.
            </div>
          ) : (
            report.code_diffs.map((d) => (
              <div key={d.relative_path} className="pp-card">
                <div style={{ display: "flex", justifyContent: "space-between", marginBottom: "10px" }}>
                  <code>{d.relative_path}</code>
                  <span className="pp-badge">{d.status}</span>
                </div>
                <div className="pp-split">
                  <div>
                    <div style={{ fontSize: "11px", color: "#8b98ab", marginBottom: "4px" }}>
                      Starter Baseline
                    </div>
                    <pre className="pp-code" style={{ maxHeight: "340px" }}>
                      {d.starter_content}
                    </pre>
                  </div>
                  <div>
                    <div style={{ fontSize: "11px", color: "#86efac", marginBottom: "4px" }}>
                      Your Code
                    </div>
                    <pre className="pp-code" style={{ maxHeight: "340px" }}>
                      {d.current_content}
                    </pre>
                  </div>
                </div>
              </div>
            ))
          )}
        </div>
      )}

      {subTab === "ai" && (
        <div style={{ display: "grid", gap: "12px" }}>
          {report.ai_transcript.length === 0 ? (
            <div className="pp-card" style={{ color: "#8b98ab" }}>
              No AI assistant turns recorded during this attempt.
            </div>
          ) : (
            report.ai_transcript.map((turn) => (
              <div key={turn.audit_id} className="pp-card">
                <div
                  style={{
                    display: "flex",
                    justifyContent: "space-between",
                    fontSize: "12px",
                    color: "#8b98ab",
                    marginBottom: "8px",
                  }}
                >
                  <span>
                    Model: <code>{turn.model}</code> • {turn.total_tokens} tokens •{" "}
                    {turn.applied_edits_count} edits
                  </span>
                  <span>{new Date(turn.created_at).toLocaleTimeString()}</span>
                </div>
                <div style={{ marginBottom: "8px", fontWeight: 600 }}>Q: {turn.question}</div>
                <pre className="pp-code">{turn.answer}</pre>
              </div>
            ))
          )}
        </div>
      )}

      {subTab === "prompt" && (
        <div className="pp-split">
          <div className="pp-card">
            <h4 style={{ margin: "0 0 8px" }}>README.md</h4>
            <pre className="pp-code">{challenge.readme_markdown || "Not provided"}</pre>
          </div>
          <div className="pp-card">
            <h4 style={{ margin: "0 0 8px" }}>AI_ASSISTANT_RULES.md</h4>
            <pre className="pp-code">{challenge.ai_rules_markdown || "Default OA policy"}</pre>
          </div>
        </div>
      )}
    </div>
  );
}
