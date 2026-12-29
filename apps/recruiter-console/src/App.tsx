import { useCallback, useEffect, useState } from "react";
import {
  PlatformApiClient,
  type AssessmentDto,
  type AssessmentLifecycleState,
  type AssessmentVersionDto,
  type CandidateDossierResponse,
  type CandidateInvite,
  type DemoBootstrapResponse,
  type MonitoringEvent,
  type MonitoringPolicy,
} from "@platform/api-client";

const API_BASE = "http://127.0.0.1:8080";
const CANDIDATE_PORTAL_URL = "http://127.0.0.1:5174";
const DEFAULT_ORG_ID = "11111111-1111-4111-8111-111111111111";

const client = new PlatformApiClient(API_BASE);

interface AnalysisResult {
  repository_digest: string;
  detected_languages: string[];
  lockfiles: string[];
  confidence_score: number;
  requires_recruiter_confirmation: boolean;
  warnings: string[];
  proposed_manifest: Record<string, unknown>;
  file_count?: number;
  files?: string[];
  public_test_count?: number;
  hidden_test_count?: number;
}

const DEFAULT_MONITORING_POLICY: MonitoringPolicy = {
  track_tab_switches: true,
  track_copy_paste: true,
  max_tab_switches: 5,
  ai_assistant_enabled: true,
  ai_mode: "read_only",
  ai_behavior_profile: "helpful",
  ai_model: "gemini-3.5-flash-lite",
  ai_custom_instructions: "",
  terminal_enabled: true,
  preview_enabled: true,
  require_honor_code: true,
  auto_lock_on_tab_limit: true,
  enforce_timer_expiry: true,
};

function effectivePolicyAiMode(policy: MonitoringPolicy): "disabled" | "read_only" | "write_code" {
  if (!policy.ai_assistant_enabled || policy.ai_mode === "disabled") return "disabled";
  if (policy.ai_mode === "write_code" || policy.ai_mode === "write-code") return "write_code";
  return "read_only";
}

export interface RecruiterConsoleProps {
  assessmentState?: AssessmentLifecycleState;
}

export function RecruiterConsole(_props: RecruiterConsoleProps) {
  const [consoleTab, setConsoleTab] = useState<"authoring" | "monitoring">("authoring");
  const [assessments, setAssessments] = useState<AssessmentDto[]>([]);
  const [selectedAssessment, setSelectedAssessment] = useState<AssessmentDto | null>(null);
  const [title, setTitle] = useState("ShopSphere Full-Stack Storefront, API & SQLite DB");
  const [duration, setDuration] = useState(90);

  const [sourceTab, setSourceTab] = useState<"templates" | "github" | "zip">("templates");
  const [selectedTemplate, setSelectedTemplate] = useState<
    "shopsphere-fullstack-sqlite" | "node-todo-debug"
  >("shopsphere-fullstack-sqlite");
  const [githubUrl, setGithubUrl] = useState("https://github.com/expressjs/express");
  const [archiveBase64, setArchiveBase64] = useState<string | null>(null);
  const [archiveName, setArchiveName] = useState<string>("");

  const [analysis, setAnalysis] = useState<AnalysisResult | null>(null);
  const [publishedVersion, setPublishedVersion] = useState<AssessmentVersionDto | null>(null);
  const [showManifestJson, setShowManifestJson] = useState(false);

  // Invite & Monitoring Settings state
  const [candidateEmail, setCandidateEmail] = useState("");
  const [candidateName, setCandidateName] = useState("");
  const [policy, setPolicy] = useState<MonitoringPolicy>(DEFAULT_MONITORING_POLICY);
  const [invites, setInvites] = useState<CandidateInvite[]>([]);
  const [selectedInviteEvents, setSelectedInviteEvents] = useState<{
    invite: CandidateInvite;
    events: MonitoringEvent[];
  } | null>(null);
  const [selectedDossier, setSelectedDossier] = useState<CandidateDossierResponse | null>(null);
  const [dossierTab, setDossierTab] = useState<"overview" | "diff" | "ai" | "events">("overview");

  const [busy, setBusy] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [recruiterToken, setRecruiterToken] = useState<string | null>(() =>
    typeof window !== "undefined" ? sessionStorage.getItem("recruiter_signed_token") : null,
  );
  const [recruiterKeyInput, setRecruiterKeyInput] = useState("");
  const [needsRecruiterLogin, setNeedsRecruiterLogin] = useState(false);
  const [log, setLog] = useState<string[]>([]);

  const pushLog = useCallback(
    (msg: string) => setLog((prev) => [`[${new Date().toLocaleTimeString()}] ${msg}`, ...prev]),
    [],
  );

  const authenticateRecruiter = useCallback(
    async (accessKey?: string): Promise<string> => {
      const res = await client.request<{ bearer_token: string }>("/v1/recruiter/login", {
        method: "POST",
        body: JSON.stringify({
          organization_id: DEFAULT_ORG_ID,
          email: "recruiter@platform.local",
          access_key: accessKey ?? (recruiterKeyInput.trim() || "recruiter-dev-key"),
        }),
      });
      sessionStorage.setItem("recruiter_signed_token", res.bearer_token);
      setRecruiterToken(res.bearer_token);
      setNeedsRecruiterLogin(false);
      return res.bearer_token;
    },
    [recruiterKeyInput],
  );

  const ensureRecruiterToken = useCallback(async (): Promise<string> => {
    if (recruiterToken) return recruiterToken;
    try {
      return await authenticateRecruiter();
    } catch (e) {
      setNeedsRecruiterLogin(true);
      throw e;
    }
  }, [authenticateRecruiter, recruiterToken]);

  const loadAssessments = useCallback(
    async (preferId?: string) => {
      try {
        const tok = await ensureRecruiterToken();
        const list = await client.request<AssessmentDto[]>("/v1/assessments", {
          token: tok,
        });
        setAssessments(list);
        if (preferId) {
          const hit = list.find((a) => a.assessment_id === preferId) ?? null;
          if (hit) setSelectedAssessment(hit);
        } else if (list[0] && !selectedAssessment) {
          setSelectedAssessment(list[0]);
        }
        return list;
      } catch (e) {
        pushLog(`Error loading assessments: ${(e as Error).message}`);
        return [];
      }
    },
    [ensureRecruiterToken, pushLog, selectedAssessment],
  );

  const loadInvites = useCallback(async () => {
    try {
      const tok = await ensureRecruiterToken();
      const list = await client.request<CandidateInvite[]>("/v1/invites", {
        token: tok,
      });
      setInvites(list);
    } catch (e) {
      pushLog(`Error loading invites: ${(e as Error).message}`);
    }
  }, [ensureRecruiterToken, pushLog]);

  useEffect(() => {
    void loadAssessments();
    void loadInvites();
  }, []);

  // Poll monitoring table live when viewing Monitoring & Reset tab
  useEffect(() => {
    if (consoleTab !== "monitoring") return;
    void loadInvites();
    const timer = setInterval(() => void loadInvites(), 4000);
    return () => clearInterval(timer);
  }, [consoleTab, loadInvites]);

  const handleCreateAssessment = async () => {
    if (!title.trim()) return;
    setBusy(true);
    setErrorMsg(null);
    try {
      const created = await client.request<AssessmentDto>("/v1/assessments", {
        method: "POST",
        token: await ensureRecruiterToken(),
        body: JSON.stringify({
          organization_id: DEFAULT_ORG_ID,
          title: title.trim(),
          duration_minutes: duration,
        }),
      });
      setSelectedAssessment(created);
      setPublishedVersion(null);
      pushLog(`Created assessment "${created.title}"`);
      await loadAssessments(created.assessment_id);
    } catch (e) {
      const msg = (e as Error).message;
      setErrorMsg(msg);
      pushLog(`Create failed: ${msg}`);
    } finally {
      setBusy(false);
    }
  };

  const handleFileUpload = (file: File | undefined) => {
    if (!file) return;
    setArchiveName(file.name);
    const reader = new FileReader();
    reader.onload = () => {
      const result = String(reader.result || "");
      const base64 = result.includes(",") ? result.split(",")[1] || "" : result;
      setArchiveBase64(base64);
      pushLog(`Loaded ZIP archive ${file.name} (${file.size} bytes)`);
    };
    reader.readAsDataURL(file);
  };

  const handleAnalyzeTemplate = async (
    tplId: "shopsphere-fullstack-sqlite" | "node-todo-debug",
  ) => {
    setBusy(true);
    setErrorMsg(null);
    setSelectedTemplate(tplId);
    try {
      const res = await client.request<AnalysisResult>("/v1/assessments/analyze", {
        method: "POST",
        token: await ensureRecruiterToken(),
        body: JSON.stringify({
          name: tplId,
          archive_base64: null,
          use_sample_repo: true,
          template_id: tplId,
        }),
      });
      setAnalysis(res);
      setPublishedVersion(null);
      pushLog(
        `Analyzed "${tplId}": ${res.file_count ?? 0} files, ${res.public_test_count ?? 0} public + ${res.hidden_test_count ?? 0} hidden tests`,
      );
    } catch (e) {
      const msg = (e as Error).message;
      setErrorMsg(msg);
    } finally {
      setBusy(false);
    }
  };

  const handleAnalyzeGithub = async () => {
    if (!githubUrl.trim()) return;
    setBusy(true);
    setErrorMsg(null);
    try {
      const repoName =
        githubUrl.trim().replace(/\.git$/, "").split("/").pop() || "github-repo";
      const res = await client.request<AnalysisResult>("/v1/assessments/analyze", {
        method: "POST",
        token: await ensureRecruiterToken(),
        body: JSON.stringify({
          name: repoName,
          archive_base64: null,
          use_sample_repo: false,
          github_url: githubUrl.trim(),
        }),
      });
      setAnalysis(res);
      setPublishedVersion(null);
      pushLog(`Cloned & analyzed GitHub repo "${repoName}" (${res.file_count ?? 0} files)`);
    } catch (e) {
      setErrorMsg((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const handleAnalyzeZip = async () => {
    if (!archiveBase64) return;
    setBusy(true);
    setErrorMsg(null);
    try {
      const res = await client.request<AnalysisResult>("/v1/assessments/analyze", {
        method: "POST",
        token: await ensureRecruiterToken(),
        body: JSON.stringify({
          name: archiveName.replace(/\.zip$/i, "") || "uploaded-repo",
          archive_base64: archiveBase64,
          use_sample_repo: false,
        }),
      });
      setAnalysis(res);
      setPublishedVersion(null);
      pushLog(`Analyzed uploaded ZIP (${res.file_count ?? 0} files)`);
    } catch (e) {
      setErrorMsg((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const handleBuildAndPublish = async () => {
    if (!selectedAssessment || !analysis) return;
    setBusy(true);
    setErrorMsg(null);
    try {
      const tok = await ensureRecruiterToken();
      const freshAssessment = await client.request<AssessmentDto>(
        `/v1/assessments/${selectedAssessment.assessment_id}`,
        { token: tok },
      );

      const ver = await client.request<AssessmentVersionDto>(
        `/v1/assessments/${freshAssessment.assessment_id}/versions`,
        {
          method: "POST",
          token: tok,
          body: JSON.stringify({
            repository_digest: analysis.repository_digest,
            environment_definition: analysis.proposed_manifest,
            expected_assessment_version: freshAssessment.version,
          }),
        },
      );

      const validated = await client.request<AssessmentVersionDto>(
        `/v1/assessments/${freshAssessment.assessment_id}/validate`,
        {
          method: "POST",
          token: tok,
          body: JSON.stringify({
            version_number: ver.version_number,
            expected_state_version: ver.state_version,
          }),
        },
      );

      const published = await client.request<AssessmentVersionDto>(
        `/v1/assessments/${freshAssessment.assessment_id}/publish`,
        {
          method: "POST",
          token: tok,
          body: JSON.stringify({
            version_number: validated.version_number,
            expected_state_version: validated.state_version,
          }),
        },
      );
      setPublishedVersion(published);
      await loadAssessments(freshAssessment.assessment_id);
      pushLog(`Published version v${published.version_number} for "${freshAssessment.title}"`);
    } catch (e) {
      setErrorMsg((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const handleCreateInvite = async () => {
    if (!selectedAssessment || !publishedVersion) {
      setErrorMsg("Publish an assessment version first before inviting a candidate.");
      return;
    }
    if (!candidateEmail.trim() || !candidateEmail.includes("@")) {
      setErrorMsg("Enter a valid candidate login email address.");
      return;
    }
    setBusy(true);
    setErrorMsg(null);
    try {
      const invite = await client.request<CandidateInvite>("/v1/invites", {
        method: "POST",
        token: await ensureRecruiterToken(),
        body: JSON.stringify({
          assessment_id: selectedAssessment.assessment_id,
          assessment_version_id: publishedVersion.assessment_version_id,
          candidate_email: candidateEmail.trim(),
          candidate_name: candidateName.trim() || candidateEmail.split("@")[0] || "Candidate",
          monitoring_policy: policy,
        }),
      });
      setCandidateEmail("");
      setCandidateName("");
      await loadInvites();
      setConsoleTab("monitoring");
      pushLog(`Invited ${invite.candidate_email} (Code: ${invite.invite_code})`);
    } catch (e) {
      setErrorMsg((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const handleResetInviteTest = async (invite: CandidateInvite) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      const tok = await ensureRecruiterToken();
      await client.request<CandidateInvite>(`/v1/invites/${invite.invite_id}/reset`, {
        method: "POST",
        token: tok,
      });
      await loadInvites();
      if (selectedInviteEvents?.invite.invite_id === invite.invite_id) {
        const events = await client.request<MonitoringEvent[]>(
          `/v1/invites/${invite.invite_id}/events`,
          { token: tok },
        );
        setSelectedInviteEvents({ invite: { ...invite, status: "RESET" }, events });
      }
      pushLog(`Reset test session & workspace for ${invite.candidate_email}`);
    } catch (e) {
      setErrorMsg((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const handleUpdateInvitePolicy = async (inv: CandidateInvite, nextPolicy: MonitoringPolicy) => {
    try {
      await client.request<CandidateInvite>(`/v1/invites/${inv.invite_id}/monitoring`, {
        method: "PUT",
        token: await ensureRecruiterToken(),
        body: JSON.stringify(nextPolicy),
      });
      await loadInvites();
      pushLog(`Updated monitoring settings for ${inv.candidate_email}`);
    } catch (e) {
      setErrorMsg((e as Error).message);
    }
  };

  const handleViewEvents = async (invite: CandidateInvite) => {
    try {
      const events = await client.request<MonitoringEvent[]>(
        `/v1/invites/${invite.invite_id}/events`,
        { token: await ensureRecruiterToken() },
      );
      setSelectedInviteEvents({ invite, events });
    } catch (e) {
      setErrorMsg((e as Error).message);
    }
  };

  const handleViewDossier = async (invite: CandidateInvite) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      const dossier = await client.request<CandidateDossierResponse>(
        `/v1/invites/${invite.invite_id}/dossier`,
        { token: await ensureRecruiterToken() },
      );
      setSelectedDossier(dossier);
      setDossierTab("overview");
      setSelectedInviteEvents(null);
    } catch (e) {
      setErrorMsg((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const handleQuickDemoInvite = async () => {
    setBusy(true);
    setErrorMsg(null);
    try {
      const demo = await client.request<DemoBootstrapResponse>("/v1/demo/bootstrap", {
        method: "POST",
        body: JSON.stringify({
          template_id: "shopsphere-fullstack-sqlite",
          organization_id: DEFAULT_ORG_ID,
          candidate_email: candidateEmail.trim() || "candidate@demo.dev",
          candidate_name: candidateName.trim() || "Demo Candidate",
          monitoring_policy: policy,
        }),
      });
      await loadAssessments(demo.assessment_id);
      await loadInvites();
      setConsoleTab("monitoring");
      pushLog(
        `Provisioned ShopSphere Demo invite ${demo.invite_code ?? ""} for ${demo.invite_email ?? "candidate@demo.dev"}`,
      );
    } catch (e) {
      setErrorMsg((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div data-testid="recruiter-console" style={{ minHeight: "100vh", display: "flex", flexDirection: "column" }}>
      {/* Top Header */}
      <header
        style={{
          height: "58px",
          padding: "0 24px",
          background: "#0d111a",
          borderBottom: "1px solid var(--border)",
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          gap: "16px",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: "12px" }}>
          <span
            style={{
              width: "28px",
              height: "28px",
              borderRadius: "6px",
              background: "#1ea952",
              color: "#090c12",
              display: "grid",
              placeItems: "center",
              fontWeight: 900,
              fontSize: "15px",
            }}
          >
            H
          </span>
          <div>
            <div style={{ fontWeight: 700, fontSize: "15px" }}>Recruiter Console</div>
            <div style={{ fontSize: "11.5px", color: "var(--text-muted)" }}>
              Author assessments, invite candidates by email, configure monitoring &amp; reset tests
            </div>
          </div>
          <div style={{ display: "flex", gap: "6px", marginLeft: "16px" }}>
            <button
              type="button"
              className={`rc-btn ${consoleTab === "authoring" ? "rc-btn-primary" : ""}`}
              style={{ padding: "6px 12px", fontSize: "12px" }}
              onClick={() => setConsoleTab("authoring")}
            >
              1. Author &amp; Invite
            </button>
            <button
              type="button"
              className={`rc-btn ${consoleTab === "monitoring" ? "rc-btn-primary" : ""}`}
              style={{ padding: "6px 12px", fontSize: "12px" }}
              onClick={() => setConsoleTab("monitoring")}
            >
              2. Live Monitoring &amp; Reset ({invites.length})
            </button>
          </div>
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: "10px" }}>
          <button
            type="button"
            className="rc-btn rc-btn-green"
            disabled={busy}
            onClick={handleQuickDemoInvite}
          >
            ⚡ Quick Demo Invite (ShopSphere)
          </button>
          <a
            href={CANDIDATE_PORTAL_URL}
            target="_blank"
            rel="noreferrer"
            className="rc-btn"
            style={{ textDecoration: "none" }}
          >
            Candidate Login Page ↗
          </a>
        </div>
      </header>

      {needsRecruiterLogin && (
        <div
          style={{
            margin: "14px 24px 0",
            padding: "12px 14px",
            background: "#121a2a",
            border: "1px solid var(--blue)",
            borderRadius: "8px",
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: "12px",
          }}
        >
          <span style={{ fontSize: "12.5px" }}>
            Recruiter authentication required to issue a signed HMAC session token:
          </span>
          <div style={{ display: "flex", gap: "8px", alignItems: "center" }}>
            <input
              type="password"
              className="rc-input"
              style={{ width: "220px" }}
              value={recruiterKeyInput}
              onChange={(e) => setRecruiterKeyInput(e.target.value)}
              placeholder="Recruiter access key"
            />
            <button
              type="button"
              className="rc-btn rc-btn-green"
              onClick={() => {
                void authenticateRecruiter().then(() => {
                  void loadAssessments();
                  void loadInvites();
                });
              }}
            >
              Sign In
            </button>
          </div>
        </div>
      )}

      {errorMsg && (
        <div
          style={{
            margin: "16px 24px 0",
            padding: "10px 14px",
            background: "#2d1619",
            border: "1px solid var(--red)",
            borderRadius: "8px",
            color: "#ffb4a9",
            display: "flex",
            justifyContent: "space-between",
            fontSize: "13px",
          }}
        >
          <span>{errorMsg}</span>
          <button
            type="button"
            onClick={() => setErrorMsg(null)}
            style={{ background: "none", border: "none", color: "#ffb4a9", cursor: "pointer" }}
          >
            Dismiss
          </button>
        </div>
      )}

      {consoleTab === "authoring" ? (
        <main
          style={{
            padding: "20px 24px 28px",
            maxWidth: "1400px",
            width: "100%",
            margin: "0 auto",
            display: "grid",
            gridTemplateColumns: "minmax(360px, 1fr) minmax(440px, 1.25fr)",
            gap: "20px",
            alignItems: "start",
          }}
        >
          {/* Left Column */}
          <div style={{ display: "flex", flexDirection: "column", gap: "20px" }}>
            <section className="rc-card">
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: "12px" }}>
                <h2 style={{ margin: 0, fontSize: "14.5px" }}>1. Create or Select Assessment</h2>
                <span style={{ fontSize: "11.5px", color: "var(--text-muted)" }}>
                  {assessments.length} saved
                </span>
              </div>

              <div style={{ display: "grid", gridTemplateColumns: "1fr 82px auto", gap: "8px", marginBottom: "12px" }}>
                <input
                  className="rc-input"
                  value={title}
                  onChange={(e) => setTitle(e.target.value)}
                  placeholder="Assessment title"
                />
                <input
                  className="rc-input"
                  type="number"
                  value={duration}
                  onChange={(e) => setDuration(Number(e.target.value))}
                  title="Duration (minutes)"
                />
                <button
                  type="button"
                  className="rc-btn rc-btn-primary"
                  disabled={busy}
                  onClick={handleCreateAssessment}
                >
                  + Create Draft
                </button>
              </div>

              {assessments.length > 0 && (
                <div style={{ display: "flex", flexDirection: "column", gap: "6px", maxHeight: "155px", overflowY: "auto" }}>
                  {assessments.slice(0, 8).map((a) => {
                    const selected = selectedAssessment?.assessment_id === a.assessment_id;
                    return (
                      <button
                        key={a.assessment_id}
                        type="button"
                        onClick={() => {
                          setSelectedAssessment(a);
                          setPublishedVersion(null);
                        }}
                        style={{
                          textAlign: "left",
                          padding: "8px 10px",
                          borderRadius: "7px",
                          border: `1px solid ${selected ? "#3b82f6" : "var(--border)"}`,
                          background: selected ? "rgba(59,130,246,0.12)" : "#0b0f18",
                          color: "var(--text-main)",
                          cursor: "pointer",
                          display: "flex",
                          justifyContent: "space-between",
                          alignItems: "center",
                          gap: "8px",
                        }}
                      >
                        <span style={{ fontSize: "12.5px", fontWeight: 600, overflow: "hidden", textOverflow: "ellipsis" }}>
                          {a.title}
                        </span>
                        <span
                          className="rc-pill"
                          style={{
                            background: a.state === "PUBLISHED" ? "rgba(30,169,82,0.18)" : "#1c2333",
                            color: a.state === "PUBLISHED" ? "#25d366" : "#8b949e",
                          }}
                        >
                          {a.state} • v{a.latest_version_number ?? 0}
                        </span>
                      </button>
                    );
                  })}
                </div>
              )}
            </section>

            <section className="rc-card">
              <h2 style={{ margin: "0 0 12px", fontSize: "14.5px" }}>
                2. Choose Codebase &amp; Tests
              </h2>

              <div style={{ display: "flex", gap: "6px", marginBottom: "14px" }}>
                {(
                  [
                    { id: "templates", label: "Full-Stack Templates" },
                    { id: "github", label: "GitHub Repo URL" },
                    { id: "zip", label: "Upload .zip" },
                  ] as const
                ).map((tab) => (
                  <button
                    key={tab.id}
                    type="button"
                    className={`rc-btn ${sourceTab === tab.id ? "rc-btn-primary" : ""}`}
                    style={{ flex: 1, fontSize: "12px", padding: "6px 10px" }}
                    onClick={() => setSourceTab(tab.id)}
                  >
                    {tab.label}
                  </button>
                ))}
              </div>

              {sourceTab === "templates" && (
                <div style={{ display: "flex", flexDirection: "column", gap: "10px" }}>
                  <div
                    style={{
                      border: `1px solid ${selectedTemplate === "shopsphere-fullstack-sqlite" ? "#2563eb" : "var(--border)"}`,
                      borderRadius: "8px",
                      padding: "12px",
                      background: "#0b0f18",
                    }}
                  >
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: "8px" }}>
                      <strong style={{ fontSize: "13px" }}>
                        ShopSphere Full-Stack Storefront + API + SQLite DB
                      </strong>
                      <span className="rc-pill" style={{ background: "rgba(59,130,246,0.18)", color: "#60a5fa" }}>
                        20 Tests (10 Public + 10 Hidden)
                      </span>
                    </div>
                    <p style={{ margin: "6px 0 10px", fontSize: "12px", color: "var(--text-muted)", lineHeight: 1.5 }}>
                      Frontend (<code>public/app.js</code>), REST API (<code>src/server.js</code>),
                      SQLite DB (<code>src/db.js</code>, <code>db/schema.sql</code>, <code>db/seed.sql</code>).
                    </p>
                    <button
                      type="button"
                      className="rc-btn rc-btn-primary"
                      disabled={busy}
                      onClick={() => void handleAnalyzeTemplate("shopsphere-fullstack-sqlite")}
                    >
                      Use ShopSphere Full-Stack Repo
                    </button>
                  </div>

                  <div
                    style={{
                      border: `1px solid ${selectedTemplate === "node-todo-debug" ? "#2563eb" : "var(--border)"}`,
                      borderRadius: "8px",
                      padding: "12px",
                      background: "#0b0f18",
                    }}
                  >
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                      <strong style={{ fontSize: "13px" }}>Node.js Todo API Starter</strong>
                      <span className="rc-pill" style={{ background: "#1b2232", color: "#8b949e" }}>
                        4 Tests (2 Public + 2 Hidden)
                      </span>
                    </div>
                    <button
                      type="button"
                      className="rc-btn"
                      style={{ marginTop: "8px" }}
                      disabled={busy}
                      onClick={() => void handleAnalyzeTemplate("node-todo-debug")}
                    >
                      Use Todo API Repo
                    </button>
                  </div>
                </div>
              )}

              {sourceTab === "github" && (
                <div style={{ display: "flex", flexDirection: "column", gap: "10px" }}>
                  <div style={{ display: "flex", gap: "8px" }}>
                    <input
                      className="rc-input"
                      value={githubUrl}
                      onChange={(e) => setGithubUrl(e.target.value)}
                      placeholder="https://github.com/owner/repo"
                    />
                    <button
                      type="button"
                      className="rc-btn rc-btn-primary"
                      style={{ whiteSpace: "nowrap" }}
                      disabled={busy || !githubUrl.trim()}
                      onClick={handleAnalyzeGithub}
                    >
                      Clone &amp; Analyze
                    </button>
                  </div>
                </div>
              )}

              {sourceTab === "zip" && (
                <div style={{ display: "flex", flexDirection: "column", gap: "10px" }}>
                  <input
                    type="file"
                    accept=".zip"
                    onChange={(e) => handleFileUpload(e.target.files?.[0])}
                    style={{ color: "var(--text-muted)", fontSize: "12.5px" }}
                  />
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                    <span style={{ fontSize: "12px", color: "var(--text-muted)" }}>
                      {archiveName ? `Selected: ${archiveName}` : "No .zip selected"}
                    </span>
                    <button
                      type="button"
                      className="rc-btn rc-btn-primary"
                      disabled={busy || !archiveBase64}
                      onClick={handleAnalyzeZip}
                    >
                      Analyze Uploaded .zip
                    </button>
                  </div>
                </div>
              )}
            </section>
          </div>

          {/* Right Column: Publish + Monitoring Settings + Email Invite */}
          <div style={{ display: "flex", flexDirection: "column", gap: "20px" }}>
            <section className="rc-card">
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: "12px" }}>
                <h2 style={{ margin: 0, fontSize: "14.5px" }}>3. Validate &amp; Publish Version</h2>
                {analysis && (
                  <button
                    type="button"
                    className="rc-btn"
                    style={{ padding: "3px 8px", fontSize: "11px" }}
                    onClick={() => setShowManifestJson((v) => !v)}
                  >
                    {showManifestJson ? "Hide JSON" : "Manifest JSON"}
                  </button>
                )}
              </div>

              {analysis ? (
                <div style={{ display: "flex", flexDirection: "column", gap: "12px" }}>
                  <div style={{ display: "grid", gridTemplateColumns: "repeat(4, minmax(0, 1fr))", gap: "8px" }}>
                    <StatBox label="Languages" value={analysis.detected_languages.join(", ") || "js"} />
                    <StatBox label="Files" value={String(analysis.file_count ?? analysis.files?.length ?? 0)} />
                    <StatBox label="Public Tests" value={String(analysis.public_test_count ?? 0)} accent="#25d366" />
                    <StatBox label="Hidden Tests" value={String(analysis.hidden_test_count ?? 0)} accent="#c084fc" />
                  </div>

                  {showManifestJson && (
                    <pre
                      style={{
                        background: "#0b0f18",
                        border: "1px solid var(--border)",
                        borderRadius: "7px",
                        padding: "10px",
                        maxHeight: "160px",
                        overflow: "auto",
                        fontSize: "11px",
                        margin: 0,
                      }}
                    >
                      {JSON.stringify(analysis.proposed_manifest, null, 2)}
                    </pre>
                  )}

                  <div style={{ display: "flex", alignItems: "center", gap: "10px" }}>
                    <button
                      type="button"
                      className="rc-btn rc-btn-primary"
                      disabled={busy || !selectedAssessment}
                      onClick={handleBuildAndPublish}
                    >
                      {selectedAssessment
                        ? `Validate & Publish "${selectedAssessment.title}"`
                        : "Select Draft in Step 1 First"}
                    </button>
                    {publishedVersion && (
                      <span className="rc-pill" style={{ background: "rgba(30,169,82,0.18)", color: "#25d366" }}>
                        Published v{publishedVersion.version_number}
                      </span>
                    )}
                  </div>
                </div>
              ) : (
                <div style={{ color: "var(--text-muted)", fontSize: "13px" }}>
                  Select a repository template or GitHub repo in Step 2 first.
                </div>
              )}
            </section>

            {/* Step 4: Monitoring Settings + Candidate Login Invite */}
            <section className="rc-card">
              <h2 style={{ margin: "0 0 12px", fontSize: "14.5px" }}>
                4. Monitoring Settings &amp; Invite Candidate by Email
              </h2>

              <div
                style={{
                  display: "grid",
                  gridTemplateColumns: "1fr 1fr",
                  gap: "8px 14px",
                  padding: "12px",
                  background: "#0b0f18",
                  border: "1px solid var(--border)",
                  borderRadius: "8px",
                  marginBottom: "14px",
                  fontSize: "12.5px",
                }}
              >
                <PolicyToggle
                  label="Tab-Switch Proctoring Alert"
                  checked={policy.track_tab_switches}
                  onChange={(v) => setPolicy((p) => ({ ...p, track_tab_switches: v }))}
                />
                <PolicyToggle
                  label="Auto-Lock on Tab Limit Exceeded"
                  checked={policy.auto_lock_on_tab_limit ?? true}
                  onChange={(v) => setPolicy((p) => ({ ...p, auto_lock_on_tab_limit: v }))}
                />
                <PolicyToggle
                  label="Copy / Paste Audit Logging"
                  checked={policy.track_copy_paste}
                  onChange={(v) => setPolicy((p) => ({ ...p, track_copy_paste: v }))}
                />
                <div
                  style={{
                    gridColumn: "1 / -1",
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: "10px",
                    padding: "4px 6px",
                    background: "rgba(255,255,255,0.03)",
                    borderRadius: "6px",
                  }}
                >
                  <span>Candidate AI Mode &amp; Agent Profile</span>
                  <select
                    className="rc-input"
                    style={{ width: "220px", padding: "4px 8px", fontSize: "12px" }}
                    value={effectivePolicyAiMode(policy)}
                    onChange={(e) => {
                      const mode = e.target.value as "disabled" | "read_only" | "write_code";
                      setPolicy((p) => ({
                        ...p,
                        ai_mode: mode,
                        ai_assistant_enabled: mode !== "disabled",
                      }));
                    }}
                  >
                    <option value="disabled">No AI (Disabled)</option>
                    <option value="read_only">Read-Only Agent (Inspect &amp; Tests)</option>
                    <option value="write_code">Autonomous Agent (Read, Edit &amp; Tests)</option>
                  </select>
                </div>
                <div
                  style={{
                    gridColumn: "1 / -1",
                    display: "grid",
                    gridTemplateColumns: "1fr 1fr",
                    gap: "8px",
                    padding: "4px 6px",
                    background: "rgba(255,255,255,0.02)",
                    borderRadius: "6px",
                  }}
                >
                  <div>
                    <div style={{ fontSize: "11px", color: "var(--text-muted)", marginBottom: "3px" }}>
                      AI Behavior Calibration
                    </div>
                    <select
                      className="rc-input"
                      style={{ padding: "4px 8px", fontSize: "12px" }}
                      value={policy.ai_behavior_profile ?? "helpful"}
                      onChange={(e) =>
                        setPolicy((p) => ({ ...p, ai_behavior_profile: e.target.value }))
                      }
                    >
                      <option value="helpful">Helpful &amp; Accurate</option>
                      <option value="subtle_misdirection">
                        Test Candidate (Subtle Wrong Hints)
                      </option>
                      <option value="socratic">Socratic (Questions Only)</option>
                    </select>
                  </div>
                  <div>
                    <div style={{ fontSize: "11px", color: "var(--text-muted)", marginBottom: "3px" }}>
                      Gemini Model
                    </div>
                    <select
                      className="rc-input"
                      style={{ padding: "4px 8px", fontSize: "12px" }}
                      value={policy.ai_model ?? "gemini-3.5-flash-lite"}
                      onChange={(e) => setPolicy((p) => ({ ...p, ai_model: e.target.value }))}
                    >
                      <option value="gemini-3.5-flash-lite">gemini-3.5-flash-lite (Fast)</option>
                      <option value="gemini-3.5-flash">gemini-3.5-flash</option>
                      <option value="gemini-flash-latest">gemini-flash-latest</option>
                      <option value="gemini-3.1-pro-preview">gemini-3.1-pro-preview</option>
                      <option value="gemini-pro-latest">gemini-pro-latest</option>
                    </select>
                  </div>
                  <div style={{ gridColumn: "1 / -1" }}>
                    <input
                      className="rc-input"
                      style={{ padding: "4px 8px", fontSize: "11.5px" }}
                      value={policy.ai_custom_instructions ?? ""}
                      onChange={(e) =>
                        setPolicy((p) => ({ ...p, ai_custom_instructions: e.target.value }))
                      }
                      placeholder="Optional recruiter prompt instructions for AI agent behavior..."
                    />
                  </div>
                </div>
                <PolicyToggle
                  label="On-Demand Terminal Access"
                  checked={policy.terminal_enabled}
                  onChange={(v) => setPolicy((p) => ({ ...p, terminal_enabled: v }))}
                />
                <PolicyToggle
                  label="Application Live Preview"
                  checked={policy.preview_enabled}
                  onChange={(v) => setPolicy((p) => ({ ...p, preview_enabled: v }))}
                />
                <PolicyToggle
                  label="Require Honor Code Check"
                  checked={policy.require_honor_code}
                  onChange={(v) => setPolicy((p) => ({ ...p, require_honor_code: v }))}
                />
                <PolicyToggle
                  label="Enforce Server Timer Expiry"
                  checked={policy.enforce_timer_expiry ?? true}
                  onChange={(v) => setPolicy((p) => ({ ...p, enforce_timer_expiry: v }))}
                />
              </div>

              <div style={{ display: "grid", gridTemplateColumns: "1fr 1.2fr auto", gap: "8px" }}>
                <input
                  className="rc-input"
                  value={candidateName}
                  onChange={(e) => setCandidateName(e.target.value)}
                  placeholder="Candidate full name"
                />
                <input
                  className="rc-input"
                  type="email"
                  value={candidateEmail}
                  onChange={(e) => setCandidateEmail(e.target.value)}
                  placeholder="Candidate login email (e.g. alex@company.com)"
                />
                <button
                  type="button"
                  className="rc-btn rc-btn-green"
                  disabled={busy || !publishedVersion}
                  onClick={handleCreateInvite}
                >
                  Invite Candidate
                </button>
              </div>
              <p style={{ margin: "8px 0 0", fontSize: "11.5px", color: "var(--text-muted)" }}>
                Candidates must sign in on the Candidate Login Page using the exact email invited here.
              </p>
            </section>
          </div>
        </main>
      ) : (
        /* Tab 2: Live Monitoring & Reset Test Page */
        <main
          style={{
            padding: "20px 24px 28px",
            maxWidth: "1440px",
            width: "100%",
            margin: "0 auto",
            display: "flex",
            flexDirection: "column",
            gap: "18px",
          }}
        >
          <section className="rc-card">
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: "14px" }}>
              <div>
                <h2 style={{ margin: 0, fontSize: "15.5px" }}>
                  Live Candidate Monitoring &amp; Session Reset
                </h2>
                <p style={{ margin: "4px 0 0", fontSize: "12px", color: "var(--text-muted)" }}>
                  Real-time tab switch detection, paste monitoring, test progress, policy controls, and 1-click full test reset.
                </p>
              </div>
              <button type="button" className="rc-btn" onClick={() => void loadInvites()}>
                ↻ Refresh Now
              </button>
            </div>

            {invites.length === 0 ? (
              <div style={{ padding: "24px", textAlign: "center", color: "var(--text-muted)", fontSize: "13px" }}>
                No candidate invites yet. Create and publish an assessment or click ⚡ Quick Demo Invite.
              </div>
            ) : (
              <div style={{ overflowX: "auto" }}>
                <table style={{ width: "100%", borderCollapse: "collapse", fontSize: "12.5px" }}>
                  <thead>
                    <tr style={{ borderBottom: "1px solid var(--border)", textAlign: "left", color: "var(--text-muted)" }}>
                      <th style={thStyle}>Candidate</th>
                      <th style={thStyle}>Invite Code &amp; Login Link</th>
                      <th style={thStyle}>Status</th>
                      <th style={thStyle}>Tab Switches</th>
                      <th style={thStyle}>Paste Events</th>
                      <th style={thStyle}>Tests / Score</th>
                      <th style={thStyle}>Monitoring Settings</th>
                      <th style={thStyle}>Actions</th>
                    </tr>
                  </thead>
                  <tbody>
                    {invites.map((inv) => {
                      const inviteUrl = `${CANDIDATE_PORTAL_URL}/?invite=${inv.invite_code}`;
                      const tabWarn =
                        inv.monitoring_policy.track_tab_switches &&
                        inv.tab_switch_count >= inv.monitoring_policy.max_tab_switches;
                      return (
                        <tr key={inv.invite_id} style={{ borderBottom: "1px solid var(--border)" }}>
                          <td style={tdStyle}>
                            <div style={{ fontWeight: 600 }}>{inv.candidate_name}</div>
                            <div style={{ fontSize: "11.5px", color: "var(--text-muted)" }}>
                              {inv.candidate_email}
                            </div>
                          </td>
                          <td style={tdStyle}>
                            <div style={{ fontFamily: "monospace", fontWeight: 700, color: "#60a5fa" }}>
                              {inv.invite_code}
                            </div>
                            <div style={{ display: "flex", gap: "6px", marginTop: "4px" }}>
                              <button
                                type="button"
                                className="rc-btn"
                                style={{ padding: "2px 7px", fontSize: "11px" }}
                                onClick={() => void navigator.clipboard?.writeText(inviteUrl)}
                              >
                                Copy Link
                              </button>
                              <a
                                href={inviteUrl}
                                target="_blank"
                                rel="noreferrer"
                                style={{ color: "#25d366", fontSize: "11px", textDecoration: "none", alignSelf: "center" }}
                              >
                                Open ↗
                              </a>
                            </div>
                          </td>
                          <td style={tdStyle}>
                            <span
                              className="rc-pill"
                              style={{
                                background:
                                  inv.status === "SUBMITTED"
                                    ? "rgba(30,169,82,0.18)"
                                    : inv.status === "STARTED"
                                      ? "rgba(59,130,246,0.18)"
                                      : inv.status === "RESET"
                                        ? "rgba(226,168,50,0.18)"
                                        : "#1c2333",
                                color:
                                  inv.status === "SUBMITTED"
                                    ? "#25d366"
                                    : inv.status === "STARTED"
                                      ? "#60a5fa"
                                      : inv.status === "RESET"
                                        ? "#e2a832"
                                        : "#c9d1d9",
                              }}
                            >
                              {inv.status}
                            </span>
                            {inv.reset_count > 0 && (
                              <div style={{ fontSize: "10.5px", color: "var(--text-muted)", marginTop: "3px" }}>
                                Resets: {inv.reset_count}
                              </div>
                            )}
                          </td>
                          <td style={tdStyle}>
                            <span style={{ fontWeight: 700, color: tabWarn ? "#f45d5d" : "#e6edf3" }}>
                              {inv.tab_switch_count}
                            </span>
                            <span style={{ color: "var(--text-muted)", fontSize: "11px" }}>
                              {" "}
                              / {inv.monitoring_policy.max_tab_switches}
                            </span>
                          </td>
                          <td style={tdStyle}>{inv.paste_event_count}</td>
                          <td style={tdStyle}>
                            <div>
                              Public: <strong>{inv.last_test_passed}/{inv.last_test_total}</strong>
                            </div>
                            {inv.submission_score && (
                              <div style={{ color: "#25d366", fontWeight: 700 }}>
                                Hidden: {inv.submission_score}
                              </div>
                            )}
                          </td>
                          <td style={tdStyle}>
                            <div style={{ display: "flex", gap: "6px", flexWrap: "wrap" }}>
                              <MiniToggle
                                label="Tabs"
                                active={inv.monitoring_policy.track_tab_switches}
                                onClick={() =>
                                  void handleUpdateInvitePolicy(inv, {
                                    ...inv.monitoring_policy,
                                    track_tab_switches: !inv.monitoring_policy.track_tab_switches,
                                  })
                                }
                              />
                              <MiniToggle
                                label="Paste"
                                active={inv.monitoring_policy.track_copy_paste}
                                onClick={() =>
                                  void handleUpdateInvitePolicy(inv, {
                                    ...inv.monitoring_policy,
                                    track_copy_paste: !inv.monitoring_policy.track_copy_paste,
                                  })
                                }
                              />
                              <select
                                className="rc-input"
                                style={{
                                  padding: "2px 6px",
                                  fontSize: "10.5px",
                                  width: "auto",
                                  borderRadius: "4px",
                                }}
                                value={effectivePolicyAiMode(inv.monitoring_policy)}
                                onChange={(e) => {
                                  const nextMode = e.target.value as
                                    | "disabled"
                                    | "read_only"
                                    | "write_code";
                                  void handleUpdateInvitePolicy(inv, {
                                    ...inv.monitoring_policy,
                                    ai_mode: nextMode,
                                    ai_assistant_enabled: nextMode !== "disabled",
                                  });
                                }}
                              >
                                <option value="disabled">No AI</option>
                                <option value="read_only">AI: Read</option>
                                <option value="write_code">AI: Write</option>
                              </select>
                              <select
                                className="rc-input"
                                style={{
                                  padding: "2px 6px",
                                  fontSize: "10.5px",
                                  width: "auto",
                                  borderRadius: "4px",
                                }}
                                value={inv.monitoring_policy.ai_behavior_profile ?? "helpful"}
                                onChange={(e) =>
                                  void handleUpdateInvitePolicy(inv, {
                                    ...inv.monitoring_policy,
                                    ai_behavior_profile: e.target.value,
                                  })
                                }
                                title="AI Behavior Profile"
                              >
                                <option value="helpful">Accurate</option>
                                <option value="subtle_misdirection">Mislead Test</option>
                                <option value="socratic">Socratic</option>
                              </select>
                              <MiniToggle
                                label="Term"
                                active={inv.monitoring_policy.terminal_enabled}
                                onClick={() =>
                                  void handleUpdateInvitePolicy(inv, {
                                    ...inv.monitoring_policy,
                                    terminal_enabled: !inv.monitoring_policy.terminal_enabled,
                                  })
                                }
                              />
                            </div>
                          </td>
                          <td style={tdStyle}>
                            <div style={{ display: "flex", gap: "6px" }}>
                              <button
                                type="button"
                                className="rc-btn rc-btn-blue"
                                style={{ padding: "4px 9px", fontSize: "11.5px" }}
                                onClick={() => void handleViewDossier(inv)}
                              >
                                Dossier
                              </button>
                              <button
                                type="button"
                                className="rc-btn"
                                style={{ padding: "4px 9px", fontSize: "11.5px" }}
                                onClick={() => void handleViewEvents(inv)}
                              >
                                Logs
                              </button>
                              <button
                                type="button"
                                className="rc-btn"
                                style={{
                                  padding: "4px 9px",
                                  fontSize: "11.5px",
                                  borderColor: "rgba(226,168,50,0.45)",
                                  color: "#fbbf24",
                                }}
                                disabled={busy}
                                onClick={() => void handleResetInviteTest(inv)}
                              >
                                ↺ Reset Test
                              </button>
                            </div>
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </div>
            )}
          </section>

          {selectedDossier && (
            <section className="rc-card">
              <div
                style={{
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  marginBottom: "12px",
                  flexWrap: "wrap",
                  gap: "10px",
                }}
              >
                <div>
                  <h3 style={{ margin: 0, fontSize: "15px" }}>
                    Candidate Dossier — {selectedDossier.invite.candidate_name} (
                    {selectedDossier.invite.candidate_email})
                  </h3>
                  <div style={{ fontSize: "11.5px", color: "var(--text-muted)", marginTop: "3px" }}>
                    Code: <code>{selectedDossier.invite.invite_code}</code> • Status:{" "}
                    <strong>{selectedDossier.invite.status}</strong> • Score:{" "}
                    <strong>{selectedDossier.invite.submission_score ?? "Pending"}</strong>
                  </div>
                </div>
                <div style={{ display: "flex", gap: "6px", flexWrap: "wrap" }}>
                  {(
                    [
                      ["overview", "Overview & Grading"],
                      [
                        "diff",
                        `Code Diff (${(selectedDossier.submissions[0]?.code_diff_json?.modified_files ?? selectedDossier.live_code_diff?.modified_files ?? []).length})`,
                      ],
                      ["ai", `AI Audit (${selectedDossier.ai_logs.length})`],
                      ["events", `Events (${selectedDossier.events.length})`],
                    ] as const
                  ).map(([tabId, label]) => (
                    <button
                      key={tabId}
                      type="button"
                      className={`rc-btn ${dossierTab === tabId ? "rc-btn-blue" : ""}`}
                      style={{ padding: "4px 10px", fontSize: "11.5px" }}
                      onClick={() => setDossierTab(tabId)}
                    >
                      {label}
                    </button>
                  ))}
                  <button
                    type="button"
                    className="rc-btn"
                    style={{ padding: "4px 10px", fontSize: "11.5px" }}
                    onClick={() => setSelectedDossier(null)}
                  >
                    Close
                  </button>
                </div>
              </div>

              {dossierTab === "overview" && (
                <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: "12px" }}>
                  <div
                    style={{
                      background: "#0b0f18",
                      border: "1px solid var(--border)",
                      borderRadius: "8px",
                      padding: "12px",
                      fontSize: "12.5px",
                      lineHeight: 1.7,
                    }}
                  >
                    <div style={{ fontWeight: 700, marginBottom: "6px" }}>Proctoring & Policy</div>
                    <div>
                      AI Mode:{" "}
                      <strong>{effectivePolicyAiMode(selectedDossier.invite.monitoring_policy)}</strong>
                    </div>
                    <div>
                      Tab Switches: <strong>{selectedDossier.invite.tab_switch_count}</strong> /{" "}
                      {selectedDossier.invite.monitoring_policy.max_tab_switches} (auto-lock:{" "}
                      {(selectedDossier.invite.monitoring_policy.auto_lock_on_tab_limit ?? true)
                        ? "on"
                        : "off"}
                      )
                    </div>
                    <div>
                      Paste Events: <strong>{selectedDossier.invite.paste_event_count}</strong> •
                      Resets: <strong>{selectedDossier.invite.reset_count}</strong>
                    </div>
                    <div>
                      Public Tests:{" "}
                      <strong>
                        {selectedDossier.invite.last_test_passed}/
                        {selectedDossier.invite.last_test_total}
                      </strong>
                    </div>
                  </div>
                  <div
                    style={{
                      background: "#0b0f18",
                      border: "1px solid var(--border)",
                      borderRadius: "8px",
                      padding: "12px",
                      fontSize: "12.5px",
                      lineHeight: 1.6,
                    }}
                  >
                    <div style={{ fontWeight: 700, marginBottom: "6px" }}>
                      Persisted Submission Evaluations ({selectedDossier.submissions.length})
                    </div>
                    {selectedDossier.submissions.length === 0 ? (
                      <div style={{ color: "var(--text-muted)" }}>
                        No finalized submission persisted yet.
                      </div>
                    ) : (
                      selectedDossier.submissions.map((sub) => (
                        <div
                          key={sub.submission_id}
                          style={{
                            borderTop: "1px solid var(--border)",
                            paddingTop: "6px",
                            marginTop: "6px",
                          }}
                        >
                          <div>
                            <strong>
                              {sub.passed_tests}/{sub.total_tests} hidden tests passed
                            </strong>{" "}
                            ({sub.duration_ms}ms)
                          </div>
                          <div style={{ color: "var(--text-muted)", fontSize: "11.5px" }}>
                            {sub.candidate_visible_summary}
                          </div>
                        </div>
                      ))
                    )}
                  </div>
                </div>
              )}

              {dossierTab === "diff" && (
                <div style={{ display: "flex", flexDirection: "column", gap: "10px", maxHeight: "360px", overflowY: "auto" }}>
                  {(() => {
                    const mods =
                      selectedDossier.submissions[0]?.code_diff_json?.modified_files ??
                      selectedDossier.live_code_diff?.modified_files ??
                      [];
                    if (mods.length === 0) {
                      return (
                        <div style={{ color: "var(--text-muted)", fontSize: "12.5px" }}>
                          No code changes detected relative to starter repository yet.
                        </div>
                      );
                    }
                    return mods.map((diff) => (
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
                            <pre style={{ margin: 0, maxHeight: "180px", overflow: "auto", fontSize: "11px", background: "#070a10", padding: "8px", borderRadius: "6px" }}>
                              {diff.starter_content}
                            </pre>
                          </div>
                          <div>
                            <div style={{ fontSize: "11px", color: "#3fb950", marginBottom: "4px" }}>
                              Candidate Code
                            </div>
                            <pre style={{ margin: 0, maxHeight: "180px", overflow: "auto", fontSize: "11px", background: "#070a10", padding: "8px", borderRadius: "6px" }}>
                              {diff.current_content}
                            </pre>
                          </div>
                        </div>
                      </div>
                    ));
                  })()}
                </div>
              )}

              {dossierTab === "ai" && (
                <div style={{ display: "flex", flexDirection: "column", gap: "8px", maxHeight: "340px", overflowY: "auto" }}>
                  {selectedDossier.ai_logs.length === 0 ? (
                    <div style={{ color: "var(--text-muted)", fontSize: "12.5px" }}>
                      No AI queries recorded for this invite.
                    </div>
                  ) : (
                    selectedDossier.ai_logs.map((item) => (
                      <div
                        key={item.audit_id}
                        style={{
                          background: "#0b0f18",
                          border: "1px solid var(--border)",
                          borderRadius: "8px",
                          padding: "10px",
                          fontSize: "12px",
                        }}
                      >
                        <div style={{ display: "flex", justifyContent: "space-between", color: "var(--text-muted)", marginBottom: "6px", fontSize: "11px" }}>
                          <span>
                            Mode: <strong>{item.policy_mode}</strong> • Model: <code>{item.model}</code> •{" "}
                            {item.total_tokens} tokens
                          </span>
                          <span>{new Date(item.created_at).toLocaleString()}</span>
                        </div>
                        <div style={{ marginBottom: "6px" }}>
                          <strong>Q:</strong> {item.question}
                        </div>
                        <div style={{ color: "#c9d1d9", whiteSpace: "pre-wrap" }}>
                          <strong>A:</strong> {item.answer}
                        </div>
                      </div>
                    ))
                  )}
                </div>
              )}

              {dossierTab === "events" && (
                <div style={{ display: "flex", flexDirection: "column", gap: "5px", maxHeight: "300px", overflowY: "auto" }}>
                  {selectedDossier.events.length === 0 ? (
                    <div style={{ color: "var(--text-muted)", fontSize: "12px" }}>No events recorded yet.</div>
                  ) : (
                    selectedDossier.events.map((ev) => (
                      <div
                        key={ev.event_id}
                        style={{
                          display: "flex",
                          justifyContent: "space-between",
                          padding: "6px 10px",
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
                          {new Date(ev.created_at).toLocaleTimeString()}
                        </span>
                      </div>
                    ))
                  )}
                </div>
              )}
            </section>
          )}

          {selectedInviteEvents && (
            <section className="rc-card">
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: "10px" }}>
                <h3 style={{ margin: 0, fontSize: "14px" }}>
                  Audit Events — {selectedInviteEvents.invite.candidate_email} ({selectedInviteEvents.invite.invite_code})
                </h3>
                <button
                  type="button"
                  className="rc-btn"
                  style={{ padding: "3px 9px", fontSize: "11px" }}
                  onClick={() => setSelectedInviteEvents(null)}
                >
                  Close
                </button>
              </div>
              <div style={{ maxHeight: "220px", overflowY: "auto", display: "flex", flexDirection: "column", gap: "5px" }}>
                {selectedInviteEvents.events.length === 0 ? (
                  <div style={{ color: "var(--text-muted)", fontSize: "12px" }}>No events recorded yet.</div>
                ) : (
                  selectedInviteEvents.events.map((ev) => (
                    <div
                      key={ev.event_id}
                      style={{
                        display: "flex",
                        justifyContent: "space-between",
                        padding: "6px 10px",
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
                        {new Date(ev.created_at).toLocaleTimeString()}
                      </span>
                    </div>
                  ))
                )}
              </div>
            </section>
          )}
        </main>
      )}

      {/* Compact Footer Audit Log */}
      <footer style={{ padding: "0 24px 20px", maxWidth: "1440px", width: "100%", margin: "0 auto" }}>
        <section className="rc-card" style={{ padding: "12px 16px" }}>
          <pre
            style={{
              margin: 0,
              maxHeight: "90px",
              overflow: "auto",
              fontSize: "11.5px",
              color: "#93c5fd",
            }}
          >
            {log.join("\n") || "Ready."}
          </pre>
        </section>
      </footer>
    </div>
  );
}

function StatBox({ label, value, accent }: { label: string; value: string; accent?: string }) {
  return (
    <div style={{ background: "#0b0f18", border: "1px solid var(--border)", borderRadius: "7px", padding: "8px 10px" }}>
      <div style={{ fontSize: "10.5px", color: "var(--text-muted)", marginBottom: "2px" }}>{label}</div>
      <div style={{ fontSize: "13px", fontWeight: 700, color: accent ?? "#e6edf3" }}>{value}</div>
    </div>
  );
}

function PolicyToggle({
  label,
  checked,
  onChange,
}: {
  label: string;
  checked: boolean;
  onChange: (val: boolean) => void;
}) {
  return (
    <label style={{ display: "flex", alignItems: "center", gap: "8px", cursor: "pointer" }}>
      <input type="checkbox" checked={checked} onChange={(e) => onChange(e.target.checked)} />
      <span>{label}</span>
    </label>
  );
}

function MiniToggle({
  label,
  active,
  onClick,
}: {
  label: string;
  active: boolean;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      style={{
        padding: "2px 7px",
        fontSize: "10.5px",
        fontWeight: 700,
        borderRadius: "4px",
        cursor: "pointer",
        border: `1px solid ${active ? "#2563eb" : "var(--border)"}`,
        background: active ? "rgba(37,99,235,0.18)" : "#0b0f18",
        color: active ? "#93c5fd" : "#6e7681",
      }}
    >
      {label}
    </button>
  );
}

const thStyle: React.CSSProperties = { padding: "8px 10px", fontSize: "11.5px", fontWeight: 600 };
const tdStyle: React.CSSProperties = { padding: "10px", verticalAlign: "top" };
