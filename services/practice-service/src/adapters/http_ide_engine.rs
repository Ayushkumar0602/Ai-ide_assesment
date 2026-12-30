use std::{sync::Arc, time::Duration};

use async_trait::async_trait;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::Utc;
use platform_security::is_prod_runtime;
use platform_telemetry::CircuitBreaker;
use serde::Deserialize;
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::{
    domain::{
        AiTurnAuditView, AttemptStatus, ChallengeDescriptor, ModifiedFileDiffView,
        MonitoringEventView, PracticeAiMode,
    },
    ports::{
        AssessmentIdeEnginePort, PracticeServiceError, ProvisionedIdeSession,
        UpstreamDossierSnapshot,
    },
};

pub const DEFAULT_PRACTICE_ORG_ID: Uuid = Uuid::from_u128(0x22222222_2222_4222_8222_222222222222);

pub struct HttpControlPlaneAdapter {
    base_url: String,
    client: reqwest::Client,
    org_id: Uuid,
    recruiter_access_key: String,
    cached_recruiter_token: Arc<Mutex<Option<String>>>,
    breaker: CircuitBreaker,
}

impl HttpControlPlaneAdapter {
    #[must_use]
    pub fn from_env() -> Self {
        let base_url = std::env::var("CONTROL_PLANE_URL")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "http://127.0.0.1:8080".to_string())
            .trim_end_matches('/')
            .to_string();
        let recruiter_access_key = std::env::var("RECRUITER_ACCESS_KEY")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "recruiter-dev-key".to_string());
        if is_prod_runtime()
            && (recruiter_access_key == "recruiter-dev-key" || recruiter_access_key.len() < 16)
        {
            tracing::error!(
                "RECRUITER_ACCESS_KEY is missing or using dev default in production runtime"
            );
        }
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(120))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());

        Self {
            base_url,
            client,
            org_id: DEFAULT_PRACTICE_ORG_ID,
            recruiter_access_key,
            cached_recruiter_token: Arc::new(Mutex::new(None)),
            breaker: CircuitBreaker::new(5, chrono::Duration::seconds(20)),
        }
    }

    async fn recruiter_token(&self) -> Result<String, PracticeServiceError> {
        {
            let guard = self.cached_recruiter_token.lock().await;
            if let Some(tok) = &*guard {
                return Ok(tok.clone());
            }
        }
        self.refresh_recruiter_token(None).await
    }

    async fn refresh_recruiter_token(
        &self,
        stale_token: Option<&str>,
    ) -> Result<String, PracticeServiceError> {
        #[derive(Deserialize)]
        struct LoginResp {
            bearer_token: String,
        }

        let mut guard = self.cached_recruiter_token.lock().await;
        if let (Some(stale), Some(current)) = (stale_token, guard.as_deref())
            && current != stale
        {
            return Ok(current.to_string());
        }

        let resp = self
            .client
            .post(format!("{}/v1/recruiter/login", self.base_url))
            .json(&serde_json::json!({
                "organization_id": self.org_id,
                "email": "practice-engine@platform.local",
                "access_key": self.recruiter_access_key,
            }))
            .send()
            .await
            .map_err(|e| PracticeServiceError::Upstream(format!("recruiter login failed: {e}")))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(PracticeServiceError::Upstream(format!(
                "recruiter login rejected ({status}): {text}"
            )));
        }

        let body: LoginResp = resp
            .json()
            .await
            .map_err(|e| PracticeServiceError::Upstream(format!("invalid login json: {e}")))?;
        *guard = Some(body.bearer_token.clone());
        Ok(body.bearer_token)
    }

    fn check_breaker(&self) -> Result<(), PracticeServiceError> {
        if !self.breaker.allow_request(Utc::now()) {
            return Err(PracticeServiceError::Upstream(
                "control-plane circuit breaker open after repeated upstream failures".to_string(),
            ));
        }
        Ok(())
    }

    async fn post_json_with_recruiter<B: serde::Serialize, T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        payload: &B,
    ) -> Result<T, PracticeServiceError> {
        self.check_breaker()?;
        let mut token = self.recruiter_token().await?;
        let url = format!("{}{}", self.base_url, path);
        let req_id = Uuid::now_v7().to_string();
        let idem_key = Uuid::now_v7().to_string();

        let resp = self
            .client
            .post(&url)
            .bearer_auth(&token)
            .header("x-request-id", &req_id)
            .header("idempotency-key", &idem_key)
            .json(payload)
            .send()
            .await
            .map_err(|e| {
                self.breaker.record_failure(Utc::now());
                PracticeServiceError::Upstream(format!("POST {path} error: {e}"))
            })?;

        let resp = if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
            token = self.refresh_recruiter_token(Some(&token)).await?;
            self.client
                .post(&url)
                .bearer_auth(&token)
                .header("x-request-id", &req_id)
                .header("idempotency-key", &idem_key)
                .json(payload)
                .send()
                .await
                .map_err(|e| {
                    self.breaker.record_failure(Utc::now());
                    PracticeServiceError::Upstream(format!("POST {path} retry error: {e}"))
                })?
        } else {
            resp
        };

        if !resp.status().is_success() {
            let status = resp.status();
            if status.is_server_error() {
                self.breaker.record_failure(Utc::now());
            }
            let txt = resp.text().await.unwrap_or_default();
            return Err(PracticeServiceError::Upstream(format!(
                "POST {path} returned {status}: {txt}"
            )));
        }

        self.breaker.record_success();
        resp.json::<T>()
            .await
            .map_err(|e| PracticeServiceError::Upstream(format!("POST {path} json error: {e}")))
    }
}

#[async_trait]
impl AssessmentIdeEnginePort for HttpControlPlaneAdapter {
    async fn ensure_challenge_published(
        &self,
        challenge: &ChallengeDescriptor,
        zip_bytes: &[u8],
    ) -> Result<(Uuid, Uuid, String), PracticeServiceError> {
        #[derive(Deserialize)]
        struct AnalyzeResp {
            repository_digest: String,
            proposed_manifest: serde_json::Value,
        }
        #[derive(Deserialize)]
        struct AssessmentResp {
            assessment_id: Uuid,
            version: u64,
        }
        #[derive(Deserialize)]
        struct VersionResp {
            assessment_version_id: Uuid,
            version_number: u32,
            state_version: u64,
        }

        let archive_base64 = STANDARD.encode(zip_bytes);
        let analyzed: AnalyzeResp = self
            .post_json_with_recruiter(
                "/v1/assessments/analyze",
                &serde_json::json!({
                    "name": challenge.slug,
                    "archive_base64": archive_base64,
                    "use_sample_repo": false,
                }),
            )
            .await?;

        let title = format!("Practice: {}", challenge.title);
        let created: AssessmentResp = self
            .post_json_with_recruiter(
                "/v1/assessments",
                &serde_json::json!({
                    "organization_id": self.org_id,
                    "title": title,
                    "duration_minutes": challenge.duration_minutes,
                }),
            )
            .await?;

        let ver: VersionResp = self
            .post_json_with_recruiter(
                &format!("/v1/assessments/{}/versions", created.assessment_id),
                &serde_json::json!({
                    "repository_digest": analyzed.repository_digest,
                    "environment_definition": analyzed.proposed_manifest,
                    "expected_assessment_version": created.version,
                }),
            )
            .await?;

        let validated: VersionResp = self
            .post_json_with_recruiter(
                &format!("/v1/assessments/{}/validate", created.assessment_id),
                &serde_json::json!({
                    "version_number": ver.version_number,
                    "expected_state_version": ver.state_version,
                }),
            )
            .await?;

        let published: VersionResp = self
            .post_json_with_recruiter(
                &format!("/v1/assessments/{}/publish", created.assessment_id),
                &serde_json::json!({
                    "version_number": validated.version_number,
                    "expected_state_version": validated.state_version,
                }),
            )
            .await?;

        Ok((
            created.assessment_id,
            published.assessment_version_id,
            analyzed.repository_digest,
        ))
    }

    async fn provision_practice_workspace(
        &self,
        assessment_id: Uuid,
        version_id: Uuid,
        learner_handle: &str,
        ai_mode: PracticeAiMode,
        ai_rules_markdown: &str,
        duration_minutes: u32,
    ) -> Result<ProvisionedIdeSession, PracticeServiceError> {
        #[derive(Deserialize)]
        struct InviteResp {
            invite_id: Uuid,
            invite_code: String,
        }
        #[derive(Deserialize)]
        struct CandidateLoginResp {
            bearer_token: String,
            invite: InviteWithWsResp,
        }
        #[derive(Deserialize)]
        struct InviteWithWsResp {
            workspace_id: Option<Uuid>,
        }

        let email = practice_candidate_email(learner_handle);
        let custom_instructions = if matches!(ai_mode, PracticeAiMode::WriteCode) {
            "Autonomous Write-Code practice mode enabled: locate defects efficiently, apply surgical edit_file patches, and run run_public_tests to verify."
                .to_string()
        } else if ai_rules_markdown.trim().is_empty() {
            "This is a self-serve OA practice session. Follow workspace policy strictly."
                .to_string()
        } else {
            format!(
                "Follow these challenge AI rules strictly:\n{}",
                ai_rules_markdown.trim()
            )
        };

        let ai_assistant_enabled = !matches!(ai_mode, PracticeAiMode::Disabled);
        let invite: InviteResp = self
            .post_json_with_recruiter(
                "/v1/invites",
                &serde_json::json!({
                    "assessment_id": assessment_id,
                    "assessment_version_id": version_id,
                    "candidate_email": email,
                    "candidate_name": learner_handle,
                    "duration_minutes": duration_minutes,
                    "monitoring_policy": {
                        "track_tab_switches": true,
                        "track_copy_paste": true,
                        "max_tab_switches": 25,
                        "ai_assistant_enabled": ai_assistant_enabled,
                        "ai_mode": ai_mode.as_str(),
                        "ai_behavior_profile": "helpful",
                        "ai_model": "gemini-3-flash-preview",
                        "ai_custom_instructions": custom_instructions,
                        "terminal_enabled": true,
                        "preview_enabled": true,
                        "require_honor_code": false,
                        "auto_lock_on_tab_limit": false,
                        "enforce_timer_expiry": false,
                    }
                }),
            )
            .await?;

        let login_resp = self
            .client
            .post(format!("{}/v1/candidate/login", self.base_url))
            .json(&serde_json::json!({
                "invite_code": invite.invite_code,
                "email": email,
            }))
            .send()
            .await
            .map_err(|e| PracticeServiceError::Upstream(format!("candidate login failed: {e}")))?;
        if !login_resp.status().is_success() {
            let status = login_resp.status();
            let txt = login_resp.text().await.unwrap_or_default();
            return Err(PracticeServiceError::Upstream(format!(
                "candidate login failed ({status}): {txt}"
            )));
        }
        let login: CandidateLoginResp = login_resp.json().await.map_err(|e| {
            PracticeServiceError::Upstream(format!("invalid candidate login json: {e}"))
        })?;
        let workspace_id = login.invite.workspace_id.ok_or_else(|| {
            PracticeServiceError::Upstream(
                "candidate login did not return workspace_id".to_string(),
            )
        })?;

        let start_idem = Uuid::now_v7().to_string();
        let start_resp = self
            .client
            .post(format!(
                "{}/v1/candidate/invites/{}/start",
                self.base_url, invite.invite_id
            ))
            .header("idempotency-key", &start_idem)
            .header("x-request-id", Uuid::now_v7().to_string())
            .bearer_auth(&login.bearer_token)
            .send()
            .await
            .map_err(|e| PracticeServiceError::Upstream(format!("start invite failed: {e}")))?;
        if !start_resp.status().is_success() {
            let status = start_resp.status();
            let txt = start_resp.text().await.unwrap_or_default();
            return Err(PracticeServiceError::Upstream(format!(
                "start invite failed ({status}): {txt}"
            )));
        }

        Ok(ProvisionedIdeSession {
            assessment_id,
            version_id,
            repo_digest: String::new(),
            invite_id: invite.invite_id,
            invite_code: invite.invite_code,
            workspace_id,
            candidate_bearer_token: login.bearer_token,
        })
    }

    async fn fetch_dossier_snapshot(
        &self,
        invite_id: Uuid,
    ) -> Result<UpstreamDossierSnapshot, PracticeServiceError> {
        self.check_breaker()?;
        let mut token = self.recruiter_token().await?;
        let url = format!("{}/v1/invites/{}/dossier", self.base_url, invite_id);
        let backoff_ms = [120u64, 320u64];
        let mut last_err = String::from("GET dossier failed");

        let mut resp_ok = None;
        for attempt in 0..=backoff_ms.len() {
            let req_id = Uuid::now_v7().to_string();
            let attempt_res = self
                .client
                .get(&url)
                .bearer_auth(&token)
                .header("x-request-id", &req_id)
                .send()
                .await;

            match attempt_res {
                Ok(mut resp) => {
                    if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
                        token = self.refresh_recruiter_token(Some(&token)).await?;
                        resp = self
                            .client
                            .get(&url)
                            .bearer_auth(&token)
                            .header("x-request-id", &req_id)
                            .send()
                            .await
                            .map_err(|e| {
                                self.breaker.record_failure(Utc::now());
                                PracticeServiceError::Upstream(format!(
                                    "GET dossier retry error: {e}"
                                ))
                            })?;
                    }
                    if resp.status().is_success() {
                        self.breaker.record_success();
                        resp_ok = Some(resp);
                        break;
                    }
                    let status = resp.status();
                    let code = status.as_u16();
                    let txt = resp.text().await.unwrap_or_default();
                    last_err = format!("GET dossier returned {status}: {txt}");
                    let retryable = code == 429 || status.is_server_error();
                    if retryable && attempt < backoff_ms.len() {
                        let jitter = (u64::from(invite_id.as_bytes()[0]) % 47) + 13;
                        tokio::time::sleep(Duration::from_millis(backoff_ms[attempt] + jitter))
                            .await;
                        continue;
                    }
                    if status.is_server_error() {
                        self.breaker.record_failure(Utc::now());
                    }
                    return Err(PracticeServiceError::Upstream(last_err));
                }
                Err(err) => {
                    last_err = format!("GET dossier error: {err}");
                    if attempt < backoff_ms.len() {
                        let jitter = (u64::from(invite_id.as_bytes()[0]) % 47) + 13;
                        tokio::time::sleep(Duration::from_millis(backoff_ms[attempt] + jitter))
                            .await;
                        continue;
                    }
                    self.breaker.record_failure(Utc::now());
                    return Err(PracticeServiceError::Upstream(last_err));
                }
            }
        }
        let resp = resp_ok.ok_or(PracticeServiceError::Upstream(last_err))?;

        let val: serde_json::Value = resp
            .json()
            .await
            .map_err(|e| PracticeServiceError::Upstream(format!("invalid dossier json: {e}")))?;

        let inv = val.get("invite").unwrap_or(&serde_json::Value::Null);
        let status_str = inv
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("ACTIVE");
        let status = AttemptStatus::parse_lossy(status_str);

        let started_at = inv
            .get("started_at")
            .and_then(|v| v.as_str())
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&chrono::Utc));
        let submitted_at = inv
            .get("submitted_at")
            .and_then(|v| v.as_str())
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&chrono::Utc));

        let submissions = val
            .get("submissions")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let latest_sub = submissions.first();

        let sub_passed = latest_sub.and_then(|s| s.get("passed_tests").and_then(|v| v.as_u64()));
        let sub_total = latest_sub.and_then(|s| s.get("total_tests").and_then(|v| v.as_u64()));
        let (passed_tests, total_tests) = match (sub_passed, sub_total) {
            (Some(p), Some(t)) if t > 0 => (p as u32, t as u32),
            _ => (
                inv.get("last_test_passed")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as u32,
                inv.get("last_test_total")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as u32,
            ),
        };
        let submission_summary = latest_sub
            .and_then(|s| s.get("candidate_visible_summary"))
            .and_then(|v| v.as_str())
            .map(str::to_string);

        let tab_switch_count = inv
            .get("tab_switch_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        let paste_event_count = inv
            .get("paste_event_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;

        let mut code_diffs = Vec::new();
        if let Some(files) = val
            .get("live_code_diff")
            .and_then(|d| d.get("modified_files").or_else(|| d.get("files")))
            .and_then(|f| f.as_array())
            .or_else(|| {
                latest_sub
                    .and_then(|s| s.get("code_diff_json"))
                    .and_then(|d| d.get("modified_files").or_else(|| d.get("files")))
                    .and_then(|f| f.as_array())
            })
        {
            for item in files {
                code_diffs.push(ModifiedFileDiffView {
                    relative_path: item
                        .get("relative_path")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    status: item
                        .get("status")
                        .and_then(|v| v.as_str())
                        .unwrap_or("modified")
                        .to_string(),
                    starter_content: item
                        .get("starter_content")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    current_content: item
                        .get("current_content")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                });
            }
        }

        let ai_logs = val
            .get("ai_logs")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let mut ai_transcript = Vec::with_capacity(ai_logs.len());
        for log in ai_logs {
            let raw_pj = log.get("proposed_edits_json");
            let edits_arr = raw_pj
                .and_then(|v| {
                    v.as_array()
                        .or_else(|| v.get("edits").and_then(|e| e.as_array()))
                })
                .cloned()
                .unwrap_or_default();
            let steps_arr = raw_pj
                .and_then(|v| v.get("agent_steps").and_then(|s| s.as_array()))
                .cloned()
                .unwrap_or_else(|| edits_arr.clone());
            let applied_edits_count = edits_arr
                .iter()
                .filter(|e| e.get("applied").and_then(|v| v.as_bool()).unwrap_or(false))
                .count() as u32;
            ai_transcript.push(AiTurnAuditView {
                audit_id: log
                    .get("audit_id")
                    .and_then(|v| v.as_str())
                    .and_then(|s| Uuid::parse_str(s).ok())
                    .unwrap_or_else(Uuid::new_v4),
                question: log
                    .get("question")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                answer: log
                    .get("answer")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                model: log
                    .get("model")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown")
                    .to_string(),
                total_tokens: log
                    .get("total_tokens")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as u32,
                applied_edits_count,
                tool_steps: steps_arr,
                created_at: log
                    .get("created_at")
                    .and_then(|v| v.as_str())
                    .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                    .map_or_else(chrono::Utc::now, |dt| dt.with_timezone(&chrono::Utc)),
            });
        }

        let raw_events = val
            .get("events")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let events = raw_events
            .into_iter()
            .map(|ev| MonitoringEventView {
                event_type: ev
                    .get("event_type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                detail: ev
                    .get("detail")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                created_at: ev
                    .get("created_at")
                    .and_then(|v| v.as_str())
                    .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                    .map_or_else(chrono::Utc::now, |dt| dt.with_timezone(&chrono::Utc)),
            })
            .collect();

        Ok(UpstreamDossierSnapshot {
            status,
            passed_tests,
            total_tests,
            started_at,
            submitted_at,
            tab_switch_count,
            paste_event_count,
            submission_summary,
            code_diffs,
            ai_transcript,
            events,
        })
    }

    async fn delete_invite(&self, invite_id: Uuid) -> Result<(), PracticeServiceError> {
        let mut token = self.recruiter_token().await?;
        let url = format!("{}/v1/invites/{invite_id}", self.base_url);
        let resp = self
            .client
            .delete(&url)
            .bearer_auth(&token)
            .send()
            .await
            .map_err(|e| PracticeServiceError::Upstream(format!("DELETE invite error: {e}")))?;

        let resp = if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
            token = self.refresh_recruiter_token(Some(&token)).await?;
            self.client
                .delete(&url)
                .bearer_auth(&token)
                .send()
                .await
                .map_err(|e| {
                    PracticeServiceError::Upstream(format!("DELETE invite retry error: {e}"))
                })?
        } else {
            resp
        };

        if resp.status().is_success()
            || resp.status() == reqwest::StatusCode::NOT_FOUND
            || resp.status() == reqwest::StatusCode::GONE
        {
            return Ok(());
        }
        let status = resp.status();
        let txt = resp.text().await.unwrap_or_default();
        Err(PracticeServiceError::Upstream(format!(
            "DELETE /v1/invites/{invite_id} returned {status}: {txt}"
        )))
    }
}

#[must_use]
pub fn practice_candidate_email(handle: &str) -> String {
    let cleaned: String = handle
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect();
    let local = if cleaned.is_empty() {
        "guest".to_string()
    } else {
        cleaned
    };
    format!("{local}@practice.local")
}
