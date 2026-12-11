-- Knowledge pages of engine projects (ADR-127): markdown kept with the
-- project, the context for the assistant that builds things in it. Each
-- page has a slug unique in its project, an order, and a revision that
-- every save bumps (a save on an older revision is refused).

CREATE TABLE engine_project_pages (
    id          uuid PRIMARY KEY,
    project_id  uuid NOT NULL,
    org_id      uuid NOT NULL,
    slug        text NOT NULL CHECK (slug ~ '^[a-z][a-z0-9-]{0,63}$'),
    title       text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 200),
    -- Markdown, at most 256 KB.
    body        text NOT NULL DEFAULT '' CHECK (octet_length(body) <= 262144),
    position    integer NOT NULL DEFAULT 0,
    revision    integer NOT NULL DEFAULT 1 CHECK (revision >= 1),
    created_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    updated_at  timestamptz NOT NULL DEFAULT now(),
    UNIQUE (project_id, slug),
    -- The page is of its project's organization, and goes with the project.
    FOREIGN KEY (project_id, org_id) REFERENCES engine_projects (id, org_id) ON DELETE CASCADE
);

CREATE INDEX engine_project_pages_order ON engine_project_pages (project_id, position, slug);

ALTER TABLE engine_project_pages ENABLE ROW LEVEL SECURITY;
CREATE POLICY engine_project_pages_all ON engine_project_pages FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
