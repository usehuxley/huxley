-- Relationships someone removed that a source mustn't add back (sc-393).
-- Deleting a `connects_to` that network discovery made keeps a block for
-- the pair, either way round (a_id < b_id), so the next scan that sees the
-- same link leaves it out of the CMDB. Allowing it again deletes the block.

CREATE TABLE cmdb_relationship_blocks (
    id          uuid PRIMARY KEY,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    a_id        uuid NOT NULL REFERENCES assets (id) ON DELETE CASCADE,
    b_id        uuid NOT NULL REFERENCES assets (id) ON DELETE CASCADE,
    kind        text NOT NULL CHECK (kind IN ('runs_on', 'depends_on', 'connects_to', 'hosts', 'licensed_by', 'backs_up')),
    source      text NOT NULL CHECK (source ~ '^[a-z][a-z0-9_]{0,31}$'),
    created_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    CHECK (a_id < b_id),
    UNIQUE (a_id, b_id, kind, source)
);
CREATE INDEX cmdb_relationship_blocks_org ON cmdb_relationship_blocks (org_id, source);
CREATE INDEX cmdb_relationship_blocks_b ON cmdb_relationship_blocks (b_id);

ALTER TABLE cmdb_relationship_blocks ENABLE ROW LEVEL SECURITY;
CREATE POLICY cmdb_relationship_blocks_all ON cmdb_relationship_blocks FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
