-- Each version of a pack installed in an organization, kept (the five most
-- recent versions) so an upgrade can be rolled back: an earlier version is
-- reviewed and installed again like any other.
CREATE TABLE pack_install_history (
    id            uuid PRIMARY KEY,
    org_id        uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    pack_key      text NOT NULL,
    version       text NOT NULL,
    bytes         bytea NOT NULL,
    installed_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    installed_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, pack_key, version)
);
CREATE INDEX pack_install_history_pack ON pack_install_history (org_id, pack_key, installed_at DESC);

ALTER TABLE pack_install_history ENABLE ROW LEVEL SECURITY;
CREATE POLICY pack_install_history_all ON pack_install_history FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
