import type { LearnerAnalyticsSummary, PracticeAttempt } from "./types";

interface Props {
  summary: LearnerAnalyticsSummary;
  attempts: PracticeAttempt[];
}

export function MasteryCharts({ summary, attempts }: Props) {
  const completedTrend = [...attempts]
    .filter((a) => a.status === "SUBMITTED" || a.status === "LOCKED")
    .reverse()
    .slice(-10)
    .map((a, idx) => ({
      idx: idx + 1,
      slug: a.challenge_slug.replace(/^mock-\d+-/, ""),
      pct: Math.round((a.passed_tests / Math.max(a.total_tests, 1)) * 100),
    }));

  return (
    <div className="pp-split" style={{ marginBottom: "18px" }}>
      <div className="pp-card">
        <div style={{ display: "flex", justifyContent: "space-between", marginBottom: "10px" }}>
          <div>
            <h3 style={{ margin: 0, fontSize: "15px" }}>Stack Mastery Breakdown</h3>
            <div style={{ fontSize: "12px", color: "#8b98ab" }}>
              Average vs Best score percentage across OA stacks
            </div>
          </div>
          <span className="pp-badge">{summary.completed_attempts} Completed</span>
        </div>

        <svg viewBox="0 0 460 190" style={{ width: "100%", height: "190px", display: "block" }}>
          {summary.stack_mastery.map((st, i) => {
            const y = 18 + i * 42;
            const avgW = Math.round((st.avg_score_pct / 100) * 240);
            const bestW = Math.round((st.best_score_pct / 100) * 240);
            return (
              <g key={st.stack}>
                <text x="6" y={y + 13} fill="#e6edf3" fontSize="12" fontWeight="600">
                  {st.stack}
                </text>
                <text x="6" y={y + 27} fill="#8b98ab" fontSize="10">
                  {st.completed}/{st.attempts} done
                </text>
                <rect x="115" y={y + 4} width="240" height="10" rx="5" fill="#131a25" />
                <rect x="115" y={y + 4} width={bestW} height="10" rx="5" fill="#1d4ed8" opacity="0.45" />
                <rect x="115" y={y + 16} width="240" height="8" rx="4" fill="#131a25" />
                <rect x="115" y={y + 16} width={avgW} height="8" rx="4" fill="#22c55e" />
                <text x="366" y={y + 14} fill="#93c5fd" fontSize="11" fontWeight="700">
                  Best {st.best_score_pct}%
                </text>
                <text x="366" y={y + 26} fill="#86efac" fontSize="10">
                  Avg {st.avg_score_pct}%
                </text>
              </g>
            );
          })}
        </svg>
      </div>

      <div className="pp-card">
        <div style={{ display: "flex", justifyContent: "space-between", marginBottom: "10px" }}>
          <div>
            <h3 style={{ margin: 0, fontSize: "15px" }}>Score Progression Over Practice Runs</h3>
            <div style={{ fontSize: "12px", color: "#8b98ab" }}>
              Last {completedTrend.length || 0} completed OA sessions
            </div>
          </div>
          <span className="pp-badge">
            Self-Reliance {summary.average_self_reliance_pct}%
          </span>
        </div>

        {completedTrend.length === 0 ? (
          <div
            style={{
              height: "190px",
              display: "grid",
              placeItems: "center",
              color: "#8b98ab",
              fontSize: "13px",
              border: "1px dashed #202a3b",
              borderRadius: "8px",
            }}
          >
            Complete a practice assessment to chart your progression curve.
          </div>
        ) : (
          <svg viewBox="0 0 460 190" style={{ width: "100%", height: "190px", display: "block" }}>
            {[0, 25, 50, 75, 100].map((tick) => {
              const y = 152 - (tick / 100) * 125;
              return (
                <g key={tick}>
                  <line x1="36" y1={y} x2="442" y2={y} stroke="#1d2738" strokeDasharray="3 3" />
                  <text x="4" y={y + 4} fill="#6e7c91" fontSize="10">
                    {tick}%
                  </text>
                </g>
              );
            })}
            {completedTrend.length > 1 && (
              <polyline
                fill="none"
                stroke="#38bdf8"
                strokeWidth="2.5"
                points={completedTrend
                  .map((p, i) => {
                    const x = 52 + (i * 370) / Math.max(completedTrend.length - 1, 1);
                    const y = 152 - (p.pct / 100) * 125;
                    return `${x},${y}`;
                  })
                  .join(" ")}
              />
            )}
            {completedTrend.map((p, i) => {
              const x =
                completedTrend.length === 1
                  ? 230
                  : 52 + (i * 370) / Math.max(completedTrend.length - 1, 1);
              const y = 152 - (p.pct / 100) * 125;
              return (
                <g key={`${p.idx}-${p.slug}`}>
                  <circle cx={x} cy={y} r="5" fill="#22c55e" stroke="#080b10" strokeWidth="2" />
                  <text x={x} y={y - 10} textAnchor="middle" fill="#e6edf3" fontSize="10" fontWeight="700">
                    {p.pct}%
                  </text>
                  <text x={x} y="176" textAnchor="middle" fill="#8b98ab" fontSize="9">
                    #{p.idx}
                  </text>
                </g>
              );
            })}
          </svg>
        )}
      </div>
    </div>
  );
}
