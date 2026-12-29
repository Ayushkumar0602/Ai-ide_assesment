#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use platform_security::AuthContext;
use platform_types::{
    AssessmentVersionId, CandidateId, IdempotencyKey, OrganizationId, SessionId, Sha256Digest,
    SubmissionId, WorkspaceId,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use workspace_agent::WorkspaceAgent;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EvaluationState {
    Pending,
    Running,
    Completed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubmissionRecord {
    pub submission_id: SubmissionId,
    pub organization_id: OrganizationId,
    pub candidate_id: CandidateId,
    pub session_id: SessionId,
    pub workspace_id: WorkspaceId,
    pub assessment_version_id: AssessmentVersionId,
    pub repository_digest: Sha256Digest,
    pub final_high_water_mark: u64,
    pub content_digest: Sha256Digest,
    pub idempotency_key: IdempotencyKey,
    pub immutable: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvaluationRun {
    pub submission_id: SubmissionId,
    pub state: EvaluationState,
    pub exit_code: Option<i32>,
    pub passed_tests: u32,
    pub total_tests: u32,
    pub duration_ms: u64,
    pub grader_version: String,
    pub candidate_visible_summary: String,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum GradingError {
    #[error("authorization denied: {0}")]
    Security(#[from] platform_security::SecurityError),
    #[error("snapshot barrier failed: {0}")]
    SnapshotFailed(String),
    #[error("hidden grader failed: {0}")]
    GraderFailed(String),
    #[error("submission not found: {0}")]
    NotFound(SubmissionId),
}

#[async_trait]
pub trait HiddenGraderSandbox: Send + Sync {
    async fn run_hidden_tests(
        &self,
        submission: &SubmissionRecord,
        hidden_suite_digest: &Sha256Digest,
        timeout: Duration,
    ) -> Result<EvaluationRun, String>;
}

pub struct SubmissionAndGradingService<G: HiddenGraderSandbox> {
    grader: G,
    submissions: Arc<Mutex<HashMap<SubmissionId, SubmissionRecord>>>,
    submission_idem: Arc<Mutex<HashMap<(WorkspaceId, String), SubmissionId>>>,
    evaluations: Arc<Mutex<HashMap<SubmissionId, EvaluationRun>>>,
}

impl<G: HiddenGraderSandbox> SubmissionAndGradingService<G> {
    #[must_use]
    pub fn new(grader: G) -> Self {
        Self {
            grader,
            submissions: Arc::new(Mutex::new(HashMap::new())),
            submission_idem: Arc::new(Mutex::new(HashMap::new())),
            evaluations: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn finalize_submission(
        &self,
        auth: &AuthContext,
        agent: &WorkspaceAgent,
        session_id: SessionId,
        assessment_version_id: AssessmentVersionId,
        repository_digest: Sha256Digest,
        idempotency_key: IdempotencyKey,
        now: DateTime<Utc>,
    ) -> Result<(SubmissionRecord, bool), GradingError> {
        auth.require_workspace(
            agent.organization_id,
            agent.candidate_id,
            agent.workspace_id,
        )?;

        // Check idempotency before triggering freeze/checkpoint
        if let Ok(idem_guard) = self.submission_idem.lock()
            && let Some(existing_id) =
                idem_guard.get(&(agent.workspace_id, idempotency_key.as_str().to_string()))
            && let Ok(subs) = self.submissions.lock()
            && let Some(existing) = subs.get(existing_id)
        {
            return Ok((existing.clone(), false));
        }

        let ckpt = agent
            .freeze_and_checkpoint(idempotency_key.clone())
            .map_err(|e| GradingError::SnapshotFailed(e.to_string()))?;

        let mut idem_guard = self
            .submission_idem
            .lock()
            .map_err(|_| GradingError::SnapshotFailed("lock poisoned".to_string()))?;
        let key = (agent.workspace_id, idempotency_key.as_str().to_string());
        if let Some(existing_id) = idem_guard.get(&key) {
            let subs = self
                .submissions
                .lock()
                .map_err(|_| GradingError::SnapshotFailed("lock poisoned".to_string()))?;
            if let Some(existing) = subs.get(existing_id) {
                return Ok((existing.clone(), false));
            }
        }

        let sub = SubmissionRecord {
            submission_id: SubmissionId::new_v7(),
            organization_id: agent.organization_id,
            candidate_id: agent.candidate_id,
            session_id,
            workspace_id: agent.workspace_id,
            assessment_version_id,
            repository_digest,
            final_high_water_mark: ckpt.high_water_seq,
            content_digest: ckpt.content_digest,
            idempotency_key,
            immutable: true,
            created_at: now,
        };

        idem_guard.insert(key, sub.submission_id);
        if let Ok(mut subs) = self.submissions.lock() {
            subs.insert(sub.submission_id, sub.clone());
        }
        Ok((sub, true))
    }

    /// Runs hidden tests in a separate sandbox idempotently (replays cached completed EvaluationRun).
    pub async fn evaluate_submission(
        &self,
        submission_id: SubmissionId,
        hidden_suite_digest: &Sha256Digest,
        timeout: Duration,
    ) -> Result<EvaluationRun, GradingError> {
        if let Ok(evals) = self.evaluations.lock()
            && let Some(existing) = evals.get(&submission_id)
            && existing.state == EvaluationState::Completed
        {
            return Ok(existing.clone());
        }

        let sub = self
            .submissions
            .lock()
            .map_err(|_| GradingError::GraderFailed("lock poisoned".to_string()))?
            .get(&submission_id)
            .cloned()
            .ok_or(GradingError::NotFound(submission_id))?;

        let run = tokio::time::timeout(
            timeout,
            self.grader
                .run_hidden_tests(&sub, hidden_suite_digest, timeout),
        )
        .await
        .map_err(|_| GradingError::GraderFailed("hidden grader timed out".to_string()))?
        .map_err(GradingError::GraderFailed)?;

        if let Ok(mut evals) = self.evaluations.lock() {
            evals.insert(submission_id, run.clone());
        }
        Ok(run)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        sync::atomic::{AtomicUsize, Ordering},
    };

    use platform_security::ActorRole;
    use platform_types::RuntimeId;
    use workspace_agent::{FileSyncOperation, ProcessLimits, file_sync::sha256_digest};

    use super::*;

    struct MockHiddenGrader {
        executions: AtomicUsize,
    }

    #[async_trait]
    impl HiddenGraderSandbox for MockHiddenGrader {
        async fn run_hidden_tests(
            &self,
            submission: &SubmissionRecord,
            _hidden_suite_digest: &Sha256Digest,
            _timeout: Duration,
        ) -> Result<EvaluationRun, String> {
            self.executions.fetch_add(1, Ordering::SeqCst);
            Ok(EvaluationRun {
                submission_id: submission.submission_id,
                state: EvaluationState::Completed,
                exit_code: Some(0),
                passed_tests: 10,
                total_tests: 10,
                duration_ms: 42,
                grader_version: "grader-v1.0".to_string(),
                candidate_visible_summary: "Submission evaluated".to_string(),
            })
        }
    }

    #[tokio::test]
    async fn edit_vs_submit_race_duplicate_submit_and_idempotent_grading() {
        let dir = std::env::temp_dir().join(format!("grader-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();

        let org = OrganizationId::new_v4();
        let cand = CandidateId::new_v4();
        let ws = WorkspaceId::new_v4();
        let agent = WorkspaceAgent::new(
            ws,
            org,
            cand,
            RuntimeId::new_v4(),
            dir.clone(),
            ProcessLimits::default(),
        )
        .unwrap();

        let code = b"export const ok = true;".to_vec();
        agent
            .files
            .apply(FileSyncOperation::Create {
                relative_path: "index.js".to_string(),
                op_seq: 1,
                bytes: code.clone(),
                sha256: sha256_digest(&code),
            })
            .unwrap();

        let auth = AuthContext {
            actor_id: cand.as_uuid(),
            organization_id: org,
            role: ActorRole::Candidate,
            candidate_id: Some(cand),
            bound_workspace_id: Some(ws),
        };

        let svc = SubmissionAndGradingService::new(MockHiddenGrader {
            executions: AtomicUsize::new(0),
        });
        let repo_digest = Sha256Digest::parse(format!("sha256:{}", "f".repeat(64))).unwrap();
        let hidden_digest = Sha256Digest::parse(format!("sha256:{}", "9".repeat(64))).unwrap();
        let idem = IdempotencyKey::parse("submit-idem-001").unwrap();

        let (sub1, created1) = svc
            .finalize_submission(
                &auth,
                &agent,
                SessionId::new_v4(),
                AssessmentVersionId::new_v4(),
                repo_digest.clone(),
                idem.clone(),
                Utc::now(),
            )
            .await
            .unwrap();
        assert!(created1);
        assert!(sub1.immutable);
        assert_eq!(sub1.final_high_water_mark, 1);

        // Post-finalization edits are rejected by the freeze barrier
        assert!(
            agent
                .files
                .apply(FileSyncOperation::Delete {
                    relative_path: "index.js".to_string(),
                    op_seq: 2,
                    expected_revision: 1,
                })
                .is_err()
        );

        // Duplicate submit returns existing immutable submission
        let (sub2, created2) = svc
            .finalize_submission(
                &auth,
                &agent,
                SessionId::new_v4(),
                AssessmentVersionId::new_v4(),
                repo_digest,
                idem,
                Utc::now(),
            )
            .await
            .unwrap();
        assert!(!created2);
        assert_eq!(sub1.submission_id, sub2.submission_id);

        // Idempotent evaluation replay executes hidden grader only once
        let e1 = svc
            .evaluate_submission(sub1.submission_id, &hidden_digest, Duration::from_secs(5))
            .await
            .unwrap();
        let e2 = svc
            .evaluate_submission(sub1.submission_id, &hidden_digest, Duration::from_secs(5))
            .await
            .unwrap();
        assert_eq!(e1, e2);
        assert_eq!(svc.grader.executions.load(Ordering::SeqCst), 1);

        let _ = fs::remove_dir_all(&dir);
    }
}
