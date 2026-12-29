import type { AssessmentDto, CandidateInvite } from "@platform/api-client";

interface AnalyticsChartsProps {
  invites: CandidateInvite[];
  assessments: AssessmentDto[];
  busy?: boolean;
  onSelectAssessment?: (assessmentId: string) => void;
  onSelectCandidate?: (invite: CandidateInvite) => void;
  onViewActiveSessions?: () => void;
  onLockSession?: (invite: CandidateInvite) => void;
  onResetSession?: (invite: CandidateInvite) => void;
  onDeleteInvite?: (invite: CandidateInvite) => void;
}

function parseScoreRatio(score: string | null): number | null {
  if (!score) return null;
  const parts = score.split("/");
  if (parts.length !== 2) return null;
  const passed = Number(parts[0]);
  const total = Number(parts[1]);
  if (!Number.isFinite(passed) || !Number.isFinite(total) || total <= 0) return null;
  return (passed / total) * 100;
}

function formatElapsed(startedAt: string | null): string {
  if (!startedAt) return "—";
  const ms = Date.now() - new Date(startedAt).getTime();
  if (Number.isNaN(ms) || ms < 0) return "0m";
  const mins = Math.floor(ms / 60000);
  const secs = Math.floor((ms % 60000) / 1000);
  return `${mins}m ${secs}s`;
}

export function AnalyticsCharts({
  invites,
  assessments,
  busy = false,
  onSelectAssessment,
  onSelectCandidate,
  onViewActiveSessions,
  onLockSession,
  onResetSession,
  onDeleteInvite,
}: AnalyticsChartsProps) {
  const total = invites.length;
  const activeInvites = invites.filter((i) => i.status === "STARTED");
  const activeCount = activeInvites.length;
  const submittedCount = invites.filter((i) => i.status === "SUBMITTED").length;
  const invitedCount = invites.filter((i) => i.status === "INVITED" || i.status === "RESET").length;
  const lockedCount = invites.filter((i) => i.status === "LOCKED").length;

  const scores = invites
    .map((i) => parseScoreRatio(i.submission_score))
    .filter((n): n is number => n !== null);
  const avgScore =
    scores.length > 0 ? Math.round(scores.reduce((a, b) => a + b, 0) / scores.length) : 0;

  const flaggedCandidates = invites.filter(
    (i) =>
      i.status === "LOCKED" ||
      (i.monitoring_policy.track_tab_switches &&
        i.tab_switch_count >= i.monitoring_policy.max_tab_switches) ||
      i.paste_event_count >= 5,
  );

  // Funnel breakdown
  const statusBuckets = [
    { label: "Invited / Reset", count: invitedCount, color: "#64748b" },
    { label: "Active In IDE", count: activeCount, color: "#3b82f6" },
    { label: "Submitted", count: submittedCount, color: "#1ea952" },
    { label: "Proctor Locked", count: lockedCount, color: "#f45d5d" },
  ];

  // Score histogram buckets
  const histBuckets = [
    { label: "0–25%", min: 0, max: 25, color: "#f45d5d" },
    { label: "26–50%", min: 25.01, max: 50, color: "#f59e0b" },
    { label: "51–75%", min: 50.01, max: 75, color: "#3b82f6" },
    { label: "76–100%", min: 75.01, max: 100, color: "#1ea952" },
  ].map((b) => ({
    ...b,
    count: scores.filter((s) => s >= b.min && s <= b.max).length,
  }));
  const maxHist = Math.max(1, ...histBuckets.map((b) => b.count));

  // Top telemetry risk candidates for proctoring bar graph
  const telemetryTop = [...invites]
    .sort(
      (a, b) =>
        b.tab_switch_count * 3 +
        b.paste_event_count -
        (a.tab_switch_count * 3 + a.paste_event_count),
    )
    .slice(0, 7);
  const maxTelemetry = Math.max(
    1,
    ...telemetryTop.flatMap((i) => [
      i.tab_switch_count,
      i.paste_event_count,
      i.monitoring_policy.max_tab_switches,
    ]),
  );

  // AI Mode Mix
  const aiMix = [
    {
      label: "Write Code Agent",
      count: invites.filter(
        (i) => i.monitoring_policy.ai_assistant_enabled && i.monitoring_policy.ai_mode === "write_code",
      ).length,
      color: "#22c55e",
    },
    {
      label: "Read-Only Agent",
      count: invites.filter(
        (i) =>
          i.monitoring_policy.ai_assistant_enabled &&
          (!i.monitoring_policy.ai_mode || i.monitoring_policy.ai_mode === "read_only"),
      ).length,
      color: "#60a5fa",
    },
    {
      label: "Disabled (No AI)",
      count: invites.filter(
        (i) => !i.monitoring_policy.ai_assistant_enabled || i.monitoring_policy.ai_mode === "disabled",
      ).length,
      color: "#64748b",
    },
    {
      label: "Calibration: Misdirection",
      count: invites.filter((i) => i.monitoring_policy.ai_behavior_profile === "subtle_misdirection")
        .length,
      color: "#f59e0b",
    },
  ];

  // Assessment Throughput Breakdown
  const assessmentStats = assessments.map((a) => {
    const mine = invites.filter((i) => i.assessment_id === a.assessment_id);
    const subs = mine.filter((i) => i.status === "SUBMITTED");
    const sc = mine
      .map((i) => parseScoreRatio(i.submission_score))
      .filter((n): n is number => n !== null);
    const avg = sc.length > 0 ? Math.round(sc.reduce((x, y) => x + y, 0) / sc.length) : null;
    return {
      assessment: a,
      total: mine.length,
      active: mine.filter((i) => i.status === "STARTED").length,
      submitted: subs.length,
      avg,
    };
  });

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: "18px" }} data-testid="recruiter-analytics">
      {/* KPI Strip */}
      <div
        style={{
          display: "grid",
          gridTemplateColumns: "repeat(auto-fit, minmax(175px, 1fr))",
          gap: "12px",
        }}
      >
        <KpiCard
          label="Live Assessments"
          value={String(assessments.filter((a) => a.state === "PUBLISHED").length)}
          sub={`${assessments.length} total templates/drafts`}
          accent="#60a5fa"
        />
        <KpiCard
          label="Total Invites"
          value={String(total)}
          sub={`${invitedCount} awaiting start`}
        />
        <KpiCard
          label="Active In IDE"
          value={String(activeCount)}
          sub="Live candidate sessions (click to filter)"
          accent="#3b82f6"
          onClick={onViewActiveSessions}
        />
        <KpiCard
          label="Completion Rate"
          value={total > 0 ? `${Math.round((submittedCount / total) * 100)}%` : "0%"}
          sub={`${submittedCount} submitted`}
          accent="#25d366"
        />
        <KpiCard
          label="Avg Final Score"
          value={scores.length > 0 ? `${avgScore}%` : "—"}
          sub={`${scores.length} graded submissions`}
          accent="#a855f7"
        />
        <KpiCard
          label="Integrity Flags"
          value={String(flaggedCandidates.length)}
          sub="Limit reached / locked / high paste"
          accent={flaggedCandidates.length > 0 ? "#f45d5d" : "#8b949e"}
        />
      </div>

      {/* Live Active Sessions Explorer (directly exposes who/what each Active In IDE session is) */}
      <section className="rc-card" data-testid="active-sessions-panel">
        <div
          style={{
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            flexWrap: "wrap",
            gap: "10px",
            marginBottom: "10px",
          }}
        >
          <div>
            <h3 style={{ margin: 0, fontSize: "14.5px", display: "flex", alignItems: "center", gap: "8px" }}>
              <span
                style={{
                  width: "8px",
                  height: "8px",
                  borderRadius: "50%",
                  background: activeCount > 0 ? "#3b82f6" : "#64748b",
                  display: "inline-block",
                }}
              />
              Live Active Candidate Sessions ({activeCount})
            </h3>
            <div style={{ fontSize: "11.5px", color: "var(--text-muted)" }}>
              Every currently running candidate IDE window with direct Dossier, Lock, Reset &amp; Delete controls
            </div>
          </div>
          {onViewActiveSessions && activeCount > 0 && (
            <button
              type="button"
              className="rc-btn"
              style={{ padding: "5px 10px", fontSize: "11.5px" }}
              onClick={onViewActiveSessions}
            >
              View All Active in Candidates Table →
            </button>
          )}
        </div>

        {activeInvites.length === 0 ? (
          <div style={{ padding: "14px", background: "#0b0f18", border: "1px solid var(--border)", borderRadius: "8px", fontSize: "12.5px", color: "var(--text-muted)" }}>
            No candidates are currently active inside an IDE window.
          </div>
        ) : (
          <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(320px, 1fr))", gap: "10px" }}>
            {activeInvites.map((inv) => (
              <div
                key={inv.invite_id}
                style={{
                  background: "#0b0f18",
                  border: "1px solid rgba(59,130,246,0.35)",
                  borderRadius: "9px",
                  padding: "11px 13px",
                  display: "flex",
                  flexDirection: "column",
                  gap: "7px",
                }}
              >
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "flex-start", gap: "8px" }}>
                  <div style={{ minWidth: 0 }}>
                    <div style={{ fontWeight: 700, fontSize: "13px" }}>{inv.candidate_name}</div>
                    <div style={{ fontSize: "11.5px", color: "var(--text-muted)", overflow: "hidden", textOverflow: "ellipsis" }}>
                      {inv.candidate_email}
                    </div>
                  </div>
                  <code style={{ color: "#60a5fa", fontSize: "11.5px", fontWeight: 700 }}>
                    {inv.invite_code}
                  </code>
                </div>
                <div style={{ fontSize: "11.5px", color: "#c9d1d9", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                  {inv.assessment_title}
                </div>
                <div style={{ display: "flex", justifyContent: "space-between", fontSize: "11px", color: "var(--text-muted)" }}>
                  <span>Elapsed: <strong>{formatElapsed(inv.started_at)}</strong></span>
                  <span>
                    Tabs: <strong style={{ color: inv.tab_switch_count >= inv.monitoring_policy.max_tab_switches ? "#f45d5d" : "#e6edf3" }}>{inv.tab_switch_count}/{inv.monitoring_policy.max_tab_switches}</strong> • Public: <strong>{inv.last_test_passed}/{inv.last_test_total}</strong>
                  </span>
                </div>
                <div style={{ display: "flex", gap: "6px", flexWrap: "wrap", paddingTop: "2px" }}>
                  <button
                    type="button"
                    className="rc-btn rc-btn-primary"
                    style={{ padding: "3px 9px", fontSize: "11px" }}
                    onClick={() => onSelectCandidate?.(inv)}
                  >
                    Dossier
                  </button>
                  <button
                    type="button"
                    className="rc-btn"
                    style={{ padding: "3px 8px", fontSize: "11px", color: "#fbbf24" }}
                    disabled={busy}
                    onClick={() => onResetSession?.(inv)}
                  >
                    ↺ Reset
                  </button>
                  <button
                    type="button"
                    className="rc-btn"
                    style={{ padding: "3px 8px", fontSize: "11px", color: "#f97583", borderColor: "rgba(244,93,93,0.4)" }}
                    disabled={busy}
                    onClick={() => onLockSession?.(inv)}
                  >
                    Lock
                  </button>
                  <button
                    type="button"
                    className="rc-btn"
                    style={{ padding: "3px 8px", fontSize: "11px", background: "rgba(244,93,93,0.14)", color: "#ff8585", borderColor: "rgba(244,93,93,0.4)" }}
                    disabled={busy}
                    onClick={() => onDeleteInvite?.(inv)}
                  >
                    Delete
                  </button>
                </div>
              </div>
            ))}
          </div>
        )}
      </section>

      {/* 2x2 Charts Grid */}
      <div
        style={{
          display: "grid",
          gridTemplateColumns: "repeat(auto-fit, minmax(420px, 1fr))",
          gap: "16px",
        }}
      >
        {/* Chart 1: Session Lifecycle Funnel */}
        <section className="rc-card">
          <div style={{ display: "flex", justifyContent: "space-between", marginBottom: "12px" }}>
            <div>
              <h3 style={{ margin: 0, fontSize: "14px" }}>Candidate Pipeline &amp; Status Funnel</h3>
              <div style={{ fontSize: "11.5px", color: "var(--text-muted)" }}>
                Real-time distribution across active, completed, and locked sessions
              </div>
            </div>
          </div>

          {/* Stacked Bar SVG */}
          <svg width="100%" height="28" viewBox="0 0 400 28" preserveAspectRatio="none" style={{ borderRadius: "6px", overflow: "hidden", marginBottom: "12px", background: "#0b0f18" }}>
            {total === 0 ? (
              <rect x="0" y="0" width="400" height="28" fill="#1b2232" />
            ) : (
              (() => {
                let offsetX = 0;
                return statusBuckets.map((b) => {
                  const width = (b.count / total) * 400;
                  const rect = (
                    <rect
                      key={b.label}
                      x={offsetX}
                      y={0}
                      width={width}
                      height={28}
                      fill={b.color}
                    >
                      <title>{`${b.label}: ${b.count}`}</title>
                    </rect>
                  );
                  offsetX += width;
                  return rect;
                });
              })()
            )}
          </svg>

          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "8px" }}>
            {statusBuckets.map((b) => {
              const pct = total > 0 ? Math.round((b.count / total) * 100) : 0;
              return (
                <div
                  key={b.label}
                  style={{
                    background: "#0b0f18",
                    border: "1px solid var(--border)",
                    borderRadius: "7px",
                    padding: "8px 10px",
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                    fontSize: "12px",
                  }}
                >
                  <span style={{ display: "inline-flex", alignItems: "center", gap: "7px" }}>
                    <span style={{ width: "8px", height: "8px", borderRadius: "2px", background: b.color }} />
                    <span>{b.label}</span>
                  </span>
                  <strong style={{ fontFamily: "monospace" }}>
                    {b.count} ({pct}%)
                  </strong>
                </div>
              );
            })}
          </div>
        </section>

        {/* Chart 2: Score Distribution SVG Bar Graph */}
        <section className="rc-card">
          <div style={{ marginBottom: "10px" }}>
            <h3 style={{ margin: 0, fontSize: "14px" }}>Submission Score Distribution</h3>
            <div style={{ fontSize: "11.5px", color: "var(--text-muted)" }}>
              Hidden test pass-rate cohorts across finalized assessments
            </div>
          </div>
          {scores.length === 0 ? (
            <div style={{ height: "155px", display: "grid", placeItems: "center", color: "var(--text-muted)", fontSize: "12.5px" }}>
              No finalized submissions scored yet.
            </div>
          ) : (
            <svg width="100%" height="165" viewBox="0 0 420 165" aria-label="Score distribution chart">
              {/* Grid lines */}
              {[0.25, 0.5, 0.75, 1].map((g) => {
                const y = 130 - g * 100;
                return (
                  <line
                    key={g}
                    x1="28"
                    y1={y}
                    x2="405"
                    y2={y}
                    stroke="#1e2636"
                    strokeDasharray="3 3"
                  />
                );
              })}
              <line x1="28" y1="130" x2="405" y2="130" stroke="#2c3549" />
              {histBuckets.map((b, idx) => {
                const barW = 54;
                const x = 52 + idx * 90;
                const h = (b.count / maxHist) * 95;
                const y = 130 - h;
                return (
                  <g key={b.label}>
                    <rect
                      x={x}
                      y={y}
                      width={barW}
                      height={Math.max(2, h)}
                      rx="5"
                      fill={b.color}
                      opacity="0.9"
                    />
                    <text
                      x={x + barW / 2}
                      y={Math.max(18, y - 6)}
                      textAnchor="middle"
                      fill="#e6edf3"
                      fontSize="11.5"
                      fontWeight="700"
                    >
                      {b.count}
                    </text>
                    <text
                      x={x + barW / 2}
                      y="150"
                      textAnchor="middle"
                      fill="#8b949e"
                      fontSize="11"
                    >
                      {b.label}
                    </text>
                  </g>
                );
              })}
            </svg>
          )}
        </section>

        {/* Chart 3: Proctoring Telemetry & Tab-Switch / Paste Graph */}
        <section className="rc-card">
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "flex-start", marginBottom: "10px" }}>
            <div>
              <h3 style={{ margin: 0, fontSize: "14px" }}>Proctoring Telemetry Monitor</h3>
              <div style={{ fontSize: "11.5px", color: "var(--text-muted)" }}>
                Top candidates by tab-switches (amber/red) vs paste bursts (blue)
              </div>
            </div>
            <div style={{ display: "flex", gap: "10px", fontSize: "11px", color: "var(--text-muted)" }}>
              <span><span style={{ color: "#f59e0b" }}>■</span> Tab Switches</span>
              <span><span style={{ color: "#60a5fa" }}>■</span> Paste Events</span>
            </div>
          </div>

          {telemetryTop.length === 0 ? (
            <div style={{ height: "170px", display: "grid", placeItems: "center", color: "var(--text-muted)", fontSize: "12.5px" }}>
              Invite candidates to view live proctoring telemetry.
            </div>
          ) : (
            <div style={{ display: "flex", flexDirection: "column", gap: "7px" }}>
              {telemetryTop.map((inv) => {
                const limit = inv.monitoring_policy.max_tab_switches || 5;
                const over = inv.tab_switch_count >= limit;
                const tabPct = Math.min(100, (inv.tab_switch_count / maxTelemetry) * 100);
                const pastePct = Math.min(100, (inv.paste_event_count / maxTelemetry) * 100);
                return (
                  <button
                    key={inv.invite_id}
                    type="button"
                    onClick={() => onSelectCandidate?.(inv)}
                    style={{
                      textAlign: "left",
                      background: "#0b0f18",
                      border: "1px solid var(--border)",
                      borderRadius: "7px",
                      padding: "7px 10px",
                      cursor: "pointer",
                      color: "var(--text-main)",
                    }}
                  >
                    <div style={{ display: "flex", justifyContent: "space-between", fontSize: "11.5px", marginBottom: "4px" }}>
                      <span style={{ fontWeight: 600 }}>
                        {inv.candidate_name}{" "}
                        <span style={{ color: "var(--text-muted)", fontWeight: 400 }}>({inv.invite_code})</span>
                      </span>
                      <span style={{ fontFamily: "monospace", color: over ? "#f45d5d" : "#c9d1d9" }}>
                        {inv.tab_switch_count}/{limit} tabs • {inv.paste_event_count} paste
                      </span>
                    </div>
                    <svg width="100%" height="12" viewBox="0 0 300 12" preserveAspectRatio="none">
                      <rect x="0" y="0" width="300" height="5" rx="2" fill="#171d2c" />
                      <rect
                        x="0"
                        y="0"
                        width={Math.max(2, (tabPct / 100) * 300)}
                        height="5"
                        rx="2"
                        fill={over ? "#f45d5d" : "#f59e0b"}
                      />
                      <rect x="0" y="7" width="300" height="5" rx="2" fill="#171d2c" />
                      <rect
                        x="0"
                        y="7"
                        width={Math.max(2, (pastePct / 100) * 300)}
                        height="5"
                        rx="2"
                        fill="#60a5fa"
                      />
                    </svg>
                  </button>
                );
              })}
            </div>
          )}
        </section>

        {/* Chart 4: Live Assessments Throughput + AI Policy Breakdown */}
        <section className="rc-card">
          <div style={{ marginBottom: "10px" }}>
            <h3 style={{ margin: 0, fontSize: "14px" }}>Assessments Load &amp; AI Configuration Mix</h3>
            <div style={{ fontSize: "11.5px", color: "var(--text-muted)" }}>
              Click any live assessment below to filter candidates &amp; monitoring
            </div>
          </div>

          <div style={{ display: "flex", gap: "8px", flexWrap: "wrap", marginBottom: "12px" }}>
            {aiMix.map((m) => (
              <span
                key={m.label}
                style={{
                  fontSize: "11px",
                  padding: "3px 8px",
                  borderRadius: "6px",
                  background: "#0b0f18",
                  border: "1px solid var(--border)",
                  display: "inline-flex",
                  alignItems: "center",
                  gap: "6px",
                }}
              >
                <span style={{ width: "7px", height: "7px", borderRadius: "50%", background: m.color }} />
                <span>{m.label}:</span>
                <strong>{m.count}</strong>
              </span>
            ))}
          </div>

          <div style={{ display: "flex", flexDirection: "column", gap: "6px", maxHeight: "190px", overflowY: "auto" }}>
            {assessmentStats.length === 0 ? (
              <div style={{ color: "var(--text-muted)", fontSize: "12px" }}>
                No assessments authored yet.
              </div>
            ) : (
              assessmentStats.map((row) => (
                <button
                  key={row.assessment.assessment_id}
                  type="button"
                  onClick={() => onSelectAssessment?.(row.assessment.assessment_id)}
                  style={{
                    textAlign: "left",
                    padding: "8px 10px",
                    borderRadius: "7px",
                    border: "1px solid var(--border)",
                    background: "#0b0f18",
                    color: "var(--text-main)",
                    cursor: "pointer",
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                    gap: "10px",
                    fontSize: "12px",
                  }}
                >
                  <div style={{ minWidth: 0 }}>
                    <div style={{ fontWeight: 600, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                      {row.assessment.title}
                    </div>
                    <div style={{ fontSize: "11px", color: "var(--text-muted)" }}>
                      {row.assessment.state} • {row.total} invited • {row.active} active • {row.submitted} done
                    </div>
                  </div>
                  <span
                    className="rc-pill"
                    style={{
                      background: row.avg !== null ? "rgba(30,169,82,0.16)" : "#1b2232",
                      color: row.avg !== null ? "#25d366" : "#8b949e",
                      flexShrink: 0,
                    }}
                  >
                    {row.avg !== null ? `Avg ${row.avg}%` : "No scores"}
                  </span>
                </button>
              ))
            )}
          </div>
        </section>
      </div>
    </div>
  );
}

function KpiCard({
  label,
  value,
  sub,
  accent,
  onClick,
}: {
  label: string;
  value: string;
  sub: string;
  accent?: string;
  onClick?: () => void;
}) {
  return (
    <div
      className="rc-card"
      role={onClick ? "button" : undefined}
      tabIndex={onClick ? 0 : undefined}
      onClick={onClick}
      onKeyDown={(e) => {
        if (onClick && (e.key === "Enter" || e.key === " ")) {
          e.preventDefault();
          onClick();
        }
      }}
      style={{
        padding: "14px 16px",
        display: "flex",
        flexDirection: "column",
        gap: "4px",
        cursor: onClick ? "pointer" : "default",
      }}
    >
      <div style={{ fontSize: "11px", color: "var(--text-muted)", fontWeight: 600, textTransform: "uppercase", letterSpacing: "0.04em" }}>
        {label}
      </div>
      <div style={{ fontSize: "24px", fontWeight: 800, color: accent ?? "#f0f6fc" }}>{value}</div>
      <div style={{ fontSize: "11.5px", color: "var(--text-muted)" }}>{sub}</div>
    </div>
  );
}
