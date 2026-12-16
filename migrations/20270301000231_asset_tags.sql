-- Asset tags (sc-136): the number on the label stuck to a device. Typed in
-- by hand, or taken from the organization's own sequence (prefix from the
-- `numbering.asset_tag_prefix` setting, e.g. ACME-00042) when tags are
-- printed or on demand. Unique within an organization, ignoring case.

ALTER TABLE assets
    ADD COLUMN asset_tag text NOT NULL DEFAULT '' CHECK (length(asset_tag) <= 64);
CREATE UNIQUE INDEX assets_asset_tag ON assets (org_id, lower(asset_tag)) WHERE asset_tag <> '';

-- The last number taken from each organization's sequence.
CREATE TABLE asset_tag_counters (
    org_id       uuid PRIMARY KEY REFERENCES organizations (id) ON DELETE CASCADE,
    last_number  bigint NOT NULL DEFAULT 0 CHECK (last_number >= 0)
);
ALTER TABLE asset_tag_counters ENABLE ROW LEVEL SECURITY;
CREATE POLICY asset_tag_counters_all ON asset_tag_counters FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
