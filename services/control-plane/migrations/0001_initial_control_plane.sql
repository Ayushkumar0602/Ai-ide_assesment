-- Initial control-plane durable metadata schema (P3)
-- Enforces tenant scoping, immutable published versions, idempotency keys, and optimistic concurrency.

CREATE TABLE IF NOT EXISTS assessments (
    assessment_id UUID PRIMARY KEY,
    organization_id UUID NOT NULL,
    title TEXT NOT NULL,
    duration_minutes INTEGER NOT NULL CHECK (duration_minutes BETWEEN 5 AND 10080),
    latest_version_number INTEGER NULL,
    state TEXT NOT NULL,
    version BIGINT NOT NULL CHECK (version >= 1),
    created_at TIMESTAMPTZ NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_assessments_org ON assessments (organization_id, created_at DESC);

CREATE TABLE IF NOT EXISTS assessment_versions (
    assessment_version_id UUID PRIMARY KEY,
    assessment_id UUID NOT NULL REFERENCES assessments (assessment_id) ON DELETE RESTRICT,
    organization_id UUID NOT NULL,
    version_number INTEGER NOT NULL CHECK (version_number >= 1),
    state TEXT NOT NULL,
    state_version BIGINT NOT NULL CHECK (state_version >= 1),
    repository_digest TEXT NOT NULL,
    environment_definition JSONB NOT NULL,
    environment_image_digest TEXT NULL,
    immutable BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL,
    published_at TIMESTAMPTZ NULL,
    UNIQUE (assessment_id, version_number)
);

CREATE INDEX IF NOT EXISTS idx_assessment_versions_org ON assessment_versions (organization_id, assessment_id);

CREATE TABLE IF NOT EXISTS candidate_sessions (
    session_id UUID PRIMARY KEY,
    organization_id UUID NOT NULL,
    assessment_id UUID NOT NULL REFERENCES assessments (assessment_id) ON DELETE RESTRICT,
    assessment_version_id UUID NOT NULL REFERENCES assessment_versions (assessment_version_id) ON DELETE RESTRICT,
    candidate_id UUID NOT NULL,
    workspace_id UUID NULL,
    selected_runtime_profile TEXT NULL,
    state TEXT NOT NULL,
    state_version BIGINT NOT NULL CHECK (state_version >= 1),
    idempotency_key TEXT NOT NULL,
    started_at TIMESTAMPTZ NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    UNIQUE (organization_id, assessment_version_id, candidate_id, idempotency_key)
);

CREATE INDEX IF NOT EXISTS idx_candidate_sessions_org_candidate
    ON candidate_sessions (organization_id, candidate_id, assessment_id);

CREATE TABLE IF NOT EXISTS workspaces (
    workspace_id UUID PRIMARY KEY,
    organization_id UUID NOT NULL,
    assessment_id UUID NOT NULL REFERENCES assessments (assessment_id) ON DELETE RESTRICT,
    assessment_version_id UUID NOT NULL REFERENCES assessment_versions (assessment_version_id) ON DELETE RESTRICT,
    candidate_id UUID NOT NULL,
    session_id UUID NOT NULL REFERENCES candidate_sessions (session_id) ON DELETE RESTRICT,
    cell_id TEXT NOT NULL,
    state TEXT NOT NULL,
    state_version BIGINT NOT NULL CHECK (state_version >= 1),
    revision_high_water_mark BIGINT NOT NULL DEFAULT 0 CHECK (revision_high_water_mark >= 0),
    idempotency_key TEXT NOT NULL,
    last_checkpoint_at TIMESTAMPTZ NULL,
    created_at TIMESTAMPTZ NOT NULL,
    UNIQUE (organization_id, session_id, idempotency_key),
    UNIQUE (session_id)
);

CREATE INDEX IF NOT EXISTS idx_workspaces_org_cell_state
    ON workspaces (organization_id, cell_id, state);

CREATE TABLE IF NOT EXISTS outbox_events (
    event_id UUID PRIMARY KEY,
    aggregate_type TEXT NOT NULL,
    aggregate_id UUID NOT NULL,
    event_type TEXT NOT NULL,
    schema_version INTEGER NOT NULL DEFAULT 1,
    idempotency_key TEXT NOT NULL,
    payload JSONB NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT NOW(),
    published_at TIMESTAMPTZ NULL,
    UNIQUE (event_type, idempotency_key)
);

CREATE INDEX IF NOT EXISTS idx_outbox_unpublished
    ON outbox_events (created_at ASC)
    WHERE published_at IS NULL;
