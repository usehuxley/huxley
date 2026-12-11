-- Knowledge pages a pack installed (ADR-127), as knowledge templates record
-- theirs: the pack (its key, name and version, and the slug it gave the
-- page) and the revision it wrote. A page whose revision has moved on since
-- was changed here, so upgrading the pack leaves it alone.

ALTER TABLE engine_project_pages
    ADD COLUMN pack jsonb,
    ADD COLUMN pack_revision integer;
