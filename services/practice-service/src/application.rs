use std::sync::Arc;

use chrono::Utc;
use uuid::Uuid;

use crate::{
    domain::{
        AttemptAnalysisReport, AttemptStatus, ChallengeDescriptor, LearnerAnalyticsSummary,
        PracticeAiCoachReview, PracticeAiMode, PracticeAttempt, PracticeChallengeCatalogItem,
        PracticeDomainError, build_learner_summary, classify_challenge, compute_attempt_metrics,
    },
    ports::{
        AssessmentIdeEnginePort, ChallengeCatalogPort, PostTestCoachPort, PracticeAttemptStorePort,
        PracticeServiceError, UpstreamDossierSnapshot,
    },
};

#[derive(Clone)]
pub struct PracticeService {
    catalog: Arc<dyn ChallengeCatalogPort>,
    ide_engine: Arc<dyn AssessmentIdeEnginePort>,
    store: Arc<dyn PracticeAttemptStorePort>,
    coach: Arc<dyn PostTestCoachPort>,
}

impl PracticeService {
    #[must_use]
    pub fn new(
        catalog: Arc<dyn ChallengeCatalogPort>,
        ide_engine: Arc<dyn AssessmentIdeEnginePort>,
        store: Arc<dyn PracticeAttemptStorePort>,
        coach: Arc<dyn PostTestCoachPort>,
    ) -> Self {
        Self {
            catalog,
            ide_engine,
            store,
            coach,
        }
    }

    pub async fn sync_catalog(&self) -> Result<Vec<ChallengeDescriptor>, PracticeServiceError> {
        let packages = self.catalog.fetch_all_challenges().await?;
        for mut pkg in packages {
            if let Ok(Some(existing)) = self.store.get_challenge(&pkg.descriptor.slug).await
                && existing.control_plane_assessment_id.is_some()
            {
                pkg.descriptor.control_plane_assessment_id = existing.control_plane_assessment_id;
                pkg.descriptor.control_plane_version_id = existing.control_plane_version_id;
                pkg.descriptor.repo_digest = existing.repo_digest;
            }
            self.store.upsert_challenge(&pkg.descriptor).await?;
        }
        self.store.list_challenges().await
    }

    pub async fn list_catalog(
        &self,
        learner_handle: Option<&str>,
    ) -> Result<Vec<PracticeChallengeCatalogItem>, PracticeServiceError> {
        let mut challenges = self.store.list_challenges().await?;
        if challenges.is_empty() {
            challenges = self.sync_catalog().await?;
        }
        let attempts = self.store.list_attempts(learner_handle).await?;

        Ok(challenges
            .into_iter()
            .map(|c| {
                let mine: Vec<&PracticeAttempt> = attempts
                    .iter()
                    .filter(|a| a.challenge_slug == c.slug)
                    .collect();
                let best_pct = mine
                    .iter()
                    .filter(|a| a.status.is_completed())
                    .map(|a| {
                        ((u64::from(a.passed_tests) * 100) / u64::from(a.total_tests.max(1)))
                            .min(100) as u32
                    })
                    .max();
                let latest_status = mine.first().map(|a| a.status.as_str().to_string());
                let cls = classify_challenge(&c);
                PracticeChallengeCatalogItem {
                    slug: c.slug,
                    title: c.title,
                    domain_summary: c.domain_summary,
                    stack: c.stack,
                    category: cls.category,
                    difficulty: cls.difficulty,
                    preview_supported: cls.preview_supported,
                    has_hidden_tests: cls.has_hidden_tests,
                    hidden_test_count: cls.hidden_test_count,
                    source_collection: cls.source_collection,
                    solve_guidance: cls.solve_guidance,
                    test_count: c.test_count,
                    duration_minutes: c.duration_minutes,
                    published_ready: c.control_plane_assessment_id.is_some(),
                    attempts_count: u32::try_from(mine.len()).unwrap_or(0),
                    best_score_pct: best_pct,
                    latest_status,
                }
            })
            .collect())
    }

    pub async fn start_practice_attempt(
        &self,
        slug: &str,
        learner_handle: &str,
        ai_mode_raw: &str,
        duration_minutes: Option<u32>,
    ) -> Result<PracticeAttempt, PracticeServiceError> {
        let clean_handle = sanitize_learner_handle(learner_handle)?;
        let ai_mode = PracticeAiMode::parse_lossy(ai_mode_raw);

        let mut challenge = self
            .store
            .get_challenge(slug)
            .await?
            .ok_or_else(|| PracticeDomainError::ChallengeNotFound(slug.to_string()))?;

        let (assessment_id, version_id) = match (
            challenge.control_plane_assessment_id,
            challenge.control_plane_version_id,
        ) {
            (Some(aid), Some(vid)) => (aid, vid),
            _ => {
                let zip_bytes = self.catalog.package_challenge_zip(slug).await?;
                let (aid, vid, digest) = self
                    .ide_engine
                    .ensure_challenge_published(&challenge, &zip_bytes)
                    .await?;
                self.store
                    .update_challenge_publishing(slug, aid, vid, &digest)
                    .await?;
                challenge.control_plane_assessment_id = Some(aid);
                challenge.control_plane_version_id = Some(vid);
                challenge.repo_digest = digest;
                (aid, vid)
            }
        };

        let mins = duration_minutes
            .unwrap_or(challenge.duration_minutes)
            .clamp(15, 180);

        let provisioned = match self
            .ide_engine
            .provision_practice_workspace(
                assessment_id,
                version_id,
                &clean_handle,
                ai_mode,
                &challenge.ai_rules_markdown,
                mins,
            )
            .await
        {
            Ok(p) => p,
            Err(_) => {
                // If core control plane was cleared or assessment removed, republish automatically once.
                let zip_bytes = self.catalog.package_challenge_zip(slug).await?;
                let (aid, vid, digest) = self
                    .ide_engine
                    .ensure_challenge_published(&challenge, &zip_bytes)
                    .await?;
                self.store
                    .update_challenge_publishing(slug, aid, vid, &digest)
                    .await?;
                self.ide_engine
                    .provision_practice_workspace(
                        aid,
                        vid,
                        &clean_handle,
                        ai_mode,
                        &challenge.ai_rules_markdown,
                        mins,
                    )
                    .await?
            }
        };

        let attempt = PracticeAttempt {
            attempt_id: Uuid::new_v4(),
            challenge_slug: challenge.slug,
            learner_handle: clean_handle,
            ai_mode: ai_mode.as_str().to_string(),
            status: AttemptStatus::Active,
            control_plane_invite_id: provisioned.invite_id,
            control_plane_invite_code: provisioned.invite_code,
            control_plane_workspace_id: Some(provisioned.workspace_id),
            control_plane_bearer_token: None,
            passed_tests: 0,
            total_tests: challenge.test_count,
            duration_seconds: None,
            ai_turns_count: 0,
            ai_total_tokens: 0,
            ai_edits_count: 0,
            candidate_modified_files: 0,
            tab_switch_count: 0,
            paste_event_count: 0,
            started_at: Utc::now(),
            submitted_at: None,
        };
        self.store.insert_attempt(&attempt).await?;
        Ok(attempt)
    }

    fn apply_dossier_to_attempt(attempt: &mut PracticeAttempt, dossier: &UpstreamDossierSnapshot) {
        attempt.status = dossier.status;
        if dossier.total_tests > 0 {
            attempt.passed_tests = dossier.passed_tests;
            attempt.total_tests = dossier.total_tests;
        }
        attempt.tab_switch_count = dossier.tab_switch_count;
        attempt.paste_event_count = dossier.paste_event_count;
        attempt.ai_turns_count = u32::try_from(dossier.ai_transcript.len()).unwrap_or(0);
        attempt.ai_total_tokens = dossier
            .ai_transcript
            .iter()
            .map(|t| t.total_tokens)
            .fold(0u32, u32::saturating_add);
        attempt.ai_edits_count = dossier
            .ai_transcript
            .iter()
            .map(|t| t.applied_edits_count)
            .fold(0u32, u32::saturating_add);
        attempt.candidate_modified_files = u32::try_from(dossier.code_diffs.len()).unwrap_or(0);

        if let Some(sub_at) = dossier.submitted_at {
            attempt.submitted_at = Some(sub_at);
            let start = dossier.started_at.unwrap_or(attempt.started_at);
            let secs = sub_at.signed_duration_since(start).num_seconds().max(0);
            attempt.duration_seconds = Some(u32::try_from(secs).unwrap_or(0));
        }

        // Persist refreshed live/final metrics and strip token once completed.
        if attempt.status.is_completed() {
            attempt.control_plane_bearer_token = None;
        }
    }

    pub async fn readiness_check(&self) -> Result<(), PracticeServiceError> {
        self.store.readiness_ping().await
    }

    pub async fn list_attempts(
        &self,
        learner_handle: Option<&str>,
    ) -> Result<Vec<PracticeAttempt>, PracticeServiceError> {
        self.list_attempts_paginated(learner_handle, 50, 0).await
    }

    pub async fn list_attempts_paginated(
        &self,
        learner_handle: Option<&str>,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<PracticeAttempt>, PracticeServiceError> {
        let mut attempts = self
            .store
            .list_attempts_paginated(learner_handle, limit.clamp(1, 100), offset)
            .await?;
        let active_targets: Vec<(usize, Uuid)> = attempts
            .iter()
            .enumerate()
            .filter(|(_, a)| !a.status.is_completed())
            .map(|(idx, a)| (idx, a.control_plane_invite_id))
            .collect();

        if !active_targets.is_empty() {
            let sync_sem = Arc::new(tokio::sync::Semaphore::new(6));
            let mut join_set = tokio::task::JoinSet::new();
            for (idx, invite_id) in active_targets {
                let ide = Arc::clone(&self.ide_engine);
                let sem = Arc::clone(&sync_sem);
                join_set.spawn(async move {
                    let Ok(_permit) = sem.acquire_owned().await else {
                        return (
                            idx,
                            Err(PracticeServiceError::Upstream(
                                "dossier sync cancelled".to_string(),
                            )),
                        );
                    };
                    (idx, ide.fetch_dossier_snapshot(invite_id).await)
                });
            }
            while let Some(res) = join_set.join_next().await {
                if let Ok((idx, Ok(dossier))) = res {
                    Self::apply_dossier_to_attempt(&mut attempts[idx], &dossier);
                    let _ = self.store.update_attempt_telemetry(&attempts[idx]).await;
                }
            }
        }
        Ok(attempts)
    }

    pub async fn verify_attempt_owner(
        &self,
        attempt_id: Uuid,
        caller_handle: &str,
    ) -> Result<PracticeAttempt, PracticeServiceError> {
        let attempt = self
            .store
            .get_attempt(attempt_id)
            .await?
            .ok_or(PracticeDomainError::AttemptNotFound(attempt_id))?;
        let clean = sanitize_learner_handle(caller_handle)?;
        if attempt.learner_handle != clean {
            return Err(PracticeDomainError::Forbidden(
                "caller does not own this practice attempt".to_string(),
            )
            .into());
        }
        Ok(attempt)
    }

    pub async fn delete_attempt(&self, attempt_id: Uuid) -> Result<(), PracticeServiceError> {
        let attempt = self
            .store
            .get_attempt(attempt_id)
            .await?
            .ok_or(PracticeDomainError::AttemptNotFound(attempt_id))?;
        // Propagate transient upstream cleanup errors before deleting locally so retries don't leak workspaces.
        self.ide_engine
            .delete_invite(attempt.control_plane_invite_id)
            .await?;
        let _ = self.store.delete_attempt(attempt_id).await?;
        Ok(())
    }

    pub async fn get_attempt_analysis(
        &self,
        attempt_id: Uuid,
    ) -> Result<AttemptAnalysisReport, PracticeServiceError> {
        let mut attempt = self
            .store
            .get_attempt(attempt_id)
            .await?
            .ok_or(PracticeDomainError::AttemptNotFound(attempt_id))?;
        let challenge = self
            .store
            .get_challenge(&attempt.challenge_slug)
            .await?
            .ok_or_else(|| {
                PracticeDomainError::ChallengeNotFound(attempt.challenge_slug.clone())
            })?;

        let dossier = self
            .ide_engine
            .fetch_dossier_snapshot(attempt.control_plane_invite_id)
            .await?;

        Self::apply_dossier_to_attempt(&mut attempt, &dossier);
        self.store.update_attempt_telemetry(&attempt).await?;

        let metrics = compute_attempt_metrics(&attempt, &challenge);
        let unlocked = attempt.status.is_completed();
        let official_solution_markdown = unlocked.then(|| challenge.solution_markdown.clone());
        let ai_coach_review = if unlocked {
            self.store.get_ai_review(attempt_id).await?
        } else {
            None
        };

        Ok(AttemptAnalysisReport {
            attempt,
            challenge,
            metrics,
            submission_summary: dossier.submission_summary,
            code_diffs: dossier.code_diffs,
            ai_transcript: dossier.ai_transcript,
            events: dossier.events,
            solution_unlocked: unlocked,
            official_solution_markdown,
            ai_coach_review,
        })
    }

    pub async fn generate_ai_coach_review(
        &self,
        attempt_id: Uuid,
    ) -> Result<PracticeAiCoachReview, PracticeServiceError> {
        let report = self.get_attempt_analysis(attempt_id).await?;
        if !report.attempt.status.is_completed() {
            return Err(PracticeDomainError::SolutionLockedUntilSubmitted.into());
        }
        let dossier = self
            .ide_engine
            .fetch_dossier_snapshot(report.attempt.control_plane_invite_id)
            .await?;
        let review = self
            .coach
            .generate_review(&report.attempt, &report.challenge, &dossier)
            .await?;
        self.store.save_ai_review(&review).await?;
        Ok(review)
    }

    pub async fn get_learner_summary(
        &self,
        learner_handle: &str,
    ) -> Result<LearnerAnalyticsSummary, PracticeServiceError> {
        let clean = sanitize_learner_handle(learner_handle)?;
        let challenges = self.store.list_challenges().await?;
        let attempts = self.list_attempts(Some(&clean)).await?;
        Ok(build_learner_summary(&clean, &attempts, &challenges))
    }
}

fn sanitize_learner_handle(raw: &str) -> Result<String, PracticeDomainError> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Ok("guest".to_string());
    }
    if trimmed.len() > 64 {
        return Err(PracticeDomainError::Validation(
            "handle must be <= 64 characters".to_string(),
        ));
    }
    Ok(trimmed)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;
    use chrono::Utc;
    use uuid::Uuid;

    use super::*;
    use crate::{
        domain::{AiTurnAuditView, ModifiedFileDiffView, PracticeChallengeCatalogItem},
        ports::{LoadedChallengePackage, ProvisionedIdeSession, UpstreamDossierSnapshot},
    };

    struct StubCatalog;
    #[async_trait]
    impl ChallengeCatalogPort for StubCatalog {
        async fn fetch_all_challenges(
            &self,
        ) -> Result<Vec<LoadedChallengePackage>, PracticeServiceError> {
            Ok(vec![LoadedChallengePackage {
                descriptor: sample_challenge(),
                zip_bytes: vec![1, 2, 3],
            }])
        }
        async fn package_challenge_zip(
            &self,
            _slug: &str,
        ) -> Result<Vec<u8>, PracticeServiceError> {
            Ok(vec![1, 2, 3])
        }
    }

    struct StubIdeEngine {
        status: Mutex<AttemptStatus>,
    }
    #[async_trait]
    impl AssessmentIdeEnginePort for StubIdeEngine {
        async fn ensure_challenge_published(
            &self,
            _challenge: &ChallengeDescriptor,
            _zip_bytes: &[u8],
        ) -> Result<(Uuid, Uuid, String), PracticeServiceError> {
            Ok((Uuid::new_v4(), Uuid::new_v4(), "digest-1".to_string()))
        }
        async fn provision_practice_workspace(
            &self,
            assessment_id: Uuid,
            version_id: Uuid,
            _learner_handle: &str,
            _ai_mode: PracticeAiMode,
            _ai_rules_markdown: &str,
            _duration_minutes: u32,
        ) -> Result<ProvisionedIdeSession, PracticeServiceError> {
            Ok(ProvisionedIdeSession {
                assessment_id,
                version_id,
                repo_digest: "digest-1".to_string(),
                invite_id: Uuid::new_v4(),
                invite_code: "HR-PRACTICE01".to_string(),
                workspace_id: Uuid::new_v4(),
                candidate_bearer_token: "secret-token".to_string(),
            })
        }
        async fn fetch_dossier_snapshot(
            &self,
            _invite_id: Uuid,
        ) -> Result<UpstreamDossierSnapshot, PracticeServiceError> {
            let status = *self.status.lock().unwrap();
            Ok(UpstreamDossierSnapshot {
                status,
                passed_tests: 5,
                total_tests: 6,
                started_at: Some(Utc::now()),
                submitted_at: if status.is_completed() {
                    Some(Utc::now())
                } else {
                    None
                },
                tab_switch_count: 1,
                paste_event_count: 0,
                submission_summary: Some("5/6 passed".to_string()),
                code_diffs: vec![ModifiedFileDiffView {
                    relative_path: "src/main.cpp".to_string(),
                    status: "modified".to_string(),
                    starter_content: "old".to_string(),
                    current_content: "new".to_string(),
                }],
                ai_transcript: vec![AiTurnAuditView {
                    audit_id: Uuid::new_v4(),
                    question: "hint?".to_string(),
                    answer: "check rounding".to_string(),
                    model: "gemini".to_string(),
                    total_tokens: 120,
                    applied_edits_count: 0,
                    tool_steps: vec![],
                    created_at: Utc::now(),
                }],
                events: vec![],
            })
        }
        async fn delete_invite(&self, _invite_id: Uuid) -> Result<(), PracticeServiceError> {
            Ok(())
        }
    }

    struct MemStore {
        challenges: Mutex<Vec<ChallengeDescriptor>>,
        attempts: Mutex<Vec<PracticeAttempt>>,
        reviews: Mutex<Vec<PracticeAiCoachReview>>,
    }
    impl MemStore {
        fn new() -> Self {
            Self {
                challenges: Mutex::new(vec![sample_challenge()]),
                attempts: Mutex::new(Vec::new()),
                reviews: Mutex::new(Vec::new()),
            }
        }
    }
    #[async_trait]
    impl PracticeAttemptStorePort for MemStore {
        async fn upsert_challenge(
            &self,
            challenge: &ChallengeDescriptor,
        ) -> Result<(), PracticeServiceError> {
            let mut g = self.challenges.lock().unwrap();
            g.retain(|c| c.slug != challenge.slug);
            g.push(challenge.clone());
            Ok(())
        }
        async fn list_challenges(&self) -> Result<Vec<ChallengeDescriptor>, PracticeServiceError> {
            Ok(self.challenges.lock().unwrap().clone())
        }
        async fn get_challenge(
            &self,
            slug: &str,
        ) -> Result<Option<ChallengeDescriptor>, PracticeServiceError> {
            Ok(self
                .challenges
                .lock()
                .unwrap()
                .iter()
                .find(|c| c.slug == slug)
                .cloned())
        }
        async fn update_challenge_publishing(
            &self,
            slug: &str,
            assessment_id: Uuid,
            version_id: Uuid,
            repo_digest: &str,
        ) -> Result<(), PracticeServiceError> {
            let mut g = self.challenges.lock().unwrap();
            if let Some(c) = g.iter_mut().find(|c| c.slug == slug) {
                c.control_plane_assessment_id = Some(assessment_id);
                c.control_plane_version_id = Some(version_id);
                c.repo_digest = repo_digest.to_string();
            }
            Ok(())
        }
        async fn insert_attempt(
            &self,
            attempt: &PracticeAttempt,
        ) -> Result<(), PracticeServiceError> {
            self.attempts.lock().unwrap().push(attempt.clone());
            Ok(())
        }
        async fn update_attempt_telemetry(
            &self,
            attempt: &PracticeAttempt,
        ) -> Result<(), PracticeServiceError> {
            let mut g = self.attempts.lock().unwrap();
            if let Some(slot) = g.iter_mut().find(|a| a.attempt_id == attempt.attempt_id) {
                *slot = attempt.clone();
            }
            Ok(())
        }
        async fn get_attempt(
            &self,
            attempt_id: Uuid,
        ) -> Result<Option<PracticeAttempt>, PracticeServiceError> {
            Ok(self
                .attempts
                .lock()
                .unwrap()
                .iter()
                .find(|a| a.attempt_id == attempt_id)
                .cloned())
        }
        async fn list_attempts(
            &self,
            _learner_handle: Option<&str>,
        ) -> Result<Vec<PracticeAttempt>, PracticeServiceError> {
            Ok(self.attempts.lock().unwrap().clone())
        }
        async fn delete_attempt(
            &self,
            attempt_id: Uuid,
        ) -> Result<Option<PracticeAttempt>, PracticeServiceError> {
            let mut g = self.attempts.lock().unwrap();
            let pos = g.iter().position(|a| a.attempt_id == attempt_id);
            Ok(pos.map(|i| g.remove(i)))
        }
        async fn save_ai_review(
            &self,
            review: &PracticeAiCoachReview,
        ) -> Result<(), PracticeServiceError> {
            self.reviews.lock().unwrap().push(review.clone());
            Ok(())
        }
        async fn get_ai_review(
            &self,
            attempt_id: Uuid,
        ) -> Result<Option<PracticeAiCoachReview>, PracticeServiceError> {
            Ok(self
                .reviews
                .lock()
                .unwrap()
                .iter()
                .find(|r| r.attempt_id == attempt_id)
                .cloned())
        }
    }

    struct StubCoach;
    #[async_trait]
    impl PostTestCoachPort for StubCoach {
        async fn generate_review(
            &self,
            attempt: &PracticeAttempt,
            _challenge: &ChallengeDescriptor,
            _dossier: &UpstreamDossierSnapshot,
        ) -> Result<PracticeAiCoachReview, PracticeServiceError> {
            Ok(PracticeAiCoachReview {
                review_id: Uuid::new_v4(),
                attempt_id: attempt.attempt_id,
                model: "stub-model".to_string(),
                verdict_summary: "5/6 passed".to_string(),
                strengths: vec!["Good debugging".to_string()],
                mistakes: vec!["One edge case missed".to_string()],
                ai_coaching_feedback: "Nice self reliance".to_string(),
                next_steps: vec!["Check solution diff".to_string()],
                created_at: Utc::now(),
            })
        }
    }

    fn sample_challenge() -> ChallengeDescriptor {
        ChallengeDescriptor {
            slug: "mock-06-shift-roster-desk".to_string(),
            title: "Shift Roster Desk".to_string(),
            domain_summary: "Fix scheduling bugs".to_string(),
            stack: "C++".to_string(),
            test_count: 6,
            duration_minutes: 60,
            source_repo: "https://github.com/example/practice".to_string(),
            readme_markdown: "# Shift Roster Desk".to_string(),
            ai_rules_markdown: "Read only".to_string(),
            solution_markdown: "# Secret Solution".to_string(),
            control_plane_assessment_id: None,
            control_plane_version_id: None,
            repo_digest: String::new(),
            synced_at: Utc::now(),
        }
    }

    #[tokio::test]
    async fn solution_and_coach_remain_locked_until_submitted() {
        let ide = Arc::new(StubIdeEngine {
            status: Mutex::new(AttemptStatus::Active),
        });
        let store = Arc::new(MemStore::new());
        let svc = PracticeService::new(
            Arc::new(StubCatalog),
            ide.clone(),
            store,
            Arc::new(StubCoach),
        );

        let catalog: Vec<PracticeChallengeCatalogItem> =
            svc.list_catalog(Some("alice")).await.unwrap();
        assert_eq!(catalog.len(), 1);

        let attempt = svc
            .start_practice_attempt("mock-06-shift-roster-desk", "alice", "read_only", None)
            .await
            .unwrap();
        assert_eq!(attempt.status, AttemptStatus::Active);

        // While ACTIVE, official solution MUST stay hidden and AI coach MUST return SolutionLockedUntilSubmitted.
        let active_report = svc.get_attempt_analysis(attempt.attempt_id).await.unwrap();
        assert!(!active_report.solution_unlocked);
        assert!(active_report.official_solution_markdown.is_none());

        let coach_err = svc
            .generate_ai_coach_review(attempt.attempt_id)
            .await
            .unwrap_err();
        assert!(matches!(
            coach_err,
            PracticeServiceError::Domain(PracticeDomainError::SolutionLockedUntilSubmitted)
        ));

        // Transition upstream status -> SUBMITTED
        *ide.status.lock().unwrap() = AttemptStatus::Submitted;
        let done_report = svc.get_attempt_analysis(attempt.attempt_id).await.unwrap();
        assert!(done_report.solution_unlocked);
        assert_eq!(
            done_report.official_solution_markdown.as_deref(),
            Some("# Secret Solution")
        );
        assert!(done_report.attempt.control_plane_bearer_token.is_none());
        assert_eq!(done_report.metrics.score_pct, 83);

        let review = svc
            .generate_ai_coach_review(attempt.attempt_id)
            .await
            .unwrap();
        assert_eq!(review.verdict_summary, "5/6 passed");

        // Deleting attempt cleans it from list_attempts.
        svc.delete_attempt(attempt.attempt_id).await.unwrap();
        assert!(svc.list_attempts(Some("alice")).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn list_attempts_syncs_active_attempts_from_control_plane() {
        let ide = Arc::new(StubIdeEngine {
            status: Mutex::new(AttemptStatus::Active),
        });
        let store = Arc::new(MemStore::new());
        let svc = PracticeService::new(
            Arc::new(StubCatalog),
            ide.clone(),
            store,
            Arc::new(StubCoach),
        );
        let attempt = svc
            .start_practice_attempt("mock-06-shift-roster-desk", "alice", "read_only", None)
            .await
            .unwrap();

        *ide.status.lock().unwrap() = AttemptStatus::Submitted;
        let synced = svc.list_attempts(Some("alice")).await.unwrap();
        assert_eq!(synced.len(), 1);
        assert_eq!(synced[0].attempt_id, attempt.attempt_id);
        assert_eq!(synced[0].status, AttemptStatus::Submitted);
        assert_eq!(synced[0].passed_tests, 5);
        assert_eq!(synced[0].total_tests, 6);
        assert_eq!(synced[0].ai_turns_count, 1);
        assert_eq!(synced[0].ai_total_tokens, 120);
        assert_eq!(synced[0].candidate_modified_files, 1);

        // Ownership enforcement blocks cross-learner access and never serializes bearer tokens.
        assert!(
            svc.verify_attempt_owner(attempt.attempt_id, "alice")
                .await
                .is_ok()
        );
        assert!(matches!(
            svc.verify_attempt_owner(attempt.attempt_id, "bob")
                .await
                .unwrap_err(),
            PracticeServiceError::Domain(PracticeDomainError::Forbidden(_))
        ));
        let json = serde_json::to_value(&synced[0]).unwrap();
        assert!(json.get("control_plane_bearer_token").is_none());
    }
}
