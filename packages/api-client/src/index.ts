// Generated from contracts/openapi/initial-api.yaml — verified by scripts/check-contracts.mjs.

export type AssessmentLifecycleState =
  | "DRAFT"
  | "ANALYZING"
  | "BUILDING"
  | "VALIDATING"
  | "READY"
  | "PUBLISHED"
  | "ARCHIVED";

export type SessionLifecycleState =
  | "CREATED"
  | "ACTIVE"
  | "PAUSED"
  | "EXPIRED"
  | "SUBMITTED"
  | "CLOSED";

export type WorkspaceLifecycleState =
  | "REQUESTED"
  | "RESERVED"
  | "PROVISIONING"
  | "READY"
  | "ACTIVE"
  | "DISCONNECTED"
  | "DEGRADED"
  | "RECOVERING"
  | "FINALIZING"
  | "FROZEN"
  | "TERMINATING"
  | "TERMINATED"
  | "FAILED";

export interface HealthStatus {
  status: "ok" | "degraded";
  service: string;
  version: string;
}

export interface ErrorResponse {
  code: string;
  message: string;
  retryable: boolean;
  request_id: string;
  correlation_id?: string;
}

export interface AssessmentDto {
  assessment_id: string;
  organization_id: string;
  title: string;
  latest_version_number: number | null;
  state: AssessmentLifecycleState;
  version: number;
  created_at: string;
}

export interface AssessmentVersionDto {
  assessment_version_id: string;
  assessment_id: string;
  version_number: number;
  state: AssessmentLifecycleState;
  state_version: number;
  repository_digest: string;
  environment_image_digest: string | null;
  immutable: boolean;
}

export interface WorkspaceSearchMatch {
  path: string;
  line: number;
  text: string;
}

export interface HiddenEvaluationResponse {
  closed: boolean;
  evaluation: {
    submission_id: string;
    state: string;
    exit_code: number | null;
    passed_tests: number;
    total_tests: number;
    duration_ms: number;
    grader_version: string;
    candidate_visible_summary: string;
  };
}

export interface WorkspaceRuntimeInfo {
  workspace_id: string;
  ide_gateway_url: string;
  preview_url: string | null;
  files: string[];
  instructions: string;
  container_running: boolean;
  terminal_active?: boolean;
  preview_active?: boolean;
  preview_supported?: boolean;
  hidden_test_count?: number;
  architecture_mode?: string;
  assessment_title?: string | null;
  preview_logs?: string | null;
}

export interface WorkspaceFileEntry {
  relative_path: string;
  revision: number;
  size_bytes: number;
  sha256: string;
  readonly?: boolean;
}

export interface WorkspaceFileContent {
  relative_path: string;
  content: string;
  revision: number;
  sha256: string;
  readonly?: boolean;
}

export interface WorkspaceTestCaseView {
  id: string;
  name: string;
  description: string;
  status: "pending" | "passed" | "failed" | string;
  output?: string | null;
}

export interface TestRunOutput {
  exit_code: number;
  stdout: string;
  stderr: string;
  cases?: WorkspaceTestCaseView[];
  hidden_test_count?: number;
}

export interface WorkspaceTestCasesResponse {
  public_cases: WorkspaceTestCaseView[];
  hidden_test_count: number;
  last_run_exit_code: number | null;
  last_run_stdout: string;
  last_run_stderr: string;
}

export interface AiProposedEditDto {
  relative_path: string;
  summary: string;
  applied: boolean;
  previous_content?: string | null;
  updated_content?: string | null;
}

export interface AiAgentStepDto {
  step: number;
  tool: string;
  target: string;
  summary: string;
  ok: boolean;
  detail?: string | null;
}

export interface AiKeyStatusDto {
  id: string;
  masked: string;
  cooled_down_secs: number;
}

export type AiStreamChunk =
  | { type: "status"; phase: string; message: string }
  | { type: "tool_start"; step: number; tool: string; target: string }
  | {
      type: "tool_result";
      step: number;
      tool: string;
      target: string;
      summary: string;
      ok: boolean;
      edit?: AiProposedEditDto | null;
      detail?: string | null;
    }
  | { type: "done"; response: AiQuestionResponse }
  | { type: "error"; message: string };

export interface CandidateConclusionSummary {
  invite_id: string;
  invite_code: string;
  assessment_title: string;
  candidate_name: string;
  candidate_email: string;
  status: string;
  started_at: string | null;
  submitted_at: string | null;
  duration_minutes: number;
  submission_score: string | null;
  last_test_passed: number;
  last_test_total: number;
  tab_switch_count: number;
  paste_event_count: number;
  ai_turns_count: number;
  total_ai_tokens: number;
  last_submission_summary: string | null;
}

export interface AiHistoryTurn {
  audit_id: string;
  question: string;
  answer: string;
  model: string;
  total_tokens: number;
  proposed_edits: AiProposedEditDto[];
  agent_steps: AiAgentStepDto[];
  created_at: string;
}

export interface AiQuestionResponse {
  answer: string;
  model: string;
  total_tokens: number;
  usage_reported?: boolean;
  excluded_hidden_paths: string[];
  mode?: "disabled" | "read_only" | "write_code" | string;
  proposed_edits?: AiProposedEditDto[];
  agent_steps?: AiAgentStepDto[];
}

export interface DemoBootstrapResponse {
  organization_id: string;
  assessment_id: string;
  assessment_version_id: string;
  candidate_id: string;
  session_id: string;
  workspace_id: string;
  bearer_token: string;
  runtime: WorkspaceRuntimeInfo;
  invite_code?: string | null;
  invite_email?: string | null;
}

export interface MonitoringPolicy {
  track_tab_switches: boolean;
  track_copy_paste: boolean;
  max_tab_switches: number;
  ai_assistant_enabled: boolean;
  ai_mode?: "disabled" | "read_only" | "write_code" | string;
  ai_behavior_profile?: "helpful" | "subtle_misdirection" | "socratic" | string;
  ai_model?: string;
  ai_custom_instructions?: string;
  terminal_enabled: boolean;
  preview_enabled: boolean;
  require_honor_code: boolean;
  auto_lock_on_tab_limit?: boolean;
  enforce_timer_expiry?: boolean;
}

export interface CandidateInvite {
  invite_id: string;
  invite_code: string;
  organization_id: string;
  assessment_id: string;
  assessment_version_id: string;
  assessment_title: string;
  duration_minutes: number;
  candidate_id: string;
  candidate_email: string;
  candidate_name: string;
  status: string;
  session_id: string | null;
  workspace_id: string | null;
  monitoring_policy: MonitoringPolicy;
  tab_switch_count: number;
  paste_event_count: number;
  reset_count: number;
  last_test_passed: number;
  last_test_total: number;
  submission_score: string | null;
  last_heartbeat_at: string | null;
  started_at: string | null;
  submitted_at: string | null;
  created_at: string;
}

export interface MonitoringEvent {
  event_id: string;
  invite_id: string;
  organization_id: string;
  workspace_id: string | null;
  event_type: string;
  detail: string;
  created_at: string;
}

export interface SubmissionDossierRecord {
  submission_id: string;
  invite_id: string | null;
  organization_id: string;
  workspace_id: string;
  session_id: string;
  candidate_id: string;
  content_digest: string;
  passed_tests: number;
  total_tests: number;
  duration_ms: number;
  candidate_visible_summary: string;
  hidden_report_json: Record<string, unknown>;
  code_diff_json: {
    modified_files?: ModifiedFileDiff[];
    unchanged_count?: number;
  };
  submitted_at: string;
}

export interface AiAuditLogRecord {
  audit_id: string;
  invite_id: string | null;
  organization_id: string;
  workspace_id: string;
  candidate_id: string;
  policy_mode: string;
  model: string;
  question: string;
  answer: string;
  proposed_edits_json:
    | AiProposedEditDto[]
    | { edits?: AiProposedEditDto[]; agent_steps?: AiAgentStepDto[] };
  total_tokens: number;
  created_at: string;
}

export interface ModifiedFileDiff {
  relative_path: string;
  status: "modified" | "added" | "deleted" | string;
  starter_content: string;
  current_content: string;
}

export interface CandidateDossierResponse {
  invite: CandidateInvite;
  events: MonitoringEvent[];
  ai_logs: AiAuditLogRecord[];
  submissions: SubmissionDossierRecord[];
  live_code_diff: {
    modified_files?: ModifiedFileDiff[];
    unchanged_count?: number;
  } | null;
}

export interface WorkspaceView {
  workspace_id: string;
  session_id: string;
  assessment_version_id: string;
  cell_id: string;
  state: WorkspaceLifecycleState;
  state_version: number;
  revision_high_water_mark: number;
  last_checkpoint_at: string | null;
  ide_gateway_url: string | null;
}

export class ApiHttpError extends Error {
  constructor(
    message: string,
    public readonly status: number,
    public readonly code?: string,
    public readonly details?: Record<string, unknown>,
  ) {
    super(message);
    this.name = "ApiHttpError";
  }
}

export class PlatformApiClient {
  constructor(private readonly baseUrl: string) {}

  async getHealth(fetchImpl: typeof fetch = fetch): Promise<HealthStatus> {
    const res = await fetchImpl(`${this.baseUrl}/healthz`);
    if (!res.ok) {
      throw new Error(`Health check failed with status ${res.status}`);
    }
    return (await res.json()) as HealthStatus;
  }

  async request<T>(
    path: string,
    options: RequestInit & { token?: string } = {},
  ): Promise<T> {
    const headers = new Headers(options.headers);
    if (!headers.has("Content-Type") && options.body) {
      headers.set("Content-Type", "application/json");
    }
    if (options.token) {
      headers.set("Authorization", `Bearer ${options.token}`);
    }
    const res = await fetch(`${this.baseUrl}${path}`, {
      ...options,
      headers,
    });
    const text = await res.text();
    const data = text ? JSON.parse(text) : null;
    if (!res.ok) {
      const msg = data?.message || `HTTP ${res.status}`;
      throw new ApiHttpError(msg, res.status, data?.code, data?.details);
    }
    return data as T;
  }
}
