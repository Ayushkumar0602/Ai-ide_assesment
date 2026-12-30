use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum PracticeDomainError {
    #[error("challenge '{0}' not found")]
    ChallengeNotFound(String),
    #[error("practice attempt '{0}' not found")]
    AttemptNotFound(Uuid),
    #[error("invalid learner handle or request: {0}")]
    Validation(String),
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error("solution and post-test debrief unlock only after submission")]
    SolutionLockedUntilSubmitted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PracticeAiMode {
    Disabled,
    ReadOnly,
    WriteCode,
}

impl PracticeAiMode {
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::ReadOnly => "read_only",
            Self::WriteCode => "write_code",
        }
    }

    #[must_use]
    pub fn parse_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "disabled" | "none" | "no_ai" => Self::Disabled,
            "write_code" | "write-code" | "agent" => Self::WriteCode,
            _ => Self::ReadOnly,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AttemptStatus {
    Active,
    Submitted,
    Locked,
}

impl AttemptStatus {
    #[must_use]
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Submitted => "SUBMITTED",
            Self::Locked => "LOCKED",
        }
    }

    #[must_use]
    pub fn parse_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_uppercase().as_str() {
            "SUBMITTED" => Self::Submitted,
            "LOCKED" => Self::Locked,
            _ => Self::Active,
        }
    }

    #[must_use]
    pub fn is_completed(&self) -> bool {
        matches!(self, Self::Submitted | Self::Locked)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChallengeDescriptor {
    pub slug: String,
    pub title: String,
    pub domain_summary: String,
    pub stack: String,
    pub test_count: u32,
    pub duration_minutes: u32,
    pub source_repo: String,
    pub readme_markdown: String,
    pub ai_rules_markdown: String,
    #[serde(skip_serializing)]
    pub solution_markdown: String,
    pub control_plane_assessment_id: Option<Uuid>,
    pub control_plane_version_id: Option<Uuid>,
    pub repo_digest: String,
    pub synced_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PracticeChallengeCatalogItem {
    pub slug: String,
    pub title: String,
    pub domain_summary: String,
    pub stack: String,
    pub category: String,
    pub difficulty: String,
    pub preview_supported: bool,
    pub has_hidden_tests: bool,
    pub hidden_test_count: u32,
    pub source_collection: String,
    pub solve_guidance: String,
    pub test_count: u32,
    pub duration_minutes: u32,
    pub published_ready: bool,
    pub attempts_count: u32,
    pub best_score_pct: Option<u32>,
    pub latest_status: Option<String>,
}

pub struct ChallengeClassification {
    pub category: String,
    pub difficulty: String,
    pub preview_supported: bool,
    pub has_hidden_tests: bool,
    pub hidden_test_count: u32,
    pub source_collection: String,
    pub solve_guidance: String,
}

#[must_use]
pub fn classify_challenge(c: &ChallengeDescriptor) -> ChallengeClassification {
    let readme_lower = c.readme_markdown.to_ascii_lowercase();
    let hidden_count = parse_hidden_count_marker(&c.readme_markdown)
        .unwrap_or_else(|| if c.slug.starts_with("mock-") { 4 } else { 0 });
    let has_hidden = hidden_count > 0 || readme_lower.contains("hidden test");

    if c.slug.starts_with("python-bugbash-") {
        let diff = if readme_lower.contains("**difficulty:** easy") {
            "Easy"
        } else if readme_lower.contains("**difficulty:** hard") {
            "Hard"
        } else {
            "Medium"
        };
        return ChallengeClassification {
            category: "Python Bug-Bash + Hidden Grading".to_string(),
            difficulty: diff.to_string(),
            preview_supported: false,
            has_hidden_tests: true,
            hidden_test_count: hidden_count.max(2),
            source_collection: "Bug-Bash Exercises (technoadnan)".to_string(),
            solve_guidance: format!(
                "Pure Python + pytest ({} public + {} hidden on Submit). No Live Preview needed.",
                c.test_count,
                hidden_count.max(2)
            ),
        };
    }

    if c.slug.starts_with("python-prolly-") {
        let preview = readme_lower.contains("live http flask api preview supported");
        let diff = if c.duration_minutes >= 60 {
            "Hard"
        } else {
            "Medium"
        };
        return ChallengeClassification {
            category: if preview {
                "Web Apps & APIs (Live Preview)".to_string()
            } else {
                "Systems, Concurrency & State".to_string()
            },
            difficulty: diff.to_string(),
            preview_supported: preview,
            has_hidden_tests: false,
            hidden_test_count: 0,
            source_collection: "Illegal Prolly (LeetCode Projects)".to_string(),
            solve_guidance: if preview {
                "Flask REST API with Live Preview + pytest suite (API & persistence bugs)."
                    .to_string()
            } else {
                "Pure Python systems/concurrency debugging (rate limiter, memory budget, security). No preview needed."
                    .to_string()
            },
        };
    }

    if c.slug == "node-taskflow-mongo" {
        return ChallengeClassification {
            category: "Web Apps & APIs (Live Preview)".to_string(),
            difficulty: "Medium".to_string(),
            preview_supported: true,
            has_hidden_tests: false,
            hidden_test_count: 0,
            source_collection: "TaskFlow (Node + MongoDB)".to_string(),
            solve_guidance:
                "Node.js + Express + MongoMemoryServer (`jest`) with `/api/health` Live Preview."
                    .to_string(),
        };
    }

    if c.slug == "python-bananagram-pricing" {
        return ChallengeClassification {
            category: "Systems, Concurrency & State".to_string(),
            difficulty: "Medium".to_string(),
            preview_supported: false,
            has_hidden_tests: false,
            hidden_test_count: 0,
            source_collection: "Bananagram Pricing (FastAPI)".to_string(),
            solve_guidance:
                "FastAPI + SQLAlchemy pricing service bug (`pytest` unit suite, no Live Preview)."
                    .to_string(),
        };
    }

    if c.slug.starts_with("django-") {
        return ChallengeClassification {
            category: "Web Apps & APIs (Live Preview)".to_string(),
            difficulty: "Medium".to_string(),
            preview_supported: true,
            has_hidden_tests: false,
            hidden_test_count: 0,
            source_collection: "AI Interview (Django DRF)".to_string(),
            solve_guidance:
                "Full Django REST backend (`manage.py runserver`) with Live Preview + pytest."
                    .to_string(),
        };
    }

    if c.slug.starts_with("java-") {
        let preview = c.stack.to_ascii_lowercase().contains("spring");
        let diff = if c.slug.contains("03-") || c.duration_minutes >= 60 {
            "Hard"
        } else {
            "Medium"
        };
        return ChallengeClassification {
            category: if preview {
                "Web Apps & APIs (Live Preview)".to_string()
            } else {
                "Core Java OOP & C++".to_string()
            },
            difficulty: diff.to_string(),
            preview_supported: preview,
            has_hidden_tests: false,
            hidden_test_count: 0,
            source_collection: "Interview Prep (Java / Spring)".to_string(),
            solve_guidance: if preview {
                "Spring Boot REST API with Live Preview + Maven JUnit suite.".to_string()
            } else {
                "Core Java 21 OOP & design drills (Maven JUnit, no Live Preview).".to_string()
            },
        };
    }

    let is_cpp = c.stack.eq_ignore_ascii_case("C++");
    let preview = !is_cpp && c.stack.to_ascii_lowercase().contains("node");
    ChallengeClassification {
        category: if preview {
            "Web Apps & APIs (Live Preview)".to_string()
        } else {
            "Core Java OOP & C++".to_string()
        },
        difficulty: if c.duration_minutes >= 60 {
            "Hard"
        } else {
            "Medium"
        }
        .to_string(),
        preview_supported: preview,
        has_hidden_tests: has_hidden,
        hidden_test_count: hidden_count,
        source_collection: "OA Full-Stack Mocks (Anirudh)".to_string(),
        solve_guidance: if preview {
            "Multi-layer Express/UI/DB assessment with Live Preview + hidden grading.".to_string()
        } else {
            "Low-level C++ concurrency & systems mock (`test.sh` runner, no preview).".to_string()
        },
    }
}

fn parse_hidden_count_marker(readme: &str) -> Option<u32> {
    for line in readme.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(idx) = lower.find("hidden tests:") {
            let tail = &lower[idx + "hidden tests:".len()..];
            for tok in tail.split_whitespace() {
                let digits = tok.trim_matches(|c: char| !c.is_ascii_digit());
                if !digits.is_empty()
                    && let Ok(n) = digits.parse::<u32>()
                {
                    return Some(n);
                }
            }
        }
    }
    None
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PracticeAttempt {
    pub attempt_id: Uuid,
    pub challenge_slug: String,
    pub learner_handle: String,
    pub ai_mode: String,
    pub status: AttemptStatus,
    pub control_plane_invite_id: Uuid,
    pub control_plane_invite_code: String,
    pub control_plane_workspace_id: Option<Uuid>,
    #[serde(skip_serializing)]
    pub control_plane_bearer_token: Option<String>,
    pub passed_tests: u32,
    pub total_tests: u32,
    pub duration_seconds: Option<u32>,
    pub ai_turns_count: u32,
    pub ai_total_tokens: u32,
    pub ai_edits_count: u32,
    pub candidate_modified_files: u32,
    pub tab_switch_count: u32,
    pub paste_event_count: u32,
    pub started_at: DateTime<Utc>,
    pub submitted_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModifiedFileDiffView {
    pub relative_path: String,
    pub status: String,
    pub starter_content: String,
    pub current_content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiTurnAuditView {
    pub audit_id: Uuid,
    pub question: String,
    pub answer: String,
    pub model: String,
    pub total_tokens: u32,
    pub applied_edits_count: u32,
    pub tool_steps: Vec<serde_json::Value>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitoringEventView {
    pub event_type: String,
    pub detail: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PracticeAiCoachReview {
    pub review_id: Uuid,
    pub attempt_id: Uuid,
    pub model: String,
    pub verdict_summary: String,
    pub strengths: Vec<String>,
    pub mistakes: Vec<String>,
    pub ai_coaching_feedback: String,
    pub next_steps: Vec<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttemptMetricsBreakdown {
    pub score_pct: u32,
    pub time_used_seconds: u32,
    pub time_budget_seconds: u32,
    pub pace_per_test_seconds: u32,
    pub ai_turns_count: u32,
    pub ai_total_tokens: u32,
    pub ai_applied_edits_count: u32,
    pub ai_self_reliance_pct: u32,
    pub modified_files_count: u32,
    pub tab_switch_count: u32,
    pub paste_event_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttemptAnalysisReport {
    pub attempt: PracticeAttempt,
    pub challenge: ChallengeDescriptor,
    pub metrics: AttemptMetricsBreakdown,
    pub submission_summary: Option<String>,
    pub code_diffs: Vec<ModifiedFileDiffView>,
    pub ai_transcript: Vec<AiTurnAuditView>,
    pub events: Vec<MonitoringEventView>,
    pub solution_unlocked: bool,
    pub official_solution_markdown: Option<String>,
    pub ai_coach_review: Option<PracticeAiCoachReview>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StackMasteryStat {
    pub stack: String,
    pub attempts: u32,
    pub completed: u32,
    pub avg_score_pct: u32,
    pub best_score_pct: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LearnerAnalyticsSummary {
    pub learner_handle: String,
    pub total_attempts: u32,
    pub completed_attempts: u32,
    pub average_score_pct: u32,
    pub average_self_reliance_pct: u32,
    pub total_ai_tokens: u64,
    pub average_duration_seconds: u32,
    pub stack_mastery: Vec<StackMasteryStat>,
    pub recent_attempts: Vec<PracticeAttempt>,
}

#[must_use]
pub fn compute_ai_self_reliance_pct(
    ai_turns: u32,
    ai_applied_edits: u32,
    modified_files: u32,
) -> u32 {
    if modified_files == 0 && ai_turns == 0 {
        return 100;
    }
    let edit_penalty = ai_applied_edits.saturating_mul(18).min(60);
    let turn_penalty = ai_turns.saturating_mul(4).min(30);
    100u32
        .saturating_sub(edit_penalty)
        .saturating_sub(turn_penalty)
}

#[must_use]
pub fn compute_attempt_metrics(
    attempt: &PracticeAttempt,
    challenge: &ChallengeDescriptor,
) -> AttemptMetricsBreakdown {
    let total = attempt.total_tests.max(challenge.test_count).max(1);
    let score_pct = ((u64::from(attempt.passed_tests) * 100) / u64::from(total)).min(100) as u32;
    let time_used = attempt.duration_seconds.unwrap_or_else(|| {
        let elapsed = Utc::now()
            .signed_duration_since(attempt.started_at)
            .num_seconds();
        u32::try_from(elapsed.max(0)).unwrap_or(0)
    });
    let budget = challenge.duration_minutes.saturating_mul(60);
    let pace = time_used / total;
    let reliance = compute_ai_self_reliance_pct(
        attempt.ai_turns_count,
        attempt.ai_edits_count,
        attempt.candidate_modified_files,
    );

    AttemptMetricsBreakdown {
        score_pct,
        time_used_seconds: time_used,
        time_budget_seconds: budget,
        pace_per_test_seconds: pace,
        ai_turns_count: attempt.ai_turns_count,
        ai_total_tokens: attempt.ai_total_tokens,
        ai_applied_edits_count: attempt.ai_edits_count,
        ai_self_reliance_pct: reliance,
        modified_files_count: attempt.candidate_modified_files,
        tab_switch_count: attempt.tab_switch_count,
        paste_event_count: attempt.paste_event_count,
    }
}

#[must_use]
pub fn build_learner_summary(
    learner_handle: &str,
    attempts: &[PracticeAttempt],
    challenges: &[ChallengeDescriptor],
) -> LearnerAnalyticsSummary {
    let completed: Vec<&PracticeAttempt> = attempts
        .iter()
        .filter(|a| a.status.is_completed())
        .collect();
    let total_attempts = u32::try_from(attempts.len()).unwrap_or(0);
    let completed_attempts = u32::try_from(completed.len()).unwrap_or(0);

    let score_sum: u64 = completed
        .iter()
        .map(|a| {
            let denom = u64::from(a.total_tests.max(1));
            (u64::from(a.passed_tests) * 100) / denom
        })
        .sum();
    let average_score_pct = if completed.is_empty() {
        0
    } else {
        (score_sum / completed.len() as u64).min(100) as u32
    };

    let reliance_sum: u64 = attempts
        .iter()
        .map(|a| {
            u64::from(compute_ai_self_reliance_pct(
                a.ai_turns_count,
                a.ai_edits_count,
                a.candidate_modified_files,
            ))
        })
        .sum();
    let average_self_reliance_pct = if attempts.is_empty() {
        100
    } else {
        (reliance_sum / attempts.len() as u64) as u32
    };

    let total_ai_tokens: u64 = attempts.iter().map(|a| u64::from(a.ai_total_tokens)).sum();
    let dur_sum: u64 = completed
        .iter()
        .filter_map(|a| a.duration_seconds.map(u64::from))
        .sum();
    let dur_cnt = completed
        .iter()
        .filter(|a| a.duration_seconds.is_some())
        .count() as u64;
    let average_duration_seconds = dur_sum.checked_div(dur_cnt).unwrap_or(0) as u32;

    let mut stack_names = vec!["Django", "C++", "Node.js", "Spring Boot"];
    for c in challenges {
        if !stack_names.iter().any(|s| *s == c.stack) {
            stack_names.push(&c.stack);
        }
    }

    let stack_mastery = stack_names
        .into_iter()
        .map(|stack_name| {
            let matching_slugs: Vec<&str> = challenges
                .iter()
                .filter(|c| c.stack == stack_name)
                .map(|c| c.slug.as_str())
                .collect();
            let matching: Vec<&PracticeAttempt> = attempts
                .iter()
                .filter(|a| matching_slugs.contains(&a.challenge_slug.as_str()))
                .collect();
            let comp: Vec<&PracticeAttempt> = matching
                .iter()
                .copied()
                .filter(|a| a.status.is_completed())
                .collect();
            let mut best = 0u32;
            let mut sum = 0u64;
            for a in &comp {
                let pct = ((u64::from(a.passed_tests) * 100) / u64::from(a.total_tests.max(1)))
                    .min(100) as u32;
                best = best.max(pct);
                sum += u64::from(pct);
            }
            let avg = if comp.is_empty() {
                0
            } else {
                (sum / comp.len() as u64) as u32
            };
            StackMasteryStat {
                stack: stack_name.to_string(),
                attempts: u32::try_from(matching.len()).unwrap_or(0),
                completed: u32::try_from(comp.len()).unwrap_or(0),
                avg_score_pct: avg,
                best_score_pct: best,
            }
        })
        .collect();

    LearnerAnalyticsSummary {
        learner_handle: learner_handle.to_string(),
        total_attempts,
        completed_attempts,
        average_score_pct,
        average_self_reliance_pct,
        total_ai_tokens,
        average_duration_seconds,
        stack_mastery,
        recent_attempts: attempts.iter().take(12).cloned().collect(),
    }
}
