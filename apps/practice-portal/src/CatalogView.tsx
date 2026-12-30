import { useMemo, useState } from "react";

import type { PracticeAiMode, PracticeChallengeCatalogItem } from "./types";

interface Props {
  challenges: PracticeChallengeCatalogItem[];
  aiMode: PracticeAiMode;
  onChangeAiMode: (mode: PracticeAiMode) => void;
  startingSlug: string | null;
  onStartChallenge: (slug: string) => void;
  syncing: boolean;
  onSync: () => void;
}

function stackBadgeClass(stack: string): string {
  const s = stack.toLowerCase();
  if (s.includes("django") || s.includes("python") || s.includes("fastapi")) {
    return "pp-badge django";
  }
  if (s.includes("c++")) return "pp-badge cpp";
  if (s.includes("node")) return "pp-badge node";
  if (s.includes("spring") || s.includes("java")) return "pp-badge java";
  return "pp-badge";
}

export function CatalogView({
  challenges,
  aiMode,
  onChangeAiMode,
  startingSlug,
  onStartChallenge,
  syncing,
  onSync,
}: Props) {
  const [stackFilter, setStackFilter] = useState<string>("All");
  const [query, setQuery] = useState("");

  const stacks = useMemo(() => {
    const uniq = Array.from(new Set(challenges.map((c) => c.stack)));
    return ["All", ...uniq];
  }, [challenges]);

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return challenges.filter((c) => {
      if (stackFilter !== "All" && c.stack !== stackFilter) return false;
      if (!q) return true;
      return (
        c.title.toLowerCase().includes(q) ||
        c.slug.toLowerCase().includes(q) ||
        c.domain_summary.toLowerCase().includes(q) ||
        c.stack.toLowerCase().includes(q)
      );
    });
  }, [challenges, stackFilter, query]);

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
        <div style={{ display: "flex", gap: "8px", flexWrap: "wrap", alignItems: "center" }}>
          {stacks.map((st) => (
            <button
              key={st}
              type="button"
              className={`pp-tab ${stackFilter === st ? "active" : ""}`}
              onClick={() => setStackFilter(st)}
            >
              {st}
            </button>
          ))}
        </div>

        <div style={{ display: "flex", gap: "10px", flexWrap: "wrap", alignItems: "center" }}>
          <input
            className="pp-input"
            placeholder="Filter mocks..."
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            style={{ width: "180px" }}
          />
          <label style={{ fontSize: "12px", color: "#8b98ab", display: "flex", gap: "6px", alignItems: "center" }}>
            AI Mode:
            <select
              className="pp-select"
              value={aiMode}
              onChange={(e) => onChangeAiMode(e.target.value as PracticeAiMode)}
            >
              <option value="read_only">OA Read-Only (Default)</option>
              <option value="write_code">AI Agent (Write Code)</option>
              <option value="disabled">No AI (Hardcore)</option>
            </select>
          </label>
          <button
            type="button"
            className="pp-btn"
            onClick={onSync}
            disabled={syncing}
          >
            {syncing ? "Syncing GitHub..." : "Sync GitHub Catalog"}
          </button>
        </div>
      </div>

      <div className="pp-catalog-grid">
        {filtered.map((ch) => (
          <div key={ch.slug} className="pp-challenge-card" data-testid={`challenge-${ch.slug}`}>
            <div>
              <div
                style={{
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  gap: "8px",
                  marginBottom: "8px",
                }}
              >
                <span className={stackBadgeClass(ch.stack)}>{ch.stack}</span>
                <span style={{ fontSize: "11px", color: "#8b98ab" }}>
                  {ch.test_count} tests • {ch.duration_minutes}m budget
                </span>
              </div>
              <h3 style={{ margin: "0 0 6px", fontSize: "16px", color: "#f8fafc" }}>{ch.title}</h3>
              <div style={{ fontSize: "11px", color: "#64748b", marginBottom: "8px", fontFamily: "monospace" }}>
                {ch.slug}
              </div>
              <p style={{ margin: 0, fontSize: "13px", color: "#94a3b8", lineHeight: 1.5 }}>
                {ch.domain_summary}
              </p>
            </div>

            <div
              style={{
                borderTop: "1px solid #1e293b",
                paddingTop: "12px",
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                gap: "10px",
                flexWrap: "wrap",
              }}
            >
              <div style={{ fontSize: "12px", color: "#94a3b8" }}>
                {ch.best_score_pct !== null ? (
                  <span style={{ color: ch.best_score_pct === 100 ? "#4ade80" : "#38bdf8", fontWeight: 700 }}>
                    Best: {ch.best_score_pct}% ({ch.attempts_count} run{ch.attempts_count === 1 ? "" : "s"})
                  </span>
                ) : ch.attempts_count > 0 ? (
                  <span>
                    {ch.attempts_count} run{ch.attempts_count === 1 ? "" : "s"} ({ch.latest_status ?? "ACTIVE"})
                  </span>
                ) : (
                  <span>Not attempted yet</span>
                )}
              </div>

              <button
                type="button"
                className="pp-btn primary"
                disabled={startingSlug !== null}
                onClick={() => onStartChallenge(ch.slug)}
              >
                {startingSlug === ch.slug ? "Provisioning IDE..." : "Start Practice →"}
              </button>
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}
