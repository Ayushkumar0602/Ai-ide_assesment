#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use std::sync::Arc;

use chrono::{DateTime, Utc};
use control_plane_domain::{
    Assessment, AssessmentLifecycleState, AssessmentVersion, CandidateSession, DomainError,
    ServiceHealthState, WorkspaceMetadata,
};
use control_plane_ports::{
    AssessmentRepository, Clock, IdGenerator, IdempotentResult, PortError, ReadinessProbe,
    SessionRepository, WorkspaceMetadataRepository,
};
use platform_security::{AuthContext, SecurityError};
use platform_types::{
    AssessmentId, AssessmentVersionId, CandidateId, CellId, IdempotencyKey, OrganizationId,
    SessionId, Sha256Digest, StateVersion, WorkspaceId,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum ApplicationError {
    #[error("authorization denied: {0}")]
    Security(#[from] SecurityError),
    #[error("domain error: {0}")]
    Domain(#[from] DomainError),
    #[error("infrastructure error: {0}")]
    Infrastructure(String),
}

impl From<PortError> for ApplicationError {
    fn from(value: PortError) -> Self {
        match value {
            PortError::Domain(d) => Self::Domain(d),
            PortError::Unavailable(m) | PortError::Timeout(m) | PortError::Internal(m) => {
                Self::Infrastructure(m)
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HealthReport {
    pub status: ServiceHealthState,
    pub service: String,
    pub version: String,
    pub failed_dependencies: Vec<String>,
}

pub struct HealthService {
    service_name: String,
    version: String,
    probes: Vec<Arc<dyn ReadinessProbe>>,
}

impl HealthService {
    #[must_use]
    pub fn new(
        service_name: impl Into<String>,
        version: impl Into<String>,
        probes: Vec<Arc<dyn ReadinessProbe>>,
    ) -> Self {
        Self {
            service_name: service_name.into(),
            version: version.into(),
            probes,
        }
    }

    #[must_use]
    pub fn liveness(&self) -> HealthReport {
        HealthReport {
            status: ServiceHealthState::Healthy,
            service: self.service_name.clone(),
            version: self.version.clone(),
            failed_dependencies: Vec::new(),
        }
    }

    pub async fn readiness(&self) -> HealthReport {
        let mut failed = Vec::new();
        for probe in &self.probes {
            if probe.check_ready().await.is_err() {
                failed.push(probe.dependency_name().to_string());
            }
        }
        let status = if failed.is_empty() {
            ServiceHealthState::Healthy
        } else {
            ServiceHealthState::Degraded
        };
        HealthReport {
            status,
            service: self.service_name.clone(),
            version: self.version.clone(),
            failed_dependencies: failed,
        }
    }
}

pub struct SystemClock;
impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

pub struct UuidV7Generator;
impl IdGenerator for UuidV7Generator {
    fn next_uuid(&self) -> Uuid {
        Uuid::now_v7()
    }
}

#[derive(Debug, Clone)]
pub struct CreateAssessmentCmd {
    pub organization_id: OrganizationId,
    pub title: String,
    pub duration_minutes: u32,
}

#[derive(Debug, Clone)]
pub struct CreateAssessmentVersionCmd {
    pub organization_id: OrganizationId,
    pub assessment_id: AssessmentId,
    pub repository_digest: Sha256Digest,
    pub environment_definition: serde_json::Value,
    pub expected_assessment_version: Option<StateVersion>,
}

#[derive(Debug, Clone)]
pub struct TransitionVersionCmd {
    pub organization_id: OrganizationId,
    pub assessment_id: AssessmentId,
    pub version_number: u32,
    pub next_state: AssessmentLifecycleState,
    pub expected_state_version: StateVersion,
    pub environment_image_digest: Option<Sha256Digest>,
}

#[derive(Debug, Clone)]
pub struct StartSessionCmd {
    pub organization_id: OrganizationId,
    pub assessment_id: AssessmentId,
    pub assessment_version_id: AssessmentVersionId,
    pub candidate_id: CandidateId,
    pub selected_runtime_profile: Option<String>,
    pub idempotency_key: IdempotencyKey,
}

#[derive(Debug, Clone)]
pub struct RequestWorkspaceRefCmd {
    pub organization_id: OrganizationId,
    pub session_id: SessionId,
    pub idempotency_key: IdempotencyKey,
}

pub struct ControlPlaneService {
    assessments: Arc<dyn AssessmentRepository>,
    sessions: Arc<dyn SessionRepository>,
    workspaces: Arc<dyn WorkspaceMetadataRepository>,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    default_cell_id: CellId,
}

impl ControlPlaneService {
    #[must_use]
    pub fn new(
        assessments: Arc<dyn AssessmentRepository>,
        sessions: Arc<dyn SessionRepository>,
        workspaces: Arc<dyn WorkspaceMetadataRepository>,
        clock: Arc<dyn Clock>,
        ids: Arc<dyn IdGenerator>,
        default_cell_id: CellId,
    ) -> Self {
        Self {
            assessments,
            sessions,
            workspaces,
            clock,
            ids,
            default_cell_id,
        }
    }

    pub async fn create_assessment(
        &self,
        auth: &AuthContext,
        cmd: CreateAssessmentCmd,
    ) -> Result<Assessment, ApplicationError> {
        auth.require_recruiter(cmd.organization_id)?;
        let id = AssessmentId::from_uuid(self.ids.next_uuid());
        let assessment = Assessment::create(
            id,
            cmd.organization_id,
            cmd.title,
            cmd.duration_minutes,
            self.clock.now(),
        )?;
        self.assessments.create_assessment(&assessment).await?;
        Ok(assessment)
    }

    pub async fn get_assessment(
        &self,
        auth: &AuthContext,
        organization_id: OrganizationId,
        assessment_id: AssessmentId,
    ) -> Result<Assessment, ApplicationError> {
        auth.require_recruiter(organization_id)?;
        self.assessments
            .get_assessment(organization_id, assessment_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("assessment not found".to_string()).into())
    }

    pub async fn list_assessments(
        &self,
        auth: &AuthContext,
        organization_id: OrganizationId,
    ) -> Result<Vec<Assessment>, ApplicationError> {
        auth.require_recruiter(organization_id)?;
        Ok(self.assessments.list_assessments(organization_id).await?)
    }

    pub async fn get_assessment_version(
        &self,
        auth: &AuthContext,
        organization_id: OrganizationId,
        assessment_version_id: AssessmentVersionId,
    ) -> Result<AssessmentVersion, ApplicationError> {
        auth.require_organization(organization_id)?;
        self.assessments
            .get_version_by_id(organization_id, assessment_version_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("assessment version not found".to_string()).into())
    }

    pub async fn get_latest_assessment_version(
        &self,
        auth: &AuthContext,
        organization_id: OrganizationId,
        assessment_id: AssessmentId,
    ) -> Result<AssessmentVersion, ApplicationError> {
        auth.require_organization(organization_id)?;
        let assessment = self
            .assessments
            .get_assessment(organization_id, assessment_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("assessment not found".to_string()))?;
        let version_number = assessment.latest_version_number.ok_or_else(|| {
            DomainError::NotFound("assessment has no published version yet".to_string())
        })?;
        self.assessments
            .get_version(organization_id, assessment_id, version_number)
            .await?
            .ok_or_else(|| {
                DomainError::NotFound("latest assessment version not found".to_string()).into()
            })
    }

    pub async fn create_assessment_version(
        &self,
        auth: &AuthContext,
        cmd: CreateAssessmentVersionCmd,
    ) -> Result<AssessmentVersion, ApplicationError> {
        auth.require_recruiter(cmd.organization_id)?;
        let mut assessment = self
            .assessments
            .get_assessment(cmd.organization_id, cmd.assessment_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("assessment not found".to_string()))?;

        let expected = cmd
            .expected_assessment_version
            .unwrap_or(assessment.version);
        let next_version_num = assessment.latest_version_number.unwrap_or(0) + 1;
        assessment.record_new_version(next_version_num, expected)?;

        let version = AssessmentVersion::create_draft(
            AssessmentVersionId::from_uuid(self.ids.next_uuid()),
            cmd.assessment_id,
            cmd.organization_id,
            next_version_num,
            cmd.repository_digest,
            cmd.environment_definition,
            self.clock.now(),
        )?;

        self.assessments
            .create_version(&assessment, expected, &version)
            .await?;
        Ok(version)
    }

    pub async fn transition_assessment_version(
        &self,
        auth: &AuthContext,
        cmd: TransitionVersionCmd,
    ) -> Result<AssessmentVersion, ApplicationError> {
        auth.require_recruiter(cmd.organization_id)?;
        let mut version = self
            .assessments
            .get_version(cmd.organization_id, cmd.assessment_id, cmd.version_number)
            .await?
            .ok_or_else(|| DomainError::NotFound("assessment version not found".to_string()))?;

        version.transition(
            cmd.next_state,
            cmd.expected_state_version,
            cmd.environment_image_digest,
            self.clock.now(),
        )?;

        self.assessments
            .save_version(&version, cmd.expected_state_version)
            .await?;
        Ok(version)
    }

    pub async fn start_session(
        &self,
        auth: &AuthContext,
        cmd: StartSessionCmd,
    ) -> Result<IdempotentResult<CandidateSession>, ApplicationError> {
        auth.require_candidate(cmd.organization_id, cmd.candidate_id)?;

        let assessment = self
            .assessments
            .get_assessment(cmd.organization_id, cmd.assessment_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("assessment not found".to_string()))?;

        let version = self
            .assessments
            .get_version_by_id(cmd.organization_id, cmd.assessment_version_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("assessment version not found".to_string()))?;

        if version.assessment_id != assessment.assessment_id {
            return Err(DomainError::Validation(
                "assessment_version_id does not belong to assessment_id".to_string(),
            )
            .into());
        }
        if version.state != AssessmentLifecycleState::Published || !version.immutable {
            return Err(DomainError::Validation(
                "cannot start candidate session against an unpublished assessment version"
                    .to_string(),
            )
            .into());
        }

        let session = CandidateSession::start(
            SessionId::from_uuid(self.ids.next_uuid()),
            cmd.organization_id,
            cmd.assessment_id,
            cmd.assessment_version_id,
            cmd.candidate_id,
            cmd.selected_runtime_profile,
            assessment.duration_minutes,
            cmd.idempotency_key.clone(),
            self.clock.now(),
        );

        let result = self
            .sessions
            .create_or_get_idempotent(&session, &cmd.idempotency_key)
            .await?;
        Ok(result)
    }

    pub async fn get_session(
        &self,
        auth: &AuthContext,
        organization_id: OrganizationId,
        session_id: SessionId,
    ) -> Result<CandidateSession, ApplicationError> {
        let session = self
            .sessions
            .get_session(organization_id, session_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("session not found".to_string()))?;
        auth.require_candidate(session.organization_id, session.candidate_id)?;
        Ok(session)
    }

    pub async fn request_workspace_ref(
        &self,
        auth: &AuthContext,
        cmd: RequestWorkspaceRefCmd,
    ) -> Result<IdempotentResult<WorkspaceMetadata>, ApplicationError> {
        let mut session = self
            .sessions
            .get_session(cmd.organization_id, cmd.session_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("session not found".to_string()))?;

        auth.require_candidate(session.organization_id, session.candidate_id)?;

        let ws = WorkspaceMetadata::request(
            WorkspaceId::from_uuid(self.ids.next_uuid()),
            session.organization_id,
            session.assessment_id,
            session.assessment_version_id,
            session.candidate_id,
            session.session_id,
            self.default_cell_id.clone(),
            cmd.idempotency_key.clone(),
            self.clock.now(),
        );

        let res = self
            .workspaces
            .create_or_get_idempotent(&ws, &cmd.idempotency_key)
            .await?;

        let workspace_id = match &res {
            IdempotentResult::Created(w) | IdempotentResult::Existing(w) => w.workspace_id,
        };

        if session.workspace_id.is_none() {
            let expected = session.state_version;
            session.bind_workspace(workspace_id, expected)?;
            // Best-effort bind under race; if another concurrent caller already bound it, ignore concurrency conflict after verifying.
            if let Err(PortError::Domain(DomainError::ConcurrencyConflict { .. })) =
                self.sessions.save_session(&session, expected).await
            {
                // Re-read to confirm bound
                let reloaded = self
                    .sessions
                    .get_session(cmd.organization_id, cmd.session_id)
                    .await?
                    .ok_or_else(|| DomainError::NotFound("session not found".to_string()))?;
                if reloaded.workspace_id != Some(workspace_id) {
                    return Err(DomainError::Validation(
                        "session bound to conflicting workspace".to_string(),
                    )
                    .into());
                }
            }
        }

        Ok(res)
    }

    pub async fn get_workspace_ref(
        &self,
        auth: &AuthContext,
        organization_id: OrganizationId,
        workspace_id: WorkspaceId,
    ) -> Result<WorkspaceMetadata, ApplicationError> {
        let ws = self
            .workspaces
            .get_workspace(organization_id, workspace_id)
            .await?
            .ok_or_else(|| DomainError::NotFound("workspace not found".to_string()))?;
        auth.require_workspace(ws.organization_id, ws.candidate_id, ws.workspace_id)?;
        Ok(ws)
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, sync::Mutex};

    use async_trait::async_trait;
    use platform_security::ActorRole;
    use tokio::sync::Barrier;

    use super::*;

    #[derive(Default)]
    struct InMemoryRepo {
        assessments: Mutex<HashMap<(OrganizationId, AssessmentId), Assessment>>,
        versions: Mutex<HashMap<AssessmentVersionId, AssessmentVersion>>,
        sessions: Mutex<HashMap<SessionId, CandidateSession>>,
        session_idem:
            Mutex<HashMap<(OrganizationId, AssessmentVersionId, CandidateId, String), SessionId>>,
        workspaces: Mutex<HashMap<WorkspaceId, WorkspaceMetadata>>,
        workspace_idem: Mutex<HashMap<(OrganizationId, SessionId, String), WorkspaceId>>,
    }

    #[async_trait]
    impl AssessmentRepository for InMemoryRepo {
        async fn create_assessment(&self, assessment: &Assessment) -> Result<(), PortError> {
            self.assessments.lock().unwrap().insert(
                (assessment.organization_id, assessment.assessment_id),
                assessment.clone(),
            );
            Ok(())
        }

        async fn get_assessment(
            &self,
            organization_id: OrganizationId,
            assessment_id: AssessmentId,
        ) -> Result<Option<Assessment>, PortError> {
            Ok(self
                .assessments
                .lock()
                .unwrap()
                .get(&(organization_id, assessment_id))
                .cloned())
        }

        async fn list_assessments(
            &self,
            organization_id: OrganizationId,
        ) -> Result<Vec<Assessment>, PortError> {
            Ok(self
                .assessments
                .lock()
                .unwrap()
                .values()
                .filter(|a| a.organization_id == organization_id)
                .cloned()
                .collect())
        }

        async fn create_version(
            &self,
            assessment: &Assessment,
            expected_assessment_version: StateVersion,
            version: &AssessmentVersion,
        ) -> Result<(), PortError> {
            let mut assessments = self.assessments.lock().unwrap();
            let current = assessments
                .get_mut(&(assessment.organization_id, assessment.assessment_id))
                .ok_or_else(|| DomainError::NotFound("assessment".to_string()))?;
            if current.version != expected_assessment_version {
                return Err(DomainError::ConcurrencyConflict {
                    expected: expected_assessment_version.value(),
                    actual: current.version.value(),
                }
                .into());
            }
            *current = assessment.clone();
            self.versions
                .lock()
                .unwrap()
                .insert(version.assessment_version_id, version.clone());
            Ok(())
        }

        async fn get_version(
            &self,
            organization_id: OrganizationId,
            assessment_id: AssessmentId,
            version_number: u32,
        ) -> Result<Option<AssessmentVersion>, PortError> {
            Ok(self
                .versions
                .lock()
                .unwrap()
                .values()
                .find(|v| {
                    v.organization_id == organization_id
                        && v.assessment_id == assessment_id
                        && v.version_number == version_number
                })
                .cloned())
        }

        async fn get_version_by_id(
            &self,
            organization_id: OrganizationId,
            assessment_version_id: AssessmentVersionId,
        ) -> Result<Option<AssessmentVersion>, PortError> {
            Ok(self
                .versions
                .lock()
                .unwrap()
                .get(&assessment_version_id)
                .filter(|v| v.organization_id == organization_id)
                .cloned())
        }

        async fn save_version(
            &self,
            version: &AssessmentVersion,
            expected_state_version: StateVersion,
        ) -> Result<(), PortError> {
            let mut versions = self.versions.lock().unwrap();
            let cur = versions
                .get_mut(&version.assessment_version_id)
                .ok_or_else(|| DomainError::NotFound("version".to_string()))?;
            if cur.state_version != expected_state_version {
                return Err(DomainError::ConcurrencyConflict {
                    expected: expected_state_version.value(),
                    actual: cur.state_version.value(),
                }
                .into());
            }
            *cur = version.clone();
            if version.state == AssessmentLifecycleState::Published
                && let Some(a) = self
                    .assessments
                    .lock()
                    .unwrap()
                    .get_mut(&(version.organization_id, version.assessment_id))
            {
                a.state = AssessmentLifecycleState::Published;
            }
            Ok(())
        }
    }

    #[async_trait]
    impl SessionRepository for InMemoryRepo {
        async fn create_or_get_idempotent(
            &self,
            session: &CandidateSession,
            idempotency_key: &IdempotencyKey,
        ) -> Result<IdempotentResult<CandidateSession>, PortError> {
            let mut idem = self.session_idem.lock().unwrap();
            let key = (
                session.organization_id,
                session.assessment_version_id,
                session.candidate_id,
                idempotency_key.as_str().to_string(),
            );
            if let Some(existing_id) = idem.get(&key) {
                let existing = self
                    .sessions
                    .lock()
                    .unwrap()
                    .get(existing_id)
                    .cloned()
                    .unwrap();
                return Ok(IdempotentResult::Existing(existing));
            }
            idem.insert(key, session.session_id);
            self.sessions
                .lock()
                .unwrap()
                .insert(session.session_id, session.clone());
            Ok(IdempotentResult::Created(session.clone()))
        }

        async fn get_session(
            &self,
            organization_id: OrganizationId,
            session_id: SessionId,
        ) -> Result<Option<CandidateSession>, PortError> {
            Ok(self
                .sessions
                .lock()
                .unwrap()
                .get(&session_id)
                .filter(|s| s.organization_id == organization_id)
                .cloned())
        }

        async fn find_by_candidate_version(
            &self,
            organization_id: OrganizationId,
            assessment_version_id: AssessmentVersionId,
            candidate_id: CandidateId,
        ) -> Result<Option<CandidateSession>, PortError> {
            Ok(self
                .sessions
                .lock()
                .unwrap()
                .values()
                .find(|s| {
                    s.organization_id == organization_id
                        && s.assessment_version_id == assessment_version_id
                        && s.candidate_id == candidate_id
                })
                .cloned())
        }

        async fn save_session(
            &self,
            session: &CandidateSession,
            expected_state_version: StateVersion,
        ) -> Result<(), PortError> {
            let mut sessions = self.sessions.lock().unwrap();
            let cur = sessions
                .get_mut(&session.session_id)
                .ok_or_else(|| DomainError::NotFound("session".to_string()))?;
            if cur.state_version != expected_state_version {
                return Err(DomainError::ConcurrencyConflict {
                    expected: expected_state_version.value(),
                    actual: cur.state_version.value(),
                }
                .into());
            }
            *cur = session.clone();
            Ok(())
        }
    }

    #[async_trait]
    impl WorkspaceMetadataRepository for InMemoryRepo {
        async fn create_or_get_idempotent(
            &self,
            workspace: &WorkspaceMetadata,
            idempotency_key: &IdempotencyKey,
        ) -> Result<IdempotentResult<WorkspaceMetadata>, PortError> {
            let mut idem = self.workspace_idem.lock().unwrap();
            let key = (
                workspace.organization_id,
                workspace.session_id,
                idempotency_key.as_str().to_string(),
            );
            if let Some(existing_id) = idem.get(&key) {
                let existing = self
                    .workspaces
                    .lock()
                    .unwrap()
                    .get(existing_id)
                    .cloned()
                    .unwrap();
                return Ok(IdempotentResult::Existing(existing));
            }
            idem.insert(key, workspace.workspace_id);
            self.workspaces
                .lock()
                .unwrap()
                .insert(workspace.workspace_id, workspace.clone());
            Ok(IdempotentResult::Created(workspace.clone()))
        }

        async fn get_workspace(
            &self,
            organization_id: OrganizationId,
            workspace_id: WorkspaceId,
        ) -> Result<Option<WorkspaceMetadata>, PortError> {
            Ok(self
                .workspaces
                .lock()
                .unwrap()
                .get(&workspace_id)
                .filter(|w| w.organization_id == organization_id)
                .cloned())
        }

        async fn save_workspace(
            &self,
            workspace: &WorkspaceMetadata,
            expected_state_version: StateVersion,
        ) -> Result<(), PortError> {
            let mut workspaces = self.workspaces.lock().unwrap();
            let cur = workspaces
                .get_mut(&workspace.workspace_id)
                .ok_or_else(|| DomainError::NotFound("workspace".to_string()))?;
            if cur.state_version != expected_state_version {
                return Err(DomainError::ConcurrencyConflict {
                    expected: expected_state_version.value(),
                    actual: cur.state_version.value(),
                }
                .into());
            }
            *cur = workspace.clone();
            Ok(())
        }
    }

    fn setup_service() -> (Arc<ControlPlaneService>, OrganizationId, AuthContext) {
        let repo = Arc::new(InMemoryRepo::default());
        let svc = Arc::new(ControlPlaneService::new(
            repo.clone(),
            repo.clone(),
            repo,
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            CellId::parse("local-cell-01").unwrap(),
        ));
        let org_id = OrganizationId::new_v4();
        let recruiter = AuthContext {
            actor_id: Uuid::new_v4(),
            organization_id: org_id,
            role: ActorRole::Recruiter,
            candidate_id: None,
            bound_workspace_id: None,
        };
        (svc, org_id, recruiter)
    }

    async fn create_published_assessment(
        svc: &ControlPlaneService,
        org_id: OrganizationId,
        recruiter: &AuthContext,
    ) -> (Assessment, AssessmentVersion) {
        let assessment = svc
            .create_assessment(
                recruiter,
                CreateAssessmentCmd {
                    organization_id: org_id,
                    title: "Node Fullstack Debugging".to_string(),
                    duration_minutes: 90,
                },
            )
            .await
            .unwrap();
        let digest = Sha256Digest::parse(format!("sha256:{}", "b".repeat(64))).unwrap();
        let mut ver = svc
            .create_assessment_version(
                recruiter,
                CreateAssessmentVersionCmd {
                    organization_id: org_id,
                    assessment_id: assessment.assessment_id,
                    repository_digest: digest.clone(),
                    environment_definition: serde_json::json!({"apiVersion": "platform.example/v1"}),
                    expected_assessment_version: Some(assessment.version),
                },
            )
            .await
            .unwrap();

        for (next, img) in [
            (AssessmentLifecycleState::Analyzing, None),
            (AssessmentLifecycleState::Building, None),
            (AssessmentLifecycleState::Validating, None),
            (AssessmentLifecycleState::Ready, Some(digest)),
            (AssessmentLifecycleState::Published, None),
        ] {
            ver = svc
                .transition_assessment_version(
                    recruiter,
                    TransitionVersionCmd {
                        organization_id: org_id,
                        assessment_id: assessment.assessment_id,
                        version_number: ver.version_number,
                        next_state: next,
                        expected_state_version: ver.state_version,
                        environment_image_digest: img,
                    },
                )
                .await
                .unwrap();
        }
        (assessment, ver)
    }

    #[tokio::test]
    async fn concurrent_duplicate_start_creates_only_one_session() {
        let (svc, org_id, recruiter) = setup_service();
        let (assessment, ver) = create_published_assessment(&svc, org_id, &recruiter).await;

        let cand_id = CandidateId::new_v4();
        let cand_auth = AuthContext {
            actor_id: cand_id.as_uuid(),
            organization_id: org_id,
            role: ActorRole::Candidate,
            candidate_id: Some(cand_id),
            bound_workspace_id: None,
        };

        let barrier = Arc::new(Barrier::new(8));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let svc_c = svc.clone();
            let auth_c = cand_auth.clone();
            let bar_c = barrier.clone();
            let cmd = StartSessionCmd {
                organization_id: org_id,
                assessment_id: assessment.assessment_id,
                assessment_version_id: ver.assessment_version_id,
                candidate_id: cand_id,
                selected_runtime_profile: None,
                idempotency_key: IdempotencyKey::parse("concurrent-start-001").unwrap(),
            };
            handles.push(tokio::spawn(async move {
                bar_c.wait().await;
                svc_c.start_session(&auth_c, cmd).await.unwrap()
            }));
        }

        let mut created_count = 0usize;
        let mut session_ids = Vec::new();
        for h in handles {
            match h.await.unwrap() {
                IdempotentResult::Created(s) => {
                    created_count += 1;
                    session_ids.push(s.session_id);
                }
                IdempotentResult::Existing(s) => {
                    session_ids.push(s.session_id);
                }
            }
        }
        assert_eq!(created_count, 1);
        assert!(session_ids.windows(2).all(|w| w[0] == w[1]));
    }

    #[tokio::test]
    async fn stale_version_update_and_cross_tenant_authorization_fail() {
        let (svc, org_id, recruiter) = setup_service();
        let (assessment, ver) = create_published_assessment(&svc, org_id, &recruiter).await;

        // Stale state_version update rejected
        let stale = StateVersion::initial();
        let err = svc
            .transition_assessment_version(
                &recruiter,
                TransitionVersionCmd {
                    organization_id: org_id,
                    assessment_id: assessment.assessment_id,
                    version_number: ver.version_number,
                    next_state: AssessmentLifecycleState::Archived,
                    expected_state_version: stale,
                    environment_image_digest: None,
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(
            err,
            ApplicationError::Domain(DomainError::ConcurrencyConflict { .. })
        ));

        // Cross-org recruiter denied
        let other_org_recruiter = AuthContext {
            actor_id: Uuid::new_v4(),
            organization_id: OrganizationId::new_v4(),
            role: ActorRole::Recruiter,
            candidate_id: None,
            bound_workspace_id: None,
        };
        let auth_err = svc
            .get_assessment(&other_org_recruiter, org_id, assessment.assessment_id)
            .await
            .unwrap_err();
        assert!(matches!(
            auth_err,
            ApplicationError::Security(SecurityError::CrossOrganizationDenied)
        ));

        // Candidate A cannot read Candidate B's session/workspace
        let cand_a = CandidateId::new_v4();
        let cand_b = CandidateId::new_v4();
        let auth_a = AuthContext {
            actor_id: cand_a.as_uuid(),
            organization_id: org_id,
            role: ActorRole::Candidate,
            candidate_id: Some(cand_a),
            bound_workspace_id: None,
        };
        let auth_b = AuthContext {
            actor_id: cand_b.as_uuid(),
            organization_id: org_id,
            role: ActorRole::Candidate,
            candidate_id: Some(cand_b),
            bound_workspace_id: None,
        };

        let sess_a = match svc
            .start_session(
                &auth_a,
                StartSessionCmd {
                    organization_id: org_id,
                    assessment_id: assessment.assessment_id,
                    assessment_version_id: ver.assessment_version_id,
                    candidate_id: cand_a,
                    selected_runtime_profile: None,
                    idempotency_key: IdempotencyKey::parse("sess-a-0001").unwrap(),
                },
            )
            .await
            .unwrap()
        {
            IdempotentResult::Created(s) | IdempotentResult::Existing(s) => s,
        };

        let ws_a = match svc
            .request_workspace_ref(
                &auth_a,
                RequestWorkspaceRefCmd {
                    organization_id: org_id,
                    session_id: sess_a.session_id,
                    idempotency_key: IdempotencyKey::parse("ws-a-0001").unwrap(),
                },
            )
            .await
            .unwrap()
        {
            IdempotentResult::Created(w) | IdempotentResult::Existing(w) => w,
        };

        assert!(matches!(
            svc.get_session(&auth_b, org_id, sess_a.session_id).await,
            Err(ApplicationError::Security(
                SecurityError::CandidateOwnershipDenied
            ))
        ));
        assert!(matches!(
            svc.get_workspace_ref(&auth_b, org_id, ws_a.workspace_id)
                .await,
            Err(ApplicationError::Security(
                SecurityError::CandidateOwnershipDenied
            ))
        ));
    }
}
