-- Portal accounts must use a second factor after a password or link
-- sign-in (ADR-124): an authenticator app or, now, a passkey.

CREATE TABLE portal_passkeys (
    id             uuid PRIMARY KEY,
    account_id     uuid NOT NULL REFERENCES portal_accounts (id) ON DELETE CASCADE,
    credential_id  bytea NOT NULL UNIQUE,
    name           text NOT NULL,
    -- webauthn-rs's Passkey (public key, counter, backup state).
    passkey        jsonb NOT NULL,
    created_at     timestamptz NOT NULL DEFAULT now(),
    last_used_at   timestamptz
);
CREATE INDEX portal_passkeys_account ON portal_passkeys (account_id);

-- Server-side state of a WebAuthn ceremony, used once before it expires.
CREATE TABLE portal_webauthn_ceremonies (
    id            uuid PRIMARY KEY,
    account_id    uuid NOT NULL REFERENCES portal_accounts (id) ON DELETE CASCADE,
    -- Set when answering a sign-in's challenge; null when adding a passkey.
    challenge_id  uuid REFERENCES portal_mfa_challenges (id) ON DELETE CASCADE,
    state         jsonb NOT NULL,
    expires_at    timestamptz NOT NULL
);
CREATE INDEX portal_webauthn_ceremonies_expires ON portal_webauthn_ceremonies (expires_at);

-- Always required now: the per-company setting goes.
DELETE FROM org_settings WHERE key = 'portal.require_mfa';
