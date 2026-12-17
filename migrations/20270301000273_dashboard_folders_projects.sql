-- Dashboards in folders and engine projects (ADR-134, sc-171), like the
-- other library items: a shared dashboard is in one folder of its
-- organization (or none) and at most one engine project of it. Personal
-- dashboards stay out of both: they're their owner's alone.
--
-- `system` marks the built-in ones (installed by Huxley at the root, or
-- from a built-in pack): they're kept in the System folder and don't join
-- projects. Huxley files the built-in dashboards there when it next makes
-- sure they're installed.

ALTER TABLE dashboards
    ADD COLUMN folder_id uuid REFERENCES folders (id) ON DELETE SET NULL,
    ADD COLUMN project_id uuid,
    ADD COLUMN system boolean NOT NULL DEFAULT false,
    ADD CONSTRAINT dashboards_project_fkey FOREIGN KEY (project_id, org_id)
        REFERENCES engine_projects (id, org_id) ON DELETE SET NULL (project_id),
    ADD CONSTRAINT dashboards_personal_unfiled
        CHECK (owner_user_id IS NULL OR (folder_id IS NULL AND project_id IS NULL));
CREATE INDEX dashboards_folder ON dashboards (folder_id);
CREATE INDEX dashboards_project ON dashboards (project_id) WHERE project_id IS NOT NULL;

-- Folders hold dashboards too.
ALTER TABLE folders DROP CONSTRAINT folders_kind_check;
ALTER TABLE folders ADD CONSTRAINT folders_kind_check
    CHECK (kind IN ('workflow', 'form', 'script', 'dataset', 'snippet', 'report', 'report_block',
                    'widget', 'dashboard'));
