-- Portal email preferences (ADR-135 addendum, sc-166): client contacts can
-- turn off kinds of portal email (announcements first), from their profile
-- or from a manage link in the email itself, without signing in.
--
-- Row-level security follows the portal account: a row is visible where
-- its account is.

CREATE TABLE portal_email_preferences (
    account_id  uuid NOT NULL REFERENCES portal_accounts (id) ON DELETE CASCADE,
    -- A kind registered in huxley-notify (portal_email::KINDS).
    kind        text NOT NULL CHECK (kind ~ '^[a-z][a-z_.]{0,62}$'),
    email       boolean NOT NULL,
    updated_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (account_id, kind)
);

ALTER TABLE portal_email_preferences ENABLE ROW LEVEL SECURITY;
CREATE POLICY portal_email_preferences_all ON portal_email_preferences FOR ALL TO huxley_app
    USING (EXISTS (SELECT 1 FROM portal_accounts a WHERE a.id = account_id))
    WITH CHECK (EXISTS (SELECT 1 FROM portal_accounts a WHERE a.id = account_id));

-- Manage/unsubscribe links: one per email sent, for that account and that
-- kind only. Only the SHA-256 of the token is kept; it lapses after a
-- while, and goes with the account.
CREATE TABLE portal_email_links (
    token_hash  bytea PRIMARY KEY,
    account_id  uuid NOT NULL REFERENCES portal_accounts (id) ON DELETE CASCADE,
    kind        text NOT NULL CHECK (kind ~ '^[a-z][a-z_.]{0,62}$'),
    created_at  timestamptz NOT NULL DEFAULT now(),
    expires_at  timestamptz NOT NULL
);
CREATE INDEX portal_email_links_account ON portal_email_links (account_id);
CREATE INDEX portal_email_links_expiry ON portal_email_links (expires_at);

ALTER TABLE portal_email_links ENABLE ROW LEVEL SECURITY;
CREATE POLICY portal_email_links_all ON portal_email_links FOR ALL TO huxley_app
    USING (EXISTS (SELECT 1 FROM portal_accounts a WHERE a.id = account_id))
    WITH CHECK (EXISTS (SELECT 1 FROM portal_accounts a WHERE a.id = account_id));
