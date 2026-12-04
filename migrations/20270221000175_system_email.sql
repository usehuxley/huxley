-- How the instance sends its own email (ADR-121): SMTP or Microsoft Graph,
-- set up in the first-run wizard or Settings rather than the server's
-- environment. One row. The password or client secret is sealed like an
-- integration connection's secrets (huxley-crypto, the root organization's
-- data key, bound to secret_id and the purpose "system_email").

CREATE TABLE system_email (
    id             boolean PRIMARY KEY DEFAULT true CHECK (id),
    transport      text NOT NULL CHECK (transport IN ('smtp', 'graph')),
    -- `Name <address>` or a bare address.
    from_address   text NOT NULL,
    -- smtp: host, port, security, username. graph: tenantId, clientId,
    -- and optionally url and loginUrl (other Microsoft clouds).
    settings       jsonb NOT NULL DEFAULT '{}',
    secret_org_id  uuid REFERENCES organizations (id) ON DELETE RESTRICT,
    secret_id      uuid,
    secret_sealed  bytea,
    updated_by     uuid REFERENCES users (id) ON DELETE SET NULL,
    updated_at     timestamptz NOT NULL DEFAULT now(),
    CHECK ((secret_sealed IS NULL) = (secret_id IS NULL)),
    CHECK ((secret_sealed IS NULL) OR (secret_org_id IS NOT NULL))
);

ALTER TABLE system_email ENABLE ROW LEVEL SECURITY;
CREATE POLICY system_email_system ON system_email FOR ALL TO huxley_app
    USING (current_setting('huxley.org_scope', true) = '*')
    WITH CHECK (current_setting('huxley.org_scope', true) = '*');
