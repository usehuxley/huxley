-- Cached form choices (sc-180): a choice field whose choices come from an
-- integration action can keep them for a while (`options_from.cache`), so
-- the form opens without waiting on the vendor's API.
--
-- One row per form, organization the choices were looked up for, and key:
-- a SHA-256 of the field, its whole `options_from` hint, the action inputs
-- as resolved for this lookup, and the person when the inputs read `user`.
-- Changing the field's settings changes the key, so old rows are never
-- read again; the retention sweep removes expired ones.
--
-- Kept in the database rather than in each API process, so every instance
-- serves (and refreshes) the same choices. Row-level security follows the
-- organization the choices were looked up for: they never cross tenants.

CREATE TABLE form_option_cache (
    form_id     uuid NOT NULL REFERENCES forms (id) ON DELETE CASCADE,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    key         bytea NOT NULL CHECK (length(key) = 32),
    choices     jsonb NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    expires_at  timestamptz NOT NULL,
    PRIMARY KEY (form_id, org_id, key)
);
CREATE INDEX form_option_cache_expiry ON form_option_cache (expires_at);

ALTER TABLE form_option_cache ENABLE ROW LEVEL SECURITY;
CREATE POLICY form_option_cache_all ON form_option_cache FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
