#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

//! Pure domain layer for control-plane bounded contexts.
//! Must not depend on HTTP frameworks, databases, brokers, Kubernetes, or cloud SDKs.

use chrono::{DateTime, Duration, Utc};
use platform_types::{
    AssessmentId, AssessmentVersionId, CandidateId, CellId, IdempotencyKey, OrganizationId,
    SessionId, Sha256Digest, StateVersion, WorkspaceId,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceHealthState {
    Healthy,
    Degraded,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum DomainError {
    #[error("validation error: {0}")]
    Validation(String),
    #[error("invalid state transition from {from} to {to}")]
    InvalidTransition { from: String, to: String },
    #[error("optimistic concurrency conflict: expected version {expected}, found {actual}")]
    ConcurrencyConflict { expected: u64, actual: u64 },
    #[error("not found: {0}")]
    NotFound(String),
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error("immutable resource cannot be modified: {0}")]
    Immutable(String),
    #[error("idempotency key conflict: {0}")]
    IdempotencyConflict(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AssessmentLifecycleState {
    Draft,
    Analyzing,
    Building,
    Validating,
    Ready,
    Published,
    Archived,
}

impl AssessmentLifecycleState {
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Draft => "DRAFT",
            Self::Analyzing => "ANALYZING",
            Self::Building => "BUILDING",
            Self::Validating => "VALIDATING",
            Self::Ready => "READY",
            Self::Published => "PUBLISHED",
            Self::Archived => "ARCHIVED",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        match raw {
            "DRAFT" => Ok(Self::Draft),
            "ANALYZING" => Ok(Self::Analyzing),
            "BUILDING" => Ok(Self::Building),
            "VALIDATING" => Ok(Self::Validating),
            "READY" => Ok(Self::Ready),
            "PUBLISHED" => Ok(Self::Published),
            "ARCHIVED" => Ok(Self::Archived),
            other => Err(DomainError::Validation(format!(
                "unknown assessment lifecycle state: {other}"
            ))),
        }
    }

    #[must_use]
    pub const fn can_transition_to(&self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Draft, Self::Analyzing)
                | (Self::Analyzing, Self::Building)
                | (Self::Building, Self::Validating)
                | (Self::Validating, Self::Ready)
                | (Self::Ready, Self::Published)
                | (Self::Published, Self::Archived)
                | (
                    Self::Analyzing | Self::Building | Self::Validating | Self::Ready,
                    Self::Draft
                )
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Assessment {
    pub assessment_id: AssessmentId,
    pub organization_id: OrganizationId,
    pub title: String,
    pub duration_minutes: u32,
    pub latest_version_number: Option<u32>,
    pub state: AssessmentLifecycleState,
    pub version: StateVersion,
    pub created_at: DateTime<Utc>,
}

impl Assessment {
    pub fn create(
        assessment_id: AssessmentId,
        organization_id: OrganizationId,
        title: impl Into<String>,
        duration_minutes: u32,
        now: DateTime<Utc>,
    ) -> Result<Self, DomainError> {
        let title = title.into();
        let trimmed = title.trim();
        if trimmed.len() < 3 || trimmed.len() > 200 {
            return Err(DomainError::Validation(
                "assessment title must be 3..=200 characters".to_string(),
            ));
        }
        if !(5..=10_080).contains(&duration_minutes) {
            return Err(DomainError::Validation(
                "duration_minutes must be 5..=10080".to_string(),
            ));
        }
        Ok(Self {
            assessment_id,
            organization_id,
            title: trimmed.to_string(),
            duration_minutes,
            latest_version_number: None,
            state: AssessmentLifecycleState::Draft,
            version: StateVersion::initial(),
            created_at: now,
        })
    }

    pub fn record_new_version(
        &mut self,
        version_number: u32,
        expected_version: StateVersion,
    ) -> Result<(), DomainError> {
        if self.version != expected_version {
            return Err(DomainError::ConcurrencyConflict {
                expected: expected_version.value(),
                actual: self.version.value(),
            });
        }
        if self.state == AssessmentLifecycleState::Archived {
            return Err(DomainError::Immutable(
                "archived assessment cannot accept new versions".to_string(),
            ));
        }
        self.latest_version_number = Some(version_number);
        self.version = self
            .version
            .next()
            .ok_or_else(|| DomainError::Validation("state version overflow".to_string()))?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssessmentVersion {
    pub assessment_version_id: AssessmentVersionId,
    pub assessment_id: AssessmentId,
    pub organization_id: OrganizationId,
    pub version_number: u32,
    pub state: AssessmentLifecycleState,
    pub state_version: StateVersion,
    pub repository_digest: Sha256Digest,
    pub environment_definition: serde_json::Value,
    pub environment_image_digest: Option<Sha256Digest>,
    pub immutable: bool,
    pub created_at: DateTime<Utc>,
    pub published_at: Option<DateTime<Utc>>,
}

impl AssessmentVersion {
    #[allow(clippy::too_many_arguments)]
    pub fn create_draft(
        assessment_version_id: AssessmentVersionId,
        assessment_id: AssessmentId,
        organization_id: OrganizationId,
        version_number: u32,
        repository_digest: Sha256Digest,
        environment_definition: serde_json::Value,
        now: DateTime<Utc>,
    ) -> Result<Self, DomainError> {
        if version_number == 0 {
            return Err(DomainError::Validation(
                "version_number must be >= 1".to_string(),
            ));
        }
        if !environment_definition.is_object() {
            return Err(DomainError::Validation(
                "environment_definition must be a JSON object".to_string(),
            ));
        }
        Ok(Self {
            assessment_version_id,
            assessment_id,
            organization_id,
            version_number,
            state: AssessmentLifecycleState::Draft,
            state_version: StateVersion::initial(),
            repository_digest,
            environment_definition,
            environment_image_digest: None,
            immutable: false,
            created_at: now,
            published_at: None,
        })
    }

    pub fn transition(
        &mut self,
        next: AssessmentLifecycleState,
        expected_state_version: StateVersion,
        image_digest: Option<Sha256Digest>,
        now: DateTime<Utc>,
    ) -> Result<(), DomainError> {
        if self.state_version != expected_state_version {
            return Err(DomainError::ConcurrencyConflict {
                expected: expected_state_version.value(),
                actual: self.state_version.value(),
            });
        }
        if self.immutable && next != AssessmentLifecycleState::Archived {
            return Err(DomainError::Immutable(
                "published assessment version is immutable".to_string(),
            ));
        }
        if !self.state.can_transition_to(next) {
            return Err(DomainError::InvalidTransition {
                from: self.state.as_str().to_string(),
                to: next.as_str().to_string(),
            });
        }

        if let Some(digest) = image_digest {
            self.environment_image_digest = Some(digest);
        }

        if next == AssessmentLifecycleState::Published {
            if self.environment_image_digest.is_none() {
                return Err(DomainError::Validation(
                    "cannot publish assessment version without built environment_image_digest"
                        .to_string(),
                ));
            }
            self.immutable = true;
            self.published_at = Some(now);
        }

        self.state = next;
        self.state_version = self
            .state_version
            .next()
            .ok_or_else(|| DomainError::Validation("state version overflow".to_string()))?;
        Ok(())
    }

    pub fn update_environment_definition(
        &mut self,
        new_definition: serde_json::Value,
        expected_state_version: StateVersion,
    ) -> Result<(), DomainError> {
        if self.immutable {
            return Err(DomainError::Immutable(
                "published assessment version cannot change environment_definition".to_string(),
            ));
        }
        if self.state_version != expected_state_version {
            return Err(DomainError::ConcurrencyConflict {
                expected: expected_state_version.value(),
                actual: self.state_version.value(),
            });
        }
        if !new_definition.is_object() {
            return Err(DomainError::Validation(
                "environment_definition must be a JSON object".to_string(),
            ));
        }
        self.environment_definition = new_definition;
        self.state_version = self
            .state_version
            .next()
            .ok_or_else(|| DomainError::Validation("state version overflow".to_string()))?;
        Ok(())
    }
}

/// Separate lifecycle for candidate assessment session (distinct from logical Workspace lifecycle).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SessionLifecycleState {
    Created,
    Active,
    Paused,
    Expired,
    Submitted,
    Closed,
}

impl SessionLifecycleState {
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Created => "CREATED",
            Self::Active => "ACTIVE",
            Self::Paused => "PAUSED",
            Self::Expired => "EXPIRED",
            Self::Submitted => "SUBMITTED",
            Self::Closed => "CLOSED",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        match raw {
            "CREATED" => Ok(Self::Created),
            "ACTIVE" => Ok(Self::Active),
            "PAUSED" => Ok(Self::Paused),
            "EXPIRED" => Ok(Self::Expired),
            "SUBMITTED" => Ok(Self::Submitted),
            "CLOSED" => Ok(Self::Closed),
            other => Err(DomainError::Validation(format!(
                "unknown session lifecycle state: {other}"
            ))),
        }
    }

    #[must_use]
    pub const fn can_transition_to(&self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Created, Self::Active)
                | (Self::Active, Self::Paused | Self::Expired | Self::Submitted)
                | (Self::Paused, Self::Active | Self::Expired | Self::Submitted)
                | (Self::Expired | Self::Submitted, Self::Closed)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InviteStatus {
    Invited,
    LoggedIn,
    Started,
    Submitted,
    Locked,
    Reset,
}

impl InviteStatus {
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Invited => "INVITED",
            Self::LoggedIn => "LOGGED_IN",
            Self::Started => "STARTED",
            Self::Submitted => "SUBMITTED",
            Self::Locked => "LOCKED",
            Self::Reset => "RESET",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        match raw.trim().to_ascii_uppercase().as_str() {
            "INVITED" => Ok(Self::Invited),
            "LOGGED_IN" => Ok(Self::LoggedIn),
            "STARTED" => Ok(Self::Started),
            "SUBMITTED" => Ok(Self::Submitted),
            "LOCKED" => Ok(Self::Locked),
            "RESET" => Ok(Self::Reset),
            other => Err(DomainError::Validation(format!(
                "unknown invite status: {other}"
            ))),
        }
    }

    #[must_use]
    pub const fn is_terminal(&self) -> bool {
        matches!(self, Self::Submitted | Self::Locked)
    }

    #[must_use]
    pub const fn can_transition_to(&self, next: Self) -> bool {
        matches!(
            (self, next),
            (
                Self::Invited | Self::Reset,
                Self::LoggedIn | Self::Started | Self::Locked
            ) | (
                Self::LoggedIn,
                Self::Started | Self::Submitted | Self::Locked | Self::Reset
            ) | (Self::Started, Self::Submitted | Self::Locked | Self::Reset)
                | (Self::Submitted | Self::Locked, Self::Reset)
        )
    }
}

impl std::fmt::Display for InviteStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CandidateSession {
    pub session_id: SessionId,
    pub organization_id: OrganizationId,
    pub assessment_id: AssessmentId,
    pub assessment_version_id: AssessmentVersionId,
    pub candidate_id: CandidateId,
    pub workspace_id: Option<WorkspaceId>,
    pub selected_runtime_profile: Option<String>,
    pub state: SessionLifecycleState,
    pub state_version: StateVersion,
    pub idempotency_key: IdempotencyKey,
    pub started_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

impl CandidateSession {
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        session_id: SessionId,
        organization_id: OrganizationId,
        assessment_id: AssessmentId,
        assessment_version_id: AssessmentVersionId,
        candidate_id: CandidateId,
        selected_runtime_profile: Option<String>,
        duration_minutes: u32,
        idempotency_key: IdempotencyKey,
        now: DateTime<Utc>,
    ) -> Self {
        let expires_at = now + Duration::minutes(i64::from(duration_minutes));
        Self {
            session_id,
            organization_id,
            assessment_id,
            assessment_version_id,
            candidate_id,
            workspace_id: None,
            selected_runtime_profile,
            state: SessionLifecycleState::Active,
            state_version: StateVersion::initial(),
            idempotency_key,
            started_at: now,
            expires_at,
        }
    }

    pub fn bind_workspace(
        &mut self,
        workspace_id: WorkspaceId,
        expected_state_version: StateVersion,
    ) -> Result<(), DomainError> {
        if self.state_version != expected_state_version {
            return Err(DomainError::ConcurrencyConflict {
                expected: expected_state_version.value(),
                actual: self.state_version.value(),
            });
        }
        if let Some(existing) = self.workspace_id {
            if existing == workspace_id {
                return Ok(());
            }
            return Err(DomainError::Validation(
                "session already bound to a different workspace".to_string(),
            ));
        }
        self.workspace_id = Some(workspace_id);
        self.state_version = self
            .state_version
            .next()
            .ok_or_else(|| DomainError::Validation("state version overflow".to_string()))?;
        Ok(())
    }

    pub fn transition(
        &mut self,
        next: SessionLifecycleState,
        expected_state_version: StateVersion,
    ) -> Result<(), DomainError> {
        if self.state_version != expected_state_version {
            return Err(DomainError::ConcurrencyConflict {
                expected: expected_state_version.value(),
                actual: self.state_version.value(),
            });
        }
        if !self.state.can_transition_to(next) {
            return Err(DomainError::InvalidTransition {
                from: self.state.as_str().to_string(),
                to: next.as_str().to_string(),
            });
        }
        self.state = next;
        self.state_version = self
            .state_version
            .next()
            .ok_or_else(|| DomainError::Validation("state version overflow".to_string()))?;
        Ok(())
    }
}

/// Logical Workspace lifecycle (independent of runtime, pod, container, host, or browser socket).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WorkspaceLifecycleState {
    Requested,
    Reserved,
    Provisioning,
    Ready,
    Active,
    Disconnected,
    Degraded,
    Recovering,
    Finalizing,
    Frozen,
    Terminating,
    Terminated,
    Failed,
}

impl WorkspaceLifecycleState {
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Requested => "REQUESTED",
            Self::Reserved => "RESERVED",
            Self::Provisioning => "PROVISIONING",
            Self::Ready => "READY",
            Self::Active => "ACTIVE",
            Self::Disconnected => "DISCONNECTED",
            Self::Degraded => "DEGRADED",
            Self::Recovering => "RECOVERING",
            Self::Finalizing => "FINALIZING",
            Self::Frozen => "FROZEN",
            Self::Terminating => "TERMINATING",
            Self::Terminated => "TERMINATED",
            Self::Failed => "FAILED",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, DomainError> {
        match raw {
            "REQUESTED" => Ok(Self::Requested),
            "RESERVED" => Ok(Self::Reserved),
            "PROVISIONING" => Ok(Self::Provisioning),
            "READY" => Ok(Self::Ready),
            "ACTIVE" => Ok(Self::Active),
            "DISCONNECTED" => Ok(Self::Disconnected),
            "DEGRADED" => Ok(Self::Degraded),
            "RECOVERING" => Ok(Self::Recovering),
            "FINALIZING" => Ok(Self::Finalizing),
            "FROZEN" => Ok(Self::Frozen),
            "TERMINATING" => Ok(Self::Terminating),
            "TERMINATED" => Ok(Self::Terminated),
            "FAILED" => Ok(Self::Failed),
            other => Err(DomainError::Validation(format!(
                "unknown workspace lifecycle state: {other}"
            ))),
        }
    }

    #[must_use]
    pub const fn can_transition_to(&self, next: Self) -> bool {
        matches!(
            (self, next),
            (Self::Requested, Self::Reserved | Self::Failed)
                | (
                    Self::Reserved,
                    Self::Provisioning | Self::Failed | Self::Terminating
                )
                | (
                    Self::Provisioning,
                    Self::Ready | Self::Failed | Self::Terminating
                )
                | (
                    Self::Ready,
                    Self::Active | Self::Disconnected | Self::Degraded | Self::Finalizing
                )
                | (
                    Self::Active,
                    Self::Disconnected | Self::Degraded | Self::Finalizing
                )
                | (
                    Self::Disconnected,
                    Self::Active | Self::Degraded | Self::Finalizing
                )
                | (
                    Self::Degraded,
                    Self::Recovering | Self::Failed | Self::Terminating
                )
                | (Self::Recovering, Self::Ready | Self::Active | Self::Failed)
                | (Self::Finalizing, Self::Frozen | Self::Failed)
                | (Self::Frozen, Self::Terminating)
                | (Self::Terminating, Self::Terminated)
        )
    }
}

/// Control-plane reference metadata for a logical workspace.
/// Runtime placement and ExecutionProvider allocation are owned by the orchestrator (P5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceMetadata {
    pub workspace_id: WorkspaceId,
    pub organization_id: OrganizationId,
    pub assessment_id: AssessmentId,
    pub assessment_version_id: AssessmentVersionId,
    pub candidate_id: CandidateId,
    pub session_id: SessionId,
    pub cell_id: CellId,
    pub state: WorkspaceLifecycleState,
    pub state_version: StateVersion,
    pub revision_high_water_mark: u64,
    pub idempotency_key: IdempotencyKey,
    pub last_checkpoint_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

impl WorkspaceMetadata {
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn request(
        workspace_id: WorkspaceId,
        organization_id: OrganizationId,
        assessment_id: AssessmentId,
        assessment_version_id: AssessmentVersionId,
        candidate_id: CandidateId,
        session_id: SessionId,
        cell_id: CellId,
        idempotency_key: IdempotencyKey,
        now: DateTime<Utc>,
    ) -> Self {
        Self {
            workspace_id,
            organization_id,
            assessment_id,
            assessment_version_id,
            candidate_id,
            session_id,
            cell_id,
            state: WorkspaceLifecycleState::Requested,
            state_version: StateVersion::initial(),
            revision_high_water_mark: 0,
            idempotency_key,
            last_checkpoint_at: None,
            created_at: now,
        }
    }

    pub fn transition(
        &mut self,
        next: WorkspaceLifecycleState,
        expected_state_version: StateVersion,
    ) -> Result<(), DomainError> {
        if self.state_version != expected_state_version {
            return Err(DomainError::ConcurrencyConflict {
                expected: expected_state_version.value(),
                actual: self.state_version.value(),
            });
        }
        if !self.state.can_transition_to(next) {
            return Err(DomainError::InvalidTransition {
                from: self.state.as_str().to_string(),
                to: next.as_str().to_string(),
            });
        }
        self.state = next;
        self.state_version = self
            .state_version
            .next()
            .ok_or_else(|| DomainError::Validation("state version overflow".to_string()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_digest() -> Sha256Digest {
        Sha256Digest::parse(format!("sha256:{}", "a".repeat(64))).unwrap()
    }

    #[test]
    fn assessment_version_lifecycle_and_immutability() {
        let now = Utc::now();
        let mut ver = AssessmentVersion::create_draft(
            AssessmentVersionId::new_v4(),
            AssessmentId::new_v4(),
            OrganizationId::new_v4(),
            1,
            sample_digest(),
            serde_json::json!({"apiVersion": "platform.example/v1"}),
            now,
        )
        .unwrap();

        ver.transition(
            AssessmentLifecycleState::Analyzing,
            StateVersion::initial(),
            None,
            now,
        )
        .unwrap();
        ver.transition(
            AssessmentLifecycleState::Building,
            ver.state_version,
            None,
            now,
        )
        .unwrap();
        ver.transition(
            AssessmentLifecycleState::Validating,
            ver.state_version,
            None,
            now,
        )
        .unwrap();
        ver.transition(
            AssessmentLifecycleState::Ready,
            ver.state_version,
            Some(sample_digest()),
            now,
        )
        .unwrap();
        ver.transition(
            AssessmentLifecycleState::Published,
            ver.state_version,
            None,
            now,
        )
        .unwrap();

        assert!(ver.immutable);
        assert_eq!(
            ver.update_environment_definition(serde_json::json!({}), ver.state_version),
            Err(DomainError::Immutable(
                "published assessment version cannot change environment_definition".to_string()
            ))
        );
        assert!(matches!(
            ver.transition(
                AssessmentLifecycleState::Draft,
                ver.state_version,
                None,
                now
            ),
            Err(DomainError::Immutable(_))
        ));
    }

    #[test]
    fn stale_state_version_is_rejected() {
        let now = Utc::now();
        let mut ws = WorkspaceMetadata::request(
            WorkspaceId::new_v4(),
            OrganizationId::new_v4(),
            AssessmentId::new_v4(),
            AssessmentVersionId::new_v4(),
            CandidateId::new_v4(),
            SessionId::new_v4(),
            CellId::parse("local-cell-01").unwrap(),
            IdempotencyKey::parse("req-key-123456").unwrap(),
            now,
        );
        let stale = ws.state_version;
        ws.transition(WorkspaceLifecycleState::Reserved, stale)
            .unwrap();
        assert_eq!(
            ws.transition(WorkspaceLifecycleState::Provisioning, stale),
            Err(DomainError::ConcurrencyConflict {
                expected: 1,
                actual: 2
            })
        );
    }

    #[test]
    fn workspace_reconnect_and_session_lifecycle_are_separate() {
        let now = Utc::now();
        let mut session = CandidateSession::start(
            SessionId::new_v4(),
            OrganizationId::new_v4(),
            AssessmentId::new_v4(),
            AssessmentVersionId::new_v4(),
            CandidateId::new_v4(),
            None,
            60,
            IdempotencyKey::parse("sess-key-123456").unwrap(),
            now,
        );

        let mut ws = WorkspaceMetadata::request(
            WorkspaceId::new_v4(),
            session.organization_id,
            session.assessment_id,
            session.assessment_version_id,
            session.candidate_id,
            session.session_id,
            CellId::parse("local-cell-01").unwrap(),
            IdempotencyKey::parse("ws-key-123456").unwrap(),
            now,
        );
        session
            .bind_workspace(ws.workspace_id, session.state_version)
            .unwrap();

        for next in [
            WorkspaceLifecycleState::Reserved,
            WorkspaceLifecycleState::Provisioning,
            WorkspaceLifecycleState::Ready,
            WorkspaceLifecycleState::Active,
            WorkspaceLifecycleState::Disconnected,
            WorkspaceLifecycleState::Active,
        ] {
            ws.transition(next, ws.state_version).unwrap();
        }
        // Workspace disconnect/reconnect did not alter active session state.
        assert_eq!(session.state, SessionLifecycleState::Active);

        assert!(InviteStatus::Invited.can_transition_to(InviteStatus::LoggedIn));
        assert!(InviteStatus::Started.can_transition_to(InviteStatus::Submitted));
        assert!(!InviteStatus::Submitted.can_transition_to(InviteStatus::Started));
        assert!(InviteStatus::Submitted.is_terminal());
        assert_eq!(
            InviteStatus::parse("started").unwrap(),
            InviteStatus::Started
        );
    }
}
