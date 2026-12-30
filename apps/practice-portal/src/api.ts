import type {
  AttemptAnalysisReport,
  ChallengeDescriptor,
  LearnerAnalyticsSummary,
  PracticeAiCoachReview,
  PracticeAiMode,
  PracticeAttempt,
  PracticeChallengeCatalogItem,
} from "./types";

const ORIGIN_HOST =
  typeof window !== "undefined"
    ? `${window.location.protocol}//${window.location.hostname}`
    : "http://127.0.0.1";

const BASE_URL =
  import.meta.env.VITE_PRACTICE_SERVICE_URL?.replace(/\/$/, "") ?? `${ORIGIN_HOST}:8085`;

export const CANDIDATE_PORTAL_URL =
  import.meta.env.VITE_CANDIDATE_PORTAL_URL?.replace(/\/$/, "") ?? `${ORIGIN_HOST}:5174`;

const SESSION_TOKENS_KEY = "practice_session_tokens";

function loadTokenMap(): Record<string, string> {
  try {
    const raw = localStorage.getItem(SESSION_TOKENS_KEY);
    return raw ? (JSON.parse(raw) as Record<string, string>) : {};
  } catch {
    return {};
  }
}

function saveTokenForHandle(handle: string, token: string): void {
  try {
    const map = loadTokenMap();
    map[handle] = token;
    localStorage.setItem(SESSION_TOKENS_KEY, JSON.stringify(map));
  } catch {
    // ignore storage quota errors
  }
}

function normalizeHandle(handle?: string): string {
  return (handle ?? localStorage.getItem("practice_handle") ?? "guest").trim().toLowerCase() || "guest";
}

async function ensureSessionToken(handle?: string, forceRefresh = false): Promise<string> {
  const clean = normalizeHandle(handle);
  if (!forceRefresh) {
    const cached = loadTokenMap()[clean];
    if (cached) return cached;
  }
  const resp = await fetch(`${BASE_URL}/v1/practice/session`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ learner_handle: clean }),
  });
  const data = (await resp.json()) as { token?: string; message?: string; error?: string };
  if (!resp.ok || !data.token) {
    throw new Error(data.message || data.error || `Failed creating practice session (${resp.status})`);
  }
  saveTokenForHandle(clean, data.token);
  return data.token;
}

async function requestJson<T>(
  path: string,
  init?: RequestInit & { learnerHandle?: string; authOptional?: boolean },
): Promise<T> {
  const handle = normalizeHandle(init?.learnerHandle);
  let token = init?.authOptional
    ? loadTokenMap()[handle]
    : await ensureSessionToken(handle);

  const doFetch = async (tok?: string) => {
    const headers: Record<string, string> = {
      "Content-Type": "application/json",
      ...((init?.headers as Record<string, string>) ?? {}),
    };
    if (tok) {
      headers.Authorization = `Bearer ${tok}`;
    }
    return fetch(`${BASE_URL}${path}`, {
      ...init,
      headers,
    });
  };

  let resp = await doFetch(token);
  if (resp.status === 401 && !init?.authOptional) {
    token = await ensureSessionToken(handle, true);
    resp = await doFetch(token);
  }
  const text = await resp.text();
  let parsed: unknown = null;
  try {
    parsed = text ? JSON.parse(text) : null;
  } catch {
    parsed = null;
  }
  if (!resp.ok) {
    const errObj = parsed as { message?: string; error?: string } | null;
    throw new Error(errObj?.message || errObj?.error || `HTTP ${resp.status}`);
  }
  return parsed as T;
}

export function practiceCandidateEmail(handle: string): string {
  const cleaned = handle
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9._-]/g, "");
  return `${cleaned || "guest"}@practice.local`;
}

export function buildCandidateIdeLaunchUrl(attempt: PracticeAttempt): string {
  const email = practiceCandidateEmail(attempt.learner_handle);
  const returnUrl = window.location.origin;
  const params = new URLSearchParams({
    invite: attempt.control_plane_invite_code,
    email,
    practice_attempt_id: attempt.attempt_id,
    return_url: returnUrl,
  });
  return `${CANDIDATE_PORTAL_URL}/?${params.toString()}`;
}

export const practiceApi = {
  listChallenges(learnerHandle: string) {
    return requestJson<PracticeChallengeCatalogItem[]>("/v1/practice/challenges", {
      learnerHandle,
    });
  },
  syncChallenges() {
    return requestJson<ChallengeDescriptor[]>("/v1/practice/challenges/sync", {
      method: "POST",
    });
  },
  startAttempt(slug: string, learnerHandle: string, aiMode: PracticeAiMode) {
    return requestJson<PracticeAttempt>(
      `/v1/practice/challenges/${encodeURIComponent(slug)}/start`,
      {
        method: "POST",
        learnerHandle,
        body: JSON.stringify({
          ai_mode: aiMode,
        }),
      },
    );
  },
  listAttempts(learnerHandle: string) {
    return requestJson<PracticeAttempt[]>("/v1/practice/attempts", {
      learnerHandle,
    });
  },
  getAttemptAnalysis(attemptId: string) {
    return requestJson<AttemptAnalysisReport>(
      `/v1/practice/attempts/${encodeURIComponent(attemptId)}/analysis`,
    );
  },
  generateAiCoachReview(attemptId: string) {
    return requestJson<PracticeAiCoachReview>(
      `/v1/practice/attempts/${encodeURIComponent(attemptId)}/ai-coach`,
      { method: "POST" },
    );
  },
  getLearnerSummary(learnerHandle: string) {
    return requestJson<LearnerAnalyticsSummary>("/v1/practice/analytics/summary", {
      learnerHandle,
    });
  },
  deleteAttempt(attemptId: string) {
    return requestJson<void>(`/v1/practice/attempts/${encodeURIComponent(attemptId)}`, {
      method: "DELETE",
    });
  },
};
