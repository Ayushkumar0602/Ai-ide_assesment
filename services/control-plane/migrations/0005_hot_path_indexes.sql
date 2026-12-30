-- Index candidate_invites hot lookup paths and materialize deadline timestamps for sargable expiry sweeps.

ALTER TABLE candidate_invites
    ADD COLUMN IF NOT EXISTS expires_at TIMESTAMPTZ NULL;

UPDATE candidate_invites
SET expires_at = started_at + make_interval(mins => duration_minutes)
WHERE started_at IS NOT NULL
  AND expires_at IS NULL;

CREATE INDEX IF NOT EXISTS idx_candidate_invites_workspace_id
    ON candidate_invites (workspace_id)
    WHERE workspace_id IS NOT NULL;

CREATE INDEX IF NOT EXISTS idx_candidate_invites_active_expiry
    ON candidate_invites (expires_at)
    WHERE status NOT IN ('SUBMITTED', 'LOCKED')
      AND expires_at IS NOT NULL;
