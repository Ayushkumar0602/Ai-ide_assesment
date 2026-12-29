-- Independent schema tables for Self-Serve OA Practice & Post-Test Analysis Service.
-- Decoupled from recruiter assessment tables; interacts with Control Plane via HTTP contracts.

CREATE TABLE IF NOT EXISTS practice_challenges (
    slug TEXT PRIMARY KEY,
    title TEXT NOT NULL,
    domain_summary TEXT NOT NULL,
    stack TEXT NOT NULL,
    test_count INTEGER NOT NULL DEFAULT 6,
    duration_minutes INTEGER NOT NULL DEFAULT 60,
    source_repo TEXT NOT NULL,
    readme_markdown TEXT NOT NULL,
    ai_rules_markdown TEXT NOT NULL,
    solution_markdown TEXT NOT NULL DEFAULT '',
    control_plane_assessment_id UUID NULL,
    control_plane_version_id UUID NULL,
    repo_digest TEXT NOT NULL DEFAULT '',
    synced_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS practice_attempts (
    attempt_id UUID PRIMARY KEY,
    challenge_slug TEXT NOT NULL REFERENCES practice_challenges (slug) ON DELETE CASCADE,
    learner_handle TEXT NOT NULL,
    ai_mode TEXT NOT NULL,
    status TEXT NOT NULL,
    control_plane_invite_id UUID NOT NULL,
    control_plane_invite_code TEXT NOT NULL,
    control_plane_workspace_id UUID NULL,
    control_plane_bearer_token TEXT NULL,
    passed_tests INTEGER NOT NULL DEFAULT 0,
    total_tests INTEGER NOT NULL DEFAULT 0,
    duration_seconds INTEGER NULL,
    ai_turns_count INTEGER NOT NULL DEFAULT 0,
    ai_total_tokens INTEGER NOT NULL DEFAULT 0,
    ai_edits_count INTEGER NOT NULL DEFAULT 0,
    candidate_modified_files INTEGER NOT NULL DEFAULT 0,
    tab_switch_count INTEGER NOT NULL DEFAULT 0,
    paste_event_count INTEGER NOT NULL DEFAULT 0,
    started_at TIMESTAMPTZ NOT NULL,
    submitted_at TIMESTAMPTZ NULL
);

CREATE INDEX IF NOT EXISTS idx_practice_attempts_learner
    ON practice_attempts (learner_handle, started_at DESC);

CREATE INDEX IF NOT EXISTS idx_practice_attempts_challenge
    ON practice_attempts (challenge_slug, started_at DESC);

CREATE TABLE IF NOT EXISTS practice_ai_reviews (
    review_id UUID PRIMARY KEY,
    attempt_id UUID NOT NULL UNIQUE REFERENCES practice_attempts (attempt_id) ON DELETE CASCADE,
    model TEXT NOT NULL,
    verdict_summary TEXT NOT NULL,
    strengths_json JSONB NOT NULL,
    mistakes_json JSONB NOT NULL,
    ai_coaching_feedback TEXT NOT NULL,
    next_steps_json JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL
);
