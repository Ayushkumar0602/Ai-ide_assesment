-- Ensure candidate invite submissions remain idempotent and unique per workspace under concurrent finalization.

ALTER TABLE candidate_invites
    ADD COLUMN IF NOT EXISTS state_version BIGINT NOT NULL DEFAULT 1;

DELETE FROM assessment_submissions a
USING assessment_submissions b
WHERE a.workspace_id = b.workspace_id
  AND (a.submitted_at < b.submitted_at OR (a.submitted_at = b.submitted_at AND a.ctid < b.ctid));

CREATE UNIQUE INDEX IF NOT EXISTS uq_assessment_submissions_workspace
    ON assessment_submissions (workspace_id);
