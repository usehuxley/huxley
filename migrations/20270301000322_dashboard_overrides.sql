-- Per-organization overrides of built-in dashboards (ADR-134, sc-170).
--
-- A provider or client organization can have its own version of a
-- built-in dashboard, for itself and the organizations below it: a shared
-- dashboard at that organization whose `override_of` is the built-in's key
-- (e.g. `service-desk`). Whoever looks at a built-in dashboard by its key
-- (a link, a workflow, a schedule) gets the nearest version at or above
-- their organization: an override, or the built-in at the root.
--
-- `builtin_spec` on an override is what Huxley shipped when it was made: a
-- newer built-in version is available when what ships differs. Huxley's
-- updates never change overrides; resetting one deletes it.

ALTER TABLE dashboards ADD COLUMN override_of text;
ALTER TABLE dashboards ADD CONSTRAINT dashboards_override_shared
    CHECK (override_of IS NULL OR (owner_user_id IS NULL AND builtin IS NULL));
CREATE UNIQUE INDEX dashboards_override ON dashboards (org_id, override_of)
    WHERE override_of IS NOT NULL;
