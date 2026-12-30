import { useCallback, useEffect, useMemo, useState } from "react";
import {
  PlatformApiClient,
  type AiKeyStatusDto,
  type AssessmentDto,
  type AssessmentLifecycleState,
  type AssessmentVersionDto,
  type CandidateDossierResponse,
  type CandidateInvite,
  type DemoBootstrapResponse,
  type MonitoringEvent,
  type MonitoringPolicy,
} from "@platform/api-client";
import { AnalyticsCharts } from "./AnalyticsCharts";
import { CandidateDossierView } from "./CandidateDossierView";

const ORIGIN_HOST =
  typeof window !== "undefined"
    ? `${window.location.protocol}//${window.location.hostname}`
    : "http://127.0.0.1";
const API_BASE = import.meta.env.VITE_API_BASE_URL ?? `${ORIGIN_HOST}:8080`;
const CANDIDATE_PORTAL_URL = import.meta.env.VITE_CANDIDATE_PORTAL_URL ?? `${ORIGIN_HOST}:5174`;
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
  ai_model: "gemini-3-flash-preview",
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

function parseBatchCandidates(raw: string): Array<{ name: string; email: string }> {
  const entries: Array<{ name: string; email: string }> = [];
  for (const chunk of raw.split(/[\n,;]+/)) {
    const line = chunk.trim();
    if (!line) continue;
    const angleMatch = line.match(/^(.*?)<([^>]+@[^>]+)>$/);
    if (angleMatch) {
      const name = (angleMatch[1] ?? "").trim();
      const email = (angleMatch[2] ?? "").trim().toLowerCase();
      if (email.includes("@")) {
        entries.push({ name: name || email.split("@")[0] || "Candidate", email });
      }
      continue;
    }
    const email = line.toLowerCase();
    if (email.includes("@")) {
      entries.push({ name: email.split("@")[0] || "Candidate", email });
    }
  }
  return entries;
}

export interface RecruiterConsoleProps {
  assessmentState?: AssessmentLifecycleState;
}

type ConsoleSection = "analytics" | "candidates" | "assessments" | "dossier";

export function RecruiterConsole(_props: RecruiterConsoleProps) {
  const [section, setSection] = useState<ConsoleSection>("analytics");
  const [assessments, setAssessments] = useState<AssessmentDto[]>([]);
  const [selectedAssessment, setSelectedAssessment] = useState<AssessmentDto | null>(null);
  const [assessmentFilterId, setAssessmentFilterId] = useState<string>("ALL");

  // Authoring state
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

  // Invites & Candidate Monitoring state
  const [inviteStudioOpen, setInviteStudioOpen] = useState(false);
  const [inviteMode, setInviteMode] = useState<"single" | "batch">("single");
  const [inviteTargetAssessmentId, setInviteTargetAssessmentId] = useState<string>("");
  const [candidateEmail, setCandidateEmail] = useState("");
  const [candidateName, setCandidateName] = useState("");
  const [batchEmailsText, setBatchEmailsText] = useState("");
  const [policy, setPolicy] = useState<MonitoringPolicy>(DEFAULT_MONITORING_POLICY);
  const [invites, setInvites] = useState<CandidateInvite[]>([]);
  const [selectedInviteIds, setSelectedInviteIds] = useState<Record<string, boolean>>({});
  const [aiKeys, setAiKeys] = useState<AiKeyStatusDto[]>([]);
  const [newAiKeyInput, setNewAiKeyInput] = useState("");

  // Filtering / search on scalable Candidates view
  const [searchQuery, setSearchQuery] = useState("");
  const [statusFilter, setStatusFilter] = useState<string>("ALL");
  const [flaggedOnly, setFlaggedOnly] = useState(false);

  // Selected dossier & logs
  const [selectedInviteEvents, setSelectedInviteEvents] = useState<{
    invite: CandidateInvite;
    events: MonitoringEvent[];
  } | null>(null);
  const [selectedDossier, setSelectedDossier] = useState<CandidateDossierResponse | null>(null);

  const [busy, setBusy] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [successNotice, setSuccessNotice] = useState<string | null>(null);
  const [recruiterToken, setRecruiterToken] = useState<string | null>(() =>
    typeof window !== "undefined" ? sessionStorage.getItem("recruiter_signed_token") : null,
  );
  const [recruiterKeyInput, setRecruiterKeyInput] = useState("");
  const [needsRecruiterLogin, setNeedsRecruiterLogin] = useState(false);
  const [log, setLog] = useState<string[]>([]);

  const pushLog = useCallback(
    (msg: string) => setLog((prev) => [`[${new Date().toLocaleTimeString()}] ${msg}`, ...prev.slice(0, 49)]),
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
        const list = await client.request<AssessmentDto[]>("/v1/assessments", { token: tok });
        setAssessments(list);
        const publishedList = list.filter((a) => a.state === "PUBLISHED");
        if (preferId) {
          const hit = list.find((a) => a.assessment_id === preferId) ?? null;
          if (hit) setSelectedAssessment(hit);
          if (hit?.state === "PUBLISHED") setInviteTargetAssessmentId(hit.assessment_id);
        } else {
          if (list[0] && !selectedAssessment) setSelectedAssessment(list[0]);
          if (publishedList[0] && !inviteTargetAssessmentId) {
            setInviteTargetAssessmentId(publishedList[0].assessment_id);
          }
        }
        return list;
      } catch (e) {
        pushLog(`Error loading assessments: ${(e as Error).message}`);
        return [];
      }
    },
    [ensureRecruiterToken, inviteTargetAssessmentId, pushLog, selectedAssessment],
  );

  const loadInvites = useCallback(async () => {
    try {
      const tok = await ensureRecruiterToken();
      const list = await client.request<CandidateInvite[]>("/v1/invites", { token: tok });
      setInvites(list);
    } catch (e) {
      pushLog(`Error loading invites: ${(e as Error).message}`);
    }
  }, [ensureRecruiterToken, pushLog]);

  const loadAiKeys = useCallback(async () => {
    try {
      const tok = await ensureRecruiterToken();
      const list = await client.request<AiKeyStatusDto[]>("/v1/recruiter/ai-keys", { token: tok });
      setAiKeys(list);
    } catch (e) {
      pushLog(`Error loading AI keys: ${(e as Error).message}`);
    }
  }, [ensureRecruiterToken, pushLog]);

  useEffect(() => {
    void loadAssessments();
    void loadInvites();
    void loadAiKeys();
  }, []);

  // Poll invites live when viewing Analytics or Candidates dashboard (pauses when tab hidden)
  useEffect(() => {
    if (section !== "analytics" && section !== "candidates") return;
    if (typeof document === "undefined" || !document.hidden) {
      void loadInvites();
    }
    const timer = setInterval(() => {
      if (typeof document === "undefined" || !document.hidden) {
        void loadInvites();
      }
    }, 5000);
    const onVisibility = () => {
      if (!document.hidden) {
        void loadInvites();
      }
    };
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, [section, loadInvites]);

  const publishedAssessments = useMemo(
    () =>
      assessments.filter(
        (a) => a.state === "PUBLISHED" || (a.latest_version_number ?? 0) > 0,
      ),
    [assessments],
  );

  const scopedInvites = useMemo(() => {
    if (assessmentFilterId === "ALL") return invites;
    return invites.filter((i) => i.assessment_id === assessmentFilterId);
  }, [assessmentFilterId, invites]);

  const filteredCandidates = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return scopedInvites.filter((inv) => {
      if (statusFilter !== "ALL" && inv.status !== statusFilter) return false;
      if (flaggedOnly) {
        const overTab =
          inv.monitoring_policy.track_tab_switches &&
          inv.tab_switch_count >= inv.monitoring_policy.max_tab_switches;
        if (!overTab && inv.status !== "LOCKED" && inv.paste_event_count < 5) return false;
      }
      if (!q) return true;
      return (
        inv.candidate_name.toLowerCase().includes(q) ||
        inv.candidate_email.toLowerCase().includes(q) ||
        inv.invite_code.toLowerCase().includes(q) ||
        inv.assessment_title.toLowerCase().includes(q)
      );
    });
  }, [flaggedOnly, scopedInvites, searchQuery, statusFilter]);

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
      setSuccessNotice(`Created draft assessment "${created.title}"`);
      pushLog(`Created assessment "${created.title}"`);
      await loadAssessments(created.assessment_id);
    } catch (e) {
      setErrorMsg((e as Error).message);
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
      setErrorMsg((e as Error).message);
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
    if (!analysis) return;
    setBusy(true);
    setErrorMsg(null);
    try {
      const tok = await ensureRecruiterToken();
      let freshAssessment: AssessmentDto;
      if (selectedAssessment) {
        freshAssessment = await client.request<AssessmentDto>(
          `/v1/assessments/${selectedAssessment.assessment_id}`,
          { token: tok },
        );
      } else {
        const draftTitle = title.trim() || "Untitled Coding Assessment";
        freshAssessment = await client.request<AssessmentDto>("/v1/assessments", {
          method: "POST",
          token: tok,
          body: JSON.stringify({
            organization_id: DEFAULT_ORG_ID,
            title: draftTitle,
            duration_minutes: duration || 90,
          }),
        });
        setSelectedAssessment(freshAssessment);
      }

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
      setInviteTargetAssessmentId(freshAssessment.assessment_id);
      await loadAssessments(freshAssessment.assessment_id);
      setSuccessNotice(
        `Published "${freshAssessment.title}" v${published.version_number}. You can now invite any number of candidates.`,
      );
      pushLog(`Published version v${published.version_number} for "${freshAssessment.title}"`);
    } catch (e) {
      setErrorMsg((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const handleCreateInvite = async () => {
    const targetAssessmentId =
      inviteTargetAssessmentId ||
      selectedAssessment?.assessment_id ||
      publishedAssessments[0]?.assessment_id;
    if (!targetAssessmentId) {
      setErrorMsg("Publish or select a live assessment first before inviting candidates.");
      return;
    }

    const candidatesToCreate =
      inviteMode === "batch"
        ? parseBatchCandidates(batchEmailsText)
        : candidateEmail.trim().includes("@")
          ? [
              {
                name:
                  candidateName.trim() || candidateEmail.trim().split("@")[0] || "Candidate",
                email: candidateEmail.trim().toLowerCase(),
              },
            ]
          : [];

    if (candidatesToCreate.length === 0) {
      setErrorMsg(
        inviteMode === "batch"
          ? "Enter at least one valid email (comma or newline separated, or Name <email>)."
          : "Enter a valid candidate login email address.",
      );
      return;
    }

    setBusy(true);
    setErrorMsg(null);
    setSuccessNotice(null);
    try {
      const tok = await ensureRecruiterToken();
      const versionOverride =
        publishedVersion && publishedVersion.assessment_id === targetAssessmentId
          ? publishedVersion.assessment_version_id
          : undefined;
      const createdList: CandidateInvite[] = [];
      for (const c of candidatesToCreate) {
        const invite = await client.request<CandidateInvite>("/v1/invites", {
          method: "POST",
          token: tok,
          body: JSON.stringify({
            assessment_id: targetAssessmentId,
            assessment_version_id: versionOverride,
            candidate_email: c.email,
            candidate_name: c.name,
            monitoring_policy: policy,
          }),
        });
        createdList.push(invite);
      }
      setCandidateEmail("");
      setCandidateName("");
      setBatchEmailsText("");
      await loadInvites();
      setInviteStudioOpen(false);
      setSection("candidates");
      const firstInvite = createdList[0];
      setSuccessNotice(
        createdList.length === 1 && firstInvite
          ? `Invited ${firstInvite.candidate_email} (Code: ${firstInvite.invite_code})`
          : `Sent ${createdList.length} candidate invitations cleanly.`,
      );
      pushLog(
        createdList.length === 1 && firstInvite
          ? `Invited ${firstInvite.candidate_email} (${firstInvite.invite_code})`
          : `Batch invited ${createdList.length} candidates`,
      );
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
      if (selectedDossier?.invite.invite_id === invite.invite_id) {
        const fresh = await client.request<CandidateDossierResponse>(
          `/v1/invites/${invite.invite_id}/dossier`,
          { token: tok },
        );
        setSelectedDossier(fresh);
      }
      setSuccessNotice(`Reset session & workspace for ${invite.candidate_email}`);
      pushLog(`Reset test session & workspace for ${invite.candidate_email}`);
    } catch (e) {
      setErrorMsg((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const handleUpdateInvitePolicy = async (inv: CandidateInvite, nextPolicy: MonitoringPolicy) => {
    try {
      const tok = await ensureRecruiterToken();
      await client.request<CandidateInvite>(`/v1/invites/${inv.invite_id}/monitoring`, {
        method: "PUT",
        token: tok,
        body: JSON.stringify(nextPolicy),
      });
      await loadInvites();
      if (selectedDossier?.invite.invite_id === inv.invite_id) {
        const fresh = await client.request<CandidateDossierResponse>(
          `/v1/invites/${inv.invite_id}/dossier`,
          { token: tok },
        );
        setSelectedDossier(fresh);
      }
      pushLog(`Updated monitoring settings for ${inv.candidate_email}`);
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
      setSelectedInviteEvents(null);
      setSection("dossier");
    } catch (e) {
      setErrorMsg((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const handleDeleteInvite = async (invite: CandidateInvite) => {
    if (
      !window.confirm(
        `Delete invite key ${invite.invite_code}, candidate identity (${invite.candidate_email}), and its workspace/session permanently?`,
      )
    ) {
      return;
    }
    setBusy(true);
    setErrorMsg(null);
    try {
      const tok = await ensureRecruiterToken();
      await client.request(`/v1/invites/${invite.invite_id}`, {
        method: "DELETE",
        token: tok,
      });
      if (selectedDossier?.invite.invite_id === invite.invite_id) {
        setSelectedDossier(null);
        setSection("candidates");
      }
      setSelectedInviteIds((prev) => {
        const next = { ...prev };
        delete next[invite.invite_id];
        return next;
      });
      await loadInvites();
      setSuccessNotice(`Deleted ${invite.candidate_email} (${invite.invite_code}) & session`);
      pushLog(`Deleted invite ${invite.invite_code} (${invite.candidate_email})`);
    } catch (e) {
      setErrorMsg((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const handleBulkDeleteInvites = async () => {
    const ids = Object.entries(selectedInviteIds)
      .filter(([, checked]) => checked)
      .map(([id]) => id);
    if (ids.length === 0) return;
    if (
      !window.confirm(
        `Permanently delete ${ids.length} selected candidate invite(s), identities, and workspaces?`,
      )
    ) {
      return;
    }
    setBusy(true);
    setErrorMsg(null);
    try {
      const tok = await ensureRecruiterToken();
      for (const id of ids) {
        await client.request(`/v1/invites/${id}`, { method: "DELETE", token: tok });
      }
      setSelectedInviteIds({});
      await loadInvites();
      setSuccessNotice(`Deleted ${ids.length} candidate invite(s) & session(s).`);
      pushLog(`Bulk deleted ${ids.length} candidate sessions`);
    } catch (e) {
      setErrorMsg((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const handleLockInviteSession = async (invite: CandidateInvite) => {
    setBusy(true);
    setErrorMsg(null);
    try {
      const tok = await ensureRecruiterToken();
      await client.request<CandidateInvite>(`/v1/invites/${invite.invite_id}/lock`, {
        method: "POST",
        token: tok,
      });
      await loadInvites();
      if (selectedDossier?.invite.invite_id === invite.invite_id) {
        const fresh = await client.request<CandidateDossierResponse>(
          `/v1/invites/${invite.invite_id}/dossier`,
          { token: tok },
        );
        setSelectedDossier(fresh);
      }
      setSuccessNotice(`Locked active session for ${invite.candidate_email}`);
      pushLog(`Locked session ${invite.invite_code} (${invite.candidate_email})`);
    } catch (e) {
      setErrorMsg((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const handleDeleteAssessment = async (assessment: AssessmentDto) => {
    if (
      !window.confirm(
        `Delete assessment "${assessment.title}" along with all its versions, invites, and candidate sessions?`,
      )
    ) {
      return;
    }
    setBusy(true);
    setErrorMsg(null);
    try {
      const tok = await ensureRecruiterToken();
      await client.request(`/v1/assessments/${assessment.assessment_id}`, {
        method: "DELETE",
        token: tok,
      });
      if (selectedAssessment?.assessment_id === assessment.assessment_id) {
        setSelectedAssessment(null);
        setPublishedVersion(null);
      }
      if (assessmentFilterId === assessment.assessment_id) {
        setAssessmentFilterId("ALL");
      }
      await loadAssessments();
      await loadInvites();
      setSuccessNotice(`Deleted assessment "${assessment.title}" and linked sessions`);
      pushLog(`Deleted assessment "${assessment.title}"`);
    } catch (e) {
      setErrorMsg((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const handleAddAiKey = async () => {
    const raw = newAiKeyInput.trim();
    if (!raw) return;
    setBusy(true);
    setErrorMsg(null);
    try {
      const tok = await ensureRecruiterToken();
      const added = await client.request<AiKeyStatusDto>("/v1/recruiter/ai-keys", {
        method: "POST",
        token: tok,
        body: JSON.stringify({ api_key: raw }),
      });
      setNewAiKeyInput("");
      await loadAiKeys();
      setSuccessNotice(`Added Gemini API key ${added.masked} to rotation pool`);
      pushLog(`Added Gemini API key ${added.masked}`);
    } catch (e) {
      setErrorMsg((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  const handleRemoveAiKey = async (key: AiKeyStatusDto) => {
    if (
      !window.confirm(
        `Delete Gemini API key ${key.masked} from the active failover pool and .env?`,
      )
    ) {
      return;
    }
    setBusy(true);
    setErrorMsg(null);
    try {
      const tok = await ensureRecruiterToken();
      await client.request(`/v1/recruiter/ai-keys/${encodeURIComponent(key.id)}`, {
        method: "DELETE",
        token: tok,
      });
      await loadAiKeys();
      setSuccessNotice(`Removed Gemini API key ${key.masked}`);
      pushLog(`Deleted Gemini API key ${key.masked}`);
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
          candidate_email: candidateEmail.trim() || `candidate-${Date.now() % 10000}@demo.dev`,
          candidate_name: candidateName.trim() || "Demo Candidate",
          monitoring_policy: policy,
        }),
      });
      await loadAssessments(demo.assessment_id);
      await loadInvites();
      setSection("candidates");
      setSuccessNotice(
        `Provisioned live demo invite ${demo.invite_code ?? ""} for ${demo.invite_email ?? "candidate@demo.dev"}`,
      );
      pushLog(`Provisioned ShopSphere Demo invite ${demo.invite_code ?? ""}`);
    } catch (e) {
      setErrorMsg((e as Error).message);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div data-testid="recruiter-console" style={{ minHeight: "100vh", display: "flex", flexDirection: "column" }}>
      {/* Slim Enterprise Header */}
      <header
        style={{
          height: "56px",
          padding: "0 20px",
          background: "#0d111a",
          borderBottom: "1px solid var(--border)",
          display: "flex",
          alignItems: "center",
          justifyContent: "space-between",
          gap: "12px",
          flexShrink: 0,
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
            <div style={{ fontWeight: 700, fontSize: "14.5px" }}>
              Recruiter Assessment Control Plane
            </div>
            <div style={{ fontSize: "11px", color: "var(--text-muted)" }}>
              Multi-assessment pipeline, candidate telemetry, AI behavior calibration &amp; dossiers
            </div>
          </div>

          <div style={{ marginLeft: "12px", display: "flex", alignItems: "center", gap: "6px" }}>
            <span style={{ fontSize: "11px", color: "var(--text-muted)" }}>Scope:</span>
            <select
              className="rc-input"
              style={{ width: "230px", padding: "5px 9px", fontSize: "12px" }}
              value={assessmentFilterId}
              onChange={(e) => setAssessmentFilterId(e.target.value)}
              aria-label="Filter scope by assessment"
            >
              <option value="ALL">All Live Assessments ({assessments.length})</option>
              {assessments.map((a) => (
                <option key={a.assessment_id} value={a.assessment_id}>
                  {a.title} ({a.state})
                </option>
              ))}
            </select>
          </div>
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: "8px" }}>
          <button
            type="button"
            className="rc-btn rc-btn-primary"
            style={{ padding: "6px 12px", fontSize: "12px" }}
            onClick={() => {
              setSection("candidates");
              setInviteStudioOpen(true);
            }}
          >
            + Invite Candidate(s)
          </button>
          <button
            type="button"
            className="rc-btn rc-btn-green"
            style={{ padding: "6px 11px", fontSize: "12px" }}
            disabled={busy}
            onClick={handleQuickDemoInvite}
          >
            ⚡ Quick Demo Invite
          </button>
          <a
            href={CANDIDATE_PORTAL_URL}
            target="_blank"
            rel="noreferrer"
            className="rc-btn"
            style={{ textDecoration: "none", padding: "6px 11px", fontSize: "12px" }}
          >
            Candidate Portal ↗
          </a>
        </div>
      </header>

      {/* Main App Shell: Left Section Sidebar + Content Workspace */}
      <div style={{ flex: 1, display: "flex", minHeight: 0 }}>
        <aside
          style={{
            width: "225px",
            background: "#0b0f17",
            borderRight: "1px solid var(--border)",
            padding: "14px 10px",
            display: "flex",
            flexDirection: "column",
            gap: "6px",
            flexShrink: 0,
          }}
        >
          <div style={{ fontSize: "10.5px", fontWeight: 700, color: "var(--text-muted)", padding: "2px 10px 6px", letterSpacing: "0.06em" }}>
            SECTIONS
          </div>
          <button
            type="button"
            className={`rc-nav-item ${section === "analytics" ? "active" : ""}`}
            onClick={() => setSection("analytics")}
          >
            <span>Analytics &amp; Graphs</span>
            <span className="rc-badge">{scopedInvites.length}</span>
          </button>
          <button
            type="button"
            className={`rc-nav-item ${section === "candidates" ? "active" : ""}`}
            onClick={() => setSection("candidates")}
          >
            <span>Candidates &amp; Invites</span>
            <span className="rc-badge">{filteredCandidates.length}</span>
          </button>
          <button
            type="button"
            className={`rc-nav-item ${section === "assessments" ? "active" : ""}`}
            onClick={() => setSection("assessments")}
          >
            <span>Assessments Studio</span>
            <span className="rc-badge">{publishedAssessments.length}</span>
          </button>
          {selectedDossier && (
            <button
              type="button"
              className={`rc-nav-item ${section === "dossier" ? "active" : ""}`}
              onClick={() => setSection("dossier")}
            >
              <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                Dossier: {selectedDossier.invite.candidate_name}
              </span>
            </button>
          )}

          <div style={{ marginTop: "auto", paddingTop: "12px", borderTop: "1px solid var(--border)" }}>
            <div style={{ fontSize: "10.5px", fontWeight: 700, color: "var(--text-muted)", padding: "0 8px 6px" }}>
              ACTIVITY FEED
            </div>
            <pre
              style={{
                margin: 0,
                padding: "8px",
                background: "#080b11",
                border: "1px solid var(--border)",
                borderRadius: "7px",
                maxHeight: "150px",
                overflowY: "auto",
                fontSize: "10px",
                color: "#93c5fd",
                whiteSpace: "pre-wrap",
              }}
            >
              {log.slice(0, 6).join("\n") || "Ready."}
            </pre>
          </div>
        </aside>

        <main style={{ flex: 1, overflowY: "auto", padding: "20px 24px 32px", display: "flex", flexDirection: "column", gap: "18px" }}>
          {needsRecruiterLogin && (
            <div
              style={{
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
                    void loadAiKeys();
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
                padding: "10px 14px",
                background: "#2d1619",
                border: "1px solid var(--red)",
                borderRadius: "8px",
                color: "#ffb4a9",
                display: "flex",
                justifyContent: "space-between",
                fontSize: "12.5px",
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

          {successNotice && (
            <div
              style={{
                padding: "10px 14px",
                background: "rgba(30,169,82,0.14)",
                border: "1px solid rgba(30,169,82,0.45)",
                borderRadius: "8px",
                color: "#86efac",
                display: "flex",
                justifyContent: "space-between",
                fontSize: "12.5px",
              }}
            >
              <span>✓ {successNotice}</span>
              <button
                type="button"
                onClick={() => setSuccessNotice(null)}
                style={{ background: "none", border: "none", color: "#86efac", cursor: "pointer" }}
              >
                Dismiss
              </button>
            </div>
          )}

          {/* SECTION 1: Analytics & Monitoring Graphs */}
          {section === "analytics" && (
            <AnalyticsCharts
              invites={scopedInvites}
              assessments={assessments}
              busy={busy}
              onSelectAssessment={(id) => {
                setAssessmentFilterId(id);
                setSection("candidates");
              }}
              onSelectCandidate={(inv) => void handleViewDossier(inv)}
              onViewActiveSessions={() => {
                setStatusFilter("STARTED");
                setSection("candidates");
              }}
              onLockSession={(inv) => void handleLockInviteSession(inv)}
              onResetSession={(inv) => void handleResetInviteTest(inv)}
              onDeleteInvite={(inv) => void handleDeleteInvite(inv)}
            />
          )}

          {/* SECTION 2: Candidates, Batch Invites & Live Monitoring */}
          {section === "candidates" && (
            <div style={{ display: "flex", flexDirection: "column", gap: "18px" }}>
              {/* Collapsible / Toggleable Monitoring Settings & Invite Candidate by Email */}
              {inviteStudioOpen && (
                <section className="rc-card" style={{ borderColor: "rgba(59,130,246,0.45)" }}>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: "14px" }}>
                    <div>
                      <h2 style={{ margin: 0, fontSize: "15px" }}>
                        Monitoring Settings &amp; Invite Candidate by Email
                      </h2>
                      <div style={{ fontSize: "12px", color: "var(--text-muted)" }}>
                        Select any live published assessment, configure AI &amp; proctoring policy, and invite 1 or many candidates.
                      </div>
                    </div>
                    <button type="button" className="rc-btn" onClick={() => setInviteStudioOpen(false)}>
                      Close Panel
                    </button>
                  </div>

                  {/* Target Assessment + Single/Batch Mode */}
                  <div style={{ display: "grid", gridTemplateColumns: "1.4fr auto", gap: "10px", marginBottom: "14px", alignItems: "end" }}>
                    <div>
                      <div style={{ fontSize: "11.5px", color: "var(--text-muted)", marginBottom: "4px" }}>
                        Target Live Assessment
                      </div>
                      <select
                        className="rc-input"
                        value={inviteTargetAssessmentId}
                        onChange={(e) => setInviteTargetAssessmentId(e.target.value)}
                      >
                        <option value="">-- Choose Published Assessment --</option>
                        {publishedAssessments.map((a) => (
                          <option key={a.assessment_id} value={a.assessment_id}>
                            {a.title} (v{a.latest_version_number ?? 1})
                          </option>
                        ))}
                      </select>
                    </div>
                    <div style={{ display: "flex", gap: "6px" }}>
                      <button
                        type="button"
                        className={`rc-btn ${inviteMode === "single" ? "rc-btn-primary" : ""}`}
                        onClick={() => setInviteMode("single")}
                      >
                        Single Invite
                      </button>
                      <button
                        type="button"
                        className={`rc-btn ${inviteMode === "batch" ? "rc-btn-primary" : ""}`}
                        onClick={() => setInviteMode("batch")}
                      >
                        Batch Add Multiple
                      </button>
                    </div>
                  </div>

                  {/* Policy Groups */}
                  <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(260px, 1fr))", gap: "12px", marginBottom: "14px" }}>
                    <div style={policyCardStyle}>
                      <div style={policyCardTitleStyle}>Proctoring &amp; Integrity</div>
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
                      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: "12px" }}>
                        <span>Max Tab Switches Allowed</span>
                        <input
                          type="number"
                          min={1}
                          max={50}
                          className="rc-input"
                          style={{ width: "70px", padding: "3px 6px", fontSize: "12px" }}
                          value={policy.max_tab_switches}
                          onChange={(e) =>
                            setPolicy((p) => ({ ...p, max_tab_switches: Number(e.target.value) || 1 }))
                          }
                        />
                      </div>
                    </div>

                    <div style={policyCardStyle}>
                      <div style={policyCardTitleStyle}>AI Coding Agent &amp; Calibration</div>
                      <select
                        className="rc-input"
                        style={{ padding: "5px 8px", fontSize: "12px" }}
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
                      <select
                        className="rc-input"
                        style={{ padding: "5px 8px", fontSize: "12px" }}
                        value={policy.ai_behavior_profile ?? "helpful"}
                        onChange={(e) =>
                          setPolicy((p) => ({ ...p, ai_behavior_profile: e.target.value }))
                        }
                      >
                        <option value="helpful">Behavior: Helpful &amp; Accurate</option>
                        <option value="subtle_misdirection">
                          Behavior: Test Candidate (Subtle Wrong Hints)
                        </option>
                        <option value="socratic">Behavior: Socratic Questions Only</option>
                      </select>
                      <select
                        className="rc-input"
                        style={{ padding: "5px 8px", fontSize: "12px" }}
                        value={policy.ai_model ?? "gemini-3-flash-preview"}
                        onChange={(e) => setPolicy((p) => ({ ...p, ai_model: e.target.value }))}
                      >
                        <option value="gemini-3-flash-preview">gemini-3-flash-preview (Recommended)</option>
                        <option value="nvidia/nemotron-3.5-super-vl-120b-a12b">
                          nvidia/nemotron-3.5-super-vl-120b-a12b (NVIDIA Thinking + Tools)
                        </option>
                        <option value="gemini-3.5-flash-lite">gemini-3.5-flash-lite (Fast Lite)</option>
                        <option value="gemini-flash-latest">gemini-flash-latest</option>
                        <option value="gemini-3.1-pro-preview">gemini-3.1-pro-preview</option>
                        <option value="gemini-pro-latest">gemini-pro-latest</option>
                      </select>
                      <input
                        className="rc-input"
                        style={{ padding: "4px 8px", fontSize: "11.5px" }}
                        value={policy.ai_custom_instructions ?? ""}
                        onChange={(e) =>
                          setPolicy((p) => ({ ...p, ai_custom_instructions: e.target.value }))
                        }
                        placeholder="Optional custom instructions for Gemini agent..."
                      />
                    </div>

                    <div style={policyCardStyle}>
                      <div style={policyCardTitleStyle}>Workspace &amp; Timing</div>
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
                        label="Require Honor Code Sign-off"
                        checked={policy.require_honor_code}
                        onChange={(v) => setPolicy((p) => ({ ...p, require_honor_code: v }))}
                      />
                      <PolicyToggle
                        label="Enforce Server Timer Expiry"
                        checked={policy.enforce_timer_expiry ?? true}
                        onChange={(v) => setPolicy((p) => ({ ...p, enforce_timer_expiry: v }))}
                      />
                    </div>
                  </div>

                  {inviteMode === "single" ? (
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
                        disabled={busy || publishedAssessments.length === 0}
                        onClick={handleCreateInvite}
                      >
                        Send Invite
                      </button>
                    </div>
                  ) : (
                    <div style={{ display: "flex", flexDirection: "column", gap: "8px" }}>
                      <textarea
                        rows={3}
                        className="rc-input"
                        value={batchEmailsText}
                        onChange={(e) => setBatchEmailsText(e.target.value)}
                        placeholder={
                          "Paste multiple candidates (one per line or comma-separated):\nAlex Rivera <alex@company.com>\nsam.patel@company.com"
                        }
                      />
                      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                        <span style={{ fontSize: "11.5px", color: "var(--text-muted)" }}>
                          Detected <strong>{parseBatchCandidates(batchEmailsText).length}</strong> valid candidate email(s)
                        </span>
                        <button
                          type="button"
                          className="rc-btn rc-btn-green"
                          disabled={busy || publishedAssessments.length === 0}
                          onClick={handleCreateInvite}
                        >
                          Send Batch Invites
                        </button>
                      </div>
                    </div>
                  )}
                </section>
              )}

              {/* Scalable Monitoring Table Card */}
              <section className="rc-card">
                <div
                  style={{
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                    flexWrap: "wrap",
                    gap: "10px",
                    marginBottom: "14px",
                  }}
                >
                  <div>
                    <h2 style={{ margin: 0, fontSize: "15.5px" }}>
                      Live Candidate Monitoring &amp; Session Reset
                    </h2>
                    <p style={{ margin: "3px 0 0", fontSize: "12px", color: "var(--text-muted)" }}>
                      Search candidates across all assessments, toggle live AI/proctoring rules, inspect full dossiers, or reset tests.
                    </p>
                  </div>
                  <div style={{ display: "flex", gap: "8px", flexWrap: "wrap" }}>
                    <button
                      type="button"
                      className="rc-btn rc-btn-primary"
                      style={{ padding: "6px 11px", fontSize: "12px" }}
                      onClick={() => setInviteStudioOpen((v) => !v)}
                    >
                      {inviteStudioOpen ? "Hide Invite Form" : "+ Add Candidate(s)"}
                    </button>
                    <button
                      type="button"
                      className="rc-btn"
                      style={{ padding: "6px 11px", fontSize: "12px" }}
                      onClick={() => void loadInvites()}
                    >
                      ↻ Refresh
                    </button>
                  </div>
                </div>

                {/* Search & Filter Toolbar */}
                <div
                  style={{
                    display: "flex",
                    gap: "8px",
                    flexWrap: "wrap",
                    alignItems: "center",
                    marginBottom: "14px",
                    padding: "10px",
                    background: "#0b0f18",
                    border: "1px solid var(--border)",
                    borderRadius: "8px",
                  }}
                >
                  <input
                    className="rc-input"
                    style={{ width: "260px", padding: "6px 10px", fontSize: "12px" }}
                    value={searchQuery}
                    onChange={(e) => setSearchQuery(e.target.value)}
                    placeholder="Search name, email, code, assessment..."
                  />
                  {(["ALL", "STARTED", "INVITED", "SUBMITTED", "LOCKED", "RESET"] as const).map(
                    (st) => (
                      <button
                        key={st}
                        type="button"
                        className={`rc-btn ${statusFilter === st ? "rc-btn-primary" : ""}`}
                        style={{ padding: "4px 9px", fontSize: "11px" }}
                        onClick={() => setStatusFilter(st)}
                      >
                        {st}
                      </button>
                    ),
                  )}
                  <label style={{ marginLeft: "auto", display: "flex", alignItems: "center", gap: "6px", fontSize: "12px", cursor: "pointer" }}>
                    <input
                      type="checkbox"
                      checked={flaggedOnly}
                      onChange={(e) => setFlaggedOnly(e.target.checked)}
                    />
                    <span>Flagged Risk Only</span>
                  </label>
                  {Object.values(selectedInviteIds).filter(Boolean).length > 0 && (
                    <button
                      type="button"
                      className="rc-btn"
                      style={{
                        padding: "4px 10px",
                        fontSize: "11.5px",
                        background: "rgba(244,93,93,0.16)",
                        borderColor: "rgba(244,93,93,0.45)",
                        color: "#ff8585",
                      }}
                      disabled={busy}
                      onClick={() => void handleBulkDeleteInvites()}
                    >
                      Delete Selected ({Object.values(selectedInviteIds).filter(Boolean).length})
                    </button>
                  )}
                </div>

                {filteredCandidates.length === 0 ? (
                  <div style={{ padding: "28px", textAlign: "center", color: "var(--text-muted)", fontSize: "13px" }}>
                    No matching candidate invites. Click <strong>+ Invite Candidate(s)</strong> or{" "}
                    <strong>⚡ Quick Demo Invite</strong> to begin.
                  </div>
                ) : (
                  <div style={{ overflowX: "auto" }}>
                    <table style={{ width: "100%", borderCollapse: "collapse", fontSize: "12.5px" }}>
                      <thead>
                        <tr style={{ borderBottom: "1px solid var(--border)", textAlign: "left", color: "var(--text-muted)" }}>
                          <th style={thStyle}>
                            <input
                              type="checkbox"
                              aria-label="Select all filtered candidates"
                              checked={
                                filteredCandidates.length > 0 &&
                                filteredCandidates.every((c) => Boolean(selectedInviteIds[c.invite_id]))
                              }
                              onChange={(e) => {
                                const checked = e.target.checked;
                                setSelectedInviteIds((prev) => {
                                  const next = { ...prev };
                                  for (const c of filteredCandidates) {
                                    next[c.invite_id] = checked;
                                  }
                                  return next;
                                });
                              }}
                            />
                          </th>
                          <th style={thStyle}>Candidate</th>
                          <th style={thStyle}>Assessment &amp; Invite Code</th>
                          <th style={thStyle}>Status</th>
                          <th style={thStyle}>Integrity</th>
                          <th style={thStyle}>Scores</th>
                          <th style={thStyle}>Live Controls</th>
                          <th style={thStyle}>Actions</th>
                        </tr>
                      </thead>
                      <tbody>
                        {filteredCandidates.map((inv) => {
                          const inviteUrl = `${CANDIDATE_PORTAL_URL}/?invite=${inv.invite_code}`;
                          const tabWarn =
                            inv.monitoring_policy.track_tab_switches &&
                            inv.tab_switch_count >= inv.monitoring_policy.max_tab_switches;
                          return (
                            <tr key={inv.invite_id} className="rc-table-row" style={{ borderBottom: "1px solid var(--border)" }}>
                              <td style={tdStyle}>
                                <input
                                  type="checkbox"
                                  checked={Boolean(selectedInviteIds[inv.invite_id])}
                                  onChange={(e) =>
                                    setSelectedInviteIds((prev) => ({
                                      ...prev,
                                      [inv.invite_id]: e.target.checked,
                                    }))
                                  }
                                />
                              </td>
                              <td style={tdStyle}>
                                <div style={{ fontWeight: 600 }}>{inv.candidate_name}</div>
                                <div style={{ fontSize: "11.5px", color: "var(--text-muted)" }}>
                                  {inv.candidate_email}
                                </div>
                              </td>
                              <td style={tdStyle}>
                                <div style={{ fontSize: "12px", fontWeight: 600, maxWidth: "240px", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                                  {inv.assessment_title}
                                </div>
                                <div style={{ display: "flex", gap: "8px", marginTop: "3px", alignItems: "center" }}>
                                  <code style={{ color: "#60a5fa", fontWeight: 700, fontSize: "11.5px" }}>
                                    {inv.invite_code}
                                  </code>
                                  <button
                                    type="button"
                                    className="rc-btn"
                                    style={{ padding: "1px 6px", fontSize: "10.5px" }}
                                    onClick={() => void navigator.clipboard?.writeText(inviteUrl)}
                                  >
                                    Copy
                                  </button>
                                  <a
                                    href={inviteUrl}
                                    target="_blank"
                                    rel="noreferrer"
                                    style={{ color: "#25d366", fontSize: "11px", textDecoration: "none" }}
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
                                        : inv.status === "LOCKED"
                                          ? "rgba(244,93,93,0.18)"
                                          : inv.status === "STARTED"
                                            ? "rgba(59,130,246,0.18)"
                                            : inv.status === "RESET"
                                              ? "rgba(226,168,50,0.18)"
                                              : "#1c2333",
                                    color:
                                      inv.status === "SUBMITTED"
                                        ? "#25d366"
                                        : inv.status === "LOCKED"
                                          ? "#f45d5d"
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
                                <div style={{ color: tabWarn ? "#f45d5d" : "#e6edf3" }}>
                                  <strong>{inv.tab_switch_count}</strong> /{" "}
                                  {inv.monitoring_policy.max_tab_switches} tabs
                                </div>
                                <div style={{ fontSize: "11px", color: "var(--text-muted)" }}>
                                  {inv.paste_event_count} paste events
                                </div>
                              </td>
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
                                <div style={{ display: "flex", gap: "4px", flexWrap: "wrap", maxWidth: "230px" }}>
                                  <select
                                    className="rc-input"
                                    style={{ padding: "2px 6px", fontSize: "10.5px", width: "auto" }}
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
                                    style={{ padding: "2px 6px", fontSize: "10.5px", width: "auto" }}
                                    value={inv.monitoring_policy.ai_behavior_profile ?? "helpful"}
                                    onChange={(e) =>
                                      void handleUpdateInvitePolicy(inv, {
                                        ...inv.monitoring_policy,
                                        ai_behavior_profile: e.target.value,
                                      })
                                    }
                                  >
                                    <option value="helpful">Accurate</option>
                                    <option value="subtle_misdirection">Mislead Test</option>
                                    <option value="socratic">Socratic</option>
                                  </select>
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
                                <div style={{ display: "flex", gap: "5px", flexWrap: "wrap" }}>
                                  <button
                                    type="button"
                                    className="rc-btn rc-btn-primary"
                                    style={{ padding: "4px 9px", fontSize: "11px" }}
                                    onClick={() => void handleViewDossier(inv)}
                                  >
                                    Dossier
                                  </button>
                                  <button
                                    type="button"
                                    className="rc-btn"
                                    style={{
                                      padding: "4px 8px",
                                      fontSize: "11px",
                                      borderColor: "rgba(226,168,50,0.45)",
                                      color: "#fbbf24",
                                    }}
                                    disabled={busy}
                                    onClick={() => void handleResetInviteTest(inv)}
                                    title="Reset test session"
                                  >
                                    ↺ Reset
                                  </button>
                                  {inv.status === "STARTED" && (
                                    <button
                                      type="button"
                                      className="rc-btn"
                                      style={{
                                        padding: "4px 8px",
                                        fontSize: "11px",
                                        borderColor: "rgba(244,93,93,0.4)",
                                        color: "#f97583",
                                      }}
                                      disabled={busy}
                                      onClick={() => void handleLockInviteSession(inv)}
                                      title="Lock & terminate active session"
                                    >
                                      Lock
                                    </button>
                                  )}
                                  <button
                                    type="button"
                                    className="rc-btn"
                                    style={{
                                      padding: "4px 8px",
                                      fontSize: "11px",
                                      background: "rgba(244,93,93,0.14)",
                                      borderColor: "rgba(244,93,93,0.45)",
                                      color: "#ff8585",
                                    }}
                                    disabled={busy}
                                    onClick={() => void handleDeleteInvite(inv)}
                                    title="Delete invite key, identity, and session"
                                  >
                                    Delete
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
            </div>
          )}

          {/* SECTION 3: Assessments Library & Authoring Studio */}
          {section === "assessments" && (
            <div
              style={{
                display: "grid",
                gridTemplateColumns: "minmax(340px, 0.95fr) minmax(420px, 1.25fr)",
                gap: "18px",
                alignItems: "start",
              }}
            >
              {/* Left: Live Assessments Directory & Create Draft */}
              <section className="rc-card">
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: "12px" }}>
                  <h2 style={{ margin: 0, fontSize: "15px" }}>Assessments Library ({assessments.length})</h2>
                </div>

                <div style={{ display: "grid", gridTemplateColumns: "1fr 78px auto", gap: "8px", marginBottom: "14px" }}>
                  <input
                    className="rc-input"
                    value={title}
                    onChange={(e) => setTitle(e.target.value)}
                    placeholder="New assessment title"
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
                    + New Draft
                  </button>
                </div>

                <div style={{ display: "flex", flexDirection: "column", gap: "8px", maxHeight: "480px", overflowY: "auto" }}>
                  {assessments.map((a) => {
                    const selected = selectedAssessment?.assessment_id === a.assessment_id;
                    const invCount = invites.filter((i) => i.assessment_id === a.assessment_id).length;
                    return (
                      <div
                        key={a.assessment_id}
                        style={{
                          padding: "10px 12px",
                          borderRadius: "8px",
                          border: `1px solid ${selected ? "#3b82f6" : "var(--border)"}`,
                          background: selected ? "rgba(59,130,246,0.12)" : "#0b0f18",
                          display: "flex",
                          justifyContent: "space-between",
                          alignItems: "center",
                          gap: "10px",
                        }}
                      >
                        <button
                          type="button"
                          onClick={() => {
                            setSelectedAssessment(a);
                            setPublishedVersion(null);
                          }}
                          style={{
                            flex: 1,
                            textAlign: "left",
                            background: "transparent",
                            border: "none",
                            color: "var(--text-main)",
                            cursor: "pointer",
                            padding: 0,
                          }}
                        >
                          <div style={{ fontSize: "13px", fontWeight: 600 }}>{a.title}</div>
                          <div style={{ fontSize: "11px", color: "var(--text-muted)", marginTop: "2px" }}>
                            {a.state} • v{a.latest_version_number ?? 0} • {invCount} candidate(s)
                          </div>
                        </button>
                        <div style={{ display: "flex", gap: "6px", flexShrink: 0 }}>
                          {(a.state === "PUBLISHED" || (a.latest_version_number ?? 0) > 0) && (
                            <button
                              type="button"
                              className="rc-btn rc-btn-green"
                              style={{ padding: "4px 9px", fontSize: "11px" }}
                              onClick={() => {
                                setInviteTargetAssessmentId(a.assessment_id);
                                setSection("candidates");
                                setInviteStudioOpen(true);
                              }}
                            >
                              + Invite
                            </button>
                          )}
                          <button
                            type="button"
                            className="rc-btn"
                            style={{
                              padding: "4px 8px",
                              fontSize: "11px",
                              background: "rgba(244,93,93,0.14)",
                              borderColor: "rgba(244,93,93,0.4)",
                              color: "#ff8585",
                            }}
                            disabled={busy}
                            onClick={() => void handleDeleteAssessment(a)}
                            title="Delete assessment and linked sessions"
                          >
                            Delete
                          </button>
                        </div>
                      </div>
                    );
                  })}
                </div>
              </section>

              {/* Right: Codebase Selection + Validation & Publish */}
              <div style={{ display: "flex", flexDirection: "column", gap: "18px" }}>
                <section className="rc-card">
                  <h2 style={{ margin: "0 0 12px", fontSize: "15px" }}>
                    Attach Repository &amp; Test Suites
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
                          Analyze ShopSphere Full-Stack Repo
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
                          Analyze Todo API Repo
                        </button>
                      </div>
                    </div>
                  )}

                  {sourceTab === "github" && (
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

                <section className="rc-card">
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: "12px" }}>
                    <h2 style={{ margin: 0, fontSize: "15px" }}>Validate &amp; Publish Assessment Version</h2>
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

                      <div style={{ display: "flex", alignItems: "center", gap: "10px", flexWrap: "wrap" }}>
                        <button
                          type="button"
                          className="rc-btn rc-btn-green"
                          disabled={busy}
                          onClick={handleBuildAndPublish}
                        >
                          {selectedAssessment
                            ? `Validate & Publish "${selectedAssessment.title}"`
                            : `Create & Publish "${title.trim() || "Assessment"}"`}
                        </button>
                        {publishedVersion && (
                          <button
                            type="button"
                            className="rc-btn rc-btn-primary"
                            onClick={() => {
                              setInviteTargetAssessmentId(publishedVersion.assessment_id);
                              setSection("candidates");
                              setInviteStudioOpen(true);
                            }}
                          >
                            Invite Candidates to v{publishedVersion.version_number} →
                          </button>
                        )}
                      </div>
                    </div>
                  ) : (
                    <div style={{ color: "var(--text-muted)", fontSize: "13px" }}>
                      Analyze a repository above, then validate and publish it to start inviting candidates.
                    </div>
                  )}
                </section>

                {/* Gemini API Keys Rotation & Failover Pool */}
                <section className="rc-card" data-testid="ai-keys-panel">
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: "10px" }}>
                    <div>
                      <h2 style={{ margin: 0, fontSize: "15px" }}>
                        Gemini API Keys &amp; Failover Pool ({aiKeys.length})
                      </h2>
                      <div style={{ fontSize: "11.5px", color: "var(--text-muted)" }}>
                        Add or remove Gemini API keys used for automatic 429 rate-limit fallback rotation
                      </div>
                    </div>
                    <button
                      type="button"
                      className="rc-btn"
                      style={{ padding: "4px 9px", fontSize: "11px" }}
                      onClick={() => void loadAiKeys()}
                    >
                      ↻ Refresh
                    </button>
                  </div>

                  <div style={{ display: "flex", gap: "8px", marginBottom: "12px" }}>
                    <input
                      type="password"
                      className="rc-input"
                      value={newAiKeyInput}
                      onChange={(e) => setNewAiKeyInput(e.target.value)}
                      placeholder="Paste new Gemini API key (AQ... or AIza...) to add fallback"
                    />
                    <button
                      type="button"
                      className="rc-btn rc-btn-primary"
                      style={{ whiteSpace: "nowrap" }}
                      disabled={busy || !newAiKeyInput.trim()}
                      onClick={() => void handleAddAiKey()}
                    >
                      + Add Key
                    </button>
                  </div>

                  {aiKeys.length === 0 ? (
                    <div style={{ fontSize: "12px", color: "var(--amber)" }}>
                      No Gemini API keys active (offline fallback mode active).
                    </div>
                  ) : (
                    <div style={{ display: "flex", flexDirection: "column", gap: "6px" }}>
                      {aiKeys.map((k) => (
                        <div
                          key={k.id}
                          style={{
                            display: "flex",
                            justifyContent: "space-between",
                            alignItems: "center",
                            padding: "7px 10px",
                            background: "#0b0f18",
                            border: "1px solid var(--border)",
                            borderRadius: "7px",
                            fontSize: "12px",
                          }}
                        >
                          <div style={{ display: "flex", alignItems: "center", gap: "10px" }}>
                            <code style={{ color: "#93c5fd", fontWeight: 700 }}>{k.masked}</code>
                            <span
                              className="rc-pill"
                              style={{
                                background:
                                  k.cooled_down_secs > 0
                                    ? "rgba(226,168,50,0.18)"
                                    : "rgba(30,169,82,0.16)",
                                color: k.cooled_down_secs > 0 ? "#fbbf24" : "#25d366",
                              }}
                            >
                              {k.cooled_down_secs > 0
                                ? `Cooldown (${k.cooled_down_secs}s)`
                                : "Healthy"}
                            </span>
                          </div>
                          <button
                            type="button"
                            className="rc-btn"
                            style={{
                              padding: "3px 9px",
                              fontSize: "11px",
                              background: "rgba(244,93,93,0.14)",
                              borderColor: "rgba(244,93,93,0.4)",
                              color: "#ff8585",
                            }}
                            disabled={busy}
                            onClick={() => void handleRemoveAiKey(k)}
                          >
                            Delete Key
                          </button>
                        </div>
                      ))}
                    </div>
                  )}
                </section>
              </div>
            </div>
          )}

          {/* SECTION 4: Deep Candidate Dossier */}
          {section === "dossier" && selectedDossier && (
            <CandidateDossierView
              dossier={selectedDossier}
              busy={busy}
              onClose={() => setSection("candidates")}
              onUpdatePolicy={handleUpdateInvitePolicy}
              onResetSession={handleResetInviteTest}
              onLockSession={handleLockInviteSession}
              onDeleteInvite={handleDeleteInvite}
              onRefresh={handleViewDossier}
            />
          )}

          {selectedInviteEvents && (
            <section className="rc-card">
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: "10px" }}>
                <h3 style={{ margin: 0, fontSize: "14px" }}>
                  Audit Events — {selectedInviteEvents.invite.candidate_email}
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
            </section>
          )}
        </main>
      </div>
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
    <label style={{ display: "flex", alignItems: "center", gap: "8px", cursor: "pointer", fontSize: "12px" }}>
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

const policyCardStyle: React.CSSProperties = {
  background: "#0b0f18",
  border: "1px solid var(--border)",
  borderRadius: "8px",
  padding: "11px 12px",
  display: "flex",
  flexDirection: "column",
  gap: "8px",
};

const policyCardTitleStyle: React.CSSProperties = {
  fontSize: "11px",
  fontWeight: 700,
  color: "#93c5fd",
  textTransform: "uppercase",
  letterSpacing: "0.04em",
};

const thStyle: React.CSSProperties = { padding: "8px 10px", fontSize: "11.5px", fontWeight: 600 };
const tdStyle: React.CSSProperties = { padding: "10px", verticalAlign: "top" };
