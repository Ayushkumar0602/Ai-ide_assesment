use async_trait::async_trait;
use thiserror::Error;
use uuid::Uuid;

use crate::domain::{
    AiTurnAuditView, AttemptStatus, ChallengeDescriptor, ModifiedFileDiffView, MonitoringEventView,
    PracticeAiCoachReview, PracticeAiMode, PracticeAttempt, PracticeDomainError,
};

#[derive(Debug, Error)]
pub enum PracticeServiceError {
    #[error(transparent)]
    Domain(#[from] PracticeDomainError),
    #[error("external upstream error: {0}")]
    Upstream(String),
    #[error("storage error: {0}")]
    Storage(String),
}

#[derive(Debug, Clone)]
pub struct LoadedChallengePackage {
    pub descriptor: ChallengeDescriptor,
    pub zip_bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct ProvisionedIdeSession {
    pub assessment_id: Uuid,
    pub version_id: Uuid,
    pub repo_digest: String,
    pub invite_id: Uuid,
    pub invite_code: String,
    pub workspace_id: Uuid,
    pub candidate_bearer_token: String,
}

#[derive(Debug, Clone)]
pub struct UpstreamDossierSnapshot {
    pub status: AttemptStatus,
    pub passed_tests: u32,
    pub total_tests: u32,
    pub started_at: Option<chrono::DateTime<chrono::Utc>>,
    pub submitted_at: Option<chrono::DateTime<chrono::Utc>>,
    pub tab_switch_count: u32,
    pub paste_event_count: u32,
    pub submission_summary: Option<String>,
    pub code_diffs: Vec<ModifiedFileDiffView>,
    pub ai_transcript: Vec<AiTurnAuditView>,
    pub events: Vec<MonitoringEventView>,
}

/// Fetches public practice challenges and official solutions from external Git repositories.
#[async_trait]
pub trait ChallengeCatalogPort: Send + Sync {
    async fn fetch_all_challenges(
        &self,
    ) -> Result<Vec<LoadedChallengePackage>, PracticeServiceError>;
    async fn package_challenge_zip(&self, slug: &str) -> Result<Vec<u8>, PracticeServiceError>;
}

/// Talks to the core Assessment IDE Platform strictly via its HTTP APIs.
#[async_trait]
pub trait AssessmentIdeEnginePort: Send + Sync {
    async fn ensure_challenge_published(
        &self,
        challenge: &ChallengeDescriptor,
        zip_bytes: &[u8],
    ) -> Result<(Uuid, Uuid, String), PracticeServiceError>;

    async fn provision_practice_workspace(
        &self,
        assessment_id: Uuid,
        version_id: Uuid,
        learner_handle: &str,
        ai_mode: PracticeAiMode,
        ai_rules_markdown: &str,
        duration_minutes: u32,
    ) -> Result<ProvisionedIdeSession, PracticeServiceError>;

    async fn fetch_dossier_snapshot(
        &self,
        invite_id: Uuid,
    ) -> Result<UpstreamDossierSnapshot, PracticeServiceError>;

    async fn delete_invite(&self, invite_id: Uuid) -> Result<(), PracticeServiceError>;
}

/// Durable repository for practice challenge metadata, attempts, and coaching debriefs.
#[async_trait]
pub trait PracticeAttemptStorePort: Send + Sync {
    async fn upsert_challenge(
        &self,
        challenge: &ChallengeDescriptor,
    ) -> Result<(), PracticeServiceError>;
    async fn list_challenges(&self) -> Result<Vec<ChallengeDescriptor>, PracticeServiceError>;
    async fn get_challenge(
        &self,
        slug: &str,
    ) -> Result<Option<ChallengeDescriptor>, PracticeServiceError>;
    async fn update_challenge_publishing(
        &self,
        slug: &str,
        assessment_id: Uuid,
        version_id: Uuid,
        repo_digest: &str,
    ) -> Result<(), PracticeServiceError>;

    async fn insert_attempt(&self, attempt: &PracticeAttempt) -> Result<(), PracticeServiceError>;
    async fn update_attempt_telemetry(
        &self,
        attempt: &PracticeAttempt,
    ) -> Result<(), PracticeServiceError>;
    async fn get_attempt(
        &self,
        attempt_id: Uuid,
    ) -> Result<Option<PracticeAttempt>, PracticeServiceError>;
    async fn readiness_ping(&self) -> Result<(), PracticeServiceError> {
        Ok(())
    }
    async fn list_attempts(
        &self,
        learner_handle: Option<&str>,
    ) -> Result<Vec<PracticeAttempt>, PracticeServiceError>;
    async fn list_attempts_paginated(
        &self,
        learner_handle: Option<&str>,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<PracticeAttempt>, PracticeServiceError> {
        let mut all = self.list_attempts(learner_handle).await?;
        let skip = usize::try_from(offset).unwrap_or(usize::MAX);
        let take = usize::try_from(limit).unwrap_or(50);
        if skip >= all.len() {
            return Ok(Vec::new());
        }
        Ok(all.drain(skip..).take(take).collect())
    }
    async fn delete_attempt(
        &self,
        attempt_id: Uuid,
    ) -> Result<Option<PracticeAttempt>, PracticeServiceError>;

    async fn save_ai_review(
        &self,
        review: &PracticeAiCoachReview,
    ) -> Result<(), PracticeServiceError>;
    async fn get_ai_review(
        &self,
        attempt_id: Uuid,
    ) -> Result<Option<PracticeAiCoachReview>, PracticeServiceError>;
}

/// Evaluates finished candidate attempts + code diffs + reference solutions into actionable debriefs.
#[async_trait]
pub trait PostTestCoachPort: Send + Sync {
    async fn generate_review(
        &self,
        attempt: &PracticeAttempt,
        challenge: &ChallengeDescriptor,
        dossier: &UpstreamDossierSnapshot,
    ) -> Result<PracticeAiCoachReview, PracticeServiceError>;
}
