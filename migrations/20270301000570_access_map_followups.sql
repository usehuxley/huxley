-- Access map follow-ups (sc-397, sc-399; ADR-160 amendment).

-- Risks raised from an access map node (Add a Risk on the node's page):
-- source 'access_map', source_ref the node.
ALTER TABLE grc_risks DROP CONSTRAINT grc_risks_source_check;
ALTER TABLE grc_risks ADD CONSTRAINT grc_risks_source_check
    CHECK (source IN ('manual', 'finding', 'control_test', 'recommendation', 'incident', 'access_map'));
CREATE INDEX grc_risks_source_ref ON grc_risks (source, source_ref) WHERE source_ref IS NOT NULL;

-- Who disabled a node: an import (its record was gone, so it comes back
-- when the record does) or a person (it stays disabled).
ALTER TABLE grc_access_nodes ADD COLUMN disabled_by_import boolean NOT NULL DEFAULT false;

-- The instance's scoring weights: only the points changed from the
-- defaults in code (huxley_grc::access::analysis::Weights), by key.
CREATE TABLE grc_access_scoring (
    id          boolean PRIMARY KEY DEFAULT true CHECK (id),
    weights     jsonb NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(weights) = 'object'),
    updated_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    updated_at  timestamptz NOT NULL DEFAULT now()
);
INSERT INTO grc_access_scoring (id) VALUES (true);
