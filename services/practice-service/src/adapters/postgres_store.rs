use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::{
    domain::{AttemptStatus, ChallengeDescriptor, PracticeAiCoachReview, PracticeAttempt},
    ports::{PracticeAttemptStorePort, PracticeServiceError},
};

pub struct PostgresPracticeStore {
    pool: PgPool,
}

impl PostgresPracticeStore {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn migrate(&self) -> Result<(), PracticeServiceError> {
        sqlx::raw_sql(include_str!("../../migrations/0001_practice_schema.sql"))
            .execute(&self.pool)
            .await
            .map_err(|e| PracticeServiceError::Storage(format!("migration 0001 failed: {e}")))?;
        sqlx::raw_sql(include_str!("../../migrations/0002_practice_security.sql"))
            .execute(&self.pool)
            .await
            .map(|_| ())
            .map_err(|e| PracticeServiceError::Storage(format!("migration 0002 failed: {e}")))
    }
}

#[async_trait]
impl PracticeAttemptStorePort for PostgresPracticeStore {
    async fn upsert_challenge(
        &self,
        challenge: &ChallengeDescriptor,
    ) -> Result<(), PracticeServiceError> {
        sqlx::query(
            r#"
            INSERT INTO practice_challenges (
                slug, title, domain_summary, stack, test_count, duration_minutes,
                source_repo, readme_markdown, ai_rules_markdown, solution_markdown,
                control_plane_assessment_id, control_plane_version_id, repo_digest, synced_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)
            ON CONFLICT (slug) DO UPDATE SET
                title = EXCLUDED.title,
                domain_summary = EXCLUDED.domain_summary,
                stack = EXCLUDED.stack,
                test_count = EXCLUDED.test_count,
                duration_minutes = EXCLUDED.duration_minutes,
                source_repo = EXCLUDED.source_repo,
                readme_markdown = EXCLUDED.readme_markdown,
                ai_rules_markdown = EXCLUDED.ai_rules_markdown,
                solution_markdown = EXCLUDED.solution_markdown,
                synced_at = EXCLUDED.synced_at
            "#,
        )
        .bind(&challenge.slug)
        .bind(&challenge.title)
        .bind(&challenge.domain_summary)
        .bind(&challenge.stack)
        .bind(i32::try_from(challenge.test_count).unwrap_or(6))
        .bind(i32::try_from(challenge.duration_minutes).unwrap_or(60))
        .bind(&challenge.source_repo)
        .bind(&challenge.readme_markdown)
        .bind(&challenge.ai_rules_markdown)
        .bind(&challenge.solution_markdown)
        .bind(challenge.control_plane_assessment_id)
        .bind(challenge.control_plane_version_id)
        .bind(&challenge.repo_digest)
        .bind(challenge.synced_at)
        .execute(&self.pool)
        .await
        .map_err(|e| PracticeServiceError::Storage(format!("upsert_challenge error: {e}")))?;
        Ok(())
    }

    async fn list_challenges(&self) -> Result<Vec<ChallengeDescriptor>, PracticeServiceError> {
        let rows = sqlx::query(
            r#"
            SELECT slug, title, domain_summary, stack, test_count, duration_minutes,
                   source_repo, readme_markdown, ai_rules_markdown, solution_markdown,
                   control_plane_assessment_id, control_plane_version_id, repo_digest, synced_at
            FROM practice_challenges
            ORDER BY slug ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await
        .map_err(|e| PracticeServiceError::Storage(format!("list_challenges error: {e}")))?;

        Ok(rows.into_iter().map(row_to_challenge).collect())
    }

    async fn get_challenge(
        &self,
        slug: &str,
    ) -> Result<Option<ChallengeDescriptor>, PracticeServiceError> {
        let row = sqlx::query(
            r#"
            SELECT slug, title, domain_summary, stack, test_count, duration_minutes,
                   source_repo, readme_markdown, ai_rules_markdown, solution_markdown,
                   control_plane_assessment_id, control_plane_version_id, repo_digest, synced_at
            FROM practice_challenges
            WHERE slug = $1
            "#,
        )
        .bind(slug)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| PracticeServiceError::Storage(format!("get_challenge error: {e}")))?;

        Ok(row.map(row_to_challenge))
    }

    async fn update_challenge_publishing(
        &self,
        slug: &str,
        assessment_id: Uuid,
        version_id: Uuid,
        repo_digest: &str,
    ) -> Result<(), PracticeServiceError> {
        sqlx::query(
            r#"
            UPDATE practice_challenges
            SET control_plane_assessment_id = $2,
                control_plane_version_id = $3,
                repo_digest = $4
            WHERE slug = $1
            "#,
        )
        .bind(slug)
        .bind(assessment_id)
        .bind(version_id)
        .bind(repo_digest)
        .execute(&self.pool)
        .await
        .map_err(|e| {
            PracticeServiceError::Storage(format!("update_challenge_publishing error: {e}"))
        })?;
        Ok(())
    }

    async fn insert_attempt(&self, attempt: &PracticeAttempt) -> Result<(), PracticeServiceError> {
        sqlx::query(
            r#"
            INSERT INTO practice_attempts (
                attempt_id, challenge_slug, learner_handle, ai_mode, status,
                control_plane_invite_id, control_plane_invite_code, control_plane_workspace_id,
                control_plane_bearer_token, passed_tests, total_tests, duration_seconds,
                ai_turns_count, ai_total_tokens, ai_edits_count, candidate_modified_files,
                tab_switch_count, paste_event_count, started_at, submitted_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, $20)
            "#,
        )
        .bind(attempt.attempt_id)
        .bind(&attempt.challenge_slug)
        .bind(&attempt.learner_handle)
        .bind(&attempt.ai_mode)
        .bind(attempt.status.as_str())
        .bind(attempt.control_plane_invite_id)
        .bind(&attempt.control_plane_invite_code)
        .bind(attempt.control_plane_workspace_id)
        .bind(None::<&str>)
        .bind(i32::try_from(attempt.passed_tests).unwrap_or(0))
        .bind(i32::try_from(attempt.total_tests).unwrap_or(0))
        .bind(attempt.duration_seconds.and_then(|d| i32::try_from(d).ok()))
        .bind(i32::try_from(attempt.ai_turns_count).unwrap_or(0))
        .bind(i32::try_from(attempt.ai_total_tokens).unwrap_or(0))
        .bind(i32::try_from(attempt.ai_edits_count).unwrap_or(0))
        .bind(i32::try_from(attempt.candidate_modified_files).unwrap_or(0))
        .bind(i32::try_from(attempt.tab_switch_count).unwrap_or(0))
        .bind(i32::try_from(attempt.paste_event_count).unwrap_or(0))
        .bind(attempt.started_at)
        .bind(attempt.submitted_at)
        .execute(&self.pool)
        .await
        .map_err(|e| PracticeServiceError::Storage(format!("insert_attempt error: {e}")))?;
        Ok(())
    }

    async fn update_attempt_telemetry(
        &self,
        attempt: &PracticeAttempt,
    ) -> Result<(), PracticeServiceError> {
        sqlx::query(
            r#"
            UPDATE practice_attempts
            SET status = $2,
                control_plane_bearer_token = $3,
                passed_tests = $4,
                total_tests = $5,
                duration_seconds = $6,
                ai_turns_count = $7,
                ai_total_tokens = $8,
                ai_edits_count = $9,
                candidate_modified_files = $10,
                tab_switch_count = $11,
                paste_event_count = $12,
                submitted_at = $13,
                state_version = state_version + 1
            WHERE attempt_id = $1
            "#,
        )
        .bind(attempt.attempt_id)
        .bind(attempt.status.as_str())
        .bind(None::<&str>)
        .bind(i32::try_from(attempt.passed_tests).unwrap_or(0))
        .bind(i32::try_from(attempt.total_tests).unwrap_or(0))
        .bind(attempt.duration_seconds.and_then(|d| i32::try_from(d).ok()))
        .bind(i32::try_from(attempt.ai_turns_count).unwrap_or(0))
        .bind(i32::try_from(attempt.ai_total_tokens).unwrap_or(0))
        .bind(i32::try_from(attempt.ai_edits_count).unwrap_or(0))
        .bind(i32::try_from(attempt.candidate_modified_files).unwrap_or(0))
        .bind(i32::try_from(attempt.tab_switch_count).unwrap_or(0))
        .bind(i32::try_from(attempt.paste_event_count).unwrap_or(0))
        .bind(attempt.submitted_at)
        .execute(&self.pool)
        .await
        .map_err(|e| {
            PracticeServiceError::Storage(format!("update_attempt_telemetry error: {e}"))
        })?;
        Ok(())
    }

    async fn get_attempt(
        &self,
        attempt_id: Uuid,
    ) -> Result<Option<PracticeAttempt>, PracticeServiceError> {
        let row = sqlx::query(
            r#"
            SELECT attempt_id, challenge_slug, learner_handle, ai_mode, status,
                   control_plane_invite_id, control_plane_invite_code, control_plane_workspace_id,
                   control_plane_bearer_token, passed_tests, total_tests, duration_seconds,
                   ai_turns_count, ai_total_tokens, ai_edits_count, candidate_modified_files,
                   tab_switch_count, paste_event_count, started_at, submitted_at
            FROM practice_attempts
            WHERE attempt_id = $1
            "#,
        )
        .bind(attempt_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| PracticeServiceError::Storage(format!("get_attempt error: {e}")))?;

        Ok(row.map(row_to_attempt))
    }

    async fn readiness_ping(&self) -> Result<(), PracticeServiceError> {
        sqlx::query("SELECT 1")
            .execute(&self.pool)
            .await
            .map(|_| ())
            .map_err(|e| PracticeServiceError::Storage(format!("readiness check failed: {e}")))
    }

    async fn list_attempts(
        &self,
        learner_handle: Option<&str>,
    ) -> Result<Vec<PracticeAttempt>, PracticeServiceError> {
        self.list_attempts_paginated(learner_handle, 100, 0).await
    }

    async fn list_attempts_paginated(
        &self,
        learner_handle: Option<&str>,
        limit: u32,
        offset: u32,
    ) -> Result<Vec<PracticeAttempt>, PracticeServiceError> {
        let lim = i64::from(limit.clamp(1, 100));
        let off = i64::from(offset);
        let rows = if let Some(handle) = learner_handle {
            sqlx::query(
                r#"
                SELECT attempt_id, challenge_slug, learner_handle, ai_mode, status,
                       control_plane_invite_id, control_plane_invite_code, control_plane_workspace_id,
                       control_plane_bearer_token, passed_tests, total_tests, duration_seconds,
                       ai_turns_count, ai_total_tokens, ai_edits_count, candidate_modified_files,
                       tab_switch_count, paste_event_count, started_at, submitted_at
                FROM practice_attempts
                WHERE learner_handle = $1
                ORDER BY started_at DESC
                LIMIT $2 OFFSET $3
                "#,
            )
            .bind(handle.trim().to_ascii_lowercase())
            .bind(lim)
            .bind(off)
            .fetch_all(&self.pool)
            .await
        } else {
            sqlx::query(
                r#"
                SELECT attempt_id, challenge_slug, learner_handle, ai_mode, status,
                       control_plane_invite_id, control_plane_invite_code, control_plane_workspace_id,
                       control_plane_bearer_token, passed_tests, total_tests, duration_seconds,
                       ai_turns_count, ai_total_tokens, ai_edits_count, candidate_modified_files,
                       tab_switch_count, paste_event_count, started_at, submitted_at
                FROM practice_attempts
                ORDER BY started_at DESC
                LIMIT $1 OFFSET $2
                "#,
            )
            .bind(lim)
            .bind(off)
            .fetch_all(&self.pool)
            .await
        }
        .map_err(|e| PracticeServiceError::Storage(format!("list_attempts error: {e}")))?;

        Ok(rows.into_iter().map(row_to_attempt).collect())
    }

    async fn delete_attempt(
        &self,
        attempt_id: Uuid,
    ) -> Result<Option<PracticeAttempt>, PracticeServiceError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|e| PracticeServiceError::Storage(format!("begin tx error: {e}")))?;
        let existing = self.get_attempt(attempt_id).await?;
        if existing.is_none() {
            return Ok(None);
        }
        sqlx::query("DELETE FROM practice_ai_reviews WHERE attempt_id = $1")
            .bind(attempt_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| PracticeServiceError::Storage(format!("delete review error: {e}")))?;
        sqlx::query("DELETE FROM practice_attempts WHERE attempt_id = $1")
            .bind(attempt_id)
            .execute(&mut *tx)
            .await
            .map_err(|e| PracticeServiceError::Storage(format!("delete_attempt error: {e}")))?;
        tx.commit()
            .await
            .map_err(|e| PracticeServiceError::Storage(format!("commit tx error: {e}")))?;
        Ok(existing)
    }

    async fn save_ai_review(
        &self,
        review: &PracticeAiCoachReview,
    ) -> Result<(), PracticeServiceError> {
        let strengths_json = serde_json::to_value(&review.strengths)
            .unwrap_or_else(|_| serde_json::Value::Array(Vec::new()));
        let mistakes_json = serde_json::to_value(&review.mistakes)
            .unwrap_or_else(|_| serde_json::Value::Array(Vec::new()));
        let next_steps_json = serde_json::to_value(&review.next_steps)
            .unwrap_or_else(|_| serde_json::Value::Array(Vec::new()));

        sqlx::query(
            r#"
            INSERT INTO practice_ai_reviews (
                review_id, attempt_id, model, verdict_summary,
                strengths_json, mistakes_json, ai_coaching_feedback, next_steps_json, created_at
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
            ON CONFLICT (attempt_id) DO UPDATE SET
                review_id = EXCLUDED.review_id,
                model = EXCLUDED.model,
                verdict_summary = EXCLUDED.verdict_summary,
                strengths_json = EXCLUDED.strengths_json,
                mistakes_json = EXCLUDED.mistakes_json,
                ai_coaching_feedback = EXCLUDED.ai_coaching_feedback,
                next_steps_json = EXCLUDED.next_steps_json,
                created_at = EXCLUDED.created_at
            "#,
        )
        .bind(review.review_id)
        .bind(review.attempt_id)
        .bind(&review.model)
        .bind(&review.verdict_summary)
        .bind(strengths_json)
        .bind(mistakes_json)
        .bind(&review.ai_coaching_feedback)
        .bind(next_steps_json)
        .bind(review.created_at)
        .execute(&self.pool)
        .await
        .map_err(|e| PracticeServiceError::Storage(format!("save_ai_review error: {e}")))?;
        Ok(())
    }

    async fn get_ai_review(
        &self,
        attempt_id: Uuid,
    ) -> Result<Option<PracticeAiCoachReview>, PracticeServiceError> {
        let row = sqlx::query(
            r#"
            SELECT review_id, attempt_id, model, verdict_summary,
                   strengths_json, mistakes_json, ai_coaching_feedback, next_steps_json, created_at
            FROM practice_ai_reviews
            WHERE attempt_id = $1
            "#,
        )
        .bind(attempt_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|e| PracticeServiceError::Storage(format!("get_ai_review error: {e}")))?;

        Ok(row.map(|r| {
            let strengths: Vec<String> = r
                .try_get::<serde_json::Value, _>("strengths_json")
                .ok()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            let mistakes: Vec<String> = r
                .try_get::<serde_json::Value, _>("mistakes_json")
                .ok()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            let next_steps: Vec<String> = r
                .try_get::<serde_json::Value, _>("next_steps_json")
                .ok()
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            PracticeAiCoachReview {
                review_id: r.get("review_id"),
                attempt_id: r.get("attempt_id"),
                model: r.get("model"),
                verdict_summary: r.get("verdict_summary"),
                strengths,
                mistakes,
                ai_coaching_feedback: r.get("ai_coaching_feedback"),
                next_steps,
                created_at: r.get::<DateTime<Utc>, _>("created_at"),
            }
        }))
    }
}

fn row_to_challenge(row: sqlx::postgres::PgRow) -> ChallengeDescriptor {
    ChallengeDescriptor {
        slug: row.get("slug"),
        title: row.get("title"),
        domain_summary: row.get("domain_summary"),
        stack: row.get("stack"),
        test_count: u32::try_from(row.get::<i32, _>("test_count").max(1)).unwrap_or(6),
        duration_minutes: u32::try_from(row.get::<i32, _>("duration_minutes").max(15))
            .unwrap_or(60),
        source_repo: row.get("source_repo"),
        readme_markdown: row.get("readme_markdown"),
        ai_rules_markdown: row.get("ai_rules_markdown"),
        solution_markdown: row.get("solution_markdown"),
        control_plane_assessment_id: row.get("control_plane_assessment_id"),
        control_plane_version_id: row.get("control_plane_version_id"),
        repo_digest: row.get("repo_digest"),
        synced_at: row.get("synced_at"),
    }
}

fn row_to_attempt(row: sqlx::postgres::PgRow) -> PracticeAttempt {
    PracticeAttempt {
        attempt_id: row.get("attempt_id"),
        challenge_slug: row.get("challenge_slug"),
        learner_handle: row.get("learner_handle"),
        ai_mode: row.get("ai_mode"),
        status: AttemptStatus::parse_lossy(row.get("status")),
        control_plane_invite_id: row.get("control_plane_invite_id"),
        control_plane_invite_code: row.get("control_plane_invite_code"),
        control_plane_workspace_id: row.get("control_plane_workspace_id"),
        control_plane_bearer_token: row.get("control_plane_bearer_token"),
        passed_tests: u32::try_from(row.get::<i32, _>("passed_tests").max(0)).unwrap_or(0),
        total_tests: u32::try_from(row.get::<i32, _>("total_tests").max(0)).unwrap_or(0),
        duration_seconds: row
            .get::<Option<i32>, _>("duration_seconds")
            .and_then(|d| u32::try_from(d).ok()),
        ai_turns_count: u32::try_from(row.get::<i32, _>("ai_turns_count").max(0)).unwrap_or(0),
        ai_total_tokens: u32::try_from(row.get::<i32, _>("ai_total_tokens").max(0)).unwrap_or(0),
        ai_edits_count: u32::try_from(row.get::<i32, _>("ai_edits_count").max(0)).unwrap_or(0),
        candidate_modified_files: u32::try_from(
            row.get::<i32, _>("candidate_modified_files").max(0),
        )
        .unwrap_or(0),
        tab_switch_count: u32::try_from(row.get::<i32, _>("tab_switch_count").max(0)).unwrap_or(0),
        paste_event_count: u32::try_from(row.get::<i32, _>("paste_event_count").max(0))
            .unwrap_or(0),
        started_at: row.get("started_at"),
        submitted_at: row.get("submitted_at"),
    }
}
