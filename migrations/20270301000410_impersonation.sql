-- Impersonation (sc-318, ADR-144): an administrator acts as a staff member,
-- or opens the client portal as one of a client's contacts, to see what
-- they see. Each one needs the administrator's passkey and a reason, is
-- short-lived, and is bound to the administrator's own session: when that
-- session ends, so does the impersonation.
CREATE TABLE impersonations (
    id                        uuid PRIMARY KEY,
    admin_user_id             uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    admin_session_id          uuid NOT NULL REFERENCES sessions (id) ON DELETE CASCADE,
    -- Exactly one of these: a staff member, or a portal account.
    target_user_id            uuid REFERENCES users (id) ON DELETE CASCADE,
    target_portal_account_id  uuid REFERENCES portal_accounts (id) ON DELETE CASCADE,
    -- The portal account's company (portal impersonations).
    org_id                    uuid REFERENCES organizations (id) ON DELETE CASCADE,
    reason                    text NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 500),
    -- Staff: the hash of the impersonation cookie's token, which works only
    -- beside the administrator's session cookie. Portal: the hash of the
    -- one-time link that opens the portal session.
    token_hash                bytea NOT NULL UNIQUE,
    -- Portal: until when the link works, and when it was used.
    link_expires_at           timestamptz,
    link_used_at              timestamptz,
    started_at                timestamptz NOT NULL DEFAULT now(),
    expires_at                timestamptz NOT NULL,
    ended_at                  timestamptz,
    -- `ended` (by the administrator), `signed_out`, `expired`.
    end_reason                text,
    CHECK ((target_user_id IS NULL) <> (target_portal_account_id IS NULL)),
    CHECK (target_user_id IS DISTINCT FROM admin_user_id),
    CHECK (expires_at > started_at)
);

CREATE INDEX impersonations_admin ON impersonations (admin_user_id, started_at DESC);
CREATE INDEX impersonations_target_user ON impersonations (target_user_id, started_at DESC)
    WHERE target_user_id IS NOT NULL;
CREATE INDEX impersonations_target_portal ON impersonations (target_portal_account_id, started_at DESC)
    WHERE target_portal_account_id IS NOT NULL;

-- A portal session opened by an impersonation.
ALTER TABLE portal_sessions
    ADD COLUMN impersonation_id uuid REFERENCES impersonations (id) ON DELETE CASCADE;

-- The administrator's passkey check before impersonating: a ceremony that
-- proves who they are without signing anyone in.
ALTER TYPE webauthn_ceremony_kind ADD VALUE IF NOT EXISTS 'verify';
