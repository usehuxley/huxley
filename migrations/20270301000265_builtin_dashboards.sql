-- Built-in dashboards become designer dashboards (ADR-134, sc-165): each
-- ships as a shared dashboard at the root organization, made of built-in
-- library widgets, instead of being defined only in code. Huxley adds them
-- (and updates the ones nobody has changed) when it starts and when
-- dashboards are listed; this marks them.
--
-- `builtin` is the shipped item's key, `builtin_spec` the spec Huxley last
-- installed (a published spec that differs has been changed here), and a
-- dashboard's `module` hides it while that module is off.

ALTER TABLE dashboards
    ADD COLUMN builtin text,
    ADD COLUMN builtin_spec jsonb,
    ADD COLUMN module text;
CREATE UNIQUE INDEX dashboards_builtin ON dashboards (builtin) WHERE builtin IS NOT NULL;
ALTER TABLE dashboards ADD CONSTRAINT dashboards_builtin_shared
    CHECK (builtin IS NULL OR owner_user_id IS NULL);

ALTER TABLE widgets
    ADD COLUMN builtin text,
    ADD COLUMN builtin_spec jsonb;
CREATE UNIQUE INDEX widgets_builtin ON widgets (builtin) WHERE builtin IS NOT NULL;
