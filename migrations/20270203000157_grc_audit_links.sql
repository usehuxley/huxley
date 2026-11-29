-- Auditor access (design doc §8.18, ADR-104): a time-limited, read-only
-- link to one compliance program's frameworks, controls and evidence.
-- The token is shown once; only its hash is kept. Every view is audited.

CREATE TABLE grc_audit_links (
    id            uuid PRIMARY KEY,
    program_id    uuid NOT NULL REFERENCES grc_programs (id) ON DELETE CASCADE,
    org_id        uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    -- Who it's for: the auditor or their firm.
    label         text NOT NULL CHECK (length(btrim(label)) BETWEEN 1 AND 200),
    token_hash    bytea NOT NULL UNIQUE,
    expires_at    timestamptz NOT NULL,
    revoked_at    timestamptz,
    views         integer NOT NULL DEFAULT 0,
    last_used_at  timestamptz,
    created_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at    timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX grc_audit_links_program ON grc_audit_links (program_id);

ALTER TABLE grc_audit_links ENABLE ROW LEVEL SECURITY;
CREATE POLICY grc_audit_links_all ON grc_audit_links FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
