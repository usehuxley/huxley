-- Document signing (ADR-136, sc-210): envelopes of a PDF sent to signers in
-- steps, fields placed on its pages, signing links, a hash-chained trail per
-- envelope, templates, and the instance's sealing certificate.

CREATE TABLE sign_templates (
    id               uuid PRIMARY KEY,
    org_id           uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    name             text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    description      text NOT NULL DEFAULT '' CHECK (length(description) <= 2000),
    document_name    text NOT NULL CHECK (length(document_name) BETWEEN 1 AND 255),
    document_key     text NOT NULL,
    document_sha256  text NOT NULL,
    -- [{width, height}] in points, as displayed.
    pages            jsonb NOT NULL DEFAULT '[]',
    -- [{key, name, step, cc}]
    roles            jsonb NOT NULL DEFAULT '[]',
    -- [{role, kind, page, x, y, width, height, required, label}]
    fields           jsonb NOT NULL DEFAULT '[]',
    title            text NOT NULL DEFAULT '' CHECK (length(title) <= 200),
    message          text NOT NULL DEFAULT '' CHECK (length(message) <= 4000),
    require_code     boolean NOT NULL DEFAULT false,
    reminder_days    integer CHECK (reminder_days IS NULL OR reminder_days BETWEEN 1 AND 30),
    expiry_days      integer CHECK (expiry_days IS NULL OR expiry_days BETWEEN 1 AND 365),
    created_by       uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX sign_templates_org ON sign_templates (org_id, lower(name));

CREATE TABLE sign_envelopes (
    id                 uuid PRIMARY KEY,
    org_id             uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    title              text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 200),
    message            text NOT NULL DEFAULT '' CHECK (length(message) <= 4000),
    status             text NOT NULL DEFAULT 'draft'
                       CHECK (status IN ('draft', 'sent', 'completed', 'declined', 'voided', 'expired')),
    source_kind        text NOT NULL DEFAULT 'upload'
                       CHECK (source_kind IN ('upload', 'template', 'quote', 'quote_acceptance', 'agreement', 'policy')),
    source_id          uuid,
    source_revision    integer,
    -- Extra facts the source needs on completion (e.g. a quote's options).
    source_data        jsonb NOT NULL DEFAULT '{}',
    template_id        uuid REFERENCES sign_templates (id) ON DELETE SET NULL,
    document_name      text NOT NULL DEFAULT 'document.pdf' CHECK (length(document_name) BETWEEN 1 AND 255),
    document_key       text,
    document_sha256    text,
    pages              jsonb NOT NULL DEFAULT '[]',
    -- The upload carried signatures (rewriting it breaks them).
    document_signed    boolean NOT NULL DEFAULT false,
    require_code       boolean NOT NULL DEFAULT false,
    reminder_days      integer CHECK (reminder_days IS NULL OR reminder_days BETWEEN 1 AND 30),
    expires_at         timestamptz,
    current_step       integer NOT NULL DEFAULT 0,
    next_reminder_at   timestamptz,
    sent_at            timestamptz,
    sent_by            uuid REFERENCES users (id) ON DELETE SET NULL,
    completed_at       timestamptz,
    declined_at        timestamptz,
    voided_at          timestamptz,
    void_reason        text CHECK (void_reason IS NULL OR length(void_reason) <= 2000),
    expired_at         timestamptz,
    final_key          text,
    final_sha256       text,
    certificate_key    text,
    certificate_sha256 text,
    sealed_at          timestamptz,
    seal_error         text,
    seal_attempts      integer NOT NULL DEFAULT 0,
    seal_retry_at      timestamptz,
    audit_seq          integer NOT NULL DEFAULT 0,
    audit_hash         text,
    created_by         uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at         timestamptz NOT NULL DEFAULT now(),
    updated_at         timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX sign_envelopes_org ON sign_envelopes (org_id, created_at DESC);
CREATE INDEX sign_envelopes_status ON sign_envelopes (status, created_at DESC);
CREATE INDEX sign_envelopes_source ON sign_envelopes (source_kind, source_id) WHERE source_id IS NOT NULL;
CREATE INDEX sign_envelopes_due ON sign_envelopes (next_reminder_at) WHERE status = 'sent';
CREATE INDEX sign_envelopes_expiring ON sign_envelopes (expires_at) WHERE status = 'sent';
CREATE INDEX sign_envelopes_unsealed ON sign_envelopes (seal_retry_at)
    WHERE status = 'completed' AND sealed_at IS NULL;
CREATE UNIQUE INDEX sign_envelopes_final ON sign_envelopes (final_sha256) WHERE final_sha256 IS NOT NULL;
CREATE INDEX sign_envelopes_certificate ON sign_envelopes (certificate_sha256) WHERE certificate_sha256 IS NOT NULL;

CREATE TABLE sign_recipients (
    id                uuid PRIMARY KEY,
    envelope_id       uuid NOT NULL REFERENCES sign_envelopes (id) ON DELETE CASCADE,
    org_id            uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    role              text NOT NULL DEFAULT 'signer' CHECK (role IN ('signer', 'cc')),
    step              integer NOT NULL DEFAULT 1 CHECK (step BETWEEN 1 AND 20),
    position          integer NOT NULL DEFAULT 0,
    kind              text NOT NULL CHECK (kind IN ('staff', 'contact', 'external')),
    user_id           uuid REFERENCES users (id) ON DELETE SET NULL,
    contact_id        uuid REFERENCES crm_contacts (id) ON DELETE SET NULL,
    name              text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    email             text NOT NULL CHECK (length(email) BETWEEN 3 AND 320 AND position('@' IN email) > 1),
    template_role     text,
    status            text NOT NULL DEFAULT 'waiting'
                      CHECK (status IN ('waiting', 'sent', 'viewed', 'signed', 'declined')),
    sent_at           timestamptz,
    viewed_at         timestamptz,
    consented_at      timestamptz,
    signed_at         timestamptz,
    declined_at       timestamptz,
    decline_reason    text CHECK (decline_reason IS NULL OR length(decline_reason) <= 2000),
    -- email_code, huxley_sign_in, portal_sign_in, email_link
    verified_by       text,
    ip                text,
    user_agent        text,
    -- The adopted signature and initials: PNG, drawn or typed.
    signature_png     bytea CHECK (signature_png IS NULL OR octet_length(signature_png) <= 204800),
    signature_kind    text CHECK (signature_kind IS NULL OR signature_kind IN ('drawn', 'typed')),
    initials_png      bytea CHECK (initials_png IS NULL OR octet_length(initials_png) <= 204800),
    last_reminded_at  timestamptz,
    created_at        timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX sign_recipients_envelope ON sign_recipients (envelope_id, step, position);
CREATE INDEX sign_recipients_user ON sign_recipients (user_id) WHERE user_id IS NOT NULL;
CREATE INDEX sign_recipients_contact ON sign_recipients (contact_id) WHERE contact_id IS NOT NULL;

CREATE TABLE sign_fields (
    id           uuid PRIMARY KEY,
    envelope_id  uuid NOT NULL REFERENCES sign_envelopes (id) ON DELETE CASCADE,
    org_id       uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    recipient_id uuid NOT NULL REFERENCES sign_recipients (id) ON DELETE CASCADE,
    kind         text NOT NULL CHECK (kind IN ('signature', 'initials', 'date', 'name', 'text', 'checkbox')),
    page         integer NOT NULL CHECK (page >= 1),
    -- Fractions of the page as displayed, origin top left.
    x            double precision NOT NULL CHECK (x >= 0 AND x <= 1),
    y            double precision NOT NULL CHECK (y >= 0 AND y <= 1),
    width        double precision NOT NULL CHECK (width > 0 AND width <= 1 AND x + width <= 1.0001),
    height       double precision NOT NULL CHECK (height > 0 AND height <= 1 AND y + height <= 1.0001),
    required     boolean NOT NULL DEFAULT true,
    label        text NOT NULL DEFAULT '' CHECK (length(label) <= 200),
    position     integer NOT NULL DEFAULT 0,
    value        text CHECK (value IS NULL OR length(value) <= 2000),
    filled_at    timestamptz
);
CREATE INDEX sign_fields_envelope ON sign_fields (envelope_id, page, position);
CREATE INDEX sign_fields_recipient ON sign_fields (recipient_id);

-- Signing links: only the token's SHA-256 is kept.
CREATE TABLE sign_links (
    id               uuid PRIMARY KEY,
    recipient_id     uuid NOT NULL REFERENCES sign_recipients (id) ON DELETE CASCADE,
    envelope_id      uuid NOT NULL REFERENCES sign_envelopes (id) ON DELETE CASCADE,
    org_id           uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    token_hash       text NOT NULL UNIQUE,
    issued_via       text NOT NULL CHECK (issued_via IN ('email', 'portal', 'staff')),
    expires_at       timestamptz NOT NULL,
    verified_at      timestamptz,
    code_hash        text,
    code_expires_at  timestamptz,
    code_attempts    integer NOT NULL DEFAULT 0,
    code_sent_at     timestamptz,
    codes_sent       integer NOT NULL DEFAULT 0,
    codes_window_at  timestamptz,
    created_at       timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX sign_links_recipient ON sign_links (recipient_id);
CREATE INDEX sign_links_expiry ON sign_links (expires_at);

-- Each envelope's own trail, hash-chained (ADR-136). Insert-only.
CREATE TABLE sign_events (
    id           uuid PRIMARY KEY,
    envelope_id  uuid NOT NULL REFERENCES sign_envelopes (id) ON DELETE CASCADE,
    org_id       uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    seq          integer NOT NULL,
    at           timestamptz NOT NULL,
    kind         text NOT NULL,
    recipient_id uuid,
    actor_id     uuid,
    ip           text,
    user_agent   text,
    details      jsonb NOT NULL DEFAULT '{}',
    prev_hash    text NOT NULL,
    hash         text NOT NULL,
    UNIQUE (envelope_id, seq)
);

-- The instance's sealing certificates; one active.
CREATE TABLE sign_seal_keys (
    id           uuid PRIMARY KEY,
    source       text NOT NULL CHECK (source IN ('generated', 'uploaded')),
    -- DER certificates, leaf first.
    chain        bytea[] NOT NULL,
    -- PKCS#8, encrypted with huxley_crypto (purpose sign_seal_key).
    key_enc      bytea NOT NULL,
    key_org_id   uuid NOT NULL REFERENCES organizations (id),
    info         jsonb NOT NULL,
    active       boolean NOT NULL DEFAULT true,
    created_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at   timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX sign_seal_keys_active ON sign_seal_keys (active) WHERE active;

CREATE TABLE sign_settings (
    id                    boolean PRIMARY KEY DEFAULT true CHECK (id),
    tsa_url               text CHECK (tsa_url IS NULL OR tsa_url ~ '^https?://'),
    reminder_days         integer CHECK (reminder_days IS NULL OR reminder_days BETWEEN 1 AND 30),
    expiry_days           integer NOT NULL DEFAULT 30 CHECK (expiry_days BETWEEN 1 AND 365),
    require_code          boolean NOT NULL DEFAULT false,
    consent_text          text NOT NULL DEFAULT '' CHECK (length(consent_text) <= 4000),
    updated_at            timestamptz NOT NULL DEFAULT now()
);
INSERT INTO sign_settings (id) VALUES (true);

DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['sign_templates', 'sign_envelopes', 'sign_recipients', 'sign_fields',
                             'sign_links', 'sign_events'] LOOP
        EXECUTE format('ALTER TABLE %I ENABLE ROW LEVEL SECURITY', t);
        EXECUTE format(
            'CREATE POLICY %I ON %I FOR ALL TO huxley_app
               USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
               WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))',
            t || '_all', t);
    END LOOP;
END $$;

-- The trail can't be changed; drafts' trails go with them (cascade).
REVOKE UPDATE, DELETE, TRUNCATE ON sign_events FROM huxley_app;

-- Uploads are scanned (ADR-094).
ALTER TABLE file_scans DROP CONSTRAINT file_scans_source_check;
ALTER TABLE file_scans ADD CONSTRAINT file_scans_source_check
    CHECK (source IN ('attachment', 'receipt', 'evidence', 'evidence_request', 'vendor_document',
                      'sign_document'));

-- Read-only and technicians see envelopes; owners and admins (`*`) do
-- everything.
UPDATE roles SET permissions = permissions || '{sign:read}'
 WHERE key IN ('technician', 'read_only') AND is_system;
-- Sales people send quotes and agreements for signature.
UPDATE roles SET permissions = permissions || '{sign:read,sign:send}'
 WHERE key = 'sales' AND is_system;
