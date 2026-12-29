-- Candidate invitations, proctoring/monitoring policies, audit events, and session reset support.

CREATE TABLE IF NOT EXISTS candidate_invites (
    invite_id UUID PRIMARY KEY,
    invite_code TEXT NOT NULL UNIQUE,
    organization_id UUID NOT NULL,
    assessment_id UUID NOT NULL REFERENCES assessments (assessment_id) ON DELETE CASCADE,
    assessment_version_id UUID NOT NULL REFERENCES assessment_versions (assessment_version_id) ON DELETE CASCADE,
    assessment_title TEXT NOT NULL,
    duration_minutes INTEGER NOT NULL,
    candidate_id UUID NOT NULL,
    candidate_email TEXT NOT NULL,
    candidate_name TEXT NOT NULL,
    status TEXT NOT NULL,
    session_id UUID NULL,
    workspace_id UUID NULL,
    monitoring_policy JSONB NOT NULL,
    tab_switch_count INTEGER NOT NULL DEFAULT 0,
    paste_event_count INTEGER NOT NULL DEFAULT 0,
    reset_count INTEGER NOT NULL DEFAULT 0,
    last_test_passed INTEGER NOT NULL DEFAULT 0,
    last_test_total INTEGER NOT NULL DEFAULT 0,
    submission_score TEXT NULL,
    last_heartbeat_at TIMESTAMPTZ NULL,
    started_at TIMESTAMPTZ NULL,
    submitted_at TIMESTAMPTZ NULL,
    created_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_candidate_invites_org_created
    ON candidate_invites (organization_id, created_at DESC);

CREATE INDEX IF NOT EXISTS idx_candidate_invites_email_code
    ON candidate_invites (candidate_email, invite_code);

CREATE TABLE IF NOT EXISTS monitoring_events (
    event_id UUID PRIMARY KEY,
    invite_id UUID NOT NULL REFERENCES candidate_invites (invite_id) ON DELETE CASCADE,
    organization_id UUID NOT NULL,
    workspace_id UUID NULL,
    event_type TEXT NOT NULL,
    detail TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_monitoring_events_invite_created
    ON monitoring_events (invite_id, created_at DESC);
