-- One-time passkey grants (sc-299, ADR-124): an administrator lets a named
-- single-sign-on-only user add one passkey without "Sign In Again", for
-- identity providers that never send auth_time. Short-lived and single use;
-- only a session that began after the grant was issued can use it, and it
-- adds a passkey, nothing else (it signs nobody in).
CREATE TABLE passkey_grants (
    id          uuid PRIMARY KEY,
    user_id     uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    issued_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    expires_at  timestamptz NOT NULL,
    used_at     timestamptz,
    -- The passkey it added (the passkey may since have been removed).
    passkey_id  uuid,
    revoked_at  timestamptz,
    CHECK (expires_at > created_at)
);

CREATE INDEX passkey_grants_user ON passkey_grants (user_id, created_at DESC);

-- A passkey being added under a grant: finishing it uses the grant up.
ALTER TABLE webauthn_ceremonies
    ADD COLUMN passkey_grant_id uuid REFERENCES passkey_grants (id) ON DELETE CASCADE;
