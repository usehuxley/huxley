-- What each published workflow version changed in its interface (inputs
-- and outputs) against the version before, and whether that could break
-- callers (ADR-114). Versioned items also record the pack they came from.

ALTER TABLE workflow_versions
    ADD COLUMN changes  jsonb NOT NULL DEFAULT '[]',
    ADD COLUMN breaking boolean NOT NULL DEFAULT false,
    -- { "key", "name", "version", "edited" } of the pack the published
    -- draft came from, when it did.
    ADD COLUMN pack     jsonb;

-- The pack the draft came from; `edited` turns true once someone changes it.
ALTER TABLE workflows ADD COLUMN draft_pack jsonb;

ALTER TABLE script_versions ADD COLUMN pack jsonb;
ALTER TABLE snippet_versions ADD COLUMN pack jsonb;
ALTER TABLE integration_versions ADD COLUMN pack jsonb;
