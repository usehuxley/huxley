-- An optional account just for marketing email (sc-337), so bulk sends
-- don't affect the system mailer's reputation. Kept like system_email
-- (ADR-121): SMTP or Microsoft Graph, one row, the password or client
-- secret sealed with the root organization's data key (purpose
-- "marketing_mailer"). Without a row, marketing email goes through the
-- system mailer.

CREATE TABLE marketing_mailer (
    id             boolean PRIMARY KEY DEFAULT true CHECK (id),
    transport      text NOT NULL CHECK (transport IN ('smtp', 'graph')),
    -- `Name <address>` or a bare address; the marketing sender's From,
    -- when one is set, goes out in its place.
    from_address   text NOT NULL,
    settings       jsonb NOT NULL DEFAULT '{}',
    secret_org_id  uuid REFERENCES organizations (id) ON DELETE RESTRICT,
    secret_id      uuid,
    secret_sealed  bytea,
    updated_by     uuid REFERENCES users (id) ON DELETE SET NULL,
    updated_at     timestamptz NOT NULL DEFAULT now(),
    CHECK ((secret_sealed IS NULL) = (secret_id IS NULL)),
    CHECK ((secret_sealed IS NULL) OR (secret_org_id IS NOT NULL))
);

ALTER TABLE marketing_mailer ENABLE ROW LEVEL SECURITY;
CREATE POLICY marketing_mailer_system ON marketing_mailer FOR ALL TO huxley_app
    USING (current_setting('huxley.org_scope', true) = '*')
    WITH CHECK (current_setting('huxley.org_scope', true) = '*');
