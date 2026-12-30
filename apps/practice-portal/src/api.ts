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

async function requestJson<T>(path: string, init?: RequestInit): Promise<T> {
  const resp = await fetch(`${BASE_URL}${path}`, {
    ...init,
    headers: {
      "Content-Type": "application/json",
      ...(init?.headers ?? {}),
    },
  });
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
    return requestJson<PracticeChallengeCatalogItem[]>(
      `/v1/practice/challenges?learner_handle=${encodeURIComponent(learnerHandle)}`,
    );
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
        body: JSON.stringify({
          learner_handle: learnerHandle,
          ai_mode: aiMode,
        }),
      },
    );
  },
  listAttempts(learnerHandle: string) {
    return requestJson<PracticeAttempt[]>(
      `/v1/practice/attempts?learner_handle=${encodeURIComponent(learnerHandle)}`,
    );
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
    return requestJson<LearnerAnalyticsSummary>(
      `/v1/practice/analytics/summary?learner_handle=${encodeURIComponent(learnerHandle)}`,
    );
  },
  deleteAttempt(attemptId: string) {
    return requestJson<void>(`/v1/practice/attempts/${encodeURIComponent(attemptId)}`, {
      method: "DELETE",
    });
  },
};
