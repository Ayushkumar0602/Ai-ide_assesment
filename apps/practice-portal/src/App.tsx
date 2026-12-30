import { useCallback, useEffect, useState } from "react";

import { buildCandidateIdeLaunchUrl, practiceApi } from "./api";
import { AttemptAnalysisView } from "./AttemptAnalysisView";
import { CatalogView } from "./CatalogView";
import { MasteryCharts } from "./MasteryCharts";
import type {
  AttemptAnalysisReport,
  LearnerAnalyticsSummary,
  PracticeAiMode,
  PracticeAttempt,
  PracticeChallengeCatalogItem,
} from "./types";

type ActiveTab = "catalog" | "attempts" | "analytics";

export function App() {
  const [learnerHandle, setLearnerHandle] = useState<string>(
    () => localStorage.getItem("practice_handle") || "guest",
  );
  const [handleDraft, setHandleDraft] = useState(learnerHandle);
  const [aiMode, setAiMode] = useState<PracticeAiMode>("read_only");
  const [activeTab, setActiveTab] = useState<ActiveTab>("catalog");

  const [challenges, setChallenges] = useState<PracticeChallengeCatalogItem[]>([]);
  const [attempts, setAttempts] = useState<PracticeAttempt[]>([]);
  const [summary, setSummary] = useState<LearnerAnalyticsSummary | null>(null);
  const [selectedReport, setSelectedReport] = useState<AttemptAnalysisReport | null>(null);

  const [loading, setLoading] = useState(false);
  const [syncing, setSyncing] = useState(false);
  const [startingSlug, setStartingSlug] = useState<string | null>(null);
  const [deletingAttemptId, setDeletingAttemptId] = useState<string | null>(null);
  const [coachBusy, setCoachBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const loadAll = useCallback(async (handle: string) => {
    setLoading(true);
    setError(null);
    try {
      const [cat, att, sum] = await Promise.all([
        practiceApi.listChallenges(handle),
        practiceApi.listAttempts(handle),
        practiceApi.getLearnerSummary(handle),
      ]);
      setChallenges(cat);
      setAttempts(att);
      setSummary(sum);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setLoading(false);
    }
  }, []);

  const openAnalysis = useCallback(async (attemptId: string) => {
    setLoading(true);
    setError(null);
    try {
      const report = await practiceApi.getAttemptAnalysis(attemptId);
      setSelectedReport(report);
      setActiveTab("attempts");
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadAll(learnerHandle);
    const params = new URLSearchParams(window.location.search);
    const aid = params.get("attempt_id");
    if (aid) {
      void openAnalysis(aid);
    }
  }, [learnerHandle, loadAll, openAnalysis]);

  // Keep attempt status, test counts, and AI telemetry fresh when returning from the Candidate IDE tab.
  useEffect(() => {
    const refreshOnReturn = () => {
      if (document.visibilityState !== "visible") return;
      void loadAll(learnerHandle);
      if (selectedReport) {
        void openAnalysis(selectedReport.attempt.attempt_id);
      }
    };
    window.addEventListener("focus", refreshOnReturn);
    document.addEventListener("visibilitychange", refreshOnReturn);
    return () => {
      window.removeEventListener("focus", refreshOnReturn);
      document.removeEventListener("visibilitychange", refreshOnReturn);
    };
  }, [learnerHandle, loadAll, openAnalysis, selectedReport]);

  const handleDeleteAttempt = async (attemptId: string) => {
    setDeletingAttemptId(attemptId);
    setError(null);
    try {
      await practiceApi.deleteAttempt(attemptId);
      if (selectedReport?.attempt.attempt_id === attemptId) {
        setSelectedReport(null);
      }
      await loadAll(learnerHandle);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setDeletingAttemptId(null);
    }
  };

  const handleApplyProfile = (e: React.FormEvent) => {
    e.preventDefault();
    const cleaned = handleDraft.trim().toLowerCase() || "guest";
    localStorage.setItem("practice_handle", cleaned);
    setLearnerHandle(cleaned);
    setSelectedReport(null);
  };

  const handleSyncCatalog = async () => {
    setSyncing(true);
    setError(null);
    try {
      await practiceApi.syncChallenges();
      await loadAll(learnerHandle);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setSyncing(false);
    }
  };

  const handleStartPractice = async (slug: string) => {
    setStartingSlug(slug);
    setError(null);
    try {
      const attempt = await practiceApi.startAttempt(slug, learnerHandle, aiMode);
      const launchUrl = buildCandidateIdeLaunchUrl(attempt);
      await loadAll(learnerHandle);
      window.open(launchUrl, "_blank", "noopener,noreferrer");
      await openAnalysis(attempt.attempt_id);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setStartingSlug(null);
    }
  };

  const handleRunCoach = async () => {
    if (!selectedReport) return;
    setCoachBusy(true);
    setError(null);
    try {
      const review = await practiceApi.generateAiCoachReview(selectedReport.attempt.attempt_id);
      setSelectedReport((prev) => (prev ? { ...prev, ai_coach_review: review } : prev));
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setCoachBusy(false);
    }
  };

  return (
    <div className="pp-shell" data-testid="practice-portal">
      <header className="pp-topbar">
        <div className="pp-brand">
          <div className="pp-logo">OA</div>
          <div>
            <div style={{ fontWeight: 800, fontSize: "16px" }}>
              AI-Assisted OA Practice & Debrief
            </div>
            <div style={{ fontSize: "12px", color: "#8b98ab" }}>
              Categorized multi-stack challenges (Live Preview Web Apps • Bug-Bash w/ Hidden Tests • Illegal Prolly • Enterprise Mocks)
            </div>
          </div>
        </div>

        <nav className="pp-nav">
          <button
            type="button"
            className={`pp-tab ${activeTab === "catalog" ? "active" : ""}`}
            onClick={() => {
              setSelectedReport(null);
              setActiveTab("catalog");
            }}
          >
            Challenges ({challenges.length})
          </button>
          <button
            type="button"
            className={`pp-tab ${activeTab === "attempts" ? "active" : ""}`}
            onClick={() => setActiveTab("attempts")}
          >
            My Attempts ({attempts.length})
          </button>
          <button
            type="button"
            className={`pp-tab ${activeTab === "analytics" ? "active" : ""}`}
            onClick={() => {
              setSelectedReport(null);
              setActiveTab("analytics");
            }}
          >
            Mastery Analytics
          </button>
        </nav>

        <form onSubmit={handleApplyProfile} style={{ display: "flex", gap: "6px", alignItems: "center" }}>
          <input
            className="pp-input"
            value={handleDraft}
            onChange={(e) => setHandleDraft(e.target.value)}
            placeholder="Learner handle"
            style={{ width: "130px" }}
            aria-label="Learner Handle"
          />
          <button type="submit" className="pp-btn">
            Switch
          </button>
        </form>
      </header>

      {error && <div className="pp-banner-err">{error}</div>}

      {activeTab === "catalog" && (
        <CatalogView
          challenges={challenges}
          aiMode={aiMode}
          onChangeAiMode={setAiMode}
          startingSlug={startingSlug}
          onStartChallenge={handleStartPractice}
          syncing={syncing}
          onSync={handleSyncCatalog}
        />
      )}

      {activeTab === "attempts" && selectedReport && (
        <AttemptAnalysisView
          report={selectedReport}
          onRefresh={() => void openAnalysis(selectedReport.attempt.attempt_id)}
          onRunCoach={() => void handleRunCoach()}
          coachBusy={coachBusy}
          onBack={() => setSelectedReport(null)}
        />
      )}

      {activeTab === "attempts" && !selectedReport && (
        <div className="pp-card">
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: "12px" }}>
            <h3 style={{ margin: 0 }}>Practice History — {learnerHandle}</h3>
            <button type="button" className="pp-btn" onClick={() => void loadAll(learnerHandle)} disabled={loading}>
              {loading ? "Refreshing..." : "Refresh"}
            </button>
          </div>
          {attempts.length === 0 ? (
            <p style={{ color: "#8b98ab", margin: 0 }}>
              No attempts yet for <code>{learnerHandle}</code>. Pick any challenge in the catalog and click Start Practice.
            </p>
          ) : (
            <table className="pp-table">
              <thead>
                <tr>
                  <th>Challenge</th>
                  <th>Status</th>
                  <th>Tests</th>
                  <th>AI Usage</th>
                  <th>Started</th>
                  <th>Actions</th>
                </tr>
              </thead>
              <tbody>
                {attempts.map((a) => {
                  const pct = Math.round((a.passed_tests / Math.max(a.total_tests, 1)) * 100);
                  return (
                    <tr key={a.attempt_id}>
                      <td>
                        <div style={{ fontWeight: 600 }}>{a.challenge_slug}</div>
                        <div style={{ fontSize: "11px", color: "#8b98ab" }}>
                          Mode: {a.ai_mode} • Invite {a.control_plane_invite_code}
                        </div>
                      </td>
                      <td>
                        <span className="pp-badge">{a.status}</span>
                      </td>
                      <td>
                        {a.passed_tests}/{a.total_tests} ({pct}%)
                      </td>
                      <td>
                        {a.ai_turns_count} turns • {a.ai_total_tokens.toLocaleString()} tok
                      </td>
                      <td>{new Date(a.started_at).toLocaleString()}</td>
                      <td style={{ display: "flex", gap: "8px", flexWrap: "wrap" }}>
                        <button
                          type="button"
                          className="pp-btn primary"
                          onClick={() => void openAnalysis(a.attempt_id)}
                        >
                          {a.status === "ACTIVE" ? "Inspect Live" : "Analyze & Solution"}
                        </button>
                        {a.status === "ACTIVE" && (
                          <a
                            href={buildCandidateIdeLaunchUrl(a)}
                            className="pp-btn"
                            target="_blank"
                            rel="noreferrer"
                          >
                            Open IDE ↗
                          </a>
                        )}
                        <button
                          type="button"
                          className="pp-btn"
                          style={{ color: "#f87171", borderColor: "rgba(248, 113, 113, 0.35)" }}
                          disabled={deletingAttemptId === a.attempt_id}
                          onClick={() => void handleDeleteAttempt(a.attempt_id)}
                        >
                          {deletingAttemptId === a.attempt_id ? "Deleting..." : "Delete"}
                        </button>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}
        </div>
      )}

      {activeTab === "analytics" && summary && (
        <div>
          <div className="pp-grid-kpi">
            <div className="pp-card">
              <div className="pp-kpi-label">Completed Sessions</div>
              <div className="pp-kpi-val">{summary.completed_attempts}</div>
              <div className="pp-kpi-sub">Out of {summary.total_attempts} started</div>
            </div>
            <div className="pp-card">
              <div className="pp-kpi-label">Average Score</div>
              <div className="pp-kpi-val" style={{ color: "#4ade80" }}>
                {summary.average_score_pct}%
              </div>
              <div className="pp-kpi-sub">Across submitted practice tests</div>
            </div>
            <div className="pp-card">
              <div className="pp-kpi-label">Avg Self-Reliance</div>
              <div className="pp-kpi-val" style={{ color: "#a78bfa" }}>
                {summary.average_self_reliance_pct}%
              </div>
              <div className="pp-kpi-sub">Higher means more independent debugging</div>
            </div>
            <div className="pp-card">
              <div className="pp-kpi-label">Cumulative AI Tokens</div>
              <div className="pp-kpi-val">{summary.total_ai_tokens.toLocaleString()}</div>
              <div className="pp-kpi-sub">
                Avg duration {Math.round(summary.average_duration_seconds / 60)} min
              </div>
            </div>
          </div>

          <MasteryCharts summary={summary} attempts={attempts} />
        </div>
      )}
    </div>
  );
}
