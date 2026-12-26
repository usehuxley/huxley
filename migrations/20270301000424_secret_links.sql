-- Secret links (sc-319, ADR-148): one-time links for sending a password
-- or a small file to someone, like Password Pusher.
--
-- The payload arrives already encrypted by the browser (AES-256-GCM, the
-- key only in the link's #fragment, which never reaches the server); it is
-- sealed again at rest with the organization's data key (purpose
-- secret_link_payload, bound to the row). When a link runs out of views or
-- time, or is expired by hand, the payload is deleted (set to NULL), not
-- just flagged. Only the SHA-256 of the link's token is kept.

CREATE TABLE secret_links (
    id                 uuid PRIMARY KEY,
    org_id             uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    token_hash         bytea NOT NULL UNIQUE CHECK (length(token_hash) = 32),
    -- For staff only: what it is and who it's for. Never shown on the link.
    label              text NOT NULL DEFAULT '' CHECK (length(label) <= 200),
    payload_sealed     bytea,
    payload_bytes      integer NOT NULL CHECK (payload_bytes > 0),
    has_file           boolean NOT NULL DEFAULT false,
    -- Argon2id (PHC string) of an optional passphrase, checked before the
    -- payload is handed out.
    passphrase_hash    text,
    failed_passphrases integer NOT NULL DEFAULT 0,
    -- Only this contact, signed in to the portal, may open it.
    contact_id         uuid REFERENCES crm_contacts (id) ON DELETE CASCADE,
    -- Show a button before revealing, so link scanners don't use a view.
    retrieval_step     boolean NOT NULL DEFAULT true,
    max_views          integer NOT NULL CHECK (max_views BETWEEN 1 AND 100),
    views              integer NOT NULL DEFAULT 0 CHECK (views >= 0),
    expires_at         timestamptz NOT NULL,
    expired_at         timestamptz,
    expired_reason     text CHECK (expired_reason IN ('views', 'time', 'manual', 'passphrase')),
    ticket_id          uuid REFERENCES sd_tickets (id) ON DELETE SET NULL,
    vault_item_id      uuid REFERENCES vault_items (id) ON DELETE SET NULL,
    run_id             uuid,
    created_by         uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at         timestamptz NOT NULL DEFAULT now(),
    -- A live link has its payload; an expired one has none.
    CHECK ((expired_at IS NULL) = (payload_sealed IS NOT NULL)),
    CHECK ((expired_at IS NULL) = (expired_reason IS NULL))
);
CREATE INDEX secret_links_org ON secret_links (org_id, created_at DESC);
CREATE INDEX secret_links_creator ON secret_links (created_by, created_at DESC);
CREATE INDEX secret_links_ticket ON secret_links (ticket_id) WHERE ticket_id IS NOT NULL;
CREATE INDEX secret_links_live ON secret_links (expires_at) WHERE expired_at IS NULL;

-- Each time someone opened a link, or tried to.
CREATE TABLE secret_link_views (
    id                 uuid PRIMARY KEY,
    link_id            uuid NOT NULL REFERENCES secret_links (id) ON DELETE CASCADE,
    org_id             uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    outcome            text NOT NULL CHECK (outcome IN ('opened', 'wrong_passphrase', 'sign_in_required', 'wrong_contact')),
    ip                 inet,
    user_agent         text CHECK (length(user_agent) <= 500),
    portal_account_id  uuid REFERENCES portal_accounts (id) ON DELETE SET NULL,
    at                 timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX secret_link_views_link ON secret_link_views (link_id, at);

DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['secret_links', 'secret_link_views'] LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format(
            'CREATE POLICY %I ON %I FOR ALL TO huxley_app
               USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
               WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))',
            t || '_all', t);
    END LOOP;
END $$;

-- Instance-wide defaults and limits (Settings → Secret Links).
CREATE TABLE secret_link_settings (
    id                   boolean PRIMARY KEY DEFAULT true CHECK (id),
    default_views        integer NOT NULL DEFAULT 1 CHECK (default_views BETWEEN 1 AND 100),
    max_views            integer NOT NULL DEFAULT 10 CHECK (max_views BETWEEN 1 AND 100),
    default_hours        integer NOT NULL DEFAULT 24 CHECK (default_hours BETWEEN 1 AND 2160),
    max_days             integer NOT NULL DEFAULT 30 CHECK (max_days BETWEEN 1 AND 90),
    allow_files          boolean NOT NULL DEFAULT true,
    max_file_kb          integer NOT NULL DEFAULT 1024 CHECK (max_file_kb BETWEEN 1 AND 10240),
    retrieval_step       boolean NOT NULL DEFAULT true,
    updated_at           timestamptz NOT NULL DEFAULT now(),
    CHECK (default_views <= max_views),
    CHECK (default_hours <= max_days * 24)
);
INSERT INTO secret_link_settings (id) VALUES (true);

-- Technicians send credentials to clients' people.
UPDATE roles SET permissions = permissions || '{secret_link:create}'
 WHERE key = 'technician' AND is_system;
