use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    domain::{ChallengeDescriptor, PracticeAiCoachReview, PracticeAttempt},
    ports::{PostTestCoachPort, PracticeServiceError, UpstreamDossierSnapshot},
};

pub struct GeminiPostTestCoach {
    client: reqwest::Client,
    model: String,
}

impl GeminiPostTestCoach {
    #[must_use]
    pub fn from_env() -> Self {
        let model = read_env_or_dotenv("GEMINI_MODEL")
            .unwrap_or_else(|| "gemini-3-flash-preview".to_string());
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { client, model }
    }

    async fn call_gemini_json(
        &self,
        prompt: &str,
    ) -> Result<CoachLlmPayload, PracticeServiceError> {
        let keys = collect_gemini_keys();
        if keys.is_empty() {
            return Err(PracticeServiceError::Upstream(
                "no GEMINI_API_KEYS configured".to_string(),
            ));
        }

        let url = format!(
            "https://generativelanguage.googleapis.com/v1beta/models/{}:generateContent",
            self.model
        );

        let body = serde_json::json!({
            "contents": [{ "role": "user", "parts": [{ "text": prompt }] }],
            "generationConfig": {
                "temperature": 0.25,
                "responseMimeType": "application/json",
            }
        });

        let mut last_err = String::from("all Gemini keys failed");
        for key in keys {
            let resp = self
                .client
                .post(&url)
                .header("x-goog-api-key", &key)
                .json(&body)
                .send()
                .await;
            let resp = match resp {
                Ok(r) => r,
                Err(e) => {
                    last_err = format!("network error: {e}");
                    continue;
                }
            };
            if resp.status().as_u16() == 429 || resp.status().is_server_error() {
                last_err = format!("status {}", resp.status());
                continue;
            }
            if !resp.status().is_success() {
                let status = resp.status();
                let txt = resp.text().await.unwrap_or_default();
                last_err = format!("status {status}: {txt}");
                continue;
            }
            let raw: serde_json::Value = match resp.json().await {
                Ok(v) => v,
                Err(e) => {
                    last_err = format!("json error: {e}");
                    continue;
                }
            };
            let text = raw
                .pointer("/candidates/0/content/parts/0/text")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if let Some(parsed) = parse_coach_json(text) {
                return Ok(parsed);
            }
            last_err = "Gemini returned unparseable coach payload".to_string();
        }
        Err(PracticeServiceError::Upstream(last_err))
    }
}

#[async_trait]
impl PostTestCoachPort for GeminiPostTestCoach {
    async fn generate_review(
        &self,
        attempt: &PracticeAttempt,
        challenge: &ChallengeDescriptor,
        dossier: &UpstreamDossierSnapshot,
    ) -> Result<PracticeAiCoachReview, PracticeServiceError> {
        let diff_excerpt: String = dossier
            .code_diffs
            .iter()
            .take(5)
            .map(|d| {
                format!(
                    "--- {}\nStarter (trunc):\n{}\nCandidate Current (trunc):\n{}",
                    d.relative_path,
                    truncate_str(&d.starter_content, 800),
                    truncate_str(&d.current_content, 1000),
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n");

        let ai_excerpt: String = dossier
            .ai_transcript
            .iter()
            .take(8)
            .map(|t| {
                format!(
                    "Q: {}\nA: {}",
                    truncate_str(&t.question, 300),
                    truncate_str(&t.answer, 400)
                )
            })
            .collect::<Vec<_>>()
            .join("\n---\n");

        let prompt = format!(
            "You are a senior engineering mentor analyzing a completed OA debugging session.\n\
            Return ONLY JSON with keys:\n\
            {{\"verdict_summary\": string, \"strengths\": string[], \"mistakes\": string[], \"ai_coaching_feedback\": string, \"next_steps\": string[]}}\n\n\
            Challenge: {} ({})\n\
            Test score: {}/{}\n\
            AI Mode Used: {}, AI Turns: {}, Candidate Modified Files: {}\n\n\
            Official Reference Solution:\n{}\n\n\
            Candidate Code Changes:\n{}\n\n\
            Candidate AI Prompt History:\n{}",
            challenge.title,
            challenge.stack,
            attempt.passed_tests,
            attempt.total_tests,
            attempt.ai_mode,
            dossier.ai_transcript.len(),
            dossier.code_diffs.len(),
            truncate_str(&challenge.solution_markdown, 2500),
            if diff_excerpt.is_empty() {
                "No code edits recorded."
            } else {
                &diff_excerpt
            },
            if ai_excerpt.is_empty() {
                "No AI queries asked."
            } else {
                &ai_excerpt
            },
        );

        let payload = match self.call_gemini_json(&prompt).await {
            Ok(p) => p,
            Err(_) => build_deterministic_fallback(attempt, challenge, dossier),
        };

        Ok(PracticeAiCoachReview {
            review_id: Uuid::new_v4(),
            attempt_id: attempt.attempt_id,
            model: self.model.clone(),
            verdict_summary: payload.verdict_summary,
            strengths: payload.strengths,
            mistakes: payload.mistakes,
            ai_coaching_feedback: payload.ai_coaching_feedback,
            next_steps: payload.next_steps,
            created_at: Utc::now(),
        })
    }
}

#[derive(Deserialize)]
struct CoachLlmPayload {
    verdict_summary: String,
    #[serde(default)]
    strengths: Vec<String>,
    #[serde(default)]
    mistakes: Vec<String>,
    ai_coaching_feedback: String,
    #[serde(default)]
    next_steps: Vec<String>,
}

fn parse_coach_json(raw: &str) -> Option<CoachLlmPayload> {
    let trimmed = raw
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    serde_json::from_str::<CoachLlmPayload>(trimmed).ok()
}

fn build_deterministic_fallback(
    attempt: &PracticeAttempt,
    challenge: &ChallengeDescriptor,
    dossier: &UpstreamDossierSnapshot,
) -> CoachLlmPayload {
    let total = attempt.total_tests.max(1);
    let pct = (attempt.passed_tests * 100) / total;
    let verdict_summary = format!(
        "Scored {}/{} ({pct}%) on {} ({}). Modified {} file(s) across {} AI turn(s).",
        attempt.passed_tests,
        total,
        challenge.title,
        challenge.stack,
        dossier.code_diffs.len(),
        dossier.ai_transcript.len()
    );
    let strengths = if attempt.passed_tests == total {
        vec![
            "Passed the complete suite end-to-end.".to_string(),
            "Kept edits scoped cleanly inside application source files.".to_string(),
        ]
    } else if dossier.code_diffs.is_empty() {
        vec!["Inspected the challenge workspace cleanly.".to_string()]
    } else {
        vec![format!(
            "Targeted {} workspace file(s) for investigation.",
            dossier.code_diffs.len()
        )]
    };

    let mistakes = if attempt.passed_tests < total {
        vec![
            format!(
                "{} test(s) remained failing at submission — review the Official Solution diff below.",
                total.saturating_sub(attempt.passed_tests)
            ),
            "Run public tests incrementally after each root-cause fix before moving to the next symptom."
                .to_string(),
        ]
    } else {
        vec!["Compare your implementation against the official SOLUTION.md to verify edge-case idiomaticity."
            .to_string()]
    };

    let ai_coaching_feedback = if dossier.ai_transcript.is_empty() {
        "Solved independently without relying on the AI assistant (100% self-reliance).".to_string()
    } else {
        format!(
            "Used {} AI turn(s) ({} total tokens). Effective OA usage focuses prompts on reproducing specific test assertions rather than broad codebase rewrites.",
            dossier.ai_transcript.len(),
            attempt.ai_total_tokens
        )
    };

    let next_steps = vec![
        "Review each defect table row in the unlocked Official Solution panel.".to_string(),
        format!(
            "Retry {} under 'Read-Only' or 'Disabled' AI mode if below 100%.",
            challenge.slug
        ),
    ];

    CoachLlmPayload {
        verdict_summary,
        strengths,
        mistakes,
        ai_coaching_feedback,
        next_steps,
    }
}

fn truncate_str(s: &str, max_chars: usize) -> String {
    let mut out: String = s.chars().take(max_chars).collect();
    if s.chars().count() > max_chars {
        out.push_str("\n...[truncated]");
    }
    out
}

fn collect_gemini_keys() -> Vec<String> {
    let mut out = Vec::new();
    if let Some(multi) = read_env_or_dotenv("GEMINI_API_KEYS") {
        for part in multi.split(',') {
            let trimmed = part.trim();
            if !trimmed.is_empty() && !out.iter().any(|k| k == trimmed) {
                out.push(trimmed.to_string());
            }
        }
    }
    if let Some(single) = read_env_or_dotenv("GEMINI_API_KEY") {
        let trimmed = single.trim();
        if !trimmed.is_empty() && !out.iter().any(|k| k == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn read_env_or_dotenv(name: &str) -> Option<String> {
    if let Ok(val) = std::env::var(name)
        && !val.trim().is_empty()
    {
        return Some(val);
    }
    let raw = std::fs::read_to_string(".env").ok()?;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim() == name
        {
            let val = v.trim().trim_matches('"').trim_matches('\'');
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}
