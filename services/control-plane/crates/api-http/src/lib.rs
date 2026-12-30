#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    Extension, Json, Router,
    extract::{
        DefaultBodyLimit, FromRequestParts, Path, Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, HeaderValue, Method, Request, StatusCode, request::Parts},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
};
use control_plane_application::{
    ApplicationError, ControlPlaneService, CreateAssessmentCmd, CreateAssessmentVersionCmd,
    HealthService, RequestWorkspaceRefCmd, StartSessionCmd, TransitionVersionCmd,
};
use control_plane_domain::{
    Assessment, AssessmentLifecycleState, AssessmentVersion, CandidateSession, DomainError,
    InviteStatus, ServiceHealthState, WorkspaceMetadata,
};
use control_plane_ports::{
    AiAuditLogRecord, CandidateInvite, IdempotentResult, InviteMonitoringRepository,
    MonitoringEvent, MonitoringPolicy, SubmissionDossierRecord,
};
use platform_security::{AuthContext, SecurityError, SignedTokenCodec, constant_time_eq};
use platform_types::{
    AssessmentId, AssessmentVersionId, CandidateId, IdempotencyKey, OrganizationId, SessionId,
    Sha256Digest, StateVersion, WorkspaceId,
};
use serde::{Deserialize, Serialize};
use tower_http::{
    cors::CorsLayer,
    request_id::{MakeRequestId, PropagateRequestIdLayer, RequestId, SetRequestIdLayer},
    timeout::TimeoutLayer,
    trace::TraceLayer,
};
use uuid::Uuid;

#[async_trait::async_trait]
pub trait RequestAuthenticator: Send + Sync {
    async fn authenticate(&self, headers: &HeaderMap) -> Result<AuthContext, AuthError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthError(pub String);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalyzeRepoRequest {
    pub name: String,
    pub archive_base64: Option<String>,
    pub use_sample_repo: Option<bool>,
    #[serde(default)]
    pub github_url: Option<String>,
    #[serde(default)]
    pub template_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DemoBootstrapRequest {
    #[serde(default)]
    pub template_id: Option<String>,
    #[serde(default)]
    pub github_url: Option<String>,
    #[serde(default)]
    pub organization_id: Option<Uuid>,
    #[serde(default)]
    pub candidate_email: Option<String>,
    #[serde(default)]
    pub candidate_name: Option<String>,
    #[serde(default)]
    pub monitoring_policy: Option<MonitoringPolicy>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceRuntimeInfo {
    pub workspace_id: Uuid,
    pub ide_gateway_url: String,
    pub preview_url: Option<String>,
    pub files: Vec<String>,
    pub instructions: String,
    pub container_running: bool,
    #[serde(default)]
    pub terminal_active: bool,
    #[serde(default)]
    pub preview_active: bool,
    #[serde(default = "default_true")]
    pub preview_supported: bool,
    #[serde(default)]
    pub hidden_test_count: usize,
    #[serde(default)]
    pub architecture_mode: String,
    #[serde(default)]
    pub assessment_title: Option<String>,
    #[serde(default)]
    pub preview_logs: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceTestCaseView {
    pub id: String,
    pub name: String,
    pub description: String,
    pub status: String,
    #[serde(default)]
    pub output: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TestRunOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    #[serde(default)]
    pub cases: Vec<WorkspaceTestCaseView>,
    #[serde(default)]
    pub hidden_test_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceFileEntry {
    pub relative_path: String,
    pub revision: u64,
    pub size_bytes: usize,
    pub sha256: String,
    #[serde(default)]
    pub readonly: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceFileContent {
    pub relative_path: String,
    pub content: String,
    pub revision: u64,
    pub sha256: String,
    #[serde(default)]
    pub readonly: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReadWorkspaceFileQuery {
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceSearchMatch {
    pub path: String,
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SearchWorkspaceQuery {
    pub q: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WriteWorkspaceFileRequest {
    pub relative_path: String,
    pub content: String,
    #[serde(default)]
    pub expected_revision: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceTestCasesResponse {
    pub public_cases: Vec<WorkspaceTestCaseView>,
    pub hidden_test_count: usize,
    pub last_run_exit_code: Option<i32>,
    pub last_run_stdout: String,
    pub last_run_stderr: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AiHistoryTurnDto {
    pub role: String,
    pub text: String,
    #[serde(default)]
    pub steps_summary: Option<String>,
    #[serde(default)]
    pub edited_files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiQuestionRequest {
    pub question: String,
    #[serde(default)]
    pub active_file: Option<String>,
    #[serde(default)]
    pub context_files: Vec<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub history: Option<Vec<AiHistoryTurnDto>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AiProposedEditDto {
    pub relative_path: String,
    pub summary: String,
    pub applied: bool,
    #[serde(default)]
    pub previous_content: Option<String>,
    #[serde(default)]
    pub updated_content: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AiAgentStepDto {
    pub step: u32,
    pub tool: String,
    pub target: String,
    pub summary: String,
    pub ok: bool,
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiKeyStatusDto {
    pub id: String,
    pub masked: String,
    pub cooled_down_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AiStreamChunkDto {
    Status {
        phase: String,
        message: String,
    },
    ToolStart {
        step: u32,
        tool: String,
        target: String,
    },
    ToolResult {
        step: u32,
        tool: String,
        target: String,
        summary: String,
        ok: bool,
        edit: Option<AiProposedEditDto>,
        #[serde(default)]
        detail: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiRuntimeConfig {
    pub mode: String,
    pub behavior_profile: String,
    pub model: String,
    pub custom_instructions: String,
}

impl Default for AiRuntimeConfig {
    fn default() -> Self {
        Self {
            mode: "read_only".to_string(),
            behavior_profile: "helpful".to_string(),
            model: "gemini-3-flash-preview".to_string(),
            custom_instructions: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiQuestionResponse {
    pub answer: String,
    pub model: String,
    pub total_tokens: u32,
    #[serde(default)]
    pub usage_reported: bool,
    pub excluded_hidden_paths: Vec<String>,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub proposed_edits: Vec<AiProposedEditDto>,
    #[serde(default)]
    pub agent_steps: Vec<AiAgentStepDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DemoBootstrapResponse {
    pub organization_id: Uuid,
    pub assessment_id: Uuid,
    pub assessment_version_id: Uuid,
    pub candidate_id: Uuid,
    pub session_id: Uuid,
    pub workspace_id: Uuid,
    pub bearer_token: String,
    pub runtime: WorkspaceRuntimeInfo,
    #[serde(default)]
    pub invite_code: Option<String>,
    #[serde(default)]
    pub invite_email: Option<String>,
}

/// Interactive on-demand PTY session attached to a workspace.
#[async_trait::async_trait]
pub trait WorkspacePtySession: Send + Sync {
    async fn write_input(&self, bytes: &[u8]) -> Result<(), ApplicationError>;
    async fn resize(&self, rows: u16, cols: u16) -> Result<(), ApplicationError>;
    async fn poll_output(&self, cursor: u64) -> Result<(u64, Vec<u8>), ApplicationError>;
    fn output_notify(&self) -> Option<Arc<tokio::sync::Notify>> {
        None
    }
    async fn close(&self) -> Result<(), ApplicationError>;
}

#[async_trait::async_trait]
pub trait InteractiveRuntimePort: Send + Sync {
    async fn analyze_repository(
        &self,
        req: AnalyzeRepoRequest,
    ) -> Result<serde_json::Value, ApplicationError>;

    async fn build_and_validate(
        &self,
        repository_digest: &str,
        environment_definition: &serde_json::Value,
    ) -> Result<Sha256Digest, ApplicationError>;

    async fn provision_workspace(
        &self,
        workspace: &WorkspaceMetadata,
        version: &AssessmentVersion,
    ) -> Result<WorkspaceRuntimeInfo, ApplicationError>;

    async fn get_workspace_runtime(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<WorkspaceRuntimeInfo, ApplicationError>;

    async fn reconnect_workspace(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<WorkspaceRuntimeInfo, ApplicationError>;

    async fn list_files(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Vec<WorkspaceFileEntry>, ApplicationError>;

    async fn read_file(
        &self,
        workspace_id: WorkspaceId,
        relative_path: &str,
    ) -> Result<WorkspaceFileContent, ApplicationError>;

    async fn write_file(
        &self,
        workspace_id: WorkspaceId,
        req: WriteWorkspaceFileRequest,
    ) -> Result<WorkspaceFileContent, ApplicationError>;

    async fn get_test_cases(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<WorkspaceTestCasesResponse, ApplicationError>;

    async fn run_tests(&self, workspace_id: WorkspaceId)
    -> Result<TestRunOutput, ApplicationError>;

    async fn start_preview(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<WorkspaceRuntimeInfo, ApplicationError>;

    async fn stop_preview(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<WorkspaceRuntimeInfo, ApplicationError>;

    async fn open_terminal(
        &self,
        workspace_id: WorkspaceId,
        rows: u16,
        cols: u16,
    ) -> Result<Box<dyn WorkspacePtySession>, ApplicationError>;

    async fn ask_ai(
        &self,
        auth: &AuthContext,
        workspace_id: WorkspaceId,
        ai_config: AiRuntimeConfig,
        req: AiQuestionRequest,
    ) -> Result<AiQuestionResponse, ApplicationError>;

    async fn ask_ai_stream(
        &self,
        auth: &AuthContext,
        workspace_id: WorkspaceId,
        ai_config: AiRuntimeConfig,
        req: AiQuestionRequest,
        tx: tokio::sync::mpsc::Sender<AiStreamChunkDto>,
    ) -> Result<AiQuestionResponse, ApplicationError> {
        let _ = tx
            .send(AiStreamChunkDto::Status {
                phase: "thinking".to_string(),
                message: "Processing agent request...".to_string(),
            })
            .await;
        self.ask_ai(auth, workspace_id, ai_config, req).await
    }

    async fn finalize_and_grade(
        &self,
        auth: &AuthContext,
        workspace: &WorkspaceMetadata,
        version: &AssessmentVersion,
        idempotency_key: IdempotencyKey,
    ) -> Result<serde_json::Value, ApplicationError>;

    async fn evaluate_hidden(
        &self,
        auth: &AuthContext,
        workspace: &WorkspaceMetadata,
        version: &AssessmentVersion,
    ) -> Result<serde_json::Value, ApplicationError>;

    async fn search_workspace_files(
        &self,
        workspace_id: WorkspaceId,
        query: &str,
    ) -> Result<Vec<WorkspaceSearchMatch>, ApplicationError>;

    async fn reset_workspace(&self, workspace_id: WorkspaceId) -> Result<(), ApplicationError>;

    async fn purge_workspace(&self, workspace_id: WorkspaceId) -> Result<(), ApplicationError> {
        self.reset_workspace(workspace_id).await
    }

    async fn reset_workspace_code(
        &self,
        workspace_id: WorkspaceId,
        version: &AssessmentVersion,
    ) -> Result<WorkspaceRuntimeInfo, ApplicationError>;

    async fn compute_workspace_code_diff(
        &self,
        workspace_id: WorkspaceId,
        version: &AssessmentVersion,
    ) -> Result<serde_json::Value, ApplicationError>;

    async fn list_ai_keys(&self) -> Result<Vec<AiKeyStatusDto>, ApplicationError> {
        Ok(Vec::new())
    }

    async fn add_ai_key(&self, _raw_key: &str) -> Result<AiKeyStatusDto, ApplicationError> {
        Err(ApplicationError::Infrastructure(
            "AI key management unavailable".to_string(),
        ))
    }

    async fn remove_ai_key(&self, _key_id: &str) -> Result<bool, ApplicationError> {
        Ok(false)
    }
}

#[derive(Clone)]
pub struct ApiState {
    pub health: Arc<HealthService>,
    pub control_plane: Arc<ControlPlaneService>,
    pub authenticator: Arc<dyn RequestAuthenticator>,
    pub runtime: Option<Arc<dyn InteractiveRuntimePort>>,
    pub invites: Option<Arc<dyn InviteMonitoringRepository>>,
}

#[derive(Clone, Default)]
struct UuidRequestId;

impl MakeRequestId for UuidRequestId {
    fn make_request_id<B>(&mut self, _request: &Request<B>) -> Option<RequestId> {
        let id = Uuid::new_v4().to_string();
        HeaderValue::from_str(&id).ok().map(RequestId::new)
    }
}

#[derive(Debug, Serialize)]
struct HealthStatusDto {
    status: &'static str,
    service: String,
    version: String,
}

#[derive(Debug, Serialize)]
struct ErrorResponseDto {
    code: &'static str,
    message: String,
    retryable: bool,
    request_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    details: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct CreateAssessmentBody {
    organization_id: Uuid,
    title: String,
    duration_minutes: u32,
}

#[derive(Debug, Deserialize)]
struct CreateAssessmentVersionBody {
    repository_digest: String,
    environment_definition: serde_json::Value,
    expected_assessment_version: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct ValidateAssessmentBody {
    version_number: u32,
    expected_state_version: u64,
}

#[derive(Debug, Deserialize)]
struct PublishAssessmentBody {
    version_number: u32,
    expected_state_version: u64,
}

#[derive(Debug, Deserialize)]
struct CreateSessionBody {
    organization_id: Uuid,
    assessment_id: Uuid,
    assessment_version_id: Uuid,
    candidate_id: Uuid,
    selected_runtime_profile: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CreateWorkspaceBody {
    session_id: Uuid,
}

#[derive(Debug, Serialize)]
struct AssessmentDto {
    assessment_id: Uuid,
    organization_id: Uuid,
    title: String,
    latest_version_number: Option<u32>,
    state: AssessmentLifecycleState,
    version: u64,
    created_at: chrono::DateTime<chrono::Utc>,
}

impl From<Assessment> for AssessmentDto {
    fn from(a: Assessment) -> Self {
        Self {
            assessment_id: a.assessment_id.as_uuid(),
            organization_id: a.organization_id.as_uuid(),
            title: a.title,
            latest_version_number: a.latest_version_number,
            state: a.state,
            version: a.version.value(),
            created_at: a.created_at,
        }
    }
}

#[derive(Debug, Serialize)]
struct AssessmentVersionDto {
    assessment_version_id: Uuid,
    assessment_id: Uuid,
    version_number: u32,
    state: AssessmentLifecycleState,
    state_version: u64,
    repository_digest: String,
    environment_image_digest: Option<String>,
    immutable: bool,
}

impl From<AssessmentVersion> for AssessmentVersionDto {
    fn from(v: AssessmentVersion) -> Self {
        Self {
            assessment_version_id: v.assessment_version_id.as_uuid(),
            assessment_id: v.assessment_id.as_uuid(),
            version_number: v.version_number,
            state: v.state,
            state_version: v.state_version.value(),
            repository_digest: v.repository_digest.as_str().to_string(),
            environment_image_digest: v.environment_image_digest.map(|d| d.as_str().to_string()),
            immutable: v.immutable,
        }
    }
}

#[derive(Debug, Serialize)]
struct CandidateSessionDto {
    session_id: Uuid,
    organization_id: Uuid,
    assessment_id: Uuid,
    assessment_version_id: Uuid,
    candidate_id: Uuid,
    workspace_id: Option<Uuid>,
    state: control_plane_domain::SessionLifecycleState,
    state_version: u64,
    started_at: chrono::DateTime<chrono::Utc>,
    expires_at: chrono::DateTime<chrono::Utc>,
}

impl From<CandidateSession> for CandidateSessionDto {
    fn from(s: CandidateSession) -> Self {
        Self {
            session_id: s.session_id.as_uuid(),
            organization_id: s.organization_id.as_uuid(),
            assessment_id: s.assessment_id.as_uuid(),
            assessment_version_id: s.assessment_version_id.as_uuid(),
            candidate_id: s.candidate_id.as_uuid(),
            workspace_id: s.workspace_id.map(|w| w.as_uuid()),
            state: s.state,
            state_version: s.state_version.value(),
            started_at: s.started_at,
            expires_at: s.expires_at,
        }
    }
}

#[derive(Debug, Serialize)]
struct WorkspaceViewDto {
    workspace_id: Uuid,
    session_id: Uuid,
    assessment_version_id: Uuid,
    cell_id: String,
    state: control_plane_domain::WorkspaceLifecycleState,
    state_version: u64,
    revision_high_water_mark: u64,
    last_checkpoint_at: Option<chrono::DateTime<chrono::Utc>>,
    ide_gateway_url: Option<String>,
}

impl From<WorkspaceMetadata> for WorkspaceViewDto {
    fn from(w: WorkspaceMetadata) -> Self {
        Self {
            workspace_id: w.workspace_id.as_uuid(),
            session_id: w.session_id.as_uuid(),
            assessment_version_id: w.assessment_version_id.as_uuid(),
            cell_id: w.cell_id.as_str().to_string(),
            state: w.state,
            state_version: w.state_version.value(),
            revision_high_water_mark: w.revision_high_water_mark,
            last_checkpoint_at: w.last_checkpoint_at,
            ide_gateway_url: None,
        }
    }
}

#[derive(Default)]
struct FixedWindowRateLimiter {
    buckets: Mutex<HashMap<String, (Instant, u32)>>,
}

impl FixedWindowRateLimiter {
    fn check(&self, key: &str, max_requests: u32, window: Duration) -> Result<(), u64> {
        let now = Instant::now();
        let Ok(mut guard) = self.buckets.lock() else {
            return Ok(());
        };
        if guard.len() > 10_000 {
            guard.retain(|_, (started, _)| now.duration_since(*started) < window);
        }
        let entry = guard.entry(key.to_string()).or_insert((now, 0));
        if now.duration_since(entry.0) >= window {
            *entry = (now, 1);
            return Ok(());
        }
        if entry.1 >= max_requests {
            let remaining = window
                .saturating_sub(now.duration_since(entry.0))
                .as_secs()
                .max(1);
            return Err(remaining);
        }
        entry.1 += 1;
        Ok(())
    }
}

fn client_rate_key(headers: &HeaderMap, scope: &str, extra: Option<&str>) -> String {
    let trust_proxy = std::env::var("TRUST_PROXY_HEADERS").as_deref() == Ok("true");
    let ip = if trust_proxy {
        headers
            .get("x-real-ip")
            .or_else(|| headers.get("x-forwarded-for"))
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.split(',').next_back())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("direct")
    } else {
        "direct"
    };
    match extra {
        Some(tag) => format!("{scope}:{ip}:{tag}"),
        None => format!("{scope}:{ip}"),
    }
}

fn build_cors_layer() -> CorsLayer {
    let raw = std::env::var("ALLOWED_ORIGINS").unwrap_or_else(|_| {
        "http://127.0.0.1:5173,http://localhost:5173,http://127.0.0.1:5174,http://localhost:5174,http://127.0.0.1:8090"
            .to_string()
    });
    if raw.trim() == "*" {
        return CorsLayer::permissive();
    }
    let origins: Vec<HeaderValue> = raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .filter_map(|s| HeaderValue::from_str(s).ok())
        .collect();
    CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            http::header::AUTHORIZATION,
            http::header::CONTENT_TYPE,
            http::header::HeaderName::from_static("idempotency-key"),
            http::header::HeaderName::from_static("x-request-id"),
        ])
}

pub fn build_router(state: ApiState, request_timeout: Duration, max_body_bytes: usize) -> Router {
    let x_request_id = http::HeaderName::from_static("x-request-id");
    let rate_limiter = Arc::new(FixedWindowRateLimiter::default());

    Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .route("/v1/demo/bootstrap", post(bootstrap_demo))
        .route(
            "/v1/assessments",
            get(list_assessments).post(create_assessment),
        )
        .route("/v1/assessments/analyze", post(analyze_assessment_repo))
        .route(
            "/v1/assessments/{assessment_id}",
            get(get_assessment).delete(delete_assessment_handler),
        )
        .route(
            "/v1/assessments/{assessment_id}/versions",
            post(create_assessment_version),
        )
        .route(
            "/v1/assessments/{assessment_id}/validate",
            post(validate_assessment),
        )
        .route(
            "/v1/assessments/{assessment_id}/publish",
            post(publish_assessment),
        )
        .route("/v1/sessions", post(create_session))
        .route("/v1/sessions/{session_id}", get(get_session))
        .route("/v1/workspaces", post(create_workspace))
        .route("/v1/workspaces/{workspace_id}", get(get_workspace))
        .route(
            "/v1/workspaces/{workspace_id}/reconnect",
            post(reconnect_workspace),
        )
        .route(
            "/v1/workspaces/{workspace_id}/files",
            get(list_workspace_files),
        )
        .route(
            "/v1/workspaces/{workspace_id}/files/read",
            get(read_workspace_file),
        )
        .route(
            "/v1/workspaces/{workspace_id}/files/write",
            put(write_workspace_file),
        )
        .route(
            "/v1/workspaces/{workspace_id}/test-cases",
            get(get_workspace_test_cases),
        )
        .route(
            "/v1/workspaces/{workspace_id}/run-tests",
            post(run_workspace_tests),
        )
        .route(
            "/v1/workspaces/{workspace_id}/preview/start",
            post(start_workspace_preview),
        )
        .route(
            "/v1/workspaces/{workspace_id}/preview/stop",
            post(stop_workspace_preview),
        )
        .route(
            "/v1/workspaces/{workspace_id}/terminal/ws",
            get(workspace_terminal_ws),
        )
        .route("/v1/workspaces/{workspace_id}/ai", post(ask_workspace_ai))
        .route("/v1/workspaces/{workspace_id}/ai/ws", get(workspace_ai_ws))
        .route(
            "/v1/workspaces/{workspace_id}/ai/history",
            get(get_workspace_ai_history),
        )
        .route(
            "/v1/workspaces/{workspace_id}/reset-code",
            post(reset_workspace_code_handler),
        )
        .route(
            "/v1/workspaces/{workspace_id}/search",
            get(search_workspace),
        )
        .route(
            "/v1/workspaces/{workspace_id}/evaluate",
            post(evaluate_workspace_hidden),
        )
        .route(
            "/v1/workspaces/{workspace_id}/finalize",
            post(finalize_workspace),
        )
        .route("/v1/invites", get(list_invites).post(create_invite))
        .route("/v1/invites/{invite_id}", delete(delete_invite_handler))
        .route(
            "/v1/invites/{invite_id}/monitoring",
            put(update_invite_monitoring),
        )
        .route("/v1/invites/{invite_id}/events", get(list_invite_events))
        .route("/v1/invites/{invite_id}/dossier", get(get_invite_dossier))
        .route("/v1/invites/{invite_id}/reset", post(reset_invite_session))
        .route("/v1/invites/{invite_id}/lock", post(lock_invite_handler))
        .route(
            "/v1/recruiter/ai-keys",
            get(list_ai_keys_handler).post(add_ai_key_handler),
        )
        .route(
            "/v1/recruiter/ai-keys/{key_id}",
            delete(remove_ai_key_handler),
        )
        .route("/v1/candidate/invite-info", get(get_candidate_invite_info))
        .route("/v1/candidate/login", post(candidate_login))
        .route("/v1/candidate/conclusion", post(get_candidate_conclusion))
        .route("/v1/recruiter/login", post(recruiter_login))
        .route(
            "/v1/candidate/invites/{invite_id}/start",
            post(start_candidate_invite),
        )
        .route(
            "/v1/candidate/invites/{invite_id}/event",
            post(record_candidate_monitoring_event),
        )
        .with_state(state)
        .layer(Extension(rate_limiter))
        .layer(build_cors_layer())
        .layer(DefaultBodyLimit::max(max_body_bytes))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            request_timeout,
        ))
        .layer(TraceLayer::new_for_http())
        .layer(PropagateRequestIdLayer::new(x_request_id.clone()))
        .layer(SetRequestIdLayer::new(x_request_id, UuidRequestId))
}

fn request_id_from(headers: &HeaderMap) -> String {
    headers
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("unknown")
        .to_string()
}

fn extract_idempotency_key(headers: &HeaderMap, req_id: &str) -> Result<IdempotencyKey, Response> {
    let raw = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| {
            error_response(
                StatusCode::BAD_REQUEST,
                "MISSING_IDEMPOTENCY_KEY",
                "Idempotency-Key header is required",
                false,
                req_id,
            )
        })?;
    IdempotencyKey::parse(raw).map_err(|e| {
        error_response(
            StatusCode::BAD_REQUEST,
            "INVALID_IDEMPOTENCY_KEY",
            &e.to_string(),
            false,
            req_id,
        )
    })
}

fn error_response(
    status: StatusCode,
    code: &'static str,
    message: &str,
    retryable: bool,
    request_id: &str,
) -> Response {
    error_response_with_details(status, code, message, retryable, request_id, None)
}

fn error_response_with_details(
    status: StatusCode,
    code: &'static str,
    message: &str,
    retryable: bool,
    request_id: &str,
    details: Option<serde_json::Value>,
) -> Response {
    (
        status,
        Json(ErrorResponseDto {
            code,
            message: message.to_string(),
            retryable,
            request_id: request_id.to_string(),
            details,
        }),
    )
        .into_response()
}

fn map_app_error(err: ApplicationError, req_id: &str) -> Response {
    match err {
        ApplicationError::Security(SecurityError::UnsafePath(m)) => {
            error_response(StatusCode::BAD_REQUEST, "UNSAFE_PATH", &m, false, req_id)
        }
        ApplicationError::Security(e) => error_response(
            StatusCode::FORBIDDEN,
            "FORBIDDEN",
            &e.to_string(),
            false,
            req_id,
        ),
        ApplicationError::Domain(DomainError::Validation(m)) => error_response(
            StatusCode::BAD_REQUEST,
            "VALIDATION_ERROR",
            &m,
            false,
            req_id,
        ),
        ApplicationError::Domain(DomainError::NotFound(m)) => {
            error_response(StatusCode::NOT_FOUND, "NOT_FOUND", &m, false, req_id)
        }
        ApplicationError::Domain(
            e @ (DomainError::ConcurrencyConflict { .. }
            | DomainError::InvalidTransition { .. }
            | DomainError::Immutable(_)
            | DomainError::IdempotencyConflict(_)),
        ) => error_response(
            StatusCode::CONFLICT,
            "CONFLICT",
            &e.to_string(),
            false,
            req_id,
        ),
        ApplicationError::Domain(DomainError::Forbidden(m)) => {
            error_response(StatusCode::FORBIDDEN, "FORBIDDEN", &m, false, req_id)
        }
        ApplicationError::Infrastructure(m) => error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "INFRASTRUCTURE_UNAVAILABLE",
            &m,
            true,
            req_id,
        ),
    }
}

struct AuthenticatedCaller(AuthContext);

impl FromRequestParts<ApiState> for AuthenticatedCaller {
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &ApiState,
    ) -> Result<Self, Self::Rejection> {
        let req_id = request_id_from(&parts.headers);
        state
            .authenticator
            .authenticate(&parts.headers)
            .await
            .map(Self)
            .map_err(|e| {
                error_response(
                    StatusCode::UNAUTHORIZED,
                    "UNAUTHORIZED",
                    &e.0,
                    false,
                    &req_id,
                )
            })
    }
}

async fn healthz(State(state): State<ApiState>) -> Response {
    let report = state.health.liveness();
    (
        StatusCode::OK,
        Json(HealthStatusDto {
            status: "ok",
            service: report.service,
            version: report.version,
        }),
    )
        .into_response()
}

async fn readyz(State(state): State<ApiState>, headers: HeaderMap) -> Response {
    let req_id = request_id_from(&headers);
    let report = state.health.readiness().await;
    match report.status {
        ServiceHealthState::Healthy => (
            StatusCode::OK,
            Json(HealthStatusDto {
                status: "ok",
                service: report.service,
                version: report.version,
            }),
        )
            .into_response(),
        ServiceHealthState::Degraded => error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "DEPENDENCY_NOT_READY",
            &format!(
                "dependencies not ready: {}",
                report.failed_dependencies.join(", ")
            ),
            true,
            &req_id,
        ),
    }
}

async fn create_assessment(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Json(body): Json<CreateAssessmentBody>,
) -> Response {
    let req_id = request_id_from(&headers);
    let cmd = CreateAssessmentCmd {
        organization_id: OrganizationId::from_uuid(body.organization_id),
        title: body.title,
        duration_minutes: body.duration_minutes,
    };
    match state.control_plane.create_assessment(&auth, cmd).await {
        Ok(a) => (StatusCode::CREATED, Json(AssessmentDto::from(a))).into_response(),
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn list_assessments(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id_from(&headers);
    match state
        .control_plane
        .list_assessments(&auth, auth.organization_id)
        .await
    {
        Ok(list) => {
            let dtos: Vec<AssessmentDto> = list.into_iter().map(AssessmentDto::from).collect();
            (StatusCode::OK, Json(dtos)).into_response()
        }
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn analyze_assessment_repo(
    State(state): State<ApiState>,
    AuthenticatedCaller(_auth): AuthenticatedCaller,
    headers: HeaderMap,
    Json(body): Json<AnalyzeRepoRequest>,
) -> Response {
    let req_id = request_id_from(&headers);
    let Some(rt) = &state.runtime else {
        return error_response(
            StatusCode::NOT_IMPLEMENTED,
            "RUNTIME_DISABLED",
            "interactive runtime port is not configured",
            false,
            &req_id,
        );
    };
    match rt.analyze_repository(body).await {
        Ok(val) => (StatusCode::OK, Json(val)).into_response(),
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn get_assessment(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(assessment_id): Path<Uuid>,
) -> Response {
    let req_id = request_id_from(&headers);
    match state
        .control_plane
        .get_assessment(
            &auth,
            auth.organization_id,
            AssessmentId::from_uuid(assessment_id),
        )
        .await
    {
        Ok(a) => (StatusCode::OK, Json(AssessmentDto::from(a))).into_response(),
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn create_assessment_version(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(assessment_id): Path<Uuid>,
    Json(body): Json<CreateAssessmentVersionBody>,
) -> Response {
    let req_id = request_id_from(&headers);
    let digest = match Sha256Digest::parse(body.repository_digest) {
        Ok(d) => d,
        Err(e) => {
            return error_response(
                StatusCode::BAD_REQUEST,
                "INVALID_DIGEST",
                &e.to_string(),
                false,
                &req_id,
            );
        }
    };
    let expected_ver = body
        .expected_assessment_version
        .and_then(StateVersion::from_u64);
    let cmd = CreateAssessmentVersionCmd {
        organization_id: auth.organization_id,
        assessment_id: AssessmentId::from_uuid(assessment_id),
        repository_digest: digest,
        environment_definition: body.environment_definition,
        expected_assessment_version: expected_ver,
    };
    match state
        .control_plane
        .create_assessment_version(&auth, cmd)
        .await
    {
        Ok(v) => (StatusCode::CREATED, Json(AssessmentVersionDto::from(v))).into_response(),
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn validate_assessment(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(assessment_id): Path<Uuid>,
    Json(body): Json<ValidateAssessmentBody>,
) -> Response {
    let req_id = request_id_from(&headers);
    let Some(expected) = StateVersion::from_u64(body.expected_state_version) else {
        return error_response(
            StatusCode::BAD_REQUEST,
            "INVALID_STATE_VERSION",
            "expected_state_version must be >= 1",
            false,
            &req_id,
        );
    };
    if let Some(rt) = &state.runtime {
        // Drive full DRAFT -> ANALYZING -> BUILDING -> VALIDATING -> READY lifecycle with real sandbox build.
        let mut ver = match state
            .control_plane
            .transition_assessment_version(
                &auth,
                TransitionVersionCmd {
                    organization_id: auth.organization_id,
                    assessment_id: AssessmentId::from_uuid(assessment_id),
                    version_number: body.version_number,
                    next_state: AssessmentLifecycleState::Analyzing,
                    expected_state_version: expected,
                    environment_image_digest: None,
                },
            )
            .await
        {
            Ok(v) => v,
            Err(e) => return map_app_error(e, &req_id),
        };
        let img_digest = match rt
            .build_and_validate(ver.repository_digest.as_str(), &ver.environment_definition)
            .await
        {
            Ok(d) => d,
            Err(e) => return map_app_error(e, &req_id),
        };
        for (st, img) in [
            (AssessmentLifecycleState::Building, None),
            (AssessmentLifecycleState::Validating, None),
            (AssessmentLifecycleState::Ready, Some(img_digest)),
        ] {
            ver = match state
                .control_plane
                .transition_assessment_version(
                    &auth,
                    TransitionVersionCmd {
                        organization_id: auth.organization_id,
                        assessment_id: AssessmentId::from_uuid(assessment_id),
                        version_number: body.version_number,
                        next_state: st,
                        expected_state_version: ver.state_version,
                        environment_image_digest: img,
                    },
                )
                .await
            {
                Ok(v) => v,
                Err(e) => return map_app_error(e, &req_id),
            };
        }
        return (StatusCode::ACCEPTED, Json(AssessmentVersionDto::from(ver))).into_response();
    }
    let cmd = TransitionVersionCmd {
        organization_id: auth.organization_id,
        assessment_id: AssessmentId::from_uuid(assessment_id),
        version_number: body.version_number,
        next_state: AssessmentLifecycleState::Analyzing,
        expected_state_version: expected,
        environment_image_digest: None,
    };
    match state
        .control_plane
        .transition_assessment_version(&auth, cmd)
        .await
    {
        Ok(v) => (StatusCode::ACCEPTED, Json(AssessmentVersionDto::from(v))).into_response(),
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn publish_assessment(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(assessment_id): Path<Uuid>,
    Json(body): Json<PublishAssessmentBody>,
) -> Response {
    let req_id = request_id_from(&headers);
    let Some(expected) = StateVersion::from_u64(body.expected_state_version) else {
        return error_response(
            StatusCode::BAD_REQUEST,
            "INVALID_STATE_VERSION",
            "expected_state_version must be >= 1",
            false,
            &req_id,
        );
    };
    let cmd = TransitionVersionCmd {
        organization_id: auth.organization_id,
        assessment_id: AssessmentId::from_uuid(assessment_id),
        version_number: body.version_number,
        next_state: AssessmentLifecycleState::Published,
        expected_state_version: expected,
        environment_image_digest: None,
    };
    match state
        .control_plane
        .transition_assessment_version(&auth, cmd)
        .await
    {
        Ok(v) => (StatusCode::OK, Json(AssessmentVersionDto::from(v))).into_response(),
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn create_session(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Json(body): Json<CreateSessionBody>,
) -> Response {
    let req_id = request_id_from(&headers);
    let idem = match extract_idempotency_key(&headers, &req_id) {
        Ok(k) => k,
        Err(resp) => return resp,
    };
    let cmd = StartSessionCmd {
        organization_id: OrganizationId::from_uuid(body.organization_id),
        assessment_id: AssessmentId::from_uuid(body.assessment_id),
        assessment_version_id: AssessmentVersionId::from_uuid(body.assessment_version_id),
        candidate_id: CandidateId::from_uuid(body.candidate_id),
        selected_runtime_profile: body.selected_runtime_profile,
        idempotency_key: idem,
    };
    match state.control_plane.start_session(&auth, cmd).await {
        Ok(IdempotentResult::Created(s)) => {
            (StatusCode::CREATED, Json(CandidateSessionDto::from(s))).into_response()
        }
        Ok(IdempotentResult::Existing(s)) => {
            (StatusCode::OK, Json(CandidateSessionDto::from(s))).into_response()
        }
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn get_session(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(session_id): Path<Uuid>,
) -> Response {
    let req_id = request_id_from(&headers);
    match state
        .control_plane
        .get_session(
            &auth,
            auth.organization_id,
            SessionId::from_uuid(session_id),
        )
        .await
    {
        Ok(s) => (StatusCode::OK, Json(CandidateSessionDto::from(s))).into_response(),
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn create_workspace(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Json(body): Json<CreateWorkspaceBody>,
) -> Response {
    let req_id = request_id_from(&headers);
    let idem = match extract_idempotency_key(&headers, &req_id) {
        Ok(k) => k,
        Err(resp) => return resp,
    };
    let cmd = RequestWorkspaceRefCmd {
        organization_id: auth.organization_id,
        session_id: SessionId::from_uuid(body.session_id),
        idempotency_key: idem,
    };
    match state.control_plane.request_workspace_ref(&auth, cmd).await {
        Ok(IdempotentResult::Created(w)) => {
            let mut dto = WorkspaceViewDto::from(w.clone());
            if let Some(rt) = &state.runtime
                && let Ok(sess) = state
                    .control_plane
                    .get_session(&auth, auth.organization_id, w.session_id)
                    .await
                && let Ok(ver) = state
                    .control_plane
                    .get_assessment_version(&auth, auth.organization_id, sess.assessment_version_id)
                    .await
                && let Ok(info) = rt.provision_workspace(&w, &ver).await
            {
                dto.ide_gateway_url = Some(info.ide_gateway_url);
            }
            (StatusCode::ACCEPTED, Json(dto)).into_response()
        }
        Ok(IdempotentResult::Existing(w)) => {
            let mut dto = WorkspaceViewDto::from(w.clone());
            if let Some(rt) = &state.runtime
                && let Ok(info) = rt.get_workspace_runtime(w.workspace_id).await
            {
                dto.ide_gateway_url = Some(info.ide_gateway_url);
            }
            (StatusCode::OK, Json(dto)).into_response()
        }
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn get_workspace(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(workspace_id): Path<Uuid>,
) -> Response {
    let req_id = request_id_from(&headers);
    let ws = match state
        .control_plane
        .get_workspace_ref(
            &auth,
            auth.organization_id,
            WorkspaceId::from_uuid(workspace_id),
        )
        .await
    {
        Ok(w) => w,
        Err(e) => return map_app_error(e, &req_id),
    };
    if let Err(resp) =
        enforce_workspace_policy(&state, ws.workspace_id, WorkspaceAction::Access, &req_id).await
    {
        return resp;
    }
    if let Some(rt) = &state.runtime
        && let Ok(info) = rt.get_workspace_runtime(ws.workspace_id).await
    {
        return (
            StatusCode::OK,
            Json(serde_json::json!({
                "workspace": WorkspaceViewDto::from(ws),
                "runtime": info,
            })),
        )
            .into_response();
    }
    (StatusCode::OK, Json(WorkspaceViewDto::from(ws))).into_response()
}

async fn authorize_workspace_runtime(
    state: &ApiState,
    auth: &AuthContext,
    workspace_id: Uuid,
    req_id: &str,
) -> Result<(WorkspaceMetadata, Arc<dyn InteractiveRuntimePort>), Response> {
    let ws = state
        .control_plane
        .get_workspace_ref(
            auth,
            auth.organization_id,
            WorkspaceId::from_uuid(workspace_id),
        )
        .await
        .map_err(|e| map_app_error(e, req_id))?;
    let rt = state.runtime.as_ref().cloned().ok_or_else(|| {
        error_response(
            StatusCode::NOT_IMPLEMENTED,
            "RUNTIME_DISABLED",
            "interactive runtime port not configured",
            false,
            req_id,
        )
    })?;
    Ok((ws, rt))
}

async fn reconnect_workspace(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(workspace_id): Path<Uuid>,
) -> Response {
    let req_id = request_id_from(&headers);
    let (ws, rt) = match authorize_workspace_runtime(&state, &auth, workspace_id, &req_id).await {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    if let Err(resp) =
        enforce_workspace_policy(&state, ws.workspace_id, WorkspaceAction::Access, &req_id).await
    {
        return resp;
    }
    match rt.reconnect_workspace(ws.workspace_id).await {
        Ok(info) => (StatusCode::OK, Json(info)).into_response(),
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn list_workspace_files(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(workspace_id): Path<Uuid>,
) -> Response {
    let req_id = request_id_from(&headers);
    let (ws, rt) = match authorize_workspace_runtime(&state, &auth, workspace_id, &req_id).await {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    if let Err(resp) =
        enforce_workspace_policy(&state, ws.workspace_id, WorkspaceAction::Access, &req_id).await
    {
        return resp;
    }
    match rt.list_files(ws.workspace_id).await {
        Ok(files) => (StatusCode::OK, Json(files)).into_response(),
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn read_workspace_file(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(workspace_id): Path<Uuid>,
    Query(query): Query<ReadWorkspaceFileQuery>,
) -> Response {
    let req_id = request_id_from(&headers);
    let (ws, rt) = match authorize_workspace_runtime(&state, &auth, workspace_id, &req_id).await {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    if let Err(resp) =
        enforce_workspace_policy(&state, ws.workspace_id, WorkspaceAction::Access, &req_id).await
    {
        return resp;
    }
    match rt.read_file(ws.workspace_id, &query.path).await {
        Ok(file) => (StatusCode::OK, Json(file)).into_response(),
        Err(e) => map_app_error(e, &req_id),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WorkspaceAction {
    Access,
    WriteFile,
    RunTests,
    StartPreview,
    OpenTerminal,
    AskAi,
    ResetCode,
    Finalize,
}

async fn finalize_and_record_submission(
    state: &ApiState,
    auth: &AuthContext,
    ws: &WorkspaceMetadata,
    rt: &Arc<dyn InteractiveRuntimePort>,
    idem: IdempotencyKey,
    event_meta: Option<(&str, &str)>,
) -> Result<serde_json::Value, ApplicationError> {
    let ver = state
        .control_plane
        .get_assessment_version(auth, ws.organization_id, ws.assessment_version_id)
        .await?;
    let mut res = rt.finalize_and_grade(auth, ws, &ver, idem).await?;
    if let Some(inv_repo) = &state.invites {
        let mut p =
            u32::try_from(res["evaluation"]["passed_tests"].as_u64().unwrap_or(0)).unwrap_or(0);
        let mut t =
            u32::try_from(res["evaluation"]["total_tests"].as_u64().unwrap_or(0)).unwrap_or(0);
        let dur = res["evaluation"]["duration_ms"].as_u64().unwrap_or(0);
        let sub_id = res["submission"]["submission_id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .unwrap_or_else(Uuid::new_v4);
        let content_digest = res["submission"]["content_digest"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let summary = res["evaluation"]["candidate_visible_summary"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        let code_diff = rt
            .compute_workspace_code_diff(ws.workspace_id, &ver)
            .await
            .unwrap_or_else(|_| serde_json::json!({ "modified_files": [] }));
        if t == 0
            && let Ok(Some(inv)) = inv_repo.find_invite_by_workspace(ws.workspace_id).await
            && inv.last_test_total > 0
        {
            p = inv.last_test_passed;
            t = inv.last_test_total;
        }
        let score = format!("{p}/{t}");
        let now = chrono::Utc::now();
        let _ = inv_repo.mark_submitted(ws.workspace_id, &score, now).await;
        if let Ok(Some(inv)) = inv_repo.find_invite_by_workspace(ws.workspace_id).await {
            let _ = inv_repo
                .record_submission_report(&SubmissionDossierRecord {
                    submission_id: sub_id,
                    invite_id: Some(inv.invite_id),
                    organization_id: inv.organization_id,
                    workspace_id: ws.workspace_id,
                    session_id: ws.session_id,
                    candidate_id: ws.candidate_id,
                    content_digest,
                    passed_tests: p,
                    total_tests: t,
                    duration_ms: dur,
                    candidate_visible_summary: summary.clone(),
                    hidden_report_json: res["evaluation"].clone(),
                    code_diff_json: code_diff,
                    submitted_at: now,
                })
                .await;
            let (ev_type, ev_detail) = match event_meta {
                Some((ty, desc)) => (ty.to_string(), format!("{desc} ({score} passed)")),
                None => (
                    "submit".to_string(),
                    format!("Assessment submitted ({score} hidden tests passed)"),
                ),
            };
            let _ = inv_repo
                .record_monitoring_event(&MonitoringEvent {
                    event_id: Uuid::new_v4(),
                    invite_id: inv.invite_id,
                    organization_id: inv.organization_id,
                    workspace_id: Some(ws.workspace_id),
                    event_type: ev_type,
                    detail: ev_detail,
                    created_at: now,
                })
                .await;
            if let Some(obj) = res.as_object_mut() {
                obj.insert(
                    "conclusion".to_string(),
                    build_conclusion_summary(inv_repo.as_ref(), &inv, Some(summary)).await,
                );
            }
        }
    }
    let _ = rt.purge_workspace(ws.workspace_id).await;
    Ok(res)
}

async fn auto_finalize_expired_invite(
    state: &ApiState,
    invite: &CandidateInvite,
) -> Option<serde_json::Value> {
    let Some(inv_repo) = &state.invites else {
        return None;
    };
    if let (Some(ws_id), Some(rt)) = (invite.workspace_id, &state.runtime) {
        let auth = AuthContext {
            actor_id: invite.candidate_id.as_uuid(),
            organization_id: invite.organization_id,
            role: platform_security::ActorRole::Candidate,
            candidate_id: Some(invite.candidate_id),
            bound_workspace_id: Some(ws_id),
        };
        if let Ok(ws) = state
            .control_plane
            .get_workspace_ref(&auth, invite.organization_id, ws_id)
            .await
            && let Ok(idem) = IdempotencyKey::parse(format!("auto-expire-{}", invite.invite_id))
            && let Ok(res) = finalize_and_record_submission(
                state,
                &auth,
                &ws,
                rt,
                idem,
                Some((
                    "timer_expired",
                    "Test time completed; auto-submitted and workspace deleted",
                )),
            )
            .await
            && let Some(conc) = res.get("conclusion")
        {
            return Some(conc.clone());
        }
        let _ = rt.purge_workspace(ws_id).await;
    }
    let score = format!("{}/{}", invite.last_test_passed, invite.last_test_total);
    let now = chrono::Utc::now();
    if let Some(ws_id) = invite.workspace_id {
        let _ = inv_repo.mark_submitted(ws_id, &score, now).await;
    } else {
        let _ = inv_repo
            .mark_invite_submitted_by_id(invite.invite_id, &score, now)
            .await;
    }
    if let Ok(Some(updated)) = inv_repo.get_invite(invite.invite_id).await {
        return Some(
            build_conclusion_summary(
                inv_repo.as_ref(),
                &updated,
                Some("Test time completed; auto-submitted and workspace deleted.".to_string()),
            )
            .await,
        );
    }
    None
}

pub async fn sweep_expired_invites(state: &ApiState) {
    let Some(inv_repo) = &state.invites else {
        return;
    };
    let Ok(expired) = inv_repo
        .list_expired_active_invites(chrono::Utc::now())
        .await
    else {
        return;
    };
    if expired.is_empty() {
        return;
    }
    let sem = Arc::new(tokio::sync::Semaphore::new(4));
    let mut join_set = tokio::task::JoinSet::new();
    for inv in expired {
        let st = state.clone();
        let permit_sem = Arc::clone(&sem);
        join_set.spawn(async move {
            let Ok(_permit) = permit_sem.acquire_owned().await else {
                return;
            };
            let _ = auto_finalize_expired_invite(&st, &inv).await;
        });
    }
    while join_set.join_next().await.is_some() {}
}

async fn enforce_workspace_policy(
    state: &ApiState,
    workspace_id: WorkspaceId,
    action: WorkspaceAction,
    req_id: &str,
) -> Result<AiRuntimeConfig, Response> {
    let Some(inv_repo) = &state.invites else {
        return Ok(AiRuntimeConfig::default());
    };
    let invite = match inv_repo.find_invite_by_workspace(workspace_id).await {
        Ok(Some(inv)) => inv,
        Ok(None) => return Ok(AiRuntimeConfig::default()),
        Err(e) => return Err(map_app_error(e.into(), req_id)),
    };

    if invite.status == InviteStatus::Submitted {
        let conclusion = build_conclusion_summary(inv_repo.as_ref(), &invite, None).await;
        return Err(error_response_with_details(
            StatusCode::FORBIDDEN,
            "ASSESSMENT_SUBMITTED",
            "This test has finished and the workspace has been deleted.",
            false,
            req_id,
            Some(serde_json::json!({ "conclusion": conclusion })),
        ));
    }

    if invite.status == InviteStatus::Locked && action != WorkspaceAction::Finalize {
        let conclusion = build_conclusion_summary(inv_repo.as_ref(), &invite, None).await;
        return Err(error_response_with_details(
            StatusCode::FORBIDDEN,
            "ASSESSMENT_LOCKED",
            "Assessment locked because monitoring policy violations exceeded the allowed limit.",
            false,
            req_id,
            Some(serde_json::json!({ "conclusion": conclusion })),
        ));
    }

    if action != WorkspaceAction::Finalize
        && invite.monitoring_policy.enforce_timer_expiry
        && let Some(started_at) = invite.started_at
    {
        let deadline = started_at + chrono::Duration::minutes(i64::from(invite.duration_minutes));
        if chrono::Utc::now() >= deadline {
            if state.runtime.is_some()
                && let Some(conclusion) = auto_finalize_expired_invite(state, &invite).await
            {
                return Err(error_response_with_details(
                    StatusCode::FORBIDDEN,
                    "ASSESSMENT_SUBMITTED",
                    "Test time completed; assessment auto-submitted and workspace deleted.",
                    false,
                    req_id,
                    Some(serde_json::json!({ "conclusion": conclusion })),
                ));
            }
            return Err(error_response(
                StatusCode::FORBIDDEN,
                "ASSESSMENT_EXPIRED",
                "Assessment time has expired. Submit your final attempt or contact the recruiter.",
                false,
                req_id,
            ));
        }
    }

    let ai_mode = invite.monitoring_policy.effective_ai_mode().to_string();
    match action {
        WorkspaceAction::AskAi if ai_mode == "disabled" => {
            return Err(error_response(
                StatusCode::FORBIDDEN,
                "AI_DISABLED",
                "AI assistance is disabled by the recruiter for this assessment.",
                false,
                req_id,
            ));
        }
        WorkspaceAction::OpenTerminal if !invite.monitoring_policy.terminal_enabled => {
            return Err(error_response(
                StatusCode::FORBIDDEN,
                "TERMINAL_DISABLED",
                "Terminal access is disabled by the recruiter for this assessment.",
                false,
                req_id,
            ));
        }
        WorkspaceAction::StartPreview if !invite.monitoring_policy.preview_enabled => {
            return Err(error_response(
                StatusCode::FORBIDDEN,
                "PREVIEW_DISABLED",
                "Application preview is disabled by the recruiter for this assessment.",
                false,
                req_id,
            ));
        }
        _ => {}
    }

    let ai_cfg = AiRuntimeConfig {
        mode: ai_mode.clone(),
        behavior_profile: invite.monitoring_policy.effective_ai_behavior().to_string(),
        model: if invite.monitoring_policy.ai_model.trim().is_empty() {
            "gemini-3-flash-preview".to_string()
        } else {
            invite.monitoring_policy.ai_model.clone()
        },
        custom_instructions: invite.monitoring_policy.ai_custom_instructions.clone(),
    };
    Ok(ai_cfg)
}

async fn write_workspace_file(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(workspace_id): Path<Uuid>,
    Json(body): Json<WriteWorkspaceFileRequest>,
) -> Response {
    let req_id = request_id_from(&headers);
    let (ws, rt) = match authorize_workspace_runtime(&state, &auth, workspace_id, &req_id).await {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    if let Err(resp) =
        enforce_workspace_policy(&state, ws.workspace_id, WorkspaceAction::WriteFile, &req_id).await
    {
        return resp;
    }
    match rt.write_file(ws.workspace_id, body).await {
        Ok(file) => (StatusCode::OK, Json(file)).into_response(),
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn get_workspace_test_cases(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(workspace_id): Path<Uuid>,
) -> Response {
    let req_id = request_id_from(&headers);
    let (ws, rt) = match authorize_workspace_runtime(&state, &auth, workspace_id, &req_id).await {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    if let Err(resp) =
        enforce_workspace_policy(&state, ws.workspace_id, WorkspaceAction::Access, &req_id).await
    {
        return resp;
    }
    match rt.get_test_cases(ws.workspace_id).await {
        Ok(cases) => (StatusCode::OK, Json(cases)).into_response(),
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn run_workspace_tests(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(workspace_id): Path<Uuid>,
) -> Response {
    let req_id = request_id_from(&headers);
    let (ws, rt) = match authorize_workspace_runtime(&state, &auth, workspace_id, &req_id).await {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    if let Err(resp) =
        enforce_workspace_policy(&state, ws.workspace_id, WorkspaceAction::RunTests, &req_id).await
    {
        return resp;
    }
    match rt.run_tests(ws.workspace_id).await {
        Ok(out) => {
            if let Some(inv_repo) = &state.invites {
                let passed = out.cases.iter().filter(|c| c.status == "passed").count();
                let total = out.cases.len();
                let _ = inv_repo
                    .update_test_progress(
                        ws.workspace_id,
                        u32::try_from(passed).unwrap_or(0),
                        u32::try_from(total).unwrap_or(0),
                        chrono::Utc::now(),
                    )
                    .await;
                if let Ok(Some(inv)) = inv_repo.find_invite_by_workspace(ws.workspace_id).await {
                    let _ = inv_repo
                        .record_monitoring_event(&MonitoringEvent {
                            event_id: Uuid::new_v4(),
                            invite_id: inv.invite_id,
                            organization_id: inv.organization_id,
                            workspace_id: Some(ws.workspace_id),
                            event_type: "test_run".to_string(),
                            detail: format!(
                                "Public tests: {passed}/{total} passed (exit {})",
                                out.exit_code
                            ),
                            created_at: chrono::Utc::now(),
                        })
                        .await;
                }
            }
            (StatusCode::OK, Json(out)).into_response()
        }
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn start_workspace_preview(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(workspace_id): Path<Uuid>,
) -> Response {
    let req_id = request_id_from(&headers);
    let (ws, rt) = match authorize_workspace_runtime(&state, &auth, workspace_id, &req_id).await {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    if let Err(resp) = enforce_workspace_policy(
        &state,
        ws.workspace_id,
        WorkspaceAction::StartPreview,
        &req_id,
    )
    .await
    {
        return resp;
    }
    match rt.start_preview(ws.workspace_id).await {
        Ok(info) => (StatusCode::OK, Json(info)).into_response(),
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn stop_workspace_preview(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(workspace_id): Path<Uuid>,
) -> Response {
    let req_id = request_id_from(&headers);
    let (ws, rt) = match authorize_workspace_runtime(&state, &auth, workspace_id, &req_id).await {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    if let Err(resp) =
        enforce_workspace_policy(&state, ws.workspace_id, WorkspaceAction::Access, &req_id).await
    {
        return resp;
    }
    match rt.stop_preview(ws.workspace_id).await {
        Ok(info) => (StatusCode::OK, Json(info)).into_response(),
        Err(e) => map_app_error(e, &req_id),
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum TerminalClientMsg {
    Auth {
        token: String,
        rows: Option<u16>,
        cols: Option<u16>,
    },
    Input {
        data: String,
    },
    Resize {
        rows: u16,
        cols: u16,
    },
}

async fn workspace_terminal_ws(
    State(state): State<ApiState>,
    Path(workspace_id): Path<Uuid>,
    ws: WebSocketUpgrade,
) -> Response {
    ws.max_message_size(64 * 1024)
        .max_frame_size(64 * 1024)
        .on_upgrade(move |socket| handle_terminal_socket(state, workspace_id, socket))
}

async fn handle_terminal_socket(state: ApiState, workspace_id: Uuid, mut socket: WebSocket) {
    let auth_frame = tokio::time::timeout(Duration::from_secs(5), socket.recv()).await;
    let Ok(Some(Ok(Message::Text(first_text)))) = auth_frame else {
        let _ = socket
            .send(Message::Text(
                serde_json::json!({ "type": "error", "message": "authentication frame required" })
                    .to_string()
                    .into(),
            ))
            .await;
        return;
    };

    let Ok(TerminalClientMsg::Auth { token, rows, cols }) = serde_json::from_str(&first_text)
    else {
        let _ = socket
            .send(Message::Text(
                serde_json::json!({ "type": "error", "message": "invalid auth frame" })
                    .to_string()
                    .into(),
            ))
            .await;
        return;
    };

    let mut headers = HeaderMap::new();
    let Ok(header_val) = HeaderValue::from_str(&format!("Bearer {token}")) else {
        return;
    };
    headers.insert(http::header::AUTHORIZATION, header_val);

    let Ok(auth) = state.authenticator.authenticate(&headers).await else {
        let _ = socket
            .send(Message::Text(
                serde_json::json!({ "type": "error", "message": "unauthorized terminal session" })
                    .to_string()
                    .into(),
            ))
            .await;
        return;
    };

    let Ok(ws_meta) = state
        .control_plane
        .get_workspace_ref(
            &auth,
            auth.organization_id,
            WorkspaceId::from_uuid(workspace_id),
        )
        .await
    else {
        let _ = socket
            .send(Message::Text(
                serde_json::json!({ "type": "error", "message": "workspace forbidden or missing" })
                    .to_string()
                    .into(),
            ))
            .await;
        return;
    };

    if enforce_workspace_policy(
        &state,
        ws_meta.workspace_id,
        WorkspaceAction::OpenTerminal,
        "ws-terminal",
    )
    .await
    .is_err()
    {
        let _ = socket
            .send(Message::Text(
                serde_json::json!({
                    "type": "error",
                    "message": "terminal is disabled, expired, or locked for this assessment"
                })
                .to_string()
                .into(),
            ))
            .await;
        return;
    }

    let Some(rt) = state.runtime.as_ref().cloned() else {
        let _ = socket
            .send(Message::Text(
                serde_json::json!({ "type": "error", "message": "runtime disabled" })
                    .to_string()
                    .into(),
            ))
            .await;
        return;
    };

    let pty = match rt
        .open_terminal(
            ws_meta.workspace_id,
            rows.unwrap_or(24).clamp(4, 120),
            cols.unwrap_or(90).clamp(20, 300),
        )
        .await
    {
        Ok(p) => p,
        Err(err) => {
            let _ = socket
                .send(Message::Text(
                    serde_json::json!({ "type": "error", "message": err.to_string() })
                        .to_string()
                        .into(),
                ))
                .await;
            return;
        }
    };

    let _ = socket
        .send(Message::Text(
            serde_json::json!({ "type": "ready", "message": "On-demand workspace terminal connected\r\n" })
                .to_string()
                .into(),
        ))
        .await;

    let mut cursor = 0u64;
    let pty_notify = pty.output_notify();
    let mut fallback_tick = tokio::time::interval(Duration::from_millis(250));
    let mut policy_tick = tokio::time::interval(Duration::from_secs(5));
    let idle_deadline = tokio::time::sleep(Duration::from_secs(1800));
    tokio::pin!(idle_deadline);

    // Flush any bytes buffered during PTY startup before awaiting notifications.
    if let Ok((next_cursor, bytes)) = pty.poll_output(cursor).await
        && !bytes.is_empty()
    {
        cursor = next_cursor;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        if socket
            .send(Message::Text(
                serde_json::json!({ "type": "output", "data": text })
                    .to_string()
                    .into(),
            ))
            .await
            .is_err()
        {
            let _ = pty.close().await;
            return;
        }
    }

    loop {
        let wait_output = async {
            if let Some(ref notify) = pty_notify {
                notify.notified().await;
            } else {
                fallback_tick.tick().await;
            }
        };
        tokio::select! {
            _ = &mut idle_deadline => {
                let _ = socket.send(Message::Text(
                    serde_json::json!({ "type": "output", "data": "\r\n[terminal closed due to idle timeout to reclaim compute]\r\n" }).to_string().into()
                )).await;
                break;
            }
            _ = policy_tick.tick() => {
                if enforce_workspace_policy(
                    &state,
                    ws_meta.workspace_id,
                    WorkspaceAction::OpenTerminal,
                    "ws-terminal-tick",
                )
                .await
                .is_err()
                {
                    let _ = socket.send(Message::Text(
                        serde_json::json!({ "type": "error", "message": "terminal closed: assessment submitted, expired, or locked" })
                            .to_string()
                            .into(),
                    )).await;
                    break;
                }
            }
            _ = wait_output => {
                match pty.poll_output(cursor).await {
                    Ok((next_cursor, bytes)) if !bytes.is_empty() => {
                        cursor = next_cursor;
                        let text = String::from_utf8_lossy(&bytes).into_owned();
                        if socket.send(Message::Text(
                            serde_json::json!({ "type": "output", "data": text }).to_string().into()
                        )).await.is_err() {
                            break;
                        }
                    }
                    Ok((next_cursor, _)) => {
                        cursor = next_cursor;
                    }
                    Err(_) => break,
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Text(txt))) => {
                        idle_deadline.as_mut().reset(tokio::time::Instant::now() + Duration::from_secs(1800));
                        if let Ok(msg) = serde_json::from_str::<TerminalClientMsg>(&txt) {
                            match msg {
                                TerminalClientMsg::Input { data } => {
                                    if pty.write_input(data.as_bytes()).await.is_err() {
                                        break;
                                    }
                                }
                                TerminalClientMsg::Resize { rows, cols } => {
                                    let _ = pty.resize(rows.clamp(4, 120), cols.clamp(20, 300)).await;
                                }
                                TerminalClientMsg::Auth { .. } => {}
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                    Some(Ok(_)) => {}
                }
            }
        }
    }

    let _ = pty.close().await;
}

const ALLOWED_AI_MODELS: &[&str] = &[
    "gemini-3-flash-preview",
    "nvidia/nemotron-3.5-super-vl-120b-a12b",
    "gemini-3.5-flash-lite",
    "gemini-flash-latest",
    "gemini-3.1-pro-preview",
    "gemini-pro-latest",
];

fn apply_requested_model(
    ai_cfg: &mut AiRuntimeConfig,
    requested: Option<&str>,
) -> Result<(), String> {
    let Some(raw) = requested.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    if !ALLOWED_AI_MODELS.contains(&raw) {
        return Err(format!("unsupported AI model requested: {raw}"));
    }
    ai_cfg.model = raw.to_string();
    Ok(())
}

async fn ask_workspace_ai(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(workspace_id): Path<Uuid>,
    Json(body): Json<AiQuestionRequest>,
) -> Response {
    let req_id = request_id_from(&headers);
    let (ws, rt) = match authorize_workspace_runtime(&state, &auth, workspace_id, &req_id).await {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    let mut ai_cfg =
        match enforce_workspace_policy(&state, ws.workspace_id, WorkspaceAction::AskAi, &req_id)
            .await
        {
            Ok(cfg) => cfg,
            Err(resp) => return resp,
        };
    if let Err(msg) = apply_requested_model(&mut ai_cfg, body.model.as_deref()) {
        return error_response(
            StatusCode::BAD_REQUEST,
            "INVALID_AI_MODEL",
            &msg,
            false,
            &req_id,
        );
    }
    let audit_mode_label = format!("{}:{}", ai_cfg.mode, ai_cfg.behavior_profile);
    match rt
        .ask_ai(&auth, ws.workspace_id, ai_cfg, body.clone())
        .await
    {
        Ok(ans) => {
            persist_ai_audit(&state, &ws, &audit_mode_label, &body.question, &ans).await;
            (StatusCode::OK, Json(ans)).into_response()
        }
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn persist_ai_audit(
    state: &ApiState,
    ws: &WorkspaceMetadata,
    audit_mode_label: &str,
    question: &str,
    ans: &AiQuestionResponse,
) {
    let Some(inv_repo) = &state.invites else {
        return;
    };
    let inv_id = inv_repo
        .find_invite_by_workspace(ws.workspace_id)
        .await
        .ok()
        .flatten()
        .map(|i| i.invite_id);
    let edits_json = serde_json::json!({
        "edits": ans.proposed_edits,
        "agent_steps": ans.agent_steps,
    });
    let _ = inv_repo
        .record_ai_audit_log(&AiAuditLogRecord {
            audit_id: Uuid::new_v4(),
            invite_id: inv_id,
            organization_id: ws.organization_id,
            workspace_id: ws.workspace_id,
            candidate_id: ws.candidate_id,
            policy_mode: audit_mode_label.to_string(),
            model: ans.model.clone(),
            question: question.to_string(),
            answer: ans.answer.clone(),
            proposed_edits_json: edits_json,
            total_tokens: ans.total_tokens,
            created_at: chrono::Utc::now(),
        })
        .await;
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum AiWsClientMsg {
    Ask {
        token: String,
        question: String,
        #[serde(default)]
        active_file: Option<String>,
        #[serde(default)]
        context_files: Vec<String>,
        #[serde(default)]
        model: Option<String>,
        #[serde(default)]
        history: Option<Vec<AiHistoryTurnDto>>,
    },
}

async fn workspace_ai_ws(
    ws_upgrade: WebSocketUpgrade,
    State(state): State<ApiState>,
    Path(workspace_id): Path<Uuid>,
) -> Response {
    ws_upgrade
        .max_message_size(128 * 1024)
        .max_frame_size(64 * 1024)
        .on_upgrade(move |socket| handle_ai_ws(socket, state, workspace_id))
}

async fn handle_ai_ws(mut socket: WebSocket, state: ApiState, workspace_id: Uuid) {
    let auth_frame = tokio::time::timeout(Duration::from_secs(5), socket.recv()).await;
    let Ok(Some(Ok(Message::Text(first_text)))) = auth_frame else {
        let _ = socket
            .send(Message::Text(
                serde_json::json!({ "type": "error", "message": "authentication frame required" })
                    .to_string()
                    .into(),
            ))
            .await;
        return;
    };
    let Ok(AiWsClientMsg::Ask {
        token,
        question,
        active_file,
        context_files,
        model,
        history,
    }) = serde_json::from_str(&first_text)
    else {
        let _ = socket
            .send(Message::Text(
                serde_json::json!({ "type": "error", "message": "invalid AI WebSocket request" })
                    .to_string()
                    .into(),
            ))
            .await;
        return;
    };

    let mut headers = HeaderMap::new();
    let Ok(header_val) = HeaderValue::from_str(&format!("Bearer {token}")) else {
        return;
    };
    headers.insert(http::header::AUTHORIZATION, header_val);

    let Ok(auth) = state.authenticator.authenticate(&headers).await else {
        let _ = socket
            .send(Message::Text(
                serde_json::json!({ "type": "error", "message": "unauthorized AI session" })
                    .to_string()
                    .into(),
            ))
            .await;
        return;
    };

    let Ok(ws_meta) = state
        .control_plane
        .get_workspace_ref(
            &auth,
            auth.organization_id,
            WorkspaceId::from_uuid(workspace_id),
        )
        .await
    else {
        let _ = socket
            .send(Message::Text(
                serde_json::json!({ "type": "error", "message": "workspace forbidden or missing" })
                    .to_string()
                    .into(),
            ))
            .await;
        return;
    };

    let mut ai_cfg = match enforce_workspace_policy(
        &state,
        ws_meta.workspace_id,
        WorkspaceAction::AskAi,
        "ws-ai",
    )
    .await
    {
        Ok(cfg) => cfg,
        Err(_) => {
            let _ = socket
                .send(Message::Text(
                    serde_json::json!({
                        "type": "error",
                        "message": "AI assistant is disabled, expired, or locked for this assessment"
                    })
                    .to_string()
                    .into(),
                ))
                .await;
            return;
        }
    };
    if let Err(msg) = apply_requested_model(&mut ai_cfg, model.as_deref()) {
        let _ = socket
            .send(Message::Text(
                serde_json::json!({ "type": "error", "message": msg })
                    .to_string()
                    .into(),
            ))
            .await;
        return;
    }

    let Some(rt) = state.runtime.as_ref().cloned() else {
        let _ = socket
            .send(Message::Text(
                serde_json::json!({ "type": "error", "message": "runtime disabled" })
                    .to_string()
                    .into(),
            ))
            .await;
        return;
    };

    let audit_mode_label = format!("{}:{}", ai_cfg.mode, ai_cfg.behavior_profile);
    let req_payload = AiQuestionRequest {
        question: question.clone(),
        active_file,
        context_files,
        model,
        history,
    };

    let (tx, mut rx) = tokio::sync::mpsc::channel::<AiStreamChunkDto>(64);
    let rt_clone = rt.clone();
    let auth_clone = auth.clone();
    let ws_id = ws_meta.workspace_id;
    let handle = tokio::spawn(async move {
        rt_clone
            .ask_ai_stream(&auth_clone, ws_id, ai_cfg, req_payload, tx)
            .await
    });

    loop {
        tokio::select! {
            chunk = rx.recv() => {
                match chunk {
                    Some(ev) => {
                        if let Ok(txt) = serde_json::to_string(&ev)
                            && socket.send(Message::Text(txt.into())).await.is_err()
                        {
                            handle.abort();
                            return;
                        }
                    }
                    None => break,
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => {
                        handle.abort();
                        return;
                    }
                    _ => {}
                }
            }
        }
    }

    match handle.await {
        Ok(Ok(ans)) => {
            if enforce_workspace_policy(&state, ws_id, WorkspaceAction::AskAi, "ws-ai-finish")
                .await
                .is_err()
            {
                let _ = socket
                    .send(Message::Text(
                        serde_json::json!({ "type": "error", "message": "assessment closed before AI turn finished" })
                            .to_string()
                            .into(),
                    ))
                    .await;
                return;
            }
            persist_ai_audit(&state, &ws_meta, &audit_mode_label, &question, &ans).await;
            let _ = socket
                .send(Message::Text(
                    serde_json::json!({ "type": "done", "response": ans })
                        .to_string()
                        .into(),
                ))
                .await;
        }
        Ok(Err(e)) => {
            let _ = socket
                .send(Message::Text(
                    serde_json::json!({ "type": "error", "message": e.to_string() })
                        .to_string()
                        .into(),
                ))
                .await;
        }
        Err(join_err) => {
            let _ = socket
                .send(Message::Text(
                    serde_json::json!({ "type": "error", "message": format!("agent aborted: {join_err}") })
                        .to_string()
                        .into(),
                ))
                .await;
        }
    }
}

async fn get_workspace_ai_history(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(workspace_id): Path<Uuid>,
) -> Response {
    let req_id = request_id_from(&headers);
    let ws = match state
        .control_plane
        .get_workspace_ref(
            &auth,
            auth.organization_id,
            WorkspaceId::from_uuid(workspace_id),
        )
        .await
    {
        Ok(w) => w,
        Err(e) => return map_app_error(e, &req_id),
    };
    if let Err(e) = auth.require_workspace(ws.organization_id, ws.candidate_id, ws.workspace_id) {
        return map_app_error(ApplicationError::Security(e), &req_id);
    }
    if let Err(resp) =
        enforce_workspace_policy(&state, ws.workspace_id, WorkspaceAction::Access, &req_id).await
    {
        return resp;
    }
    let Some(inv_repo) = &state.invites else {
        return (StatusCode::OK, Json(serde_json::json!([]))).into_response();
    };
    let Ok(Some(inv)) = inv_repo.find_invite_by_workspace(ws.workspace_id).await else {
        return (StatusCode::OK, Json(serde_json::json!([]))).into_response();
    };
    let mut logs = match inv_repo
        .list_ai_audits_for_invite(inv.invite_id, ws.organization_id)
        .await
    {
        Ok(items) => items,
        Err(e) => return map_app_error(e.into(), &req_id),
    };
    // Reverse to chronological order and strip hidden behavior calibration flags.
    logs.reverse();
    let sanitized: Vec<serde_json::Value> = logs
        .into_iter()
        .map(|l| {
            let edits = l
                .proposed_edits_json
                .get("edits")
                .cloned()
                .unwrap_or_else(|| serde_json::json!([]));
            let steps = l
                .proposed_edits_json
                .get("agent_steps")
                .cloned()
                .unwrap_or_else(|| serde_json::json!([]));
            serde_json::json!({
                "audit_id": l.audit_id,
                "question": l.question,
                "answer": l.answer,
                "model": l.model,
                "total_tokens": l.total_tokens,
                "proposed_edits": edits,
                "agent_steps": steps,
                "created_at": l.created_at,
            })
        })
        .collect();
    (StatusCode::OK, Json(sanitized)).into_response()
}

async fn search_workspace(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(workspace_id): Path<Uuid>,
    Query(query): Query<SearchWorkspaceQuery>,
) -> Response {
    let req_id = request_id_from(&headers);
    let (ws, rt) = match authorize_workspace_runtime(&state, &auth, workspace_id, &req_id).await {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    if let Err(resp) =
        enforce_workspace_policy(&state, ws.workspace_id, WorkspaceAction::Access, &req_id).await
    {
        return resp;
    }
    match rt.search_workspace_files(ws.workspace_id, &query.q).await {
        Ok(hits) => (StatusCode::OK, Json(hits)).into_response(),
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn evaluate_workspace_hidden(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(workspace_id): Path<Uuid>,
) -> Response {
    let req_id = request_id_from(&headers);
    let (ws, rt) = match authorize_workspace_runtime(&state, &auth, workspace_id, &req_id).await {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    if let Err(resp) =
        enforce_workspace_policy(&state, ws.workspace_id, WorkspaceAction::RunTests, &req_id).await
    {
        return resp;
    }
    let ver = match state
        .control_plane
        .get_assessment_version(&auth, auth.organization_id, ws.assessment_version_id)
        .await
    {
        Ok(v) => v,
        Err(e) => return map_app_error(e, &req_id),
    };
    match rt.evaluate_hidden(&auth, &ws, &ver).await {
        Ok(res) => {
            if let Some(inv_repo) = &state.invites
                && let Ok(Some(inv)) = inv_repo.find_invite_by_workspace(ws.workspace_id).await
            {
                let p = res["evaluation"]["passed_tests"].as_u64().unwrap_or(0);
                let t = res["evaluation"]["total_tests"].as_u64().unwrap_or(0);
                let _ = inv_repo
                    .record_monitoring_event(&MonitoringEvent {
                        event_id: Uuid::new_v4(),
                        invite_id: inv.invite_id,
                        organization_id: inv.organization_id,
                        workspace_id: Some(ws.workspace_id),
                        event_type: "hidden_check".to_string(),
                        detail: format!(
                            "Hidden test check: {p}/{t} passed (assessment still active)"
                        ),
                        created_at: chrono::Utc::now(),
                    })
                    .await;
            }
            (StatusCode::OK, Json(res)).into_response()
        }
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn finalize_workspace(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(workspace_id): Path<Uuid>,
) -> Response {
    let req_id = request_id_from(&headers);
    let idem = match extract_idempotency_key(&headers, &req_id) {
        Ok(k) => k,
        Err(resp) => return resp,
    };
    let ws = match state
        .control_plane
        .get_workspace_ref(
            &auth,
            auth.organization_id,
            WorkspaceId::from_uuid(workspace_id),
        )
        .await
    {
        Ok(w) => w,
        Err(e) => return map_app_error(e, &req_id),
    };
    let Some(rt) = &state.runtime else {
        return error_response(
            StatusCode::NOT_IMPLEMENTED,
            "RUNTIME_DISABLED",
            "interactive runtime port not configured",
            false,
            &req_id,
        );
    };
    if let Err(resp) =
        enforce_workspace_policy(&state, ws.workspace_id, WorkspaceAction::Finalize, &req_id).await
    {
        return resp;
    }
    match finalize_and_record_submission(&state, &auth, &ws, rt, idem, None).await {
        Ok(res) => (StatusCode::ACCEPTED, Json(res)).into_response(),
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn reset_workspace_code_handler(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(workspace_id): Path<Uuid>,
) -> Response {
    let req_id = request_id_from(&headers);
    let (ws, rt) = match authorize_workspace_runtime(&state, &auth, workspace_id, &req_id).await {
        Ok(pair) => pair,
        Err(resp) => return resp,
    };
    if let Err(resp) =
        enforce_workspace_policy(&state, ws.workspace_id, WorkspaceAction::ResetCode, &req_id).await
    {
        return resp;
    }
    let ver = match state
        .control_plane
        .get_assessment_version(&auth, auth.organization_id, ws.assessment_version_id)
        .await
    {
        Ok(v) => v,
        Err(e) => return map_app_error(e, &req_id),
    };
    match rt.reset_workspace_code(ws.workspace_id, &ver).await {
        Ok(info) => {
            if let Some(inv_repo) = &state.invites
                && let Ok(Some(inv)) = inv_repo.find_invite_by_workspace(ws.workspace_id).await
            {
                let _ = inv_repo
                    .record_monitoring_event(&MonitoringEvent {
                        event_id: Uuid::new_v4(),
                        invite_id: inv.invite_id,
                        organization_id: inv.organization_id,
                        workspace_id: Some(ws.workspace_id),
                        event_type: "code_reset".to_string(),
                        detail: "Candidate reset starter code".to_string(),
                        created_at: chrono::Utc::now(),
                    })
                    .await;
            }
            (StatusCode::OK, Json(info)).into_response()
        }
        Err(e) => map_app_error(e, &req_id),
    }
}

#[derive(Debug, Deserialize)]
struct CreateInviteBody {
    assessment_id: Uuid,
    #[serde(default)]
    assessment_version_id: Option<Uuid>,
    candidate_email: String,
    candidate_name: String,
    #[serde(default)]
    monitoring_policy: Option<MonitoringPolicy>,
}

#[derive(Debug, Deserialize)]
struct CandidateLoginBody {
    invite_code: String,
    email: String,
}

#[derive(Debug, Deserialize)]
struct InviteInfoQuery {
    invite: String,
}

#[derive(Debug, Deserialize)]
struct RecordEventBody {
    event_type: String,
    detail: String,
}

async fn create_invite(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Json(body): Json<CreateInviteBody>,
) -> Response {
    let req_id = request_id_from(&headers);
    if let Err(e) = auth.require_recruiter(auth.organization_id) {
        return map_app_error(ApplicationError::Security(e), &req_id);
    }
    let Some(inv_repo) = &state.invites else {
        return error_response(
            StatusCode::NOT_IMPLEMENTED,
            "INVITES_DISABLED",
            "invite persistence store not configured",
            false,
            &req_id,
        );
    };
    let email = body.candidate_email.trim().to_ascii_lowercase();
    if !email.contains('@') {
        return error_response(
            StatusCode::BAD_REQUEST,
            "INVALID_EMAIL",
            "Valid candidate email is required",
            false,
            &req_id,
        );
    }

    let assessment = match state
        .control_plane
        .get_assessment(
            &auth,
            auth.organization_id,
            AssessmentId::from_uuid(body.assessment_id),
        )
        .await
    {
        Ok(a) => a,
        Err(e) => return map_app_error(e, &req_id),
    };
    let ver = match body.assessment_version_id {
        Some(ver_id) => {
            state
                .control_plane
                .get_assessment_version(
                    &auth,
                    auth.organization_id,
                    AssessmentVersionId::from_uuid(ver_id),
                )
                .await
        }
        None => {
            state
                .control_plane
                .get_latest_assessment_version(
                    &auth,
                    auth.organization_id,
                    AssessmentId::from_uuid(body.assessment_id),
                )
                .await
        }
    };
    let ver = match ver {
        Ok(v) => v,
        Err(e) => return map_app_error(e, &req_id),
    };

    let invite_id = Uuid::new_v4();
    let suffix = Uuid::new_v4().simple().to_string();
    let invite_code = format!("HR-{}", suffix[..16].to_ascii_uppercase());
    let invite = CandidateInvite {
        invite_id,
        invite_code,
        organization_id: auth.organization_id,
        assessment_id: assessment.assessment_id,
        assessment_version_id: ver.assessment_version_id,
        assessment_title: assessment.title,
        duration_minutes: assessment.duration_minutes,
        candidate_id: CandidateId::new_v4(),
        candidate_email: email,
        candidate_name: if body.candidate_name.trim().is_empty() {
            "Candidate".to_string()
        } else {
            body.candidate_name.trim().to_string()
        },
        status: InviteStatus::Invited,
        session_id: None,
        workspace_id: None,
        monitoring_policy: body.monitoring_policy.unwrap_or_default(),
        tab_switch_count: 0,
        paste_event_count: 0,
        reset_count: 0,
        last_test_passed: 0,
        last_test_total: 0,
        submission_score: None,
        last_heartbeat_at: None,
        started_at: None,
        submitted_at: None,
        created_at: chrono::Utc::now(),
    };

    match inv_repo.create_invite(&invite).await {
        Ok(()) => (StatusCode::CREATED, Json(invite)).into_response(),
        Err(e) => map_app_error(e.into(), &req_id),
    }
}

async fn list_invites(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id_from(&headers);
    if let Err(e) = auth.require_recruiter(auth.organization_id) {
        return map_app_error(ApplicationError::Security(e), &req_id);
    }
    let Some(inv_repo) = &state.invites else {
        return (StatusCode::OK, Json(Vec::<CandidateInvite>::new())).into_response();
    };
    match inv_repo.list_invites(auth.organization_id).await {
        Ok(list) => (StatusCode::OK, Json(list)).into_response(),
        Err(e) => map_app_error(e.into(), &req_id),
    }
}

async fn update_invite_monitoring(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(invite_id): Path<Uuid>,
    Json(policy): Json<MonitoringPolicy>,
) -> Response {
    let req_id = request_id_from(&headers);
    if let Err(e) = auth.require_recruiter(auth.organization_id) {
        return map_app_error(ApplicationError::Security(e), &req_id);
    }
    let Some(inv_repo) = &state.invites else {
        return error_response(
            StatusCode::NOT_IMPLEMENTED,
            "INVITES_DISABLED",
            "invite persistence store not configured",
            false,
            &req_id,
        );
    };
    match inv_repo
        .update_monitoring_policy(invite_id, auth.organization_id, &policy)
        .await
    {
        Ok(updated) => (StatusCode::OK, Json(updated)).into_response(),
        Err(e) => map_app_error(e.into(), &req_id),
    }
}

async fn list_invite_events(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(invite_id): Path<Uuid>,
) -> Response {
    let req_id = request_id_from(&headers);
    if let Err(e) = auth.require_recruiter(auth.organization_id) {
        return map_app_error(ApplicationError::Security(e), &req_id);
    }
    let Some(inv_repo) = &state.invites else {
        return (StatusCode::OK, Json(Vec::<MonitoringEvent>::new())).into_response();
    };
    match inv_repo
        .list_monitoring_events(invite_id, auth.organization_id)
        .await
    {
        Ok(list) => (StatusCode::OK, Json(list)).into_response(),
        Err(e) => map_app_error(e.into(), &req_id),
    }
}

async fn get_invite_dossier(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(invite_id): Path<Uuid>,
) -> Response {
    let req_id = request_id_from(&headers);
    if let Err(e) = auth.require_recruiter(auth.organization_id) {
        return map_app_error(ApplicationError::Security(e), &req_id);
    }
    let Some(inv_repo) = &state.invites else {
        return error_response(
            StatusCode::NOT_IMPLEMENTED,
            "INVITES_DISABLED",
            "invite persistence store not configured",
            false,
            &req_id,
        );
    };
    let invite = match inv_repo.get_invite(invite_id).await {
        Ok(Some(i)) if i.organization_id == auth.organization_id => i,
        Ok(Some(_)) | Ok(None) => {
            return error_response(
                StatusCode::NOT_FOUND,
                "NOT_FOUND",
                "invite not found",
                false,
                &req_id,
            );
        }
        Err(e) => return map_app_error(e.into(), &req_id),
    };

    let events = inv_repo
        .list_monitoring_events(invite_id, auth.organization_id)
        .await
        .unwrap_or_default();
    let ai_logs = inv_repo
        .list_ai_audits_for_invite(invite_id, auth.organization_id)
        .await
        .unwrap_or_default();
    let submissions = inv_repo
        .list_submissions_for_invite(invite_id, auth.organization_id)
        .await
        .unwrap_or_default();

    let mut live_code_diff = None;
    if let (Some(ws_id), Some(rt)) = (invite.workspace_id, &state.runtime)
        && let Ok(ver) = state
            .control_plane
            .get_assessment_version(&auth, auth.organization_id, invite.assessment_version_id)
            .await
        && let Ok(diff) = rt.compute_workspace_code_diff(ws_id, &ver).await
    {
        live_code_diff = Some(diff);
    }

    (
        StatusCode::OK,
        Json(serde_json::json!({
            "invite": invite,
            "events": events,
            "ai_logs": ai_logs,
            "submissions": submissions,
            "live_code_diff": live_code_diff,
        })),
    )
        .into_response()
}

async fn reset_invite_session(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(invite_id): Path<Uuid>,
) -> Response {
    let req_id = request_id_from(&headers);
    if let Err(e) = auth.require_recruiter(auth.organization_id) {
        return map_app_error(ApplicationError::Security(e), &req_id);
    }
    let Some(inv_repo) = &state.invites else {
        return error_response(
            StatusCode::NOT_IMPLEMENTED,
            "INVITES_DISABLED",
            "invite persistence store not configured",
            false,
            &req_id,
        );
    };
    let (updated, prev_ws) = match inv_repo
        .reset_invite_session(invite_id, auth.organization_id, chrono::Utc::now())
        .await
    {
        Ok(res) => res,
        Err(e) => return map_app_error(e.into(), &req_id),
    };
    if let (Some(ws_id), Some(rt)) = (prev_ws, &state.runtime) {
        let _ = rt.reset_workspace(ws_id).await;
    }
    let _ = inv_repo
        .record_monitoring_event(&MonitoringEvent {
            event_id: Uuid::new_v4(),
            invite_id: updated.invite_id,
            organization_id: updated.organization_id,
            workspace_id: None,
            event_type: "reset".to_string(),
            detail: format!(
                "Recruiter reset test session (reset #{})",
                updated.reset_count
            ),
            created_at: chrono::Utc::now(),
        })
        .await;
    (StatusCode::OK, Json(updated)).into_response()
}

async fn delete_invite_handler(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(invite_id): Path<Uuid>,
) -> Response {
    let req_id = request_id_from(&headers);
    if let Err(e) = auth.require_recruiter(auth.organization_id) {
        return map_app_error(ApplicationError::Security(e), &req_id);
    }
    let Some(inv_repo) = &state.invites else {
        return error_response(
            StatusCode::NOT_IMPLEMENTED,
            "INVITES_DISABLED",
            "invite persistence store not configured",
            false,
            &req_id,
        );
    };
    let deleted = match inv_repo
        .delete_invite(invite_id, auth.organization_id)
        .await
    {
        Ok(Some(res)) => res,
        Ok(None) => {
            return error_response(
                StatusCode::NOT_FOUND,
                "NOT_FOUND",
                "invite not found",
                false,
                &req_id,
            );
        }
        Err(e) => return map_app_error(e.into(), &req_id),
    };
    let (ws_opt, _sess_opt, _cand_id, cand_email) = deleted;
    if let (Some(ws_id), Some(rt)) = (ws_opt, &state.runtime) {
        let _ = rt.reset_workspace(ws_id).await;
    }
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "deleted": true,
            "invite_id": invite_id,
            "candidate_email": cand_email,
        })),
    )
        .into_response()
}

async fn lock_invite_handler(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(invite_id): Path<Uuid>,
) -> Response {
    let req_id = request_id_from(&headers);
    if let Err(e) = auth.require_recruiter(auth.organization_id) {
        return map_app_error(ApplicationError::Security(e), &req_id);
    }
    let Some(inv_repo) = &state.invites else {
        return error_response(
            StatusCode::NOT_IMPLEMENTED,
            "INVITES_DISABLED",
            "invite persistence store not configured",
            false,
            &req_id,
        );
    };
    let updated = match inv_repo
        .lock_invite_session(invite_id, auth.organization_id, chrono::Utc::now())
        .await
    {
        Ok(u) => u,
        Err(e) => return map_app_error(e.into(), &req_id),
    };
    if let (Some(ws_id), Some(rt)) = (updated.workspace_id, &state.runtime) {
        let _ = rt.stop_preview(ws_id).await;
    }
    let _ = inv_repo
        .record_monitoring_event(&MonitoringEvent {
            event_id: Uuid::new_v4(),
            invite_id: updated.invite_id,
            organization_id: updated.organization_id,
            workspace_id: updated.workspace_id,
            event_type: "recruiter_lock".to_string(),
            detail: "Recruiter force-closed and locked active candidate session".to_string(),
            created_at: chrono::Utc::now(),
        })
        .await;
    (StatusCode::OK, Json(updated)).into_response()
}

async fn delete_assessment_handler(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(assessment_id): Path<Uuid>,
) -> Response {
    let req_id = request_id_from(&headers);
    if let Err(e) = auth.require_recruiter(auth.organization_id) {
        return map_app_error(ApplicationError::Security(e), &req_id);
    }
    let Some(inv_repo) = &state.invites else {
        return error_response(
            StatusCode::NOT_IMPLEMENTED,
            "INVITES_DISABLED",
            "invite persistence store not configured",
            false,
            &req_id,
        );
    };
    let ws_ids = match inv_repo
        .delete_assessment(AssessmentId::from_uuid(assessment_id), auth.organization_id)
        .await
    {
        Ok(ids) => ids,
        Err(e) => return map_app_error(e.into(), &req_id),
    };
    if let Some(rt) = &state.runtime {
        for ws_id in ws_ids {
            let _ = rt.reset_workspace(ws_id).await;
        }
    }
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "deleted": true,
            "assessment_id": assessment_id,
        })),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
struct AddAiKeyBody {
    api_key: String,
}

async fn list_ai_keys_handler(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
) -> Response {
    let req_id = request_id_from(&headers);
    if let Err(e) = auth.require_recruiter(auth.organization_id) {
        return map_app_error(ApplicationError::Security(e), &req_id);
    }
    let Some(rt) = &state.runtime else {
        return (StatusCode::OK, Json(serde_json::json!([]))).into_response();
    };
    match rt.list_ai_keys().await {
        Ok(keys) => (StatusCode::OK, Json(keys)).into_response(),
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn add_ai_key_handler(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Json(body): Json<AddAiKeyBody>,
) -> Response {
    let req_id = request_id_from(&headers);
    if let Err(e) = auth.require_recruiter(auth.organization_id) {
        return map_app_error(ApplicationError::Security(e), &req_id);
    }
    let Some(rt) = &state.runtime else {
        return error_response(
            StatusCode::NOT_IMPLEMENTED,
            "RUNTIME_DISABLED",
            "runtime disabled",
            false,
            &req_id,
        );
    };
    match rt.add_ai_key(&body.api_key).await {
        Ok(added) => (StatusCode::CREATED, Json(added)).into_response(),
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn remove_ai_key_handler(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(key_id): Path<String>,
) -> Response {
    let req_id = request_id_from(&headers);
    if let Err(e) = auth.require_recruiter(auth.organization_id) {
        return map_app_error(ApplicationError::Security(e), &req_id);
    }
    let Some(rt) = &state.runtime else {
        return error_response(
            StatusCode::NOT_IMPLEMENTED,
            "RUNTIME_DISABLED",
            "runtime disabled",
            false,
            &req_id,
        );
    };
    match rt.remove_ai_key(&key_id).await {
        Ok(removed) => (
            StatusCode::OK,
            Json(serde_json::json!({ "deleted": removed, "id": key_id })),
        )
            .into_response(),
        Err(e) => map_app_error(e, &req_id),
    }
}

async fn get_candidate_invite_info(
    State(state): State<ApiState>,
    Extension(limiter): Extension<Arc<FixedWindowRateLimiter>>,
    headers: HeaderMap,
    Query(query): Query<InviteInfoQuery>,
) -> Response {
    let req_id = request_id_from(&headers);
    let rate_key = client_rate_key(&headers, "invite_info", None);
    if let Err(retry_secs) = limiter.check(&rate_key, 25, Duration::from_secs(60)) {
        return error_response(
            StatusCode::TOO_MANY_REQUESTS,
            "RATE_LIMITED",
            &format!("Too many invite lookups; retry in {retry_secs}s"),
            true,
            &req_id,
        );
    }
    let Some(inv_repo) = &state.invites else {
        return error_response(
            StatusCode::NOT_IMPLEMENTED,
            "INVITES_DISABLED",
            "invite persistence store not configured",
            false,
            &req_id,
        );
    };
    match inv_repo.find_invite_by_code(&query.invite).await {
        Ok(Some(inv)) => (
            StatusCode::OK,
            Json(serde_json::json!({
                "invite_code": inv.invite_code,
                "assessment_title": inv.assessment_title,
                "duration_minutes": inv.duration_minutes,
                "status": inv.status,
                "monitoring_policy": inv.monitoring_policy,
            })),
        )
            .into_response(),
        Ok(None) => error_response(
            StatusCode::NOT_FOUND,
            "INVITE_NOT_FOUND",
            "Invitation code not found",
            false,
            &req_id,
        ),
        Err(e) => map_app_error(e.into(), &req_id),
    }
}

async fn build_conclusion_summary(
    inv_repo: &dyn InviteMonitoringRepository,
    inv: &CandidateInvite,
    summary_override: Option<String>,
) -> serde_json::Value {
    let ai_logs = inv_repo
        .list_ai_audits_for_invite(inv.invite_id, inv.organization_id)
        .await
        .unwrap_or_default();
    let total_ai_tokens: u64 = ai_logs.iter().map(|l| u64::from(l.total_tokens)).sum();
    let submissions = inv_repo
        .list_submissions_for_invite(inv.invite_id, inv.organization_id)
        .await
        .unwrap_or_default();
    let last_summary = summary_override.or_else(|| {
        submissions
            .first()
            .map(|s| s.candidate_visible_summary.clone())
    });
    serde_json::json!({
        "invite_id": inv.invite_id,
        "invite_code": inv.invite_code,
        "assessment_title": inv.assessment_title,
        "candidate_name": inv.candidate_name,
        "candidate_email": inv.candidate_email,
        "status": inv.status,
        "started_at": inv.started_at,
        "submitted_at": inv.submitted_at,
        "duration_minutes": inv.duration_minutes,
        "submission_score": inv.submission_score,
        "last_test_passed": inv.last_test_passed,
        "last_test_total": inv.last_test_total,
        "tab_switch_count": inv.tab_switch_count,
        "paste_event_count": inv.paste_event_count,
        "ai_turns_count": ai_logs.len(),
        "total_ai_tokens": total_ai_tokens,
        "last_submission_summary": last_summary,
    })
}

async fn get_candidate_conclusion(
    State(state): State<ApiState>,
    Extension(limiter): Extension<Arc<FixedWindowRateLimiter>>,
    headers: HeaderMap,
    Json(body): Json<CandidateLoginBody>,
) -> Response {
    let req_id = request_id_from(&headers);
    let normalized_email = body.email.trim().to_ascii_lowercase();
    let rate_key = client_rate_key(&headers, "cand_conclusion", Some(&normalized_email));
    if let Err(retry_secs) = limiter.check(&rate_key, 20, Duration::from_secs(60)) {
        return error_response(
            StatusCode::TOO_MANY_REQUESTS,
            "RATE_LIMITED",
            &format!("Too many requests; retry in {retry_secs}s"),
            true,
            &req_id,
        );
    }
    let Some(inv_repo) = &state.invites else {
        return error_response(
            StatusCode::NOT_IMPLEMENTED,
            "INVITES_DISABLED",
            "invite persistence store not configured",
            false,
            &req_id,
        );
    };
    let Ok(Some(inv)) = inv_repo.find_invite_by_code(&body.invite_code).await else {
        return error_response(
            StatusCode::UNAUTHORIZED,
            "INVALID_INVITE",
            "Invalid assessment invite code",
            false,
            &req_id,
        );
    };
    if normalized_email.is_empty() || normalized_email != inv.candidate_email {
        return error_response(
            StatusCode::UNAUTHORIZED,
            "EMAIL_NOT_AUTHORIZED",
            "Email does not match the invited candidate",
            false,
            &req_id,
        );
    }
    if inv.status != InviteStatus::Submitted && inv.status != InviteStatus::Locked {
        return error_response(
            StatusCode::CONFLICT,
            "ASSESSMENT_NOT_FINISHED",
            "Assessment is still active",
            false,
            &req_id,
        );
    }
    let conclusion = build_conclusion_summary(inv_repo.as_ref(), &inv, None).await;
    (
        StatusCode::OK,
        Json(serde_json::json!({ "conclusion": conclusion })),
    )
        .into_response()
}

async fn candidate_login(
    State(state): State<ApiState>,
    Extension(limiter): Extension<Arc<FixedWindowRateLimiter>>,
    headers: HeaderMap,
    Json(body): Json<CandidateLoginBody>,
) -> Response {
    let req_id = request_id_from(&headers);
    let normalized_email = body.email.trim().to_ascii_lowercase();
    let rate_key = client_rate_key(&headers, "cand_login", Some(&normalized_email));
    if let Err(retry_secs) = limiter.check(&rate_key, 20, Duration::from_secs(60)) {
        return error_response(
            StatusCode::TOO_MANY_REQUESTS,
            "RATE_LIMITED",
            &format!("Too many login attempts; retry in {retry_secs}s"),
            true,
            &req_id,
        );
    }
    let Some(inv_repo) = &state.invites else {
        return error_response(
            StatusCode::NOT_IMPLEMENTED,
            "INVITES_DISABLED",
            "invite persistence store not configured",
            false,
            &req_id,
        );
    };

    let invite = match inv_repo.find_invite_by_code(&body.invite_code).await {
        Ok(Some(inv)) => inv,
        Ok(None) => {
            return error_response(
                StatusCode::UNAUTHORIZED,
                "INVALID_INVITE",
                "Invalid assessment invite code",
                false,
                &req_id,
            );
        }
        Err(e) => return map_app_error(e.into(), &req_id),
    };

    if normalized_email.is_empty() || normalized_email != invite.candidate_email {
        return error_response(
            StatusCode::UNAUTHORIZED,
            "EMAIL_NOT_AUTHORIZED",
            "Login email does not match the recruiter-invited email for this assessment",
            false,
            &req_id,
        );
    }

    if invite.status == InviteStatus::Locked {
        let conclusion = build_conclusion_summary(inv_repo.as_ref(), &invite, None).await;
        return error_response_with_details(
            StatusCode::FORBIDDEN,
            "ASSESSMENT_LOCKED",
            "This test has been locked due to proctoring policy limits. Contact your recruiter.",
            false,
            &req_id,
            Some(serde_json::json!({ "conclusion": conclusion })),
        );
    }

    if invite.status == InviteStatus::Submitted {
        let conclusion = build_conclusion_summary(inv_repo.as_ref(), &invite, None).await;
        return error_response_with_details(
            StatusCode::FORBIDDEN,
            "ASSESSMENT_SUBMITTED",
            "This test has already been submitted and the assessment window is locked.",
            false,
            &req_id,
            Some(serde_json::json!({ "conclusion": conclusion })),
        );
    }

    if invite.monitoring_policy.enforce_timer_expiry
        && let Some(started_at) = invite.started_at
    {
        let deadline = started_at + chrono::Duration::minutes(i64::from(invite.duration_minutes));
        if chrono::Utc::now() >= deadline {
            let conclusion = match auto_finalize_expired_invite(&state, &invite).await {
                Some(c) => c,
                None => build_conclusion_summary(inv_repo.as_ref(), &invite, None).await,
            };
            return error_response_with_details(
                StatusCode::FORBIDDEN,
                "ASSESSMENT_SUBMITTED",
                "Test time completed; assessment auto-submitted and workspace deleted.",
                false,
                &req_id,
                Some(serde_json::json!({ "conclusion": conclusion })),
            );
        }
    }

    let Some(rt) = &state.runtime else {
        return error_response(
            StatusCode::NOT_IMPLEMENTED,
            "RUNTIME_DISABLED",
            "interactive runtime port not configured",
            false,
            &req_id,
        );
    };

    let cand_auth = AuthContext {
        actor_id: invite.candidate_id.as_uuid(),
        organization_id: invite.organization_id,
        role: platform_security::ActorRole::Candidate,
        candidate_id: Some(invite.candidate_id),
        bound_workspace_id: invite.workspace_id,
    };

    let (bound_invite, runtime_info) =
        if let (Some(_sid), Some(ws_id)) = (invite.session_id, invite.workspace_id) {
            let rt_info = match rt.get_workspace_runtime(ws_id).await {
                Ok(info) => info,
                Err(e) => return map_app_error(e, &req_id),
            };
            (invite, rt_info)
        } else {
            let ver = match state
                .control_plane
                .get_assessment_version(
                    &cand_auth,
                    invite.organization_id,
                    invite.assessment_version_id,
                )
                .await
            {
                Ok(v) => v,
                Err(e) => return map_app_error(e, &req_id),
            };

            let sess = match state
                .control_plane
                .start_session(
                    &cand_auth,
                    StartSessionCmd {
                        organization_id: invite.organization_id,
                        assessment_id: invite.assessment_id,
                        assessment_version_id: invite.assessment_version_id,
                        candidate_id: invite.candidate_id,
                        selected_runtime_profile: None,
                        idempotency_key: IdempotencyKey::parse(format!(
                            "inv-{}-r{}",
                            invite.invite_id, invite.reset_count
                        ))
                        .unwrap_or_else(|_| unreachable!()),
                    },
                )
                .await
            {
                Ok(IdempotentResult::Created(s)) | Ok(IdempotentResult::Existing(s)) => s,
                Err(e) => return map_app_error(e, &req_id),
            };

            let ws = match state
                .control_plane
                .request_workspace_ref(
                    &cand_auth,
                    RequestWorkspaceRefCmd {
                        organization_id: invite.organization_id,
                        session_id: sess.session_id,
                        idempotency_key: IdempotencyKey::parse(format!(
                            "ws-{}-r{}",
                            invite.invite_id, invite.reset_count
                        ))
                        .unwrap_or_else(|_| unreachable!()),
                    },
                )
                .await
            {
                Ok(IdempotentResult::Created(w)) | Ok(IdempotentResult::Existing(w)) => w,
                Err(e) => return map_app_error(e, &req_id),
            };

            let rt_info = match rt.provision_workspace(&ws, &ver).await {
                Ok(info) => info,
                Err(e) => return map_app_error(e, &req_id),
            };

            let updated_inv = match inv_repo
                .bind_session_workspace(
                    invite.invite_id,
                    sess.session_id,
                    ws.workspace_id,
                    chrono::Utc::now(),
                )
                .await
            {
                Ok(u) => u,
                Err(e) => return map_app_error(e.into(), &req_id),
            };
            (updated_inv, rt_info)
        };

    let _ = inv_repo
        .record_monitoring_event(&MonitoringEvent {
            event_id: Uuid::new_v4(),
            invite_id: bound_invite.invite_id,
            organization_id: bound_invite.organization_id,
            workspace_id: bound_invite.workspace_id,
            event_type: "login".to_string(),
            detail: format!(
                "Candidate authenticated as {}",
                bound_invite.candidate_email
            ),
            created_at: chrono::Utc::now(),
        })
        .await;

    let cand_auth_for_token = AuthContext {
        actor_id: bound_invite.candidate_id.as_uuid(),
        organization_id: bound_invite.organization_id,
        role: platform_security::ActorRole::Candidate,
        candidate_id: Some(bound_invite.candidate_id),
        bound_workspace_id: bound_invite.workspace_id,
    };
    let bearer_token = SignedTokenCodec::from_env().issue(&cand_auth_for_token);

    (
        StatusCode::OK,
        Json(serde_json::json!({
            "bearer_token": bearer_token,
            "invite": bound_invite,
            "runtime": runtime_info,
        })),
    )
        .into_response()
}

#[derive(Debug, Deserialize)]
struct RecruiterLoginBody {
    organization_id: Uuid,
    #[serde(default)]
    email: Option<String>,
    access_key: String,
}

async fn recruiter_login(
    Extension(limiter): Extension<Arc<FixedWindowRateLimiter>>,
    headers: HeaderMap,
    Json(body): Json<RecruiterLoginBody>,
) -> Response {
    let req_id = request_id_from(&headers);
    let email = body
        .email
        .as_deref()
        .unwrap_or("recruiter@platform.local")
        .trim()
        .to_ascii_lowercase();
    let rate_key = client_rate_key(&headers, "recruiter_login", Some(&email));
    if let Err(retry_secs) = limiter.check(&rate_key, 15, Duration::from_secs(60)) {
        return error_response(
            StatusCode::TOO_MANY_REQUESTS,
            "RATE_LIMITED",
            &format!("Too many recruiter login attempts; retry in {retry_secs}s"),
            true,
            &req_id,
        );
    }

    let is_prod = platform_security::is_prod_runtime();
    let org_key_map = std::env::var("RECRUITER_ORG_KEYS").ok();
    let expected_key = org_key_map
        .as_deref()
        .and_then(|raw| {
            let target = body.organization_id.to_string();
            raw.split(',').find_map(|pair| {
                let (org_s, key_s) = pair.trim().split_once('=')?;
                (org_s.trim() == target && !key_s.trim().is_empty())
                    .then(|| key_s.trim().to_string())
            })
        })
        .or_else(|| {
            if org_key_map.is_some() {
                None
            } else {
                std::env::var("RECRUITER_ACCESS_KEY")
                    .ok()
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| (!is_prod).then(|| "recruiter-dev-key".to_string()))
            }
        });
    let Some(expected_key) = expected_key else {
        return error_response(
            StatusCode::UNAUTHORIZED,
            "INVALID_CREDENTIALS",
            "Organization recruiter access is not configured",
            false,
            &req_id,
        );
    };
    if is_prod && expected_key == "recruiter-dev-key" {
        return error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "MISCONFIGURED_AUTH",
            "Default recruiter access key is disallowed in production",
            false,
            &req_id,
        );
    }
    if !constant_time_eq(body.access_key.as_bytes(), expected_key.as_bytes()) {
        return error_response(
            StatusCode::UNAUTHORIZED,
            "INVALID_CREDENTIALS",
            "Invalid recruiter access key",
            false,
            &req_id,
        );
    }

    let codec = match SignedTokenCodec::from_env_strict(is_prod) {
        Ok(c) => c,
        Err(err) => {
            return error_response(
                StatusCode::SERVICE_UNAVAILABLE,
                "MISCONFIGURED_AUTH",
                &err,
                false,
                &req_id,
            );
        }
    };
    let actor_id = Uuid::new_v4();
    let org_id = OrganizationId::from_uuid(body.organization_id);
    let auth_ctx = AuthContext {
        actor_id,
        organization_id: org_id,
        role: platform_security::ActorRole::Recruiter,
        candidate_id: None,
        bound_workspace_id: None,
    };
    let bearer_token = codec.issue(&auth_ctx);
    (
        StatusCode::OK,
        Json(serde_json::json!({
            "bearer_token": bearer_token,
            "organization_id": org_id.as_uuid(),
            "actor_id": actor_id,
            "email": email,
        })),
    )
        .into_response()
}

async fn start_candidate_invite(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(invite_id): Path<Uuid>,
) -> Response {
    let req_id = request_id_from(&headers);
    let Some(inv_repo) = &state.invites else {
        return error_response(
            StatusCode::NOT_IMPLEMENTED,
            "INVITES_DISABLED",
            "invite persistence store not configured",
            false,
            &req_id,
        );
    };
    let invite = match inv_repo.get_invite(invite_id).await {
        Ok(Some(i)) => i,
        Ok(None) => {
            return error_response(
                StatusCode::NOT_FOUND,
                "NOT_FOUND",
                "invite missing",
                false,
                &req_id,
            );
        }
        Err(e) => return map_app_error(e.into(), &req_id),
    };
    if let Err(e) = auth.require_candidate(invite.organization_id, invite.candidate_id) {
        return map_app_error(ApplicationError::Security(e), &req_id);
    }
    match inv_repo
        .mark_session_started(invite_id, chrono::Utc::now())
        .await
    {
        Ok(updated) => {
            let _ = inv_repo
                .record_monitoring_event(&MonitoringEvent {
                    event_id: Uuid::new_v4(),
                    invite_id: updated.invite_id,
                    organization_id: updated.organization_id,
                    workspace_id: updated.workspace_id,
                    event_type: "session_start".to_string(),
                    detail: "Candidate accepted honor code and started test timer".to_string(),
                    created_at: chrono::Utc::now(),
                })
                .await;
            (StatusCode::OK, Json(updated)).into_response()
        }
        Err(e) => map_app_error(e.into(), &req_id),
    }
}

async fn record_candidate_monitoring_event(
    State(state): State<ApiState>,
    AuthenticatedCaller(auth): AuthenticatedCaller,
    headers: HeaderMap,
    Path(invite_id): Path<Uuid>,
    Json(body): Json<RecordEventBody>,
) -> Response {
    let req_id = request_id_from(&headers);
    let Some(inv_repo) = &state.invites else {
        return (StatusCode::NO_CONTENT).into_response();
    };
    let invite = match inv_repo.get_invite(invite_id).await {
        Ok(Some(i)) => i,
        _ => return (StatusCode::NO_CONTENT).into_response(),
    };
    if auth
        .require_candidate(invite.organization_id, invite.candidate_id)
        .is_err()
    {
        return error_response(
            StatusCode::FORBIDDEN,
            "FORBIDDEN",
            "forbidden",
            false,
            &req_id,
        );
    }
    let _ = inv_repo
        .record_monitoring_event(&MonitoringEvent {
            event_id: Uuid::new_v4(),
            invite_id: invite.invite_id,
            organization_id: invite.organization_id,
            workspace_id: invite.workspace_id,
            event_type: body.event_type,
            detail: body.detail,
            created_at: chrono::Utc::now(),
        })
        .await;
    (StatusCode::ACCEPTED).into_response()
}

async fn bootstrap_demo(
    State(state): State<ApiState>,
    Extension(limiter): Extension<Arc<FixedWindowRateLimiter>>,
    headers: HeaderMap,
    raw_body: axum::body::Bytes,
) -> Response {
    let req_id = request_id_from(&headers);
    let demo_allowed = if platform_security::is_prod_runtime() {
        std::env::var("ENABLE_DEMO_BOOTSTRAP").as_deref() == Ok("true")
    } else {
        std::env::var("DISABLE_DEMO_BOOTSTRAP").as_deref() != Ok("true")
    };
    if !demo_allowed {
        return error_response(
            StatusCode::FORBIDDEN,
            "DEMO_DISABLED",
            "Public demo bootstrap is disabled in this environment",
            false,
            &req_id,
        );
    }
    let rate_key = client_rate_key(&headers, "demo_bootstrap", None);
    if let Err(retry_secs) = limiter.check(&rate_key, 10, Duration::from_secs(60)) {
        return error_response(
            StatusCode::TOO_MANY_REQUESTS,
            "RATE_LIMITED",
            &format!("Demo bootstrap rate limit exceeded; retry in {retry_secs}s"),
            true,
            &req_id,
        );
    }
    let Some(rt) = &state.runtime else {
        return error_response(
            StatusCode::NOT_IMPLEMENTED,
            "RUNTIME_DISABLED",
            "interactive runtime port not configured",
            false,
            &req_id,
        );
    };
    let demo_req: DemoBootstrapRequest = serde_json::from_slice(&raw_body).unwrap_or_default();
    let template_id = demo_req
        .template_id
        .unwrap_or_else(|| "fullstack-ecommerce-sqlite".to_string());

    let org_id = demo_req
        .organization_id
        .map(OrganizationId::from_uuid)
        .unwrap_or_else(OrganizationId::new_v4);
    let recruiter_auth = AuthContext {
        actor_id: Uuid::new_v4(),
        organization_id: org_id,
        role: platform_security::ActorRole::Recruiter,
        candidate_id: None,
        bound_workspace_id: None,
    };

    let (env_name, title) = if demo_req.github_url.is_some() {
        ("github-imported-assessment", "Imported GitHub Assessment")
    } else if template_id == "node-todo-debug" {
        (
            "node-todo-api-debug",
            "Node.js Todo API Debugging Assessment",
        )
    } else {
        (
            "shopsphere-fullstack-sqlite",
            "ShopSphere Full-Stack Storefront, API & SQLite DB (20 Tests)",
        )
    };

    let analysis = match rt
        .analyze_repository(AnalyzeRepoRequest {
            name: env_name.to_string(),
            archive_base64: None,
            use_sample_repo: Some(demo_req.github_url.is_none()),
            github_url: demo_req.github_url,
            template_id: Some(template_id),
        })
        .await
    {
        Ok(v) => v,
        Err(e) => return map_app_error(e, &req_id),
    };
    let repo_digest_str = analysis["repository_digest"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let Ok(repo_digest) = Sha256Digest::parse(repo_digest_str.clone()) else {
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "DEMO_ERROR",
            "invalid sample repo digest",
            false,
            &req_id,
        );
    };
    let manifest = analysis["proposed_manifest"].clone();

    // Reuse an already-published matching template assessment under the same org to avoid
    // cluttering the Recruiter library with duplicate assessment rows on repeated demo invites.
    let existing_published = if demo_req.organization_id.is_some() {
        if let Ok(existing_list) = state
            .control_plane
            .list_assessments(&recruiter_auth, org_id)
            .await
        {
            let mut found = None;
            for cand_a in existing_list {
                if cand_a.title == title
                    && (cand_a.state == AssessmentLifecycleState::Published
                        || cand_a.latest_version_number.is_some())
                    && let Ok(v) = state
                        .control_plane
                        .get_latest_assessment_version(
                            &recruiter_auth,
                            org_id,
                            cand_a.assessment_id,
                        )
                        .await
                    && v.state == AssessmentLifecycleState::Published
                    && v.repository_digest == repo_digest
                {
                    found = Some((cand_a, v));
                    break;
                }
            }
            found
        } else {
            None
        }
    } else {
        None
    };

    let (assessment, ver) = if let Some((existing_a, existing_v)) = existing_published {
        (existing_a, existing_v)
    } else {
        let assessment = match state
            .control_plane
            .create_assessment(
                &recruiter_auth,
                CreateAssessmentCmd {
                    organization_id: org_id,
                    title: title.to_string(),
                    duration_minutes: 90,
                },
            )
            .await
        {
            Ok(a) => a,
            Err(e) => return map_app_error(e, &req_id),
        };

        let mut ver = match state
            .control_plane
            .create_assessment_version(
                &recruiter_auth,
                CreateAssessmentVersionCmd {
                    organization_id: org_id,
                    assessment_id: assessment.assessment_id,
                    repository_digest: repo_digest,
                    environment_definition: manifest.clone(),
                    expected_assessment_version: Some(assessment.version),
                },
            )
            .await
        {
            Ok(v) => v,
            Err(e) => return map_app_error(e, &req_id),
        };

        let img_digest = match rt.build_and_validate(&repo_digest_str, &manifest).await {
            Ok(d) => d,
            Err(e) => return map_app_error(e, &req_id),
        };

        for (st, img) in [
            (AssessmentLifecycleState::Analyzing, None),
            (AssessmentLifecycleState::Building, None),
            (AssessmentLifecycleState::Validating, None),
            (AssessmentLifecycleState::Ready, Some(img_digest)),
            (AssessmentLifecycleState::Published, None),
        ] {
            ver = match state
                .control_plane
                .transition_assessment_version(
                    &recruiter_auth,
                    TransitionVersionCmd {
                        organization_id: org_id,
                        assessment_id: assessment.assessment_id,
                        version_number: ver.version_number,
                        next_state: st,
                        expected_state_version: ver.state_version,
                        environment_image_digest: img,
                    },
                )
                .await
            {
                Ok(v) => v,
                Err(e) => return map_app_error(e, &req_id),
            };
        }
        (assessment, ver)
    };

    let cand_id = CandidateId::new_v4();
    let cand_auth = AuthContext {
        actor_id: cand_id.as_uuid(),
        organization_id: org_id,
        role: platform_security::ActorRole::Candidate,
        candidate_id: Some(cand_id),
        bound_workspace_id: None,
    };

    let sess = match state
        .control_plane
        .start_session(
            &cand_auth,
            StartSessionCmd {
                organization_id: org_id,
                assessment_id: assessment.assessment_id,
                assessment_version_id: ver.assessment_version_id,
                candidate_id: cand_id,
                selected_runtime_profile: None,
                idempotency_key: IdempotencyKey::parse(format!("demo-sess-{}", Uuid::new_v4()))
                    .unwrap_or_else(|_| unreachable!()),
            },
        )
        .await
    {
        Ok(IdempotentResult::Created(s)) | Ok(IdempotentResult::Existing(s)) => s,
        Err(e) => return map_app_error(e, &req_id),
    };

    let ws = match state
        .control_plane
        .request_workspace_ref(
            &cand_auth,
            RequestWorkspaceRefCmd {
                organization_id: org_id,
                session_id: sess.session_id,
                idempotency_key: IdempotencyKey::parse(format!("demo-ws-{}", Uuid::new_v4()))
                    .unwrap_or_else(|_| unreachable!()),
            },
        )
        .await
    {
        Ok(IdempotentResult::Created(w)) | Ok(IdempotentResult::Existing(w)) => w,
        Err(e) => return map_app_error(e, &req_id),
    };

    let runtime = match rt.provision_workspace(&ws, &ver).await {
        Ok(r) => r,
        Err(e) => return map_app_error(e, &req_id),
    };

    let mut invite_code_out = None;
    let mut invite_email_out = None;
    if let Some(inv_repo) = &state.invites {
        let inv_id = Uuid::new_v4();
        let inv_suffix = Uuid::new_v4().simple().to_string();
        let inv_code = format!("HR-{}", inv_suffix[..16].to_ascii_uppercase());
        let inv_email = demo_req
            .candidate_email
            .unwrap_or_else(|| "candidate@demo.dev".to_string())
            .trim()
            .to_ascii_lowercase();
        let inv_name = demo_req
            .candidate_name
            .unwrap_or_else(|| "Demo Candidate".to_string());
        let inv = CandidateInvite {
            invite_id: inv_id,
            invite_code: inv_code.clone(),
            organization_id: org_id,
            assessment_id: assessment.assessment_id,
            assessment_version_id: ver.assessment_version_id,
            assessment_title: assessment.title.clone(),
            duration_minutes: assessment.duration_minutes,
            candidate_id: cand_id,
            candidate_email: inv_email.clone(),
            candidate_name: inv_name,
            status: InviteStatus::Started,
            session_id: Some(sess.session_id),
            workspace_id: Some(ws.workspace_id),
            monitoring_policy: demo_req.monitoring_policy.unwrap_or_default(),
            tab_switch_count: 0,
            paste_event_count: 0,
            reset_count: 0,
            last_test_passed: 0,
            last_test_total: 0,
            submission_score: None,
            last_heartbeat_at: Some(chrono::Utc::now()),
            started_at: Some(chrono::Utc::now()),
            submitted_at: None,
            created_at: chrono::Utc::now(),
        };
        if inv_repo.create_invite(&inv).await.is_ok() {
            invite_code_out = Some(inv_code);
            invite_email_out = Some(inv_email);
        }
    }

    let demo_cand_auth = AuthContext {
        actor_id: cand_id.as_uuid(),
        organization_id: org_id,
        role: platform_security::ActorRole::Candidate,
        candidate_id: Some(cand_id),
        bound_workspace_id: Some(ws.workspace_id),
    };
    let bearer_token = SignedTokenCodec::from_env().issue(&demo_cand_auth);
    (
        StatusCode::CREATED,
        Json(DemoBootstrapResponse {
            organization_id: org_id.as_uuid(),
            assessment_id: assessment.assessment_id.as_uuid(),
            assessment_version_id: ver.assessment_version_id.as_uuid(),
            candidate_id: cand_id.as_uuid(),
            session_id: sess.session_id.as_uuid(),
            workspace_id: ws.workspace_id.as_uuid(),
            bearer_token,
            runtime,
            invite_code: invite_code_out,
            invite_email: invite_email_out,
        }),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, sync::Mutex};

    use async_trait::async_trait;
    use axum::body::{Body, to_bytes};
    use control_plane_application::{SystemClock, UuidV7Generator};
    use control_plane_ports::{
        AssessmentRepository, PortError, ReadinessProbe, SessionRepository,
        WorkspaceMetadataRepository,
    };
    use http::Request;
    use platform_security::ActorRole;
    use platform_types::CellId;
    use tower::ServiceExt;

    use super::*;

    struct HeaderJsonAuthenticator;
    #[async_trait]
    impl RequestAuthenticator for HeaderJsonAuthenticator {
        async fn authenticate(&self, headers: &HeaderMap) -> Result<AuthContext, AuthError> {
            let raw = headers
                .get("x-test-auth")
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| AuthError("missing x-test-auth".to_string()))?;
            serde_json::from_str::<AuthContext>(raw).map_err(|e| AuthError(e.to_string()))
        }
    }

    #[derive(Default)]
    struct TestRepo {
        assessments: Mutex<HashMap<(OrganizationId, AssessmentId), Assessment>>,
        versions: Mutex<HashMap<AssessmentVersionId, AssessmentVersion>>,
        sessions: Mutex<HashMap<SessionId, CandidateSession>>,
        session_idem:
            Mutex<HashMap<(OrganizationId, AssessmentVersionId, CandidateId, String), SessionId>>,
        workspaces: Mutex<HashMap<WorkspaceId, WorkspaceMetadata>>,
        workspace_idem: Mutex<HashMap<(OrganizationId, SessionId, String), WorkspaceId>>,
    }

    #[async_trait]
    impl AssessmentRepository for TestRepo {
        async fn create_assessment(&self, a: &Assessment) -> Result<(), PortError> {
            self.assessments
                .lock()
                .unwrap()
                .insert((a.organization_id, a.assessment_id), a.clone());
            Ok(())
        }
        async fn get_assessment(
            &self,
            org: OrganizationId,
            id: AssessmentId,
        ) -> Result<Option<Assessment>, PortError> {
            Ok(self.assessments.lock().unwrap().get(&(org, id)).cloned())
        }
        async fn list_assessments(
            &self,
            org: OrganizationId,
        ) -> Result<Vec<Assessment>, PortError> {
            Ok(self
                .assessments
                .lock()
                .unwrap()
                .values()
                .filter(|a| a.organization_id == org)
                .cloned()
                .collect())
        }
        async fn create_version(
            &self,
            a: &Assessment,
            exp: StateVersion,
            v: &AssessmentVersion,
        ) -> Result<(), PortError> {
            let mut map = self.assessments.lock().unwrap();
            let cur = map.get_mut(&(a.organization_id, a.assessment_id)).unwrap();
            if cur.version != exp {
                return Err(DomainError::ConcurrencyConflict {
                    expected: exp.value(),
                    actual: cur.version.value(),
                }
                .into());
            }
            *cur = a.clone();
            self.versions
                .lock()
                .unwrap()
                .insert(v.assessment_version_id, v.clone());
            Ok(())
        }
        async fn get_version(
            &self,
            org: OrganizationId,
            id: AssessmentId,
            num: u32,
        ) -> Result<Option<AssessmentVersion>, PortError> {
            Ok(self
                .versions
                .lock()
                .unwrap()
                .values()
                .find(|v| {
                    v.organization_id == org && v.assessment_id == id && v.version_number == num
                })
                .cloned())
        }
        async fn get_version_by_id(
            &self,
            org: OrganizationId,
            vid: AssessmentVersionId,
        ) -> Result<Option<AssessmentVersion>, PortError> {
            Ok(self
                .versions
                .lock()
                .unwrap()
                .get(&vid)
                .filter(|v| v.organization_id == org)
                .cloned())
        }
        async fn save_version(
            &self,
            v: &AssessmentVersion,
            exp: StateVersion,
        ) -> Result<(), PortError> {
            let mut map = self.versions.lock().unwrap();
            let cur = map.get_mut(&v.assessment_version_id).unwrap();
            if cur.state_version != exp {
                return Err(DomainError::ConcurrencyConflict {
                    expected: exp.value(),
                    actual: cur.state_version.value(),
                }
                .into());
            }
            *cur = v.clone();
            if v.state == AssessmentLifecycleState::Published
                && let Some(a) = self
                    .assessments
                    .lock()
                    .unwrap()
                    .get_mut(&(v.organization_id, v.assessment_id))
            {
                a.state = AssessmentLifecycleState::Published;
            }
            Ok(())
        }
    }

    #[async_trait]
    impl SessionRepository for TestRepo {
        async fn create_or_get_idempotent(
            &self,
            s: &CandidateSession,
            key: &IdempotencyKey,
        ) -> Result<IdempotentResult<CandidateSession>, PortError> {
            let mut idem = self.session_idem.lock().unwrap();
            let k = (
                s.organization_id,
                s.assessment_version_id,
                s.candidate_id,
                key.as_str().to_string(),
            );
            if let Some(id) = idem.get(&k) {
                return Ok(IdempotentResult::Existing(
                    self.sessions.lock().unwrap().get(id).cloned().unwrap(),
                ));
            }
            idem.insert(k, s.session_id);
            self.sessions
                .lock()
                .unwrap()
                .insert(s.session_id, s.clone());
            Ok(IdempotentResult::Created(s.clone()))
        }
        async fn get_session(
            &self,
            org: OrganizationId,
            id: SessionId,
        ) -> Result<Option<CandidateSession>, PortError> {
            Ok(self
                .sessions
                .lock()
                .unwrap()
                .get(&id)
                .filter(|s| s.organization_id == org)
                .cloned())
        }
        async fn find_by_candidate_version(
            &self,
            _org: OrganizationId,
            _vid: AssessmentVersionId,
            _cand: CandidateId,
        ) -> Result<Option<CandidateSession>, PortError> {
            Ok(None)
        }
        async fn save_session(
            &self,
            s: &CandidateSession,
            exp: StateVersion,
        ) -> Result<(), PortError> {
            let mut map = self.sessions.lock().unwrap();
            let cur = map.get_mut(&s.session_id).unwrap();
            if cur.state_version != exp {
                return Err(DomainError::ConcurrencyConflict {
                    expected: exp.value(),
                    actual: cur.state_version.value(),
                }
                .into());
            }
            *cur = s.clone();
            Ok(())
        }
    }

    #[async_trait]
    impl WorkspaceMetadataRepository for TestRepo {
        async fn create_or_get_idempotent(
            &self,
            w: &WorkspaceMetadata,
            key: &IdempotencyKey,
        ) -> Result<IdempotentResult<WorkspaceMetadata>, PortError> {
            let mut idem = self.workspace_idem.lock().unwrap();
            let k = (w.organization_id, w.session_id, key.as_str().to_string());
            if let Some(id) = idem.get(&k) {
                return Ok(IdempotentResult::Existing(
                    self.workspaces.lock().unwrap().get(id).cloned().unwrap(),
                ));
            }
            idem.insert(k, w.workspace_id);
            self.workspaces
                .lock()
                .unwrap()
                .insert(w.workspace_id, w.clone());
            Ok(IdempotentResult::Created(w.clone()))
        }
        async fn get_workspace(
            &self,
            org: OrganizationId,
            id: WorkspaceId,
        ) -> Result<Option<WorkspaceMetadata>, PortError> {
            Ok(self
                .workspaces
                .lock()
                .unwrap()
                .get(&id)
                .filter(|w| w.organization_id == org)
                .cloned())
        }
        async fn save_workspace(
            &self,
            w: &WorkspaceMetadata,
            exp: StateVersion,
        ) -> Result<(), PortError> {
            let mut map = self.workspaces.lock().unwrap();
            let cur = map.get_mut(&w.workspace_id).unwrap();
            if cur.state_version != exp {
                return Err(DomainError::ConcurrencyConflict {
                    expected: exp.value(),
                    actual: cur.state_version.value(),
                }
                .into());
            }
            *cur = w.clone();
            Ok(())
        }
    }

    struct AlwaysOkProbe;
    #[async_trait]
    impl ReadinessProbe for AlwaysOkProbe {
        fn dependency_name(&self) -> &'static str {
            "postgres"
        }
        async fn check_ready(&self) -> Result<(), PortError> {
            Ok(())
        }
    }

    fn make_state() -> (ApiState, Arc<TestRepo>) {
        let repo = Arc::new(TestRepo::default());
        let control_plane = Arc::new(ControlPlaneService::new(
            repo.clone(),
            repo.clone(),
            repo.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            CellId::parse("local-cell-01").unwrap(),
        ));
        (
            ApiState {
                health: Arc::new(HealthService::new(
                    "control-plane",
                    "0.1.0",
                    vec![Arc::new(AlwaysOkProbe)],
                )),
                control_plane,
                authenticator: Arc::new(HeaderJsonAuthenticator),
                runtime: None,
                invites: None,
            },
            repo,
        )
    }

    #[tokio::test]
    async fn api_contract_lifecycle_idempotency_and_auth_checks() {
        let (state, repo) = make_state();
        let router = build_router(state, Duration::from_secs(5), 1024 * 1024);

        let org_id = OrganizationId::new_v4();
        let recruiter = AuthContext {
            actor_id: Uuid::new_v4(),
            organization_id: org_id,
            role: ActorRole::Recruiter,
            candidate_id: None,
            bound_workspace_id: None,
        };
        let recruiter_hdr = serde_json::to_string(&recruiter).unwrap();

        // 1. Unauthenticated request returns 401
        let unauth_res = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/assessments")
                    .header("content-type", "application/json")
                    .body(Body::from("{}"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(unauth_res.status(), StatusCode::UNAUTHORIZED);

        // 2. Recruiter creates assessment (201)
        let create_res = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/assessments")
                    .header("content-type", "application/json")
                    .header("x-test-auth", &recruiter_hdr)
                    .body(Body::from(
                        serde_json::json!({
                            "organization_id": org_id.as_uuid(),
                            "title": "API Contract Assessment",
                            "duration_minutes": 60
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(create_res.status(), StatusCode::CREATED);
        let create_body: serde_json::Value =
            serde_json::from_slice(&to_bytes(create_res.into_body(), 65536).await.unwrap())
                .unwrap();
        let assessment_id = create_body["assessment_id"].as_str().unwrap().to_string();

        // 3. Create version (201)
        let digest = format!("sha256:{}", "d".repeat(64));
        let ver_res = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/v1/assessments/{assessment_id}/versions"))
                    .header("content-type", "application/json")
                    .header("x-test-auth", &recruiter_hdr)
                    .body(Body::from(
                        serde_json::json!({
                            "repository_digest": digest,
                            "environment_definition": {"apiVersion": "platform.example/v1"}
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ver_res.status(), StatusCode::CREATED);
        let ver_body: serde_json::Value =
            serde_json::from_slice(&to_bytes(ver_res.into_body(), 65536).await.unwrap()).unwrap();
        let ver_id =
            AssessmentVersionId::parse_str(ver_body["assessment_version_id"].as_str().unwrap())
                .unwrap();

        // Simulate build pipeline reaching READY so publish succeeds
        {
            let mut versions = repo.versions.lock().unwrap();
            let v = versions.get_mut(&ver_id).unwrap();
            let now = chrono::Utc::now();
            let sha = Sha256Digest::parse(digest).unwrap();
            v.transition(
                AssessmentLifecycleState::Analyzing,
                v.state_version,
                None,
                now,
            )
            .unwrap();
            v.transition(
                AssessmentLifecycleState::Building,
                v.state_version,
                None,
                now,
            )
            .unwrap();
            v.transition(
                AssessmentLifecycleState::Validating,
                v.state_version,
                None,
                now,
            )
            .unwrap();
            v.transition(
                AssessmentLifecycleState::Ready,
                v.state_version,
                Some(sha),
                now,
            )
            .unwrap();
        }

        // 4. Publish version (200)
        let pub_res = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/v1/assessments/{assessment_id}/publish"))
                    .header("content-type", "application/json")
                    .header("x-test-auth", &recruiter_hdr)
                    .body(Body::from(
                        serde_json::json!({
                            "version_number": 1,
                            "expected_state_version": 5
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(pub_res.status(), StatusCode::OK);

        // 5. Candidate starts session idempotently (201 first, 200 second)
        let cand_id = CandidateId::new_v4();
        let cand_auth = AuthContext {
            actor_id: cand_id.as_uuid(),
            organization_id: org_id,
            role: ActorRole::Candidate,
            candidate_id: Some(cand_id),
            bound_workspace_id: None,
        };
        let cand_hdr = serde_json::to_string(&cand_auth).unwrap();

        let sess_payload = serde_json::json!({
            "organization_id": org_id.as_uuid(),
            "assessment_id": assessment_id,
            "assessment_version_id": ver_id.as_uuid(),
            "candidate_id": cand_id.as_uuid()
        })
        .to_string();

        let s1 = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/sessions")
                    .header("content-type", "application/json")
                    .header("x-test-auth", &cand_hdr)
                    .header("idempotency-key", "http-sess-0001")
                    .body(Body::from(sess_payload.clone()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(s1.status(), StatusCode::CREATED);
        let s1_body: serde_json::Value =
            serde_json::from_slice(&to_bytes(s1.into_body(), 65536).await.unwrap()).unwrap();

        let s2 = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/sessions")
                    .header("content-type", "application/json")
                    .header("x-test-auth", &cand_hdr)
                    .header("idempotency-key", "http-sess-0001")
                    .body(Body::from(sess_payload))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(s2.status(), StatusCode::OK);
        let s2_body: serde_json::Value =
            serde_json::from_slice(&to_bytes(s2.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(s1_body["session_id"], s2_body["session_id"]);

        // 6. Request workspace ref (202)
        let ws_res = router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/workspaces")
                    .header("content-type", "application/json")
                    .header("x-test-auth", &cand_hdr)
                    .header("idempotency-key", "http-ws-0001")
                    .body(Body::from(
                        serde_json::json!({
                            "session_id": s1_body["session_id"]
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ws_res.status(), StatusCode::ACCEPTED);
    }

    #[derive(Default)]
    struct MockInviteRepo {
        invites: Mutex<HashMap<Uuid, CandidateInvite>>,
    }

    #[async_trait]
    impl InviteMonitoringRepository for MockInviteRepo {
        async fn create_invite(&self, invite: &CandidateInvite) -> Result<(), PortError> {
            self.invites
                .lock()
                .unwrap()
                .insert(invite.invite_id, invite.clone());
            Ok(())
        }
        async fn list_invites(
            &self,
            organization_id: OrganizationId,
        ) -> Result<Vec<CandidateInvite>, PortError> {
            Ok(self
                .invites
                .lock()
                .unwrap()
                .values()
                .filter(|i| i.organization_id == organization_id)
                .cloned()
                .collect())
        }
        async fn get_invite(&self, invite_id: Uuid) -> Result<Option<CandidateInvite>, PortError> {
            Ok(self.invites.lock().unwrap().get(&invite_id).cloned())
        }
        async fn find_invite_by_code(
            &self,
            invite_code: &str,
        ) -> Result<Option<CandidateInvite>, PortError> {
            let clean = invite_code.trim().to_ascii_uppercase();
            let with_prefix = if clean.starts_with("HR-") {
                clean.clone()
            } else {
                format!("HR-{clean}")
            };
            Ok(self
                .invites
                .lock()
                .unwrap()
                .values()
                .find(|i| i.invite_code == clean || i.invite_code == with_prefix)
                .cloned())
        }
        async fn find_invite_by_workspace(
            &self,
            workspace_id: WorkspaceId,
        ) -> Result<Option<CandidateInvite>, PortError> {
            Ok(self
                .invites
                .lock()
                .unwrap()
                .values()
                .find(|i| i.workspace_id == Some(workspace_id))
                .cloned())
        }
        async fn bind_session_workspace(
            &self,
            invite_id: Uuid,
            session_id: SessionId,
            workspace_id: WorkspaceId,
            now: chrono::DateTime<chrono::Utc>,
        ) -> Result<CandidateInvite, PortError> {
            let mut map = self.invites.lock().unwrap();
            let inv = map.get_mut(&invite_id).unwrap();
            inv.session_id = Some(session_id);
            inv.workspace_id = Some(workspace_id);
            inv.last_heartbeat_at = Some(now);
            Ok(inv.clone())
        }
        async fn mark_session_started(
            &self,
            invite_id: Uuid,
            now: chrono::DateTime<chrono::Utc>,
        ) -> Result<CandidateInvite, PortError> {
            let mut map = self.invites.lock().unwrap();
            let inv = map.get_mut(&invite_id).unwrap();
            inv.status = InviteStatus::Started;
            inv.started_at = Some(now);
            Ok(inv.clone())
        }
        async fn update_monitoring_policy(
            &self,
            invite_id: Uuid,
            _organization_id: OrganizationId,
            policy: &MonitoringPolicy,
        ) -> Result<CandidateInvite, PortError> {
            let mut map = self.invites.lock().unwrap();
            let inv = map.get_mut(&invite_id).unwrap();
            inv.monitoring_policy = policy.clone();
            Ok(inv.clone())
        }
        async fn record_monitoring_event(&self, _event: &MonitoringEvent) -> Result<(), PortError> {
            Ok(())
        }
        async fn update_test_progress(
            &self,
            _workspace_id: WorkspaceId,
            _passed: u32,
            _total: u32,
            _now: chrono::DateTime<chrono::Utc>,
        ) -> Result<(), PortError> {
            Ok(())
        }
        async fn mark_submitted(
            &self,
            workspace_id: WorkspaceId,
            score: &str,
            now: chrono::DateTime<chrono::Utc>,
        ) -> Result<(), PortError> {
            let mut map = self.invites.lock().unwrap();
            for inv in map.values_mut() {
                if inv.workspace_id == Some(workspace_id) {
                    inv.status = InviteStatus::Submitted;
                    inv.submission_score = Some(score.to_string());
                    inv.submitted_at = Some(now);
                }
            }
            Ok(())
        }
        async fn mark_invite_submitted_by_id(
            &self,
            invite_id: Uuid,
            score: &str,
            now: chrono::DateTime<chrono::Utc>,
        ) -> Result<(), PortError> {
            let mut map = self.invites.lock().unwrap();
            if let Some(inv) = map.get_mut(&invite_id)
                && inv.status != InviteStatus::Submitted
            {
                inv.status = InviteStatus::Submitted;
                inv.submission_score = Some(score.to_string());
                inv.submitted_at = Some(now);
            }
            Ok(())
        }
        async fn list_monitoring_events(
            &self,
            _invite_id: Uuid,
            _organization_id: OrganizationId,
        ) -> Result<Vec<MonitoringEvent>, PortError> {
            Ok(Vec::new())
        }
        async fn reset_invite_session(
            &self,
            invite_id: Uuid,
            _organization_id: OrganizationId,
            _now: chrono::DateTime<chrono::Utc>,
        ) -> Result<(CandidateInvite, Option<WorkspaceId>), PortError> {
            let map = self.invites.lock().unwrap();
            let inv = map.get(&invite_id).unwrap().clone();
            Ok((inv, None))
        }
        async fn delete_invite(
            &self,
            invite_id: Uuid,
            _organization_id: OrganizationId,
        ) -> Result<Option<(Option<WorkspaceId>, Option<SessionId>, CandidateId, String)>, PortError>
        {
            Ok(self.invites.lock().unwrap().remove(&invite_id).map(|inv| {
                (
                    inv.workspace_id,
                    inv.session_id,
                    inv.candidate_id,
                    inv.candidate_email,
                )
            }))
        }
        async fn lock_invite_session(
            &self,
            invite_id: Uuid,
            _organization_id: OrganizationId,
            _now: chrono::DateTime<chrono::Utc>,
        ) -> Result<CandidateInvite, PortError> {
            let mut map = self.invites.lock().unwrap();
            let inv = map.get_mut(&invite_id).unwrap();
            inv.status = InviteStatus::Locked;
            Ok(inv.clone())
        }
        async fn delete_assessment(
            &self,
            _assessment_id: AssessmentId,
            _organization_id: OrganizationId,
        ) -> Result<Vec<WorkspaceId>, PortError> {
            Ok(Vec::new())
        }
        async fn record_submission_report(
            &self,
            _record: &SubmissionDossierRecord,
        ) -> Result<(), PortError> {
            Ok(())
        }
        async fn list_submissions_for_invite(
            &self,
            _invite_id: Uuid,
            _organization_id: OrganizationId,
        ) -> Result<Vec<SubmissionDossierRecord>, PortError> {
            Ok(Vec::new())
        }
        async fn record_ai_audit_log(&self, _entry: &AiAuditLogRecord) -> Result<(), PortError> {
            Ok(())
        }
        async fn list_ai_audits_for_invite(
            &self,
            _invite_id: Uuid,
            _organization_id: OrganizationId,
        ) -> Result<Vec<AiAuditLogRecord>, PortError> {
            Ok(Vec::new())
        }
        async fn list_expired_active_invites(
            &self,
            now: chrono::DateTime<chrono::Utc>,
        ) -> Result<Vec<CandidateInvite>, PortError> {
            let map = self.invites.lock().unwrap();
            Ok(map
                .values()
                .filter(|inv| {
                    inv.status == InviteStatus::Started
                        && inv.monitoring_policy.enforce_timer_expiry
                        && inv.started_at.is_some_and(|st| {
                            st + chrono::Duration::minutes(i64::from(inv.duration_minutes)) <= now
                        })
                })
                .cloned()
                .collect())
        }
    }

    #[tokio::test]
    async fn backend_enforces_ai_preview_timer_locked_and_rate_limits() {
        let (mut state, _repo) = make_state();
        let inv_repo = Arc::new(MockInviteRepo::default());
        state.invites = Some(inv_repo.clone());
        let router = build_router(state.clone(), Duration::from_secs(5), 1024 * 1024);

        let org_id = OrganizationId::new_v4();
        let cand_id = CandidateId::new_v4();
        let ws_id = WorkspaceId::new_v4();
        let inv_id = Uuid::new_v4();

        inv_repo
            .create_invite(&CandidateInvite {
                invite_id: inv_id,
                invite_code: "HR-TEST1234567890AB".to_string(),
                organization_id: org_id,
                assessment_id: AssessmentId::new_v4(),
                assessment_version_id: AssessmentVersionId::new_v4(),
                assessment_title: "Policy Enforcement".to_string(),
                duration_minutes: 30,
                candidate_id: cand_id,
                candidate_email: "cand@example.com".to_string(),
                candidate_name: "Cand".to_string(),
                status: InviteStatus::Started,
                session_id: Some(SessionId::new_v4()),
                workspace_id: Some(ws_id),
                monitoring_policy: MonitoringPolicy {
                    ai_assistant_enabled: false,
                    ai_mode: "disabled".to_string(),
                    preview_enabled: false,
                    terminal_enabled: false,
                    ..MonitoringPolicy::default()
                },
                tab_switch_count: 0,
                paste_event_count: 0,
                reset_count: 0,
                last_test_passed: 0,
                last_test_total: 0,
                submission_score: None,
                last_heartbeat_at: None,
                started_at: Some(chrono::Utc::now()),
                submitted_at: None,
                created_at: chrono::Utc::now(),
            })
            .await
            .unwrap();

        assert!(
            enforce_workspace_policy(&state, ws_id, WorkspaceAction::AskAi, "r1")
                .await
                .is_err()
        );
        assert!(
            enforce_workspace_policy(&state, ws_id, WorkspaceAction::StartPreview, "r2")
                .await
                .is_err()
        );
        assert!(
            enforce_workspace_policy(&state, ws_id, WorkspaceAction::OpenTerminal, "r3")
                .await
                .is_err()
        );
        assert_eq!(
            enforce_workspace_policy(&state, ws_id, WorkspaceAction::WriteFile, "r4")
                .await
                .unwrap()
                .mode,
            "disabled"
        );

        // Expired timer rejects WriteFile but still allows Finalize
        {
            let mut map = inv_repo.invites.lock().unwrap();
            map.get_mut(&inv_id).unwrap().started_at =
                Some(chrono::Utc::now() - chrono::Duration::minutes(45));
        }
        assert!(
            enforce_workspace_policy(&state, ws_id, WorkspaceAction::WriteFile, "r5")
                .await
                .is_err()
        );
        assert!(
            enforce_workspace_policy(&state, ws_id, WorkspaceAction::Finalize, "r6")
                .await
                .is_ok()
        );

        // Login rate limiting triggers HTTP 429 on burst requests
        for _ in 0..20 {
            let res = router
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri("/v1/candidate/login")
                        .header("content-type", "application/json")
                        .header("x-forwarded-for", "203.0.113.9")
                        .body(Body::from(
                            serde_json::json!({
                                "invite_code": "WRONG",
                                "email": "brute@example.com"
                            })
                            .to_string(),
                        ))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_ne!(res.status(), StatusCode::TOO_MANY_REQUESTS);
        }
        let limited = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/candidate/login")
                    .header("content-type", "application/json")
                    .header("x-forwarded-for", "203.0.113.9")
                    .body(Body::from(
                        serde_json::json!({
                            "invite_code": "WRONG",
                            "email": "brute@example.com"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(limited.status(), StatusCode::TOO_MANY_REQUESTS);

        // Recruiter login rejects bad key and issues signed HMAC bearer token on valid key
        let bad_rec = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/recruiter/login")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "organization_id": org_id.as_uuid(),
                            "email": "lead@company.com",
                            "access_key": "wrong-key"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_rec.status(), StatusCode::UNAUTHORIZED);

        let ok_rec = router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/recruiter/login")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "organization_id": org_id.as_uuid(),
                            "email": "lead@company.com",
                            "access_key": "recruiter-dev-key"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(ok_rec.status(), StatusCode::OK);
        let rec_body: serde_json::Value =
            serde_json::from_slice(&to_bytes(ok_rec.into_body(), 65536).await.unwrap()).unwrap();
        let rec_token = rec_body["bearer_token"].as_str().unwrap();
        assert!(rec_token.starts_with("v1."));
        let verified = SignedTokenCodec::from_env().verify(rec_token).unwrap();
        assert_eq!(verified.role, platform_security::ActorRole::Recruiter);
        assert_eq!(verified.organization_id, org_id);
    }

    #[tokio::test]
    async fn submitted_invite_blocks_relogin_and_returns_conclusion_receipt() {
        let (mut state, _repo) = make_state();
        let inv_repo = Arc::new(MockInviteRepo::default());
        state.invites = Some(inv_repo.clone());
        let router = build_router(state, Duration::from_secs(5), 1024 * 1024);

        let org_id = OrganizationId::new_v4();
        let cand_id = CandidateId::new_v4();
        let ws_id = WorkspaceId::new_v4();
        let inv_id = Uuid::parse_str("33333333-3333-4333-8333-333333333333").unwrap();
        let policy = MonitoringPolicy {
            enforce_timer_expiry: false,
            ..MonitoringPolicy::default()
        };

        inv_repo
            .create_invite(&CandidateInvite {
                invite_id: inv_id,
                invite_code: "HR-DONE1234".to_string(),
                organization_id: org_id,
                assessment_id: AssessmentId::new_v4(),
                assessment_version_id: AssessmentVersionId::new_v4(),
                assessment_title: "ShopSphere Test".to_string(),
                duration_minutes: 90,
                candidate_id: cand_id,
                candidate_email: "done@example.com".to_string(),
                candidate_name: "Done Candidate".to_string(),
                status: InviteStatus::Submitted,
                session_id: Some(SessionId::new_v4()),
                workspace_id: Some(ws_id),
                monitoring_policy: policy,
                tab_switch_count: 1,
                paste_event_count: 2,
                reset_count: 0,
                last_test_passed: 10,
                last_test_total: 10,
                submission_score: Some("9/10".to_string()),
                last_heartbeat_at: None,
                started_at: Some(chrono::Utc::now()),
                submitted_at: Some(chrono::Utc::now()),
                created_at: chrono::Utc::now(),
            })
            .await
            .unwrap();

        let relogin = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/candidate/login")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "invite_code": "HR-DONE1234",
                            "email": "done@example.com"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(relogin.status(), StatusCode::FORBIDDEN);
        let body: serde_json::Value =
            serde_json::from_slice(&to_bytes(relogin.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(body["code"], "ASSESSMENT_SUBMITTED");
        assert!(body.get("bearer_token").is_none());
        assert_eq!(body["details"]["conclusion"]["submission_score"], "9/10");
        assert_eq!(
            body["details"]["conclusion"]["candidate_email"],
            "done@example.com"
        );

        // Bare 16-hex code without "HR-" prefix resolves the same invite seamlessly.
        let bare_info = router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/v1/candidate/invite-info?invite=DONE1234")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bare_info.status(), StatusCode::OK);

        let conc_resp = router
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/candidate/conclusion")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "invite_code": "HR-DONE1234",
                            "email": "done@example.com"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(conc_resp.status(), StatusCode::OK);
        let conc_body: serde_json::Value =
            serde_json::from_slice(&to_bytes(conc_resp.into_body(), 65536).await.unwrap()).unwrap();
        assert_eq!(conc_body["conclusion"]["status"], "SUBMITTED");
    }

    #[test]
    fn requested_ai_model_override_validates_allowlist() {
        let mut cfg = AiRuntimeConfig::default();
        apply_requested_model(&mut cfg, Some("nvidia/nemotron-3.5-super-vl-120b-a12b")).unwrap();
        assert_eq!(cfg.model, "nvidia/nemotron-3.5-super-vl-120b-a12b");
        apply_requested_model(&mut cfg, Some("")).unwrap();
        assert_eq!(cfg.model, "nvidia/nemotron-3.5-super-vl-120b-a12b");
        assert!(apply_requested_model(&mut cfg, Some("unknown/rogue-model")).is_err());
    }

    #[tokio::test]
    async fn expired_timer_auto_submits_and_blocks_subsequent_access() {
        let (mut state, _repo) = make_state();
        let inv_repo = Arc::new(MockInviteRepo::default());
        state.invites = Some(inv_repo.clone());
        let router = build_router(state.clone(), Duration::from_secs(5), 1024 * 1024);

        let org_id = OrganizationId::new_v4();
        let cand_id = CandidateId::new_v4();
        let ws_id = WorkspaceId::new_v4();
        let inv_id = Uuid::parse_str("44444444-4444-4444-8444-444444444444").unwrap();
        let expired_start = chrono::Utc::now() - chrono::Duration::minutes(65);

        inv_repo
            .create_invite(&CandidateInvite {
                invite_id: inv_id,
                invite_code: "HR-EXPIRE01".to_string(),
                organization_id: org_id,
                assessment_id: AssessmentId::new_v4(),
                assessment_version_id: AssessmentVersionId::new_v4(),
                assessment_title: "Expired Timed Assessment".to_string(),
                duration_minutes: 60,
                candidate_id: cand_id,
                candidate_email: "expired@example.com".to_string(),
                candidate_name: "Expired Candidate".to_string(),
                status: InviteStatus::Started,
                session_id: Some(SessionId::new_v4()),
                workspace_id: Some(ws_id),
                monitoring_policy: MonitoringPolicy {
                    enforce_timer_expiry: true,
                    ..MonitoringPolicy::default()
                },
                tab_switch_count: 0,
                paste_event_count: 0,
                reset_count: 0,
                last_test_passed: 4,
                last_test_total: 6,
                submission_score: None,
                last_heartbeat_at: None,
                started_at: Some(expired_start),
                submitted_at: None,
                created_at: expired_start,
            })
            .await
            .unwrap();

        // 1. Login on an expired invite automatically finalizes it and returns 403 ASSESSMENT_SUBMITTED + conclusion.
        let login_resp = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/candidate/login")
                    .header("content-type", "application/json")
                    .body(Body::from(
                        serde_json::json!({
                            "invite_code": "HR-EXPIRE01",
                            "email": "expired@example.com"
                        })
                        .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(login_resp.status(), StatusCode::FORBIDDEN);
        let body: serde_json::Value =
            serde_json::from_slice(&to_bytes(login_resp.into_body(), 65536).await.unwrap())
                .unwrap();
        assert_eq!(body["code"], "ASSESSMENT_SUBMITTED");
        assert_eq!(body["details"]["conclusion"]["status"], "SUBMITTED");

        let stored = inv_repo
            .find_invite_by_code("HR-EXPIRE01")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.status, InviteStatus::Submitted);

        // 2. Subsequent workspace policy checks are also denied with ASSESSMENT_SUBMITTED.
        let access_err =
            enforce_workspace_policy(&state, ws_id, WorkspaceAction::Access, "expired-access")
                .await
                .unwrap_err();
        assert_eq!(access_err.status(), StatusCode::FORBIDDEN);
        let rec_body: serde_json::Value =
            serde_json::from_slice(&to_bytes(access_err.into_body(), 65536).await.unwrap())
                .unwrap();
        assert_eq!(rec_body["code"], "ASSESSMENT_SUBMITTED");
        assert_eq!(rec_body["details"]["conclusion"]["status"], "SUBMITTED");
    }
}
