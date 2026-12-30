export type PracticeAiMode = "read_only" | "write_code" | "disabled";

export type AttemptStatus = "ACTIVE" | "SUBMITTED" | "LOCKED";

export interface PracticeChallengeCatalogItem {
  slug: string;
  title: string;
  domain_summary: string;
  stack: string;
  category: string;
  difficulty: string;
  preview_supported: boolean;
  has_hidden_tests: boolean;
  hidden_test_count: number;
  source_collection: string;
  solve_guidance: string;
  test_count: number;
  duration_minutes: number;
  published_ready: boolean;
  attempts_count: number;
  best_score_pct: number | null;
  latest_status: AttemptStatus | null;
}

export interface ChallengeDescriptor {
  slug: string;
  title: string;
  domain_summary: string;
  stack: string;
  test_count: number;
  duration_minutes: number;
  source_repo: string;
  readme_markdown: string;
  ai_rules_markdown: string;
  control_plane_assessment_id: string | null;
  control_plane_version_id: string | null;
  repo_digest: string;
  synced_at: string;
}

export interface PracticeAttempt {
  attempt_id: string;
  challenge_slug: string;
  learner_handle: string;
  ai_mode: string;
  status: AttemptStatus;
  control_plane_invite_id: string;
  control_plane_invite_code: string;
  control_plane_workspace_id: string | null;
  control_plane_bearer_token?: string | null;
  passed_tests: number;
  total_tests: number;
  duration_seconds: number | null;
  ai_turns_count: number;
  ai_total_tokens: number;
  ai_edits_count: number;
  candidate_modified_files: number;
  tab_switch_count: number;
  paste_event_count: number;
  started_at: string;
  submitted_at: string | null;
}

export interface ModifiedFileDiffView {
  relative_path: string;
  status: string;
  starter_content: string;
  current_content: string;
}

export interface AiTurnAuditView {
  audit_id: string;
  question: string;
  answer: string;
  model: string;
  total_tokens: number;
  applied_edits_count: number;
  tool_steps: Array<Record<string, unknown>>;
  created_at: string;
}

export interface MonitoringEventView {
  event_type: string;
  detail: string;
  created_at: string;
}

export interface PracticeAiCoachReview {
  review_id: string;
  attempt_id: string;
  model: string;
  verdict_summary: string;
  strengths: string[];
  mistakes: string[];
  ai_coaching_feedback: string;
  next_steps: string[];
  created_at: string;
}

export interface AttemptMetricsBreakdown {
  score_pct: number;
  time_used_seconds: number;
  time_budget_seconds: number;
  pace_per_test_seconds: number;
  ai_turns_count: number;
  ai_total_tokens: number;
  ai_applied_edits_count: number;
  ai_self_reliance_pct: number;
  modified_files_count: number;
  tab_switch_count: number;
  paste_event_count: number;
}

export interface AttemptAnalysisReport {
  attempt: PracticeAttempt;
  challenge: ChallengeDescriptor;
  metrics: AttemptMetricsBreakdown;
  submission_summary: string | null;
  code_diffs: ModifiedFileDiffView[];
  ai_transcript: AiTurnAuditView[];
  events: MonitoringEventView[];
  solution_unlocked: boolean;
  official_solution_markdown: string | null;
  ai_coach_review: PracticeAiCoachReview | null;
}

export interface StackMasteryStat {
  stack: string;
  attempts: number;
  completed: number;
  avg_score_pct: number;
  best_score_pct: number;
}

export interface LearnerAnalyticsSummary {
  learner_handle: string;
  total_attempts: number;
  completed_attempts: number;
  average_score_pct: number;
  average_self_reliance_pct: number;
  total_ai_tokens: number;
  average_duration_seconds: number;
  stack_mastery: StackMasteryStat[];
  recent_attempts: PracticeAttempt[];
}
