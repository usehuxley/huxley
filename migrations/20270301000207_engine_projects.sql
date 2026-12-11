-- Engine projects (ADR-127): a way to group workflow-engine items (workflows,
-- forms, scripts, snippets, datasets) that are worked on together. Not the
-- PSA's `projects`. An item is in at most one engine project of its own
-- organization, beside its folder (which membership never changes).

CREATE TABLE engine_projects (
    id           uuid PRIMARY KEY,
    org_id       uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    key          text NOT NULL CHECK (key ~ '^[a-z][a-z0-9-]{0,63}$'),
    name         text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    description  text CHECK (length(description) <= 2000),
    -- Hidden from lists and pickers; its items stay in it.
    archived     boolean NOT NULL DEFAULT false,
    created_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, key),
    -- For the items' (project_id, org_id) foreign keys: same organization.
    UNIQUE (id, org_id)
);

ALTER TABLE engine_projects ENABLE ROW LEVEL SECURITY;
CREATE POLICY engine_projects_all ON engine_projects FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- Deleting a project takes the item out of it (only project_id: org_id is
-- NOT NULL and stays).
ALTER TABLE workflows ADD COLUMN project_id uuid,
    ADD CONSTRAINT workflows_project_fkey FOREIGN KEY (project_id, org_id)
        REFERENCES engine_projects (id, org_id) ON DELETE SET NULL (project_id);
CREATE INDEX workflows_project ON workflows (project_id) WHERE project_id IS NOT NULL;
ALTER TABLE forms ADD COLUMN project_id uuid,
    ADD CONSTRAINT forms_project_fkey FOREIGN KEY (project_id, org_id)
        REFERENCES engine_projects (id, org_id) ON DELETE SET NULL (project_id);
CREATE INDEX forms_project ON forms (project_id) WHERE project_id IS NOT NULL;
ALTER TABLE scripts ADD COLUMN project_id uuid,
    ADD CONSTRAINT scripts_project_fkey FOREIGN KEY (project_id, org_id)
        REFERENCES engine_projects (id, org_id) ON DELETE SET NULL (project_id);
CREATE INDEX scripts_project ON scripts (project_id) WHERE project_id IS NOT NULL;
ALTER TABLE snippets ADD COLUMN project_id uuid,
    ADD CONSTRAINT snippets_project_fkey FOREIGN KEY (project_id, org_id)
        REFERENCES engine_projects (id, org_id) ON DELETE SET NULL (project_id);
CREATE INDEX snippets_project ON snippets (project_id) WHERE project_id IS NOT NULL;
ALTER TABLE datasets ADD COLUMN project_id uuid,
    ADD CONSTRAINT datasets_project_fkey FOREIGN KEY (project_id, org_id)
        REFERENCES engine_projects (id, org_id) ON DELETE SET NULL (project_id);
CREATE INDEX datasets_project ON datasets (project_id) WHERE project_id IS NOT NULL;

-- Tags (entity type `engine_project`), dropped with the project.
CREATE TRIGGER engine_projects_drop_tags AFTER DELETE ON engine_projects
    FOR EACH ROW EXECUTE FUNCTION huxley_drop_entity_tags('engine_project');

-- Like the engine items' read permissions (owner and admin hold `*`, the
-- only built-in roles with workflow:write, so they have manage).
UPDATE roles SET permissions = permissions || '{engine_project:read}'
 WHERE key IN ('technician', 'read_only') AND is_system;
