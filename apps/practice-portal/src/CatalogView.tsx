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

const CATEGORY_ORDER = [
  "Web Apps & APIs (Live Preview)",
  "Python Bug-Bash + Hidden Grading",
  "Systems, Concurrency & State",
  "Core Java OOP & C++",
];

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

function difficultyBadgeClass(diff: string): string {
  const d = diff.toLowerCase();
  if (d === "easy") return "pp-badge easy";
  if (d === "hard") return "pp-badge hard";
  return "pp-badge medium";
}

function categoryDescription(category: string): string {
  switch (category) {
    case "Web Apps & APIs (Live Preview)":
      return "Runs a live HTTP/UI server inside Docker — use Run Tests + Start Preview + Terminal.";
    case "Python Bug-Bash + Hidden Grading":
      return "Pre-bugged multi-file Python modules (`technoadnan/project`) with separate hidden edge-case tests executed on Submit. Preview is not required.";
    case "Systems, Concurrency & State":
      return "Thread safety, rate limiting, token replay, pricing math & condition locks. Unit pytest suite only — no HTTP preview.";
    case "Core Java OOP & C++":
      return "Pure JVM object-oriented design drills & low-level C++ concurrency. No HTTP preview.";
    default:
      return "";
  }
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
  const [categoryFilter, setCategoryFilter] = useState<string>("All");
  const [collectionFilter, setCollectionFilter] = useState<string>("All");
  const [stackFilter, setStackFilter] = useState<string>("All");
  const [difficultyFilter, setDifficultyFilter] = useState<string>("All");
  const [previewFilter, setPreviewFilter] = useState<"all" | "preview" | "unit">("all");
  const [unsolvedOnly, setUnsolvedOnly] = useState(false);
  const [showGuide, setShowGuide] = useState(true);
  const [query, setQuery] = useState("");

  const stacks = useMemo(() => {
    const uniq = Array.from(new Set(challenges.map((c) => c.stack)));
    return ["All", ...uniq];
  }, [challenges]);

  const collections = useMemo(() => {
    const uniq = Array.from(new Set(challenges.map((c) => c.source_collection))).sort();
    return ["All", ...uniq];
  }, [challenges]);

  const categoryCounts = useMemo(() => {
    const map = new Map<string, number>();
    for (const c of challenges) {
      map.set(c.category, (map.get(c.category) ?? 0) + 1);
    }
    return CATEGORY_ORDER.map((cat) => ({ category: cat, count: map.get(cat) ?? 0 })).filter(
      (x) => x.count > 0,
    );
  }, [challenges]);

  const previewCount = useMemo(
    () => challenges.filter((c) => c.preview_supported).length,
    [challenges],
  );
  const hiddenCount = useMemo(
    () => challenges.filter((c) => c.has_hidden_tests).length,
    [challenges],
  );

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase();
    return challenges.filter((c) => {
      if (categoryFilter !== "All" && c.category !== categoryFilter) return false;
      if (collectionFilter !== "All" && c.source_collection !== collectionFilter) return false;
      if (stackFilter !== "All" && c.stack !== stackFilter) return false;
      if (difficultyFilter !== "All" && c.difficulty !== difficultyFilter) return false;
      if (previewFilter === "preview" && !c.preview_supported) return false;
      if (previewFilter === "unit" && c.preview_supported) return false;
      if (unsolvedOnly && c.best_score_pct === 100) return false;
      if (!q) return true;
      return (
        c.title.toLowerCase().includes(q) ||
        c.slug.toLowerCase().includes(q) ||
        c.domain_summary.toLowerCase().includes(q) ||
        c.source_collection.toLowerCase().includes(q) ||
        c.solve_guidance.toLowerCase().includes(q) ||
        c.stack.toLowerCase().includes(q)
      );
    });
  }, [
    challenges,
    categoryFilter,
    collectionFilter,
    stackFilter,
    difficultyFilter,
    previewFilter,
    unsolvedOnly,
    query,
  ]);

  const grouped = useMemo(() => {
    const byCat = new Map<string, PracticeChallengeCatalogItem[]>();
    for (const c of filtered) {
      const list = byCat.get(c.category) ?? [];
      list.push(c);
      byCat.set(c.category, list);
    }
    const keys = [
      ...CATEGORY_ORDER.filter((k) => byCat.has(k)),
      ...Array.from(byCat.keys()).filter((k) => !CATEGORY_ORDER.includes(k)),
    ];
    return keys.map((k) => ({ category: k, items: byCat.get(k) ?? [] }));
  }, [filtered]);

  return (
    <div>
      {/* Quick Category Track Cards */}
      <div className="pp-track-grid">
        <button
          type="button"
          className={`pp-track-card ${categoryFilter === "All" ? "active" : ""}`}
          onClick={() => setCategoryFilter("All")}
        >
          <span className="pp-kpi-label">All Tracks</span>
          <span style={{ fontSize: "20px", fontWeight: 800 }}>{challenges.length} Exercises</span>
          <span style={{ fontSize: "12px", color: "#8b98ab" }}>
            {previewCount} Live Preview • {hiddenCount} with Hidden Tests
          </span>
        </button>

        {categoryCounts.map(({ category, count }) => (
          <button
            key={category}
            type="button"
            className={`pp-track-card ${categoryFilter === category ? "active" : ""}`}
            onClick={() => setCategoryFilter(category)}
          >
            <span className="pp-kpi-label">{category}</span>
            <span style={{ fontSize: "20px", fontWeight: 800 }}>{count} Exercises</span>
            <span style={{ fontSize: "12px", color: "#8b98ab" }}>
              {categoryDescription(category)}
            </span>
          </button>
        ))}
      </div>

      {/* Explicit Solve / Skip Guide for Repositories */}
      <div className="pp-card" style={{ marginBottom: "14px" }}>
        <div
          style={{
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            gap: "12px",
          }}
        >
          <div>
            <strong style={{ fontSize: "13px", color: "#f8fafc" }}>
              Solve / Skip Guide — What Each Repository Is Best For
            </strong>
            <div style={{ fontSize: "12px", color: "#8b98ab", marginTop: "2px" }}>
              Pick <strong>Live Preview</strong> items for full-stack/API server practice; pick{" "}
              <strong>Bug-Bash</strong> or <strong>Systems</strong> for fast unit &amp; hidden-test debugging.
            </div>
          </div>
          <button
            type="button"
            className="pp-btn"
            style={{ padding: "5px 10px", fontSize: "12px" }}
            onClick={() => setShowGuide((v) => !v)}
          >
            {showGuide ? "Hide Guide" : "Show Guide"}
          </button>
        </div>

        {showGuide && (
          <div
            style={{
              marginTop: "12px",
              paddingTop: "12px",
              borderTop: "1px solid #1e293b",
              display: "grid",
              gridTemplateColumns: "repeat(auto-fit, minmax(290px, 1fr))",
              gap: "12px",
              fontSize: "12px",
              lineHeight: 1.5,
              color: "#cbd5e1",
            }}
          >
            <div>
              <div style={{ fontWeight: 700, color: "#4ade80", marginBottom: "4px" }}>
                Bug-Bash Exercises (technoadnan/project) — 15 Exercises
              </div>
              <div>
                <strong>What it is:</strong> 15 realistic multi-file Python bug-hunts (Easy / Medium / Hard) with{" "}
                <code>tests/</code> + separate <code>hidden/test_hidden.py</code> grading run on Submit.
                Spoiler files (<code>exercise.json</code>, <code>agent.py</code>) and hidden tests are stripped from the IDE.
                <br />
                <strong>Skip if:</strong> You only want web UI / HTTP live preview (none use HTTP servers).
              </div>
            </div>

            <div>
              <div style={{ fontWeight: 700, color: "#38bdf8", marginBottom: "4px" }}>
                Illegal Prolly (AmanBanik/Illegal_prolly) — 11 Completed Projects
              </div>
              <div>
                <strong>What it is:</strong> 6 Flask APIs (<code>Proj_02, 03, 04, 06, 11, 14</code>) wired with{" "}
                <strong>Live Preview</strong> + 5 systems suites (<code>Proj_01, 07, 09, 10, 15</code>, Unit/CLI only).
                The 4 incomplete queued upstream stubs (<code>Proj_05, 08, 12, 13</code>) are automatically excluded.
                <br />
                <strong>Skip systems-only if:</strong> You want SQL/HTTP preview — filter to{" "}
                <em>Live Preview Only</em>.
              </div>
            </div>

            <div>
              <div style={{ fontWeight: 700, color: "#facc15", marginBottom: "4px" }}>
                Full-Stack, TaskFlow, Django &amp; Java/Spring Collections
              </div>
              <div>
                <strong>Solve:</strong> <code>node-taskflow-mongo</code> (Express + Mongo + Preview),{" "}
                <code>django-*</code> (11 DRF APIs w/ Preview), Spring Boot (w/ Preview), and{" "}
                <code>mock-*</code> (hidden + public full-stack).
                <br />
                <strong>No Preview Needed:</strong> <code>python-bananagram-pricing</code> (FastAPI unit suite) &amp;
                plain <code>Java 21</code> / <code>C++</code> drills.
              </div>
            </div>
          </div>
        )}
      </div>

      {/* Filter Bar */}
      <div
        className="pp-card"
        style={{
          marginBottom: "16px",
          display: "flex",
          flexDirection: "column",
          gap: "10px",
        }}
      >
        <div
          style={{
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            flexWrap: "wrap",
            gap: "10px",
          }}
        >
          <div style={{ display: "flex", gap: "6px", flexWrap: "wrap", alignItems: "center" }}>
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

          <div style={{ display: "flex", gap: "8px", flexWrap: "wrap", alignItems: "center" }}>
            <input
              className="pp-input"
              placeholder="Search title, repo, bug type..."
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              style={{ width: "210px" }}
            />
            <button type="button" className="pp-btn" onClick={onSync} disabled={syncing}>
              {syncing ? "Syncing GitHub..." : "Sync GitHub Catalog"}
            </button>
          </div>
        </div>

        <div
          style={{
            display: "flex",
            gap: "10px",
            flexWrap: "wrap",
            alignItems: "center",
            paddingTop: "8px",
            borderTop: "1px solid #1e293b",
            fontSize: "12px",
            color: "#8b98ab",
          }}
        >
          <label style={{ display: "flex", gap: "6px", alignItems: "center" }}>
            Repo:
            <select
              className="pp-select"
              value={collectionFilter}
              onChange={(e) => setCollectionFilter(e.target.value)}
            >
              {collections.map((col) => (
                <option key={col} value={col}>
                  {col}
                </option>
              ))}
            </select>
          </label>

          <label style={{ display: "flex", gap: "6px", alignItems: "center" }}>
            Difficulty:
            <select
              className="pp-select"
              value={difficultyFilter}
              onChange={(e) => setDifficultyFilter(e.target.value)}
            >
              <option value="All">All Difficulties</option>
              <option value="Easy">Easy</option>
              <option value="Medium">Medium</option>
              <option value="Hard">Hard</option>
            </select>
          </label>

          <label style={{ display: "flex", gap: "6px", alignItems: "center" }}>
            Mode:
            <select
              className="pp-select"
              value={previewFilter}
              onChange={(e) => setPreviewFilter(e.target.value as "all" | "preview" | "unit")}
            >
              <option value="all">All ({challenges.length})</option>
              <option value="preview">Live Preview Only ({previewCount})</option>
              <option value="unit">Unit / CLI Only ({challenges.length - previewCount})</option>
            </select>
          </label>

          <label style={{ display: "flex", gap: "6px", alignItems: "center" }}>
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

          <label style={{ display: "flex", gap: "6px", alignItems: "center", cursor: "pointer" }}>
            <input
              type="checkbox"
              checked={unsolvedOnly}
              onChange={(e) => setUnsolvedOnly(e.target.checked)}
            />
            Hide 100% solved
          </label>

          <span style={{ marginLeft: "auto", color: "#cbd5e1", fontWeight: 600 }}>
            Showing {filtered.length} of {challenges.length}
          </span>
        </div>
      </div>

      {/* Categorized Sections */}
      {grouped.length === 0 ? (
        <div className="pp-card" style={{ textAlign: "center", padding: "32px", color: "#8b98ab" }}>
          No challenges match your active filters.{" "}
          <button
            type="button"
            className="pp-btn"
            style={{ marginLeft: "8px" }}
            onClick={() => {
              setCategoryFilter("All");
              setCollectionFilter("All");
              setStackFilter("All");
              setDifficultyFilter("All");
              setPreviewFilter("all");
              setUnsolvedOnly(false);
              setQuery("");
            }}
          >
            Reset Filters
          </button>
        </div>
      ) : (
        grouped.map((group) => (
          <section key={group.category} style={{ marginBottom: "24px" }}>
            <div className="pp-section-head">
              <div>
                <h2 style={{ margin: 0, fontSize: "16px", color: "#f8fafc" }}>
                  {group.category}{" "}
                  <span style={{ fontSize: "13px", color: "#8b98ab", fontWeight: 500 }}>
                    ({group.items.length})
                  </span>
                </h2>
                <div style={{ fontSize: "12px", color: "#8b98ab", marginTop: "2px" }}>
                  {categoryDescription(group.category)}
                </div>
              </div>
            </div>

            <div className="pp-catalog-grid">
              {group.items.map((ch) => (
                <div key={ch.slug} className="pp-challenge-card" data-testid={`challenge-${ch.slug}`}>
                  <div>
                    <div
                      style={{
                        display: "flex",
                        justifyContent: "space-between",
                        alignItems: "center",
                        gap: "6px",
                        flexWrap: "wrap",
                        marginBottom: "8px",
                      }}
                    >
                      <div style={{ display: "flex", gap: "6px", flexWrap: "wrap" }}>
                        <span className={stackBadgeClass(ch.stack)}>{ch.stack}</span>
                        <span className={difficultyBadgeClass(ch.difficulty)}>{ch.difficulty}</span>
                        <span className={`pp-badge ${ch.preview_supported ? "preview-on" : "preview-off"}`}>
                          {ch.preview_supported ? "Live Preview" : "Unit / CLI"}
                        </span>
                        {ch.has_hidden_tests && (
                          <span className="pp-badge hidden-tests">
                            🔒 +{ch.hidden_test_count} Hidden
                          </span>
                        )}
                      </div>
                      <span style={{ fontSize: "11px", color: "#8b98ab" }}>
                        {ch.test_count} public • {ch.duration_minutes}m
                      </span>
                    </div>

                    <div style={{ fontSize: "11px", color: "#38bdf8", fontWeight: 600, marginBottom: "4px" }}>
                      {ch.source_collection}
                    </div>
                    <h3 style={{ margin: "0 0 4px", fontSize: "16px", color: "#f8fafc" }}>
                      {ch.title}
                    </h3>
                    <div
                      style={{
                        fontSize: "11px",
                        color: "#64748b",
                        marginBottom: "8px",
                        fontFamily: "monospace",
                      }}
                    >
                      {ch.slug}
                    </div>
                    <p style={{ margin: "0 0 8px", fontSize: "13px", color: "#94a3b8", lineHeight: 1.5 }}>
                      {ch.domain_summary}
                    </p>
                    <div
                      style={{
                        fontSize: "11.5px",
                        color: "#cbd5e1",
                        background: "rgba(148,163,184,0.06)",
                        borderLeft: "2px solid #38bdf8",
                        padding: "5px 8px",
                        borderRadius: "4px",
                      }}
                    >
                      <strong>Pick when:</strong> {ch.solve_guidance}
                    </div>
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
                        <span
                          style={{
                            color: ch.best_score_pct === 100 ? "#4ade80" : "#38bdf8",
                            fontWeight: 700,
                          }}
                        >
                          Solved: {ch.best_score_pct}% ({ch.attempts_count} run
                          {ch.attempts_count === 1 ? "" : "s"})
                        </span>
                      ) : ch.attempts_count > 0 ? (
                        <span>
                          {ch.attempts_count} run{ch.attempts_count === 1 ? "" : "s"} (
                          {ch.latest_status ?? "ACTIVE"})
                        </span>
                      ) : (
                        <span>Not attempted</span>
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
          </section>
        ))
      )}
    </div>
  );
}
