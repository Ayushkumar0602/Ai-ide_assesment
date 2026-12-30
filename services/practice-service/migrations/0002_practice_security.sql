-- Redact any legacy plaintext bearer tokens, enforce uniqueness per invite, and add optimistic state versioning.

UPDATE practice_attempts
SET control_plane_bearer_token = NULL
WHERE control_plane_bearer_token IS NOT NULL;

ALTER TABLE practice_attempts
    ADD COLUMN IF NOT EXISTS state_version BIGINT NOT NULL DEFAULT 1;

CREATE UNIQUE INDEX IF NOT EXISTS uq_practice_attempts_invite_id
    ON practice_attempts (control_plane_invite_id);
