#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use control_plane_domain::{
    Assessment, AssessmentLifecycleState, AssessmentVersion, CandidateSession, DomainError,
    InviteStatus, SessionLifecycleState, WorkspaceLifecycleState, WorkspaceMetadata,
};
use control_plane_ports::{
    AiAuditLogRecord, AssessmentRepository, CandidateInvite, IdempotentResult,
    InviteMonitoringRepository, MonitoringEvent, MonitoringPolicy, PortError, ReadinessProbe,
    SessionRepository, SubmissionDossierRecord, WorkspaceMetadataRepository,
};
use platform_types::{
    AssessmentId, AssessmentVersionId, CandidateId, CellId, IdempotencyKey, OrganizationId,
    SessionId, Sha256Digest, StateVersion, WorkspaceId,
};
use sqlx::{PgPool, Row, postgres::PgRow};
use uuid::Uuid;

#[derive(Clone)]
pub struct PostgresControlPlaneStore {
    pool: PgPool,
}

impl PostgresControlPlaneStore {
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn run_migrations(&self) -> Result<(), PortError> {
        sqlx::migrate!("../../migrations")
            .run(&self.pool)
            .await
            .map_err(|e| PortError::Internal(format!("migration failed: {e}")))
    }
}

#[async_trait]
impl ReadinessProbe for PostgresControlPlaneStore {
    fn dependency_name(&self) -> &'static str {
        "postgres"
    }

    async fn check_ready(&self) -> Result<(), PortError> {
        sqlx::query("SELECT 1")
            .execute(&self.pool)
            .await
            .map(|_| ())
            .map_err(|e| PortError::Unavailable(e.to_string()))
    }
}

fn map_sqlx_err(err: sqlx::Error) -> PortError {
    match err {
        sqlx::Error::PoolTimedOut => PortError::Timeout("postgres pool timed out".to_string()),
        other => PortError::Internal(other.to_string()),
    }
}

fn to_state_version(raw: i64) -> Result<StateVersion, PortError> {
    u64::try_from(raw)
        .ok()
        .and_then(StateVersion::from_u64)
        .ok_or_else(|| PortError::Internal(format!("invalid persisted state_version: {raw}")))
}

fn to_i64_version(v: StateVersion) -> Result<i64, PortError> {
    i64::try_from(v.value()).map_err(|_| PortError::Internal("state_version overflow".to_string()))
}

fn map_assessment_row(row: &PgRow) -> Result<Assessment, PortError> {
    let state_raw: String = row.try_get("state").map_err(map_sqlx_err)?;
    let duration_i32: i32 = row.try_get("duration_minutes").map_err(map_sqlx_err)?;
    let latest_ver_i32: Option<i32> = row.try_get("latest_version_number").map_err(map_sqlx_err)?;
    let version_i64: i64 = row.try_get("version").map_err(map_sqlx_err)?;

    Ok(Assessment {
        assessment_id: AssessmentId::from_uuid(
            row.try_get::<Uuid, _>("assessment_id")
                .map_err(map_sqlx_err)?,
        ),
        organization_id: OrganizationId::from_uuid(
            row.try_get::<Uuid, _>("organization_id")
                .map_err(map_sqlx_err)?,
        ),
        title: row.try_get("title").map_err(map_sqlx_err)?,
        duration_minutes: u32::try_from(duration_i32)
            .map_err(|_| PortError::Internal("negative duration_minutes".to_string()))?,
        latest_version_number: latest_ver_i32
            .map(u32::try_from)
            .transpose()
            .map_err(|_| PortError::Internal("negative latest_version_number".to_string()))?,
        state: AssessmentLifecycleState::parse(&state_raw).map_err(PortError::Domain)?,
        version: to_state_version(version_i64)?,
        created_at: row
            .try_get::<DateTime<Utc>, _>("created_at")
            .map_err(map_sqlx_err)?,
    })
}

fn map_version_row(row: &PgRow) -> Result<AssessmentVersion, PortError> {
    let state_raw: String = row.try_get("state").map_err(map_sqlx_err)?;
    let version_num_i32: i32 = row.try_get("version_number").map_err(map_sqlx_err)?;
    let state_ver_i64: i64 = row.try_get("state_version").map_err(map_sqlx_err)?;
    let repo_digest_raw: String = row.try_get("repository_digest").map_err(map_sqlx_err)?;
    let img_digest_raw: Option<String> = row
        .try_get("environment_image_digest")
        .map_err(map_sqlx_err)?;

    Ok(AssessmentVersion {
        assessment_version_id: AssessmentVersionId::from_uuid(
            row.try_get::<Uuid, _>("assessment_version_id")
                .map_err(map_sqlx_err)?,
        ),
        assessment_id: AssessmentId::from_uuid(
            row.try_get::<Uuid, _>("assessment_id")
                .map_err(map_sqlx_err)?,
        ),
        organization_id: OrganizationId::from_uuid(
            row.try_get::<Uuid, _>("organization_id")
                .map_err(map_sqlx_err)?,
        ),
        version_number: u32::try_from(version_num_i32)
            .map_err(|_| PortError::Internal("invalid version_number".to_string()))?,
        state: AssessmentLifecycleState::parse(&state_raw).map_err(PortError::Domain)?,
        state_version: to_state_version(state_ver_i64)?,
        repository_digest: Sha256Digest::parse(repo_digest_raw)
            .map_err(|e| PortError::Internal(e.to_string()))?,
        environment_definition: row
            .try_get("environment_definition")
            .map_err(map_sqlx_err)?,
        environment_image_digest: img_digest_raw
            .map(Sha256Digest::parse)
            .transpose()
            .map_err(|e| PortError::Internal(e.to_string()))?,
        immutable: row.try_get("immutable").map_err(map_sqlx_err)?,
        created_at: row.try_get("created_at").map_err(map_sqlx_err)?,
        published_at: row.try_get("published_at").map_err(map_sqlx_err)?,
    })
}

fn map_session_row(row: &PgRow) -> Result<CandidateSession, PortError> {
    let state_raw: String = row.try_get("state").map_err(map_sqlx_err)?;
    let state_ver_i64: i64 = row.try_get("state_version").map_err(map_sqlx_err)?;
    let idem_raw: String = row.try_get("idempotency_key").map_err(map_sqlx_err)?;
    let ws_uuid: Option<Uuid> = row.try_get("workspace_id").map_err(map_sqlx_err)?;

    Ok(CandidateSession {
        session_id: SessionId::from_uuid(
            row.try_get::<Uuid, _>("session_id").map_err(map_sqlx_err)?,
        ),
        organization_id: OrganizationId::from_uuid(
            row.try_get::<Uuid, _>("organization_id")
                .map_err(map_sqlx_err)?,
        ),
        assessment_id: AssessmentId::from_uuid(
            row.try_get::<Uuid, _>("assessment_id")
                .map_err(map_sqlx_err)?,
        ),
        assessment_version_id: AssessmentVersionId::from_uuid(
            row.try_get::<Uuid, _>("assessment_version_id")
                .map_err(map_sqlx_err)?,
        ),
        candidate_id: CandidateId::from_uuid(
            row.try_get::<Uuid, _>("candidate_id")
                .map_err(map_sqlx_err)?,
        ),
        workspace_id: ws_uuid.map(WorkspaceId::from_uuid),
        selected_runtime_profile: row
            .try_get("selected_runtime_profile")
            .map_err(map_sqlx_err)?,
        state: SessionLifecycleState::parse(&state_raw).map_err(PortError::Domain)?,
        state_version: to_state_version(state_ver_i64)?,
        idempotency_key: IdempotencyKey::parse(idem_raw)
            .map_err(|e| PortError::Internal(e.to_string()))?,
        started_at: row.try_get("started_at").map_err(map_sqlx_err)?,
        expires_at: row.try_get("expires_at").map_err(map_sqlx_err)?,
    })
}

fn map_workspace_row(row: &PgRow) -> Result<WorkspaceMetadata, PortError> {
    let state_raw: String = row.try_get("state").map_err(map_sqlx_err)?;
    let state_ver_i64: i64 = row.try_get("state_version").map_err(map_sqlx_err)?;
    let hwm_i64: i64 = row
        .try_get("revision_high_water_mark")
        .map_err(map_sqlx_err)?;
    let cell_raw: String = row.try_get("cell_id").map_err(map_sqlx_err)?;
    let idem_raw: String = row.try_get("idempotency_key").map_err(map_sqlx_err)?;

    Ok(WorkspaceMetadata {
        workspace_id: WorkspaceId::from_uuid(
            row.try_get::<Uuid, _>("workspace_id")
                .map_err(map_sqlx_err)?,
        ),
        organization_id: OrganizationId::from_uuid(
            row.try_get::<Uuid, _>("organization_id")
                .map_err(map_sqlx_err)?,
        ),
        assessment_id: AssessmentId::from_uuid(
            row.try_get::<Uuid, _>("assessment_id")
                .map_err(map_sqlx_err)?,
        ),
        assessment_version_id: AssessmentVersionId::from_uuid(
            row.try_get::<Uuid, _>("assessment_version_id")
                .map_err(map_sqlx_err)?,
        ),
        candidate_id: CandidateId::from_uuid(
            row.try_get::<Uuid, _>("candidate_id")
                .map_err(map_sqlx_err)?,
        ),
        session_id: SessionId::from_uuid(
            row.try_get::<Uuid, _>("session_id").map_err(map_sqlx_err)?,
        ),
        cell_id: CellId::parse(cell_raw).map_err(|e| PortError::Internal(e.to_string()))?,
        state: WorkspaceLifecycleState::parse(&state_raw).map_err(PortError::Domain)?,
        state_version: to_state_version(state_ver_i64)?,
        revision_high_water_mark: u64::try_from(hwm_i64)
            .map_err(|_| PortError::Internal("negative revision_high_water_mark".to_string()))?,
        idempotency_key: IdempotencyKey::parse(idem_raw)
            .map_err(|e| PortError::Internal(e.to_string()))?,
        last_checkpoint_at: row.try_get("last_checkpoint_at").map_err(map_sqlx_err)?,
        created_at: row.try_get("created_at").map_err(map_sqlx_err)?,
    })
}

#[async_trait]
impl AssessmentRepository for PostgresControlPlaneStore {
    async fn create_assessment(&self, assessment: &Assessment) -> Result<(), PortError> {
        let duration_i32 = i32::try_from(assessment.duration_minutes)
            .map_err(|_| PortError::Internal("duration overflow".to_string()))?;
        let latest_i32 = assessment
            .latest_version_number
            .map(i32::try_from)
            .transpose()
            .map_err(|_| PortError::Internal("version overflow".to_string()))?;
        let version_i64 = to_i64_version(assessment.version)?;

        sqlx::query(
            "INSERT INTO assessments (assessment_id, organization_id, title, duration_minutes, latest_version_number, state, version, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(assessment.assessment_id.as_uuid())
        .bind(assessment.organization_id.as_uuid())
        .bind(&assessment.title)
        .bind(duration_i32)
        .bind(latest_i32)
        .bind(assessment.state.as_str())
        .bind(version_i64)
        .bind(assessment.created_at)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx_err)?;

        Ok(())
    }

    async fn get_assessment(
        &self,
        organization_id: OrganizationId,
        assessment_id: AssessmentId,
    ) -> Result<Option<Assessment>, PortError> {
        let row = sqlx::query(
            "SELECT assessment_id, organization_id, title, duration_minutes, latest_version_number, state, version, created_at
             FROM assessments
             WHERE organization_id = $1 AND assessment_id = $2",
        )
        .bind(organization_id.as_uuid())
        .bind(assessment_id.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx_err)?;

        row.as_ref().map(map_assessment_row).transpose()
    }

    async fn list_assessments(
        &self,
        organization_id: OrganizationId,
    ) -> Result<Vec<Assessment>, PortError> {
        let rows = sqlx::query(
            "SELECT assessment_id, organization_id, title, duration_minutes, latest_version_number, state, version, created_at
             FROM assessments
             WHERE organization_id = $1
             ORDER BY created_at DESC
             LIMIT 50",
        )
        .bind(organization_id.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx_err)?;

        rows.iter().map(map_assessment_row).collect()
    }

    async fn create_version(
        &self,
        assessment: &Assessment,
        expected_assessment_version: StateVersion,
        version: &AssessmentVersion,
    ) -> Result<(), PortError> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx_err)?;
        let expected_i64 = to_i64_version(expected_assessment_version)?;
        let next_i64 = to_i64_version(assessment.version)?;
        let ver_num_i32 = i32::try_from(version.version_number)
            .map_err(|_| PortError::Internal("version_number overflow".to_string()))?;

        let updated = sqlx::query(
            "UPDATE assessments
             SET latest_version_number = $1, version = $2
             WHERE organization_id = $3 AND assessment_id = $4 AND version = $5",
        )
        .bind(ver_num_i32)
        .bind(next_i64)
        .bind(assessment.organization_id.as_uuid())
        .bind(assessment.assessment_id.as_uuid())
        .bind(expected_i64)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_err)?;

        if updated.rows_affected() == 0 {
            return Err(DomainError::ConcurrencyConflict {
                expected: expected_assessment_version.value(),
                actual: 0,
            }
            .into());
        }

        let state_ver_i64 = to_i64_version(version.state_version)?;
        sqlx::query(
            "INSERT INTO assessment_versions
             (assessment_version_id, assessment_id, organization_id, version_number, state, state_version, repository_digest, environment_definition, environment_image_digest, immutable, created_at, published_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
        )
        .bind(version.assessment_version_id.as_uuid())
        .bind(version.assessment_id.as_uuid())
        .bind(version.organization_id.as_uuid())
        .bind(ver_num_i32)
        .bind(version.state.as_str())
        .bind(state_ver_i64)
        .bind(version.repository_digest.as_str())
        .bind(&version.environment_definition)
        .bind(version.environment_image_digest.as_ref().map(Sha256Digest::as_str))
        .bind(version.immutable)
        .bind(version.created_at)
        .bind(version.published_at)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_err)?;

        tx.commit().await.map_err(map_sqlx_err)?;
        Ok(())
    }

    async fn get_version(
        &self,
        organization_id: OrganizationId,
        assessment_id: AssessmentId,
        version_number: u32,
    ) -> Result<Option<AssessmentVersion>, PortError> {
        let ver_i32 = i32::try_from(version_number)
            .map_err(|_| PortError::Internal("version_number overflow".to_string()))?;
        let row = sqlx::query(
            "SELECT assessment_version_id, assessment_id, organization_id, version_number, state, state_version, repository_digest, environment_definition, environment_image_digest, immutable, created_at, published_at
             FROM assessment_versions
             WHERE organization_id = $1 AND assessment_id = $2 AND version_number = $3",
        )
        .bind(organization_id.as_uuid())
        .bind(assessment_id.as_uuid())
        .bind(ver_i32)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx_err)?;

        row.as_ref().map(map_version_row).transpose()
    }

    async fn get_version_by_id(
        &self,
        organization_id: OrganizationId,
        assessment_version_id: AssessmentVersionId,
    ) -> Result<Option<AssessmentVersion>, PortError> {
        let row = sqlx::query(
            "SELECT assessment_version_id, assessment_id, organization_id, version_number, state, state_version, repository_digest, environment_definition, environment_image_digest, immutable, created_at, published_at
             FROM assessment_versions
             WHERE organization_id = $1 AND assessment_version_id = $2",
        )
        .bind(organization_id.as_uuid())
        .bind(assessment_version_id.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx_err)?;

        row.as_ref().map(map_version_row).transpose()
    }

    async fn save_version(
        &self,
        version: &AssessmentVersion,
        expected_state_version: StateVersion,
    ) -> Result<(), PortError> {
        let expected_i64 = to_i64_version(expected_state_version)?;
        let next_i64 = to_i64_version(version.state_version)?;

        let mut tx = self.pool.begin().await.map_err(map_sqlx_err)?;
        let updated = sqlx::query(
            "UPDATE assessment_versions
             SET state = $1, state_version = $2, environment_definition = $3, environment_image_digest = $4, immutable = $5, published_at = $6
             WHERE organization_id = $7 AND assessment_version_id = $8 AND state_version = $9",
        )
        .bind(version.state.as_str())
        .bind(next_i64)
        .bind(&version.environment_definition)
        .bind(version.environment_image_digest.as_ref().map(Sha256Digest::as_str))
        .bind(version.immutable)
        .bind(version.published_at)
        .bind(version.organization_id.as_uuid())
        .bind(version.assessment_version_id.as_uuid())
        .bind(expected_i64)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_err)?;

        if updated.rows_affected() == 0 {
            tx.rollback().await.map_err(map_sqlx_err)?;
            return Err(DomainError::ConcurrencyConflict {
                expected: expected_state_version.value(),
                actual: 0,
            }
            .into());
        }

        if version.state == AssessmentLifecycleState::Published {
            sqlx::query(
                "UPDATE assessments
                 SET state = 'PUBLISHED', version = version + 1
                 WHERE organization_id = $1 AND assessment_id = $2 AND state != 'ARCHIVED'",
            )
            .bind(version.organization_id.as_uuid())
            .bind(version.assessment_id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx_err)?;
        }

        tx.commit().await.map_err(map_sqlx_err)?;
        Ok(())
    }
}

#[async_trait]
impl SessionRepository for PostgresControlPlaneStore {
    async fn create_or_get_idempotent(
        &self,
        session: &CandidateSession,
        idempotency_key: &IdempotencyKey,
    ) -> Result<IdempotentResult<CandidateSession>, PortError> {
        let state_ver_i64 = to_i64_version(session.state_version)?;
        let inserted = sqlx::query(
            "INSERT INTO candidate_sessions
             (session_id, organization_id, assessment_id, assessment_version_id, candidate_id, workspace_id, selected_runtime_profile, state, state_version, idempotency_key, started_at, expires_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
             ON CONFLICT (organization_id, assessment_version_id, candidate_id, idempotency_key) DO NOTHING
             RETURNING session_id, organization_id, assessment_id, assessment_version_id, candidate_id, workspace_id, selected_runtime_profile, state, state_version, idempotency_key, started_at, expires_at",
        )
        .bind(session.session_id.as_uuid())
        .bind(session.organization_id.as_uuid())
        .bind(session.assessment_id.as_uuid())
        .bind(session.assessment_version_id.as_uuid())
        .bind(session.candidate_id.as_uuid())
        .bind(session.workspace_id.map(|w| w.as_uuid()))
        .bind(&session.selected_runtime_profile)
        .bind(session.state.as_str())
        .bind(state_ver_i64)
        .bind(idempotency_key.as_str())
        .bind(session.started_at)
        .bind(session.expires_at)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx_err)?;

        if let Some(row) = inserted {
            return Ok(IdempotentResult::Created(map_session_row(&row)?));
        }

        let existing = sqlx::query(
            "SELECT session_id, organization_id, assessment_id, assessment_version_id, candidate_id, workspace_id, selected_runtime_profile, state, state_version, idempotency_key, started_at, expires_at
             FROM candidate_sessions
             WHERE organization_id = $1 AND assessment_version_id = $2 AND candidate_id = $3 AND idempotency_key = $4",
        )
        .bind(session.organization_id.as_uuid())
        .bind(session.assessment_version_id.as_uuid())
        .bind(session.candidate_id.as_uuid())
        .bind(idempotency_key.as_str())
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx_err)?;

        Ok(IdempotentResult::Existing(map_session_row(&existing)?))
    }

    async fn get_session(
        &self,
        organization_id: OrganizationId,
        session_id: SessionId,
    ) -> Result<Option<CandidateSession>, PortError> {
        let row = sqlx::query(
            "SELECT session_id, organization_id, assessment_id, assessment_version_id, candidate_id, workspace_id, selected_runtime_profile, state, state_version, idempotency_key, started_at, expires_at
             FROM candidate_sessions
             WHERE organization_id = $1 AND session_id = $2",
        )
        .bind(organization_id.as_uuid())
        .bind(session_id.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx_err)?;

        row.as_ref().map(map_session_row).transpose()
    }

    async fn find_by_candidate_version(
        &self,
        organization_id: OrganizationId,
        assessment_version_id: AssessmentVersionId,
        candidate_id: CandidateId,
    ) -> Result<Option<CandidateSession>, PortError> {
        let row = sqlx::query(
            "SELECT session_id, organization_id, assessment_id, assessment_version_id, candidate_id, workspace_id, selected_runtime_profile, state, state_version, idempotency_key, started_at, expires_at
             FROM candidate_sessions
             WHERE organization_id = $1 AND assessment_version_id = $2 AND candidate_id = $3
             ORDER BY started_at DESC
             LIMIT 1",
        )
        .bind(organization_id.as_uuid())
        .bind(assessment_version_id.as_uuid())
        .bind(candidate_id.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx_err)?;

        row.as_ref().map(map_session_row).transpose()
    }

    async fn save_session(
        &self,
        session: &CandidateSession,
        expected_state_version: StateVersion,
    ) -> Result<(), PortError> {
        let expected_i64 = to_i64_version(expected_state_version)?;
        let next_i64 = to_i64_version(session.state_version)?;

        let updated = sqlx::query(
            "UPDATE candidate_sessions
             SET workspace_id = $1, state = $2, state_version = $3
             WHERE organization_id = $4 AND session_id = $5 AND state_version = $6",
        )
        .bind(session.workspace_id.map(|w| w.as_uuid()))
        .bind(session.state.as_str())
        .bind(next_i64)
        .bind(session.organization_id.as_uuid())
        .bind(session.session_id.as_uuid())
        .bind(expected_i64)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx_err)?;

        if updated.rows_affected() == 0 {
            return Err(DomainError::ConcurrencyConflict {
                expected: expected_state_version.value(),
                actual: 0,
            }
            .into());
        }
        Ok(())
    }
}

#[async_trait]
impl WorkspaceMetadataRepository for PostgresControlPlaneStore {
    async fn create_or_get_idempotent(
        &self,
        workspace: &WorkspaceMetadata,
        idempotency_key: &IdempotencyKey,
    ) -> Result<IdempotentResult<WorkspaceMetadata>, PortError> {
        let state_ver_i64 = to_i64_version(workspace.state_version)?;
        let hwm_i64 = i64::try_from(workspace.revision_high_water_mark)
            .map_err(|_| PortError::Internal("hwm overflow".to_string()))?;

        let inserted = sqlx::query(
            "INSERT INTO workspaces
             (workspace_id, organization_id, assessment_id, assessment_version_id, candidate_id, session_id, cell_id, state, state_version, revision_high_water_mark, idempotency_key, last_checkpoint_at, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
             ON CONFLICT (session_id) DO NOTHING
             RETURNING workspace_id, organization_id, assessment_id, assessment_version_id, candidate_id, session_id, cell_id, state, state_version, revision_high_water_mark, idempotency_key, last_checkpoint_at, created_at",
        )
        .bind(workspace.workspace_id.as_uuid())
        .bind(workspace.organization_id.as_uuid())
        .bind(workspace.assessment_id.as_uuid())
        .bind(workspace.assessment_version_id.as_uuid())
        .bind(workspace.candidate_id.as_uuid())
        .bind(workspace.session_id.as_uuid())
        .bind(workspace.cell_id.as_str())
        .bind(workspace.state.as_str())
        .bind(state_ver_i64)
        .bind(hwm_i64)
        .bind(idempotency_key.as_str())
        .bind(workspace.last_checkpoint_at)
        .bind(workspace.created_at)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx_err)?;

        if let Some(row) = inserted {
            return Ok(IdempotentResult::Created(map_workspace_row(&row)?));
        }

        let existing = sqlx::query(
            "SELECT workspace_id, organization_id, assessment_id, assessment_version_id, candidate_id, session_id, cell_id, state, state_version, revision_high_water_mark, idempotency_key, last_checkpoint_at, created_at
             FROM workspaces
             WHERE organization_id = $1 AND session_id = $2",
        )
        .bind(workspace.organization_id.as_uuid())
        .bind(workspace.session_id.as_uuid())
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx_err)?;

        Ok(IdempotentResult::Existing(map_workspace_row(&existing)?))
    }

    async fn get_workspace(
        &self,
        organization_id: OrganizationId,
        workspace_id: WorkspaceId,
    ) -> Result<Option<WorkspaceMetadata>, PortError> {
        let row = sqlx::query(
            "SELECT workspace_id, organization_id, assessment_id, assessment_version_id, candidate_id, session_id, cell_id, state, state_version, revision_high_water_mark, idempotency_key, last_checkpoint_at, created_at
             FROM workspaces
             WHERE organization_id = $1 AND workspace_id = $2",
        )
        .bind(organization_id.as_uuid())
        .bind(workspace_id.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx_err)?;

        row.as_ref().map(map_workspace_row).transpose()
    }

    async fn save_workspace(
        &self,
        workspace: &WorkspaceMetadata,
        expected_state_version: StateVersion,
    ) -> Result<(), PortError> {
        let expected_i64 = to_i64_version(expected_state_version)?;
        let next_i64 = to_i64_version(workspace.state_version)?;
        let hwm_i64 = i64::try_from(workspace.revision_high_water_mark)
            .map_err(|_| PortError::Internal("hwm overflow".to_string()))?;

        let updated = sqlx::query(
            "UPDATE workspaces
             SET state = $1, state_version = $2, revision_high_water_mark = $3, last_checkpoint_at = $4
             WHERE organization_id = $5 AND workspace_id = $6 AND state_version = $7",
        )
        .bind(workspace.state.as_str())
        .bind(next_i64)
        .bind(hwm_i64)
        .bind(workspace.last_checkpoint_at)
        .bind(workspace.organization_id.as_uuid())
        .bind(workspace.workspace_id.as_uuid())
        .bind(expected_i64)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx_err)?;

        if updated.rows_affected() == 0 {
            return Err(DomainError::ConcurrencyConflict {
                expected: expected_state_version.value(),
                actual: 0,
            }
            .into());
        }
        Ok(())
    }
}

fn map_invite_row(row: &PgRow) -> Result<CandidateInvite, PortError> {
    let policy_val: serde_json::Value = row.try_get("monitoring_policy").map_err(map_sqlx_err)?;
    let monitoring_policy: MonitoringPolicy = serde_json::from_value(policy_val)
        .map_err(|e| PortError::Internal(format!("invalid monitoring_policy json: {e}")))?;
    let duration_i32: i32 = row.try_get("duration_minutes").map_err(map_sqlx_err)?;
    let tab_i32: i32 = row.try_get("tab_switch_count").map_err(map_sqlx_err)?;
    let paste_i32: i32 = row.try_get("paste_event_count").map_err(map_sqlx_err)?;
    let reset_i32: i32 = row.try_get("reset_count").map_err(map_sqlx_err)?;
    let passed_i32: i32 = row.try_get("last_test_passed").map_err(map_sqlx_err)?;
    let total_i32: i32 = row.try_get("last_test_total").map_err(map_sqlx_err)?;
    let raw_status: String = row.try_get("status").map_err(map_sqlx_err)?;
    let status = InviteStatus::parse(&raw_status).map_err(PortError::Domain)?;
    let session_uuid: Option<Uuid> = row.try_get("session_id").map_err(map_sqlx_err)?;
    let ws_uuid: Option<Uuid> = row.try_get("workspace_id").map_err(map_sqlx_err)?;

    Ok(CandidateInvite {
        invite_id: row.try_get("invite_id").map_err(map_sqlx_err)?,
        invite_code: row.try_get("invite_code").map_err(map_sqlx_err)?,
        organization_id: OrganizationId::from_uuid(
            row.try_get::<Uuid, _>("organization_id")
                .map_err(map_sqlx_err)?,
        ),
        assessment_id: AssessmentId::from_uuid(
            row.try_get::<Uuid, _>("assessment_id")
                .map_err(map_sqlx_err)?,
        ),
        assessment_version_id: AssessmentVersionId::from_uuid(
            row.try_get::<Uuid, _>("assessment_version_id")
                .map_err(map_sqlx_err)?,
        ),
        assessment_title: row.try_get("assessment_title").map_err(map_sqlx_err)?,
        duration_minutes: u32::try_from(duration_i32.max(1)).unwrap_or(60),
        candidate_id: CandidateId::from_uuid(
            row.try_get::<Uuid, _>("candidate_id")
                .map_err(map_sqlx_err)?,
        ),
        candidate_email: row.try_get("candidate_email").map_err(map_sqlx_err)?,
        candidate_name: row.try_get("candidate_name").map_err(map_sqlx_err)?,
        status,
        session_id: session_uuid.map(SessionId::from_uuid),
        workspace_id: ws_uuid.map(WorkspaceId::from_uuid),
        monitoring_policy,
        tab_switch_count: u32::try_from(tab_i32.max(0)).unwrap_or(0),
        paste_event_count: u32::try_from(paste_i32.max(0)).unwrap_or(0),
        reset_count: u32::try_from(reset_i32.max(0)).unwrap_or(0),
        last_test_passed: u32::try_from(passed_i32.max(0)).unwrap_or(0),
        last_test_total: u32::try_from(total_i32.max(0)).unwrap_or(0),
        submission_score: row.try_get("submission_score").map_err(map_sqlx_err)?,
        last_heartbeat_at: row.try_get("last_heartbeat_at").map_err(map_sqlx_err)?,
        started_at: row.try_get("started_at").map_err(map_sqlx_err)?,
        submitted_at: row.try_get("submitted_at").map_err(map_sqlx_err)?,
        created_at: row.try_get("created_at").map_err(map_sqlx_err)?,
    })
}

#[async_trait]
impl InviteMonitoringRepository for PostgresControlPlaneStore {
    async fn create_invite(&self, invite: &CandidateInvite) -> Result<(), PortError> {
        let policy_json = serde_json::to_value(&invite.monitoring_policy)
            .map_err(|e| PortError::Internal(e.to_string()))?;
        let duration_i32 = i32::try_from(invite.duration_minutes)
            .map_err(|_| PortError::Internal("duration overflow".to_string()))?;
        sqlx::query(
            "INSERT INTO candidate_invites (
                invite_id, invite_code, organization_id, assessment_id, assessment_version_id,
                assessment_title, duration_minutes, candidate_id, candidate_email, candidate_name,
                status, session_id, workspace_id, monitoring_policy, tab_switch_count,
                paste_event_count, reset_count, last_test_passed, last_test_total, submission_score,
                last_heartbeat_at, started_at, submitted_at, created_at
             ) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,0,0,0,0,0,NULL,NULL,NULL,NULL,$15)",
        )
        .bind(invite.invite_id)
        .bind(&invite.invite_code)
        .bind(invite.organization_id.as_uuid())
        .bind(invite.assessment_id.as_uuid())
        .bind(invite.assessment_version_id.as_uuid())
        .bind(&invite.assessment_title)
        .bind(duration_i32)
        .bind(invite.candidate_id.as_uuid())
        .bind(&invite.candidate_email)
        .bind(&invite.candidate_name)
        .bind(invite.status.as_str())
        .bind(invite.session_id.map(|s| s.as_uuid()))
        .bind(invite.workspace_id.map(|w| w.as_uuid()))
        .bind(policy_json)
        .bind(invite.created_at)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx_err)?;
        Ok(())
    }

    async fn list_invites(
        &self,
        organization_id: OrganizationId,
    ) -> Result<Vec<CandidateInvite>, PortError> {
        let rows = sqlx::query(
            "SELECT * FROM candidate_invites WHERE organization_id = $1 ORDER BY created_at DESC",
        )
        .bind(organization_id.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx_err)?;
        rows.iter().map(map_invite_row).collect()
    }

    async fn get_invite(&self, invite_id: Uuid) -> Result<Option<CandidateInvite>, PortError> {
        let row = sqlx::query("SELECT * FROM candidate_invites WHERE invite_id = $1")
            .bind(invite_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx_err)?;
        row.as_ref().map(map_invite_row).transpose()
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
        let row = sqlx::query(
            "SELECT * FROM candidate_invites WHERE invite_code = $1 OR invite_code = $2",
        )
        .bind(&clean)
        .bind(&with_prefix)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx_err)?;
        row.as_ref().map(map_invite_row).transpose()
    }

    async fn find_invite_by_workspace(
        &self,
        workspace_id: WorkspaceId,
    ) -> Result<Option<CandidateInvite>, PortError> {
        let row = sqlx::query("SELECT * FROM candidate_invites WHERE workspace_id = $1")
            .bind(workspace_id.as_uuid())
            .fetch_optional(&self.pool)
            .await
            .map_err(map_sqlx_err)?;
        row.as_ref().map(map_invite_row).transpose()
    }

    async fn bind_session_workspace(
        &self,
        invite_id: Uuid,
        session_id: SessionId,
        workspace_id: WorkspaceId,
        now: DateTime<Utc>,
    ) -> Result<CandidateInvite, PortError> {
        let row = sqlx::query(
            "UPDATE candidate_invites
             SET session_id = $2, workspace_id = $3,
                 status = CASE WHEN status IN ('INVITED', 'RESET') THEN 'LOGGED_IN' ELSE status END,
                 last_heartbeat_at = $4
             WHERE invite_id = $1
             RETURNING *",
        )
        .bind(invite_id)
        .bind(session_id.as_uuid())
        .bind(workspace_id.as_uuid())
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx_err)?
        .ok_or_else(|| PortError::Domain(DomainError::NotFound("invite not found".to_string())))?;
        map_invite_row(&row)
    }

    async fn mark_session_started(
        &self,
        invite_id: Uuid,
        now: DateTime<Utc>,
    ) -> Result<CandidateInvite, PortError> {
        let row = sqlx::query(
            "UPDATE candidate_invites
             SET status = 'STARTED',
                 started_at = COALESCE(started_at, $2),
                 expires_at = COALESCE(expires_at, $2 + make_interval(mins => duration_minutes)),
                 last_heartbeat_at = $2
             WHERE invite_id = $1
             RETURNING *",
        )
        .bind(invite_id)
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx_err)?
        .ok_or_else(|| PortError::Domain(DomainError::NotFound("invite not found".to_string())))?;
        map_invite_row(&row)
    }

    async fn update_monitoring_policy(
        &self,
        invite_id: Uuid,
        organization_id: OrganizationId,
        policy: &MonitoringPolicy,
    ) -> Result<CandidateInvite, PortError> {
        let policy_json =
            serde_json::to_value(policy).map_err(|e| PortError::Internal(e.to_string()))?;
        let row = sqlx::query(
            "UPDATE candidate_invites
             SET monitoring_policy = $3
             WHERE invite_id = $1 AND organization_id = $2
             RETURNING *",
        )
        .bind(invite_id)
        .bind(organization_id.as_uuid())
        .bind(policy_json)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx_err)?
        .ok_or_else(|| PortError::Domain(DomainError::NotFound("invite not found".to_string())))?;
        map_invite_row(&row)
    }

    async fn record_monitoring_event(&self, event: &MonitoringEvent) -> Result<(), PortError> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx_err)?;
        sqlx::query(
            "INSERT INTO monitoring_events (event_id, invite_id, organization_id, workspace_id, event_type, detail, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(event.event_id)
        .bind(event.invite_id)
        .bind(event.organization_id.as_uuid())
        .bind(event.workspace_id.map(|w| w.as_uuid()))
        .bind(&event.event_type)
        .bind(&event.detail)
        .bind(event.created_at)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_err)?;

        let tab_delta: i32 = i32::from(event.event_type == "tab_blur");
        let paste_delta: i32 = i32::from(event.event_type == "paste");
        sqlx::query(
            "UPDATE candidate_invites
             SET tab_switch_count = tab_switch_count + $2,
                 paste_event_count = paste_event_count + $3,
                 status = CASE
                     WHEN $2 > 0
                      AND COALESCE((monitoring_policy->>'track_tab_switches')::boolean, true)
                      AND COALESCE((monitoring_policy->>'auto_lock_on_tab_limit')::boolean, true)
                      AND COALESCE((monitoring_policy->>'max_tab_switches')::int, 0) > 0
                      AND (tab_switch_count + $2) > (monitoring_policy->>'max_tab_switches')::int
                      AND status NOT IN ('SUBMITTED', 'LOCKED')
                     THEN 'LOCKED'
                     ELSE status
                 END,
                 last_heartbeat_at = $4
             WHERE invite_id = $1",
        )
        .bind(event.invite_id)
        .bind(tab_delta)
        .bind(paste_delta)
        .bind(event.created_at)
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_err)?;

        tx.commit().await.map_err(map_sqlx_err)?;
        Ok(())
    }

    async fn update_test_progress(
        &self,
        workspace_id: WorkspaceId,
        passed: u32,
        total: u32,
        now: DateTime<Utc>,
    ) -> Result<(), PortError> {
        sqlx::query(
            "UPDATE candidate_invites
             SET last_test_passed = $2, last_test_total = $3, last_heartbeat_at = $4
             WHERE workspace_id = $1",
        )
        .bind(workspace_id.as_uuid())
        .bind(i32::try_from(passed).unwrap_or(0))
        .bind(i32::try_from(total).unwrap_or(0))
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx_err)?;
        Ok(())
    }

    async fn mark_submitted(
        &self,
        workspace_id: WorkspaceId,
        score: &str,
        now: DateTime<Utc>,
    ) -> Result<(), PortError> {
        sqlx::query(
            "UPDATE candidate_invites
             SET status = 'SUBMITTED',
                 submission_score = $2,
                 submitted_at = COALESCE(submitted_at, $3),
                 last_heartbeat_at = $3,
                 state_version = state_version + 1
             WHERE workspace_id = $1 AND status <> 'SUBMITTED'",
        )
        .bind(workspace_id.as_uuid())
        .bind(score)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx_err)?;
        Ok(())
    }

    async fn mark_invite_submitted_by_id(
        &self,
        invite_id: Uuid,
        score: &str,
        now: DateTime<Utc>,
    ) -> Result<(), PortError> {
        sqlx::query(
            "UPDATE candidate_invites
             SET status = 'SUBMITTED',
                 submission_score = $2,
                 submitted_at = COALESCE(submitted_at, $3),
                 last_heartbeat_at = $3,
                 state_version = state_version + 1
             WHERE invite_id = $1 AND status <> 'SUBMITTED'",
        )
        .bind(invite_id)
        .bind(score)
        .bind(now)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx_err)?;
        Ok(())
    }

    async fn list_monitoring_events(
        &self,
        invite_id: Uuid,
        organization_id: OrganizationId,
    ) -> Result<Vec<MonitoringEvent>, PortError> {
        let rows = sqlx::query(
            "SELECT * FROM monitoring_events
             WHERE invite_id = $1 AND organization_id = $2
             ORDER BY created_at DESC
             LIMIT 100",
        )
        .bind(invite_id)
        .bind(organization_id.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx_err)?;
        rows.iter()
            .map(|r| {
                let ws_uuid: Option<Uuid> = r.try_get("workspace_id").map_err(map_sqlx_err)?;
                Ok(MonitoringEvent {
                    event_id: r.try_get("event_id").map_err(map_sqlx_err)?,
                    invite_id: r.try_get("invite_id").map_err(map_sqlx_err)?,
                    organization_id: OrganizationId::from_uuid(
                        r.try_get::<Uuid, _>("organization_id")
                            .map_err(map_sqlx_err)?,
                    ),
                    workspace_id: ws_uuid.map(WorkspaceId::from_uuid),
                    event_type: r.try_get("event_type").map_err(map_sqlx_err)?,
                    detail: r.try_get("detail").map_err(map_sqlx_err)?,
                    created_at: r.try_get("created_at").map_err(map_sqlx_err)?,
                })
            })
            .collect()
    }

    async fn reset_invite_session(
        &self,
        invite_id: Uuid,
        organization_id: OrganizationId,
        now: DateTime<Utc>,
    ) -> Result<(CandidateInvite, Option<WorkspaceId>), PortError> {
        let existing = sqlx::query(
            "SELECT workspace_id FROM candidate_invites WHERE invite_id = $1 AND organization_id = $2",
        )
        .bind(invite_id)
        .bind(organization_id.as_uuid())
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx_err)?
        .ok_or_else(|| PortError::Domain(DomainError::NotFound("invite not found".to_string())))?;

        let prev_ws: Option<Uuid> = existing.try_get("workspace_id").map_err(map_sqlx_err)?;
        let row = sqlx::query(
            "UPDATE candidate_invites
             SET status = 'RESET',
                 session_id = NULL,
                 workspace_id = NULL,
                 tab_switch_count = 0,
                 paste_event_count = 0,
                 reset_count = reset_count + 1,
                 last_test_passed = 0,
                 last_test_total = 0,
                 submission_score = NULL,
                 started_at = NULL,
                 expires_at = NULL,
                 submitted_at = NULL,
                 last_heartbeat_at = $3
             WHERE invite_id = $1 AND organization_id = $2
             RETURNING *",
        )
        .bind(invite_id)
        .bind(organization_id.as_uuid())
        .bind(now)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx_err)?;

        let updated = map_invite_row(&row)?;
        Ok((updated, prev_ws.map(WorkspaceId::from_uuid)))
    }

    async fn delete_invite(
        &self,
        invite_id: Uuid,
        organization_id: OrganizationId,
    ) -> Result<Option<(Option<WorkspaceId>, Option<SessionId>, CandidateId, String)>, PortError>
    {
        let mut tx = self.pool.begin().await.map_err(map_sqlx_err)?;
        let existing = sqlx::query(
            "SELECT workspace_id, session_id, candidate_id, candidate_email
             FROM candidate_invites
             WHERE invite_id = $1 AND organization_id = $2",
        )
        .bind(invite_id)
        .bind(organization_id.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_sqlx_err)?;

        let Some(row) = existing else {
            tx.rollback().await.map_err(map_sqlx_err)?;
            return Ok(None);
        };

        let ws_id: Option<Uuid> = row.try_get("workspace_id").map_err(map_sqlx_err)?;
        let sess_id: Option<Uuid> = row.try_get("session_id").map_err(map_sqlx_err)?;
        let cand_id: Uuid = row.try_get("candidate_id").map_err(map_sqlx_err)?;
        let cand_email: String = row.try_get("candidate_email").map_err(map_sqlx_err)?;

        sqlx::query("DELETE FROM ai_audit_logs WHERE invite_id = $1 AND organization_id = $2")
            .bind(invite_id)
            .bind(organization_id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx_err)?;

        sqlx::query(
            "DELETE FROM assessment_submissions WHERE invite_id = $1 AND organization_id = $2",
        )
        .bind(invite_id)
        .bind(organization_id.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_err)?;

        sqlx::query("DELETE FROM monitoring_events WHERE invite_id = $1 AND organization_id = $2")
            .bind(invite_id)
            .bind(organization_id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx_err)?;

        sqlx::query("DELETE FROM candidate_invites WHERE invite_id = $1 AND organization_id = $2")
            .bind(invite_id)
            .bind(organization_id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx_err)?;

        if let Some(wid) = ws_id {
            sqlx::query("DELETE FROM workspaces WHERE workspace_id = $1 AND organization_id = $2")
                .bind(wid)
                .bind(organization_id.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(map_sqlx_err)?;
        }
        if let Some(sid) = sess_id {
            sqlx::query(
                "DELETE FROM candidate_sessions WHERE session_id = $1 AND organization_id = $2",
            )
            .bind(sid)
            .bind(organization_id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx_err)?;
        }

        tx.commit().await.map_err(map_sqlx_err)?;
        Ok(Some((
            ws_id.map(WorkspaceId::from_uuid),
            sess_id.map(SessionId::from_uuid),
            CandidateId::from_uuid(cand_id),
            cand_email,
        )))
    }

    async fn lock_invite_session(
        &self,
        invite_id: Uuid,
        organization_id: OrganizationId,
        now: DateTime<Utc>,
    ) -> Result<CandidateInvite, PortError> {
        let row = sqlx::query(
            "UPDATE candidate_invites
             SET status = 'LOCKED',
                 submitted_at = COALESCE(submitted_at, $3),
                 last_heartbeat_at = $3
             WHERE invite_id = $1 AND organization_id = $2
             RETURNING *",
        )
        .bind(invite_id)
        .bind(organization_id.as_uuid())
        .bind(now)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx_err)?
        .ok_or_else(|| PortError::Domain(DomainError::NotFound("invite not found".to_string())))?;
        map_invite_row(&row)
    }

    async fn delete_assessment(
        &self,
        assessment_id: AssessmentId,
        organization_id: OrganizationId,
    ) -> Result<Vec<WorkspaceId>, PortError> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx_err)?;
        let ws_rows = sqlx::query(
            "SELECT DISTINCT workspace_id FROM (
                SELECT workspace_id FROM workspaces WHERE assessment_id = $1 AND organization_id = $2
                UNION ALL
                SELECT workspace_id FROM candidate_invites WHERE assessment_id = $1 AND organization_id = $2 AND workspace_id IS NOT NULL
             ) w",
        )
        .bind(assessment_id.as_uuid())
        .bind(organization_id.as_uuid())
        .fetch_all(&mut *tx)
        .await
        .map_err(map_sqlx_err)?;

        let ws_ids: Vec<WorkspaceId> = ws_rows
            .iter()
            .filter_map(|r| r.try_get::<Uuid, _>("workspace_id").ok())
            .map(WorkspaceId::from_uuid)
            .collect();

        sqlx::query(
            "DELETE FROM ai_audit_logs
             WHERE invite_id IN (SELECT invite_id FROM candidate_invites WHERE assessment_id = $1 AND organization_id = $2)
               AND organization_id = $2",
        )
        .bind(assessment_id.as_uuid())
        .bind(organization_id.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_err)?;

        sqlx::query(
            "DELETE FROM assessment_submissions
             WHERE invite_id IN (SELECT invite_id FROM candidate_invites WHERE assessment_id = $1 AND organization_id = $2)
               AND organization_id = $2",
        )
        .bind(assessment_id.as_uuid())
        .bind(organization_id.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_err)?;

        sqlx::query(
            "DELETE FROM monitoring_events
             WHERE invite_id IN (SELECT invite_id FROM candidate_invites WHERE assessment_id = $1 AND organization_id = $2)
               AND organization_id = $2",
        )
        .bind(assessment_id.as_uuid())
        .bind(organization_id.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_err)?;

        sqlx::query(
            "DELETE FROM candidate_invites WHERE assessment_id = $1 AND organization_id = $2",
        )
        .bind(assessment_id.as_uuid())
        .bind(organization_id.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_err)?;

        sqlx::query("DELETE FROM workspaces WHERE assessment_id = $1 AND organization_id = $2")
            .bind(assessment_id.as_uuid())
            .bind(organization_id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx_err)?;

        sqlx::query(
            "DELETE FROM candidate_sessions WHERE assessment_id = $1 AND organization_id = $2",
        )
        .bind(assessment_id.as_uuid())
        .bind(organization_id.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_err)?;

        sqlx::query(
            "DELETE FROM assessment_versions WHERE assessment_id = $1 AND organization_id = $2",
        )
        .bind(assessment_id.as_uuid())
        .bind(organization_id.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx_err)?;

        sqlx::query("DELETE FROM assessments WHERE assessment_id = $1 AND organization_id = $2")
            .bind(assessment_id.as_uuid())
            .bind(organization_id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx_err)?;

        tx.commit().await.map_err(map_sqlx_err)?;
        Ok(ws_ids)
    }

    async fn record_submission_report(
        &self,
        record: &SubmissionDossierRecord,
    ) -> Result<(), PortError> {
        sqlx::query(
            "INSERT INTO assessment_submissions (
                submission_id, invite_id, organization_id, workspace_id, session_id, candidate_id,
                content_digest, passed_tests, total_tests, duration_ms, candidate_visible_summary,
                hidden_report_json, code_diff_json, submitted_at
            ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)
            ON CONFLICT (workspace_id) DO NOTHING",
        )
        .bind(record.submission_id)
        .bind(record.invite_id)
        .bind(record.organization_id.as_uuid())
        .bind(record.workspace_id.as_uuid())
        .bind(record.session_id.as_uuid())
        .bind(record.candidate_id.as_uuid())
        .bind(&record.content_digest)
        .bind(i32::try_from(record.passed_tests).unwrap_or(0))
        .bind(i32::try_from(record.total_tests).unwrap_or(0))
        .bind(i64::try_from(record.duration_ms).unwrap_or(0))
        .bind(&record.candidate_visible_summary)
        .bind(&record.hidden_report_json)
        .bind(&record.code_diff_json)
        .bind(record.submitted_at)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx_err)?;
        Ok(())
    }

    async fn list_submissions_for_invite(
        &self,
        invite_id: Uuid,
        organization_id: OrganizationId,
    ) -> Result<Vec<SubmissionDossierRecord>, PortError> {
        let rows = sqlx::query(
            "SELECT * FROM assessment_submissions
             WHERE invite_id = $1 AND organization_id = $2
             ORDER BY submitted_at DESC
             LIMIT 25",
        )
        .bind(invite_id)
        .bind(organization_id.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx_err)?;

        rows.iter()
            .map(|r| {
                let passed_i32: i32 = r.try_get("passed_tests").map_err(map_sqlx_err)?;
                let total_i32: i32 = r.try_get("total_tests").map_err(map_sqlx_err)?;
                let dur_i64: i64 = r.try_get("duration_ms").map_err(map_sqlx_err)?;
                Ok(SubmissionDossierRecord {
                    submission_id: r.try_get("submission_id").map_err(map_sqlx_err)?,
                    invite_id: r.try_get("invite_id").map_err(map_sqlx_err)?,
                    organization_id: OrganizationId::from_uuid(
                        r.try_get::<Uuid, _>("organization_id")
                            .map_err(map_sqlx_err)?,
                    ),
                    workspace_id: WorkspaceId::from_uuid(
                        r.try_get::<Uuid, _>("workspace_id").map_err(map_sqlx_err)?,
                    ),
                    session_id: SessionId::from_uuid(
                        r.try_get::<Uuid, _>("session_id").map_err(map_sqlx_err)?,
                    ),
                    candidate_id: CandidateId::from_uuid(
                        r.try_get::<Uuid, _>("candidate_id").map_err(map_sqlx_err)?,
                    ),
                    content_digest: r.try_get("content_digest").map_err(map_sqlx_err)?,
                    passed_tests: u32::try_from(passed_i32).unwrap_or(0),
                    total_tests: u32::try_from(total_i32).unwrap_or(0),
                    duration_ms: u64::try_from(dur_i64).unwrap_or(0),
                    candidate_visible_summary: r
                        .try_get("candidate_visible_summary")
                        .map_err(map_sqlx_err)?,
                    hidden_report_json: r.try_get("hidden_report_json").map_err(map_sqlx_err)?,
                    code_diff_json: r.try_get("code_diff_json").map_err(map_sqlx_err)?,
                    submitted_at: r.try_get("submitted_at").map_err(map_sqlx_err)?,
                })
            })
            .collect()
    }

    async fn record_ai_audit_log(&self, entry: &AiAuditLogRecord) -> Result<(), PortError> {
        sqlx::query(
            "INSERT INTO ai_audit_logs (
                audit_id, invite_id, organization_id, workspace_id, candidate_id,
                policy_mode, model, question, answer, proposed_edits_json, total_tokens, created_at
            ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
        )
        .bind(entry.audit_id)
        .bind(entry.invite_id)
        .bind(entry.organization_id.as_uuid())
        .bind(entry.workspace_id.as_uuid())
        .bind(entry.candidate_id.as_uuid())
        .bind(&entry.policy_mode)
        .bind(&entry.model)
        .bind(&entry.question)
        .bind(&entry.answer)
        .bind(&entry.proposed_edits_json)
        .bind(i32::try_from(entry.total_tokens).unwrap_or(0))
        .bind(entry.created_at)
        .execute(&self.pool)
        .await
        .map_err(map_sqlx_err)?;
        Ok(())
    }

    async fn list_ai_audits_for_invite(
        &self,
        invite_id: Uuid,
        organization_id: OrganizationId,
    ) -> Result<Vec<AiAuditLogRecord>, PortError> {
        let rows = sqlx::query(
            "SELECT * FROM ai_audit_logs
             WHERE invite_id = $1 AND organization_id = $2
             ORDER BY created_at DESC
             LIMIT 100",
        )
        .bind(invite_id)
        .bind(organization_id.as_uuid())
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx_err)?;

        rows.iter()
            .map(|r| {
                let tok_i32: i32 = r.try_get("total_tokens").map_err(map_sqlx_err)?;
                Ok(AiAuditLogRecord {
                    audit_id: r.try_get("audit_id").map_err(map_sqlx_err)?,
                    invite_id: r.try_get("invite_id").map_err(map_sqlx_err)?,
                    organization_id: OrganizationId::from_uuid(
                        r.try_get::<Uuid, _>("organization_id")
                            .map_err(map_sqlx_err)?,
                    ),
                    workspace_id: WorkspaceId::from_uuid(
                        r.try_get::<Uuid, _>("workspace_id").map_err(map_sqlx_err)?,
                    ),
                    candidate_id: CandidateId::from_uuid(
                        r.try_get::<Uuid, _>("candidate_id").map_err(map_sqlx_err)?,
                    ),
                    policy_mode: r.try_get("policy_mode").map_err(map_sqlx_err)?,
                    model: r.try_get("model").map_err(map_sqlx_err)?,
                    question: r.try_get("question").map_err(map_sqlx_err)?,
                    answer: r.try_get("answer").map_err(map_sqlx_err)?,
                    proposed_edits_json: r.try_get("proposed_edits_json").map_err(map_sqlx_err)?,
                    total_tokens: u32::try_from(tok_i32).unwrap_or(0),
                    created_at: r.try_get("created_at").map_err(map_sqlx_err)?,
                })
            })
            .collect()
    }

    async fn list_expired_active_invites(
        &self,
        now: DateTime<Utc>,
    ) -> Result<Vec<CandidateInvite>, PortError> {
        let rows = sqlx::query(
            "SELECT * FROM candidate_invites
             WHERE status NOT IN ('SUBMITTED', 'LOCKED')
               AND expires_at IS NOT NULL
               AND expires_at <= $1
               AND COALESCE((monitoring_policy->>'enforce_timer_expiry')::boolean, true) = true
             ORDER BY expires_at ASC
             LIMIT 25",
        )
        .bind(now)
        .fetch_all(&self.pool)
        .await
        .map_err(map_sqlx_err)?;

        rows.iter().map(map_invite_row).collect()
    }
}

#[cfg(test)]
mod integration_tests {
    use chrono::Utc;
    use sqlx::postgres::PgPoolOptions;

    use super::*;

    #[tokio::test]
    async fn postgres_migrations_idempotency_and_optimistic_concurrency() {
        let Ok(db_url) = std::env::var("DATABASE_URL") else {
            // Integration test requires live DATABASE_URL; executed in Compose verification step.
            return;
        };

        let pool = PgPoolOptions::new()
            .max_connections(5)
            .connect(&db_url)
            .await
            .unwrap();
        let store = PostgresControlPlaneStore::new(pool);
        store.run_migrations().await.unwrap();
        store.check_ready().await.unwrap();

        let now = Utc::now();
        let org = OrganizationId::new_v4();
        let assessment_id = AssessmentId::new_v4();
        let mut assessment = Assessment::create(assessment_id, org, "PG Test", 60, now).unwrap();
        store.create_assessment(&assessment).await.unwrap();

        let digest = Sha256Digest::parse(format!("sha256:{}", "c".repeat(64))).unwrap();
        let expected_av = assessment.version;
        assessment.record_new_version(1, expected_av).unwrap();
        let mut ver = AssessmentVersion::create_draft(
            AssessmentVersionId::new_v4(),
            assessment_id,
            org,
            1,
            digest.clone(),
            serde_json::json!({"apiVersion": "platform.example/v1"}),
            now,
        )
        .unwrap();
        store
            .create_version(&assessment, expected_av, &ver)
            .await
            .unwrap();

        let stale = ver.state_version;
        ver.transition(AssessmentLifecycleState::Analyzing, stale, None, now)
            .unwrap();
        store.save_version(&ver, stale).await.unwrap();

        // Stale update fails with ConcurrencyConflict
        let err = store.save_version(&ver, stale).await.unwrap_err();
        assert!(matches!(
            err,
            PortError::Domain(DomainError::ConcurrencyConflict { .. })
        ));

        // Idempotent session creation
        let cand = CandidateId::new_v4();
        let key = IdempotencyKey::parse("pg-idem-0001").unwrap();
        let sess1 = CandidateSession::start(
            SessionId::new_v4(),
            org,
            assessment_id,
            ver.assessment_version_id,
            cand,
            None,
            60,
            key.clone(),
            now,
        );
        let sess2 = CandidateSession::start(
            SessionId::new_v4(),
            org,
            assessment_id,
            ver.assessment_version_id,
            cand,
            None,
            60,
            key.clone(),
            now,
        );

        let r1 = SessionRepository::create_or_get_idempotent(&store, &sess1, &key)
            .await
            .unwrap();
        let r2 = SessionRepository::create_or_get_idempotent(&store, &sess2, &key)
            .await
            .unwrap();
        assert!(matches!(r1, IdempotentResult::Created(_)));
        assert!(matches!(r2, IdempotentResult::Existing(_)));

        // Invite creation, monitoring events, and session reset
        let invite_id = Uuid::new_v4();
        let invite = CandidateInvite {
            invite_id,
            invite_code: format!("HR-{}", invite_id.to_string()[..8].to_ascii_uppercase()),
            organization_id: org,
            assessment_id,
            assessment_version_id: ver.assessment_version_id,
            assessment_title: "Full-Stack E-Commerce".to_string(),
            duration_minutes: 90,
            candidate_id: cand,
            candidate_email: "alice@example.com".to_string(),
            candidate_name: "Alice".to_string(),
            status: InviteStatus::Invited,
            session_id: None,
            workspace_id: None,
            monitoring_policy: MonitoringPolicy::default(),
            tab_switch_count: 0,
            paste_event_count: 0,
            reset_count: 0,
            last_test_passed: 0,
            last_test_total: 0,
            submission_score: None,
            last_heartbeat_at: None,
            started_at: None,
            submitted_at: None,
            created_at: now,
        };
        store.create_invite(&invite).await.unwrap();
        let ws_id = WorkspaceId::new_v4();
        store
            .bind_session_workspace(invite_id, sess1.session_id, ws_id, now)
            .await
            .unwrap();
        store
            .record_monitoring_event(&MonitoringEvent {
                event_id: Uuid::new_v4(),
                invite_id,
                organization_id: org,
                workspace_id: Some(ws_id),
                event_type: "tab_blur".to_string(),
                detail: "Left tab".to_string(),
                created_at: now,
            })
            .await
            .unwrap();
        let fetched = store.get_invite(invite_id).await.unwrap().unwrap();
        assert_eq!(fetched.tab_switch_count, 1);

        let (reset_inv, prev_ws) = store
            .reset_invite_session(invite_id, org, now)
            .await
            .unwrap();
        assert_eq!(reset_inv.status, InviteStatus::Reset);
        assert_eq!(reset_inv.tab_switch_count, 0);
        assert_eq!(reset_inv.reset_count, 1);
        assert_eq!(prev_ws, Some(ws_id));

        // Submission dossier & AI audit persistence
        store
            .record_ai_audit_log(&AiAuditLogRecord {
                audit_id: Uuid::new_v4(),
                invite_id: Some(invite_id),
                organization_id: org,
                workspace_id: ws_id,
                candidate_id: cand,
                policy_mode: "write_code".to_string(),
                model: "write-code-agent-v2".to_string(),
                question: "Fix health bug".to_string(),
                answer: "Updated server.js".to_string(),
                proposed_edits_json: serde_json::json!([{"relative_path": "server.js", "applied": true}]),
                total_tokens: 150,
                created_at: now,
            })
            .await
            .unwrap();
        assert_eq!(
            store
                .list_ai_audits_for_invite(invite_id, org)
                .await
                .unwrap()
                .len(),
            1
        );

        store
            .record_submission_report(&SubmissionDossierRecord {
                submission_id: Uuid::new_v4(),
                invite_id: Some(invite_id),
                organization_id: org,
                workspace_id: ws_id,
                session_id: sess1.session_id,
                candidate_id: cand,
                content_digest: digest.as_str().to_string(),
                passed_tests: 8,
                total_tests: 10,
                duration_ms: 420,
                candidate_visible_summary: "8/10 passed".to_string(),
                hidden_report_json: serde_json::json!({"passed_tests": 8, "total_tests": 10}),
                code_diff_json: serde_json::json!({"modified_files": []}),
                submitted_at: now,
            })
            .await
            .unwrap();
        assert_eq!(
            store
                .list_submissions_for_invite(invite_id, org)
                .await
                .unwrap()
                .len(),
            1
        );

        // Clean up test fixture rows so local dev Postgres remains spotless.
        let _ = store.delete_assessment(assessment_id, org).await.unwrap();
    }
}
