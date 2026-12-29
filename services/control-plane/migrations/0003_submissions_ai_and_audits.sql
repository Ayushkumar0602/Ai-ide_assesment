-- Durable submission reports, hidden grading artifacts, starter-vs-candidate diffs, and AI audit transcripts.

CREATE TABLE IF NOT EXISTS assessment_submissions (
    submission_id UUID PRIMARY KEY,
    invite_id UUID NULL REFERENCES candidate_invites (invite_id) ON DELETE CASCADE,
    organization_id UUID NOT NULL,
    workspace_id UUID NOT NULL,
    session_id UUID NOT NULL,
    candidate_id UUID NOT NULL,
    content_digest TEXT NOT NULL,
    passed_tests INTEGER NOT NULL,
    total_tests INTEGER NOT NULL,
    duration_ms BIGINT NOT NULL,
    candidate_visible_summary TEXT NOT NULL,
    hidden_report_json JSONB NOT NULL,
    code_diff_json JSONB NOT NULL,
    submitted_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_assessment_submissions_invite_time
    ON assessment_submissions (invite_id, submitted_at DESC);

CREATE TABLE IF NOT EXISTS ai_audit_logs (
    audit_id UUID PRIMARY KEY,
    invite_id UUID NULL REFERENCES candidate_invites (invite_id) ON DELETE CASCADE,
    organization_id UUID NOT NULL,
    workspace_id UUID NOT NULL,
    candidate_id UUID NOT NULL,
    policy_mode TEXT NOT NULL,
    model TEXT NOT NULL,
    question TEXT NOT NULL,
    answer TEXT NOT NULL,
    proposed_edits_json JSONB NOT NULL,
    total_tokens INTEGER NOT NULL,
    created_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_ai_audit_logs_invite_time
    ON ai_audit_logs (invite_id, created_at DESC);
