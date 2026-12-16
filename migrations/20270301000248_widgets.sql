-- Widgets (ADR-134): a question (an analytics query) and how to show its
-- answer, as an engine item like report blocks (ADR-133): an editable draft
-- (its spec, JSON) and immutable published versions; a library at an
-- organization is shared with the organizations below it. Dashboards, the
-- home page, client pages and the portal place them by key.

CREATE TABLE widgets (
    id               uuid PRIMARY KEY,
    org_id           uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    key              text NOT NULL CHECK (key ~ '^[a-z][a-z0-9-]{0,63}$'),
    name             text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    description      text CHECK (length(description) <= 2000),
    draft            jsonb NOT NULL CHECK (length(draft::text) <= 262144),
    revision         integer NOT NULL DEFAULT 1,
    current_version  integer,
    archived         boolean NOT NULL DEFAULT false,
    folder_id        uuid REFERENCES folders (id) ON DELETE SET NULL,
    project_id       uuid,
    -- Installed from a built-in pack (kept in its System folder).
    system           boolean NOT NULL DEFAULT false,
    created_by       uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, key),
    CONSTRAINT widgets_project_fkey FOREIGN KEY (project_id, org_id)
        REFERENCES engine_projects (id, org_id) ON DELETE SET NULL (project_id)
);
CREATE INDEX widgets_folder ON widgets (folder_id);
CREATE INDEX widgets_project ON widgets (project_id) WHERE project_id IS NOT NULL;

CREATE TABLE widget_versions (
    widget_id   uuid NOT NULL REFERENCES widgets (id) ON DELETE CASCADE,
    version     integer NOT NULL CHECK (version > 0),
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    spec        jsonb NOT NULL,
    notes       text CHECK (length(notes) <= 2000),
    pack        jsonb,
    created_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (widget_id, version)
);

ALTER TABLE widgets ENABLE ROW LEVEL SECURITY;
CREATE POLICY widgets_all ON widgets FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
ALTER TABLE widget_versions ENABLE ROW LEVEL SECURITY;
CREATE POLICY widget_versions_all ON widget_versions FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- Folders hold widgets too.
ALTER TABLE folders DROP CONSTRAINT folders_kind_check;
ALTER TABLE folders ADD CONSTRAINT folders_kind_check
    CHECK (kind IN ('workflow', 'form', 'script', 'dataset', 'snippet', 'report', 'report_block', 'widget'));

-- Tags (entity type `widget`), dropped with the item.
CREATE TRIGGER widgets_drop_tags AFTER DELETE ON widgets
    FOR EACH ROW EXECUTE FUNCTION huxley_drop_entity_tags('widget');
