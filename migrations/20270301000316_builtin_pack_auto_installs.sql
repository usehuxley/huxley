-- The built-in packs Huxley installed itself (sc-197): invoice review,
-- expense approval and receipt reading, when their module is on. Each is
-- installed this way once; one removed afterwards isn't installed again.
CREATE TABLE builtin_pack_auto_installs (
    pack_key      text PRIMARY KEY,
    org_id        uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    installed_at  timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE builtin_pack_auto_installs ENABLE ROW LEVEL SECURITY;
CREATE POLICY builtin_pack_auto_installs_system ON builtin_pack_auto_installs FOR ALL TO huxley_app
    USING (current_setting('huxley.org_scope', true) = '*')
    WITH CHECK (current_setting('huxley.org_scope', true) = '*');
