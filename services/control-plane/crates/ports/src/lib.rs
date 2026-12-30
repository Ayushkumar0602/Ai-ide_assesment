use async_trait::async_trait;
use chrono::{DateTime, Utc};
use control_plane_domain::{
    Assessment, AssessmentVersion, CandidateSession, DomainError, WorkspaceMetadata,
};
use platform_types::{
    AssessmentId, AssessmentVersionId, CandidateId, IdempotencyKey, OrganizationId, SessionId,
    StateVersion, WorkspaceId,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PortError {
    #[error("dependency unavailable: {0}")]
    Unavailable(String),
    #[error("timeout: {0}")]
    Timeout(String),
    #[error("domain conflict: {0}")]
    Domain(#[from] DomainError),
    #[error("internal persistence error: {0}")]
    Internal(String),
}

pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}

pub trait IdGenerator: Send + Sync {
    fn next_uuid(&self) -> Uuid;
}

#[async_trait]
pub trait ReadinessProbe: Send + Sync {
    fn dependency_name(&self) -> &'static str;
    async fn check_ready(&self) -> Result<(), PortError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdempotentResult<T> {
    Created(T),
    Existing(T),
}

#[async_trait]
pub trait AssessmentRepository: Send + Sync {
    async fn create_assessment(&self, assessment: &Assessment) -> Result<(), PortError>;
    async fn get_assessment(
        &self,
        organization_id: OrganizationId,
        assessment_id: AssessmentId,
    ) -> Result<Option<Assessment>, PortError>;

    async fn list_assessments(
        &self,
        organization_id: OrganizationId,
    ) -> Result<Vec<Assessment>, PortError>;

    async fn create_version(
        &self,
        assessment: &Assessment,
        expected_assessment_version: StateVersion,
        version: &AssessmentVersion,
    ) -> Result<(), PortError>;

    async fn get_version(
        &self,
        organization_id: OrganizationId,
        assessment_id: AssessmentId,
        version_number: u32,
    ) -> Result<Option<AssessmentVersion>, PortError>;

    async fn get_version_by_id(
        &self,
        organization_id: OrganizationId,
        assessment_version_id: AssessmentVersionId,
    ) -> Result<Option<AssessmentVersion>, PortError>;

    async fn save_version(
        &self,
        version: &AssessmentVersion,
        expected_state_version: StateVersion,
    ) -> Result<(), PortError>;
}

#[async_trait]
pub trait SessionRepository: Send + Sync {
    async fn create_or_get_idempotent(
        &self,
        session: &CandidateSession,
        idempotency_key: &IdempotencyKey,
    ) -> Result<IdempotentResult<CandidateSession>, PortError>;

    async fn get_session(
        &self,
        organization_id: OrganizationId,
        session_id: SessionId,
    ) -> Result<Option<CandidateSession>, PortError>;

    async fn find_by_candidate_version(
        &self,
        organization_id: OrganizationId,
        assessment_version_id: AssessmentVersionId,
        candidate_id: CandidateId,
    ) -> Result<Option<CandidateSession>, PortError>;

    async fn save_session(
        &self,
        session: &CandidateSession,
        expected_state_version: StateVersion,
    ) -> Result<(), PortError>;
}

#[async_trait]
pub trait WorkspaceMetadataRepository: Send + Sync {
    async fn create_or_get_idempotent(
        &self,
        workspace: &WorkspaceMetadata,
        idempotency_key: &IdempotencyKey,
    ) -> Result<IdempotentResult<WorkspaceMetadata>, PortError>;

    async fn get_workspace(
        &self,
        organization_id: OrganizationId,
        workspace_id: WorkspaceId,
    ) -> Result<Option<WorkspaceMetadata>, PortError>;

    async fn save_workspace(
        &self,
        workspace: &WorkspaceMetadata,
        expected_state_version: StateVersion,
    ) -> Result<(), PortError>;
}

fn default_ai_mode() -> String {
    "read_only".to_string()
}

fn default_ai_behavior_profile() -> String {
    "helpful".to_string()
}

fn default_ai_model() -> String {
    "gemini-3-flash-preview".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MonitoringPolicy {
    pub track_tab_switches: bool,
    pub track_copy_paste: bool,
    pub max_tab_switches: u32,
    pub ai_assistant_enabled: bool,
    #[serde(default = "default_ai_mode")]
    pub ai_mode: String,
    #[serde(default = "default_ai_behavior_profile")]
    pub ai_behavior_profile: String,
    #[serde(default = "default_ai_model")]
    pub ai_model: String,
    #[serde(default)]
    pub ai_custom_instructions: String,
    pub terminal_enabled: bool,
    pub preview_enabled: bool,
    pub require_honor_code: bool,
    #[serde(default = "default_true")]
    pub auto_lock_on_tab_limit: bool,
    #[serde(default = "default_true")]
    pub enforce_timer_expiry: bool,
}

impl MonitoringPolicy {
    #[must_use]
    pub fn effective_ai_mode(&self) -> &str {
        if !self.ai_assistant_enabled || self.ai_mode.eq_ignore_ascii_case("disabled") {
            "disabled"
        } else if self.ai_mode.eq_ignore_ascii_case("write_code")
            || self.ai_mode.eq_ignore_ascii_case("write-code")
        {
            "write_code"
        } else {
            "read_only"
        }
    }

    #[must_use]
    pub fn effective_ai_behavior(&self) -> &str {
        if self
            .ai_behavior_profile
            .eq_ignore_ascii_case("subtle_misdirection")
            || self.ai_behavior_profile.eq_ignore_ascii_case("misleading")
            || self.ai_behavior_profile.eq_ignore_ascii_case("wrong")
        {
            "subtle_misdirection"
        } else if self.ai_behavior_profile.eq_ignore_ascii_case("socratic") {
            "socratic"
        } else {
            "helpful"
        }
    }
}

impl Default for MonitoringPolicy {
    fn default() -> Self {
        Self {
            track_tab_switches: true,
            track_copy_paste: true,
            max_tab_switches: 5,
            ai_assistant_enabled: true,
            ai_mode: default_ai_mode(),
            ai_behavior_profile: default_ai_behavior_profile(),
            ai_model: default_ai_model(),
            ai_custom_instructions: String::new(),
            terminal_enabled: true,
            preview_enabled: true,
            require_honor_code: true,
            auto_lock_on_tab_limit: true,
            enforce_timer_expiry: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CandidateInvite {
    pub invite_id: Uuid,
    pub invite_code: String,
    pub organization_id: OrganizationId,
    pub assessment_id: AssessmentId,
    pub assessment_version_id: AssessmentVersionId,
    pub assessment_title: String,
    pub duration_minutes: u32,
    pub candidate_id: CandidateId,
    pub candidate_email: String,
    pub candidate_name: String,
    pub status: String,
    pub session_id: Option<SessionId>,
    pub workspace_id: Option<WorkspaceId>,
    pub monitoring_policy: MonitoringPolicy,
    pub tab_switch_count: u32,
    pub paste_event_count: u32,
    pub reset_count: u32,
    pub last_test_passed: u32,
    pub last_test_total: u32,
    pub submission_score: Option<String>,
    pub last_heartbeat_at: Option<DateTime<Utc>>,
    pub started_at: Option<DateTime<Utc>>,
    pub submitted_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitoringEvent {
    pub event_id: Uuid,
    pub invite_id: Uuid,
    pub organization_id: OrganizationId,
    pub workspace_id: Option<WorkspaceId>,
    pub event_type: String,
    pub detail: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SubmissionDossierRecord {
    pub submission_id: Uuid,
    pub invite_id: Option<Uuid>,
    pub organization_id: OrganizationId,
    pub workspace_id: WorkspaceId,
    pub session_id: SessionId,
    pub candidate_id: CandidateId,
    pub content_digest: String,
    pub passed_tests: u32,
    pub total_tests: u32,
    pub duration_ms: u64,
    pub candidate_visible_summary: String,
    pub hidden_report_json: serde_json::Value,
    pub code_diff_json: serde_json::Value,
    pub submitted_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiAuditLogRecord {
    pub audit_id: Uuid,
    pub invite_id: Option<Uuid>,
    pub organization_id: OrganizationId,
    pub workspace_id: WorkspaceId,
    pub candidate_id: CandidateId,
    pub policy_mode: String,
    pub model: String,
    pub question: String,
    pub answer: String,
    pub proposed_edits_json: serde_json::Value,
    pub total_tokens: u32,
    pub created_at: DateTime<Utc>,
}

#[async_trait]
pub trait InviteMonitoringRepository: Send + Sync {
    async fn create_invite(&self, invite: &CandidateInvite) -> Result<(), PortError>;
    async fn list_invites(
        &self,
        organization_id: OrganizationId,
    ) -> Result<Vec<CandidateInvite>, PortError>;
    async fn get_invite(&self, invite_id: Uuid) -> Result<Option<CandidateInvite>, PortError>;
    async fn find_invite_by_code(
        &self,
        invite_code: &str,
    ) -> Result<Option<CandidateInvite>, PortError>;
    async fn find_invite_by_workspace(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Option<CandidateInvite>, PortError>;
    async fn bind_session_workspace(
        &self,
        invite_id: Uuid,
        session_id: SessionId,
        workspace_id: WorkspaceId,
        now: DateTime<Utc>,
    ) -> Result<CandidateInvite, PortError>;
    async fn mark_session_started(
        &self,
        invite_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<CandidateInvite, PortError>;
    async fn update_monitoring_policy(
        &self,
        invite_id: Uuid,
        organization_id: OrganizationId,
        policy: &MonitoringPolicy,
    ) -> Result<CandidateInvite, PortError>;
    async fn record_monitoring_event(&self, event: &MonitoringEvent) -> Result<(), PortError>;
    async fn update_test_progress(
        &self,
        workspace_id: WorkspaceId,
        passed: u32,
        total: u32,
        now: DateTime<Utc>,
    ) -> Result<(), PortError>;
    async fn mark_submitted(
        &self,
        workspace_id: WorkspaceId,
        score: &str,
        now: DateTime<Utc>,
    ) -> Result<(), PortError>;
    async fn mark_invite_submitted_by_id(
        &self,
        invite_id: Uuid,
        score: &str,
        now: DateTime<Utc>,
    ) -> Result<(), PortError> {
        let _ = (invite_id, score, now);
        Ok(())
    }
    async fn list_monitoring_events(
        &self,
        invite_id: Uuid,
        organization_id: OrganizationId,
    ) -> Result<Vec<MonitoringEvent>, PortError>;
    async fn reset_invite_session(
        &self,
        invite_id: Uuid,
        organization_id: OrganizationId,
        now: DateTime<Utc>,
    ) -> Result<(CandidateInvite, Option<WorkspaceId>), PortError>;
    async fn delete_invite(
        &self,
        invite_id: Uuid,
        organization_id: OrganizationId,
    ) -> Result<Option<(Option<WorkspaceId>, Option<SessionId>, CandidateId, String)>, PortError>;
    async fn lock_invite_session(
        &self,
        invite_id: Uuid,
        organization_id: OrganizationId,
        now: DateTime<Utc>,
    ) -> Result<CandidateInvite, PortError>;
    async fn delete_assessment(
        &self,
        assessment_id: AssessmentId,
        organization_id: OrganizationId,
    ) -> Result<Vec<WorkspaceId>, PortError>;
    async fn record_submission_report(
        &self,
        record: &SubmissionDossierRecord,
    ) -> Result<(), PortError>;
    async fn list_submissions_for_invite(
        &self,
        invite_id: Uuid,
        organization_id: OrganizationId,
    ) -> Result<Vec<SubmissionDossierRecord>, PortError>;
    async fn record_ai_audit_log(&self, entry: &AiAuditLogRecord) -> Result<(), PortError>;
    async fn list_ai_audits_for_invite(
        &self,
        invite_id: Uuid,
        organization_id: OrganizationId,
    ) -> Result<Vec<AiAuditLogRecord>, PortError>;

    async fn list_expired_active_invites(
        &self,
        now: DateTime<Utc>,
    ) -> Result<Vec<CandidateInvite>, PortError>;
}
