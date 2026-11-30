-- Snippets: reusable, versioned text (JSON, HTML, Markdown, AI prompts…)
-- that workflows read with `snippet('<key>')`. Like scripts, a library at an
-- organization is shared with the organizations below it, every change is
-- a new immutable version, and snippets live in folders of their own kind.

CREATE TABLE snippets (
    id               uuid PRIMARY KEY,
    org_id           uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    key              text NOT NULL CHECK (key ~ '^[a-z][a-z0-9-]{0,63}$'),
    name             text NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
    description      text CHECK (length(description) <= 2000),
    format           text NOT NULL
                     CHECK (format IN ('text', 'markdown', 'html', 'json', 'yaml', 'xml', 'prompt')),
    current_version  integer NOT NULL DEFAULT 1,
    archived         boolean NOT NULL DEFAULT false,
    folder_id        uuid REFERENCES folders (id) ON DELETE SET NULL,
    -- Installed from a built-in pack (kept in its System folder).
    system           boolean NOT NULL DEFAULT false,
    created_by       uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at       timestamptz NOT NULL DEFAULT now(),
    updated_at       timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, key)
);
CREATE INDEX snippets_folder ON snippets (folder_id);

CREATE TABLE snippet_versions (
    snippet_id  uuid NOT NULL REFERENCES snippets (id) ON DELETE CASCADE,
    version     integer NOT NULL CHECK (version > 0),
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    content     text NOT NULL CHECK (length(content) <= 262144),
    notes       text CHECK (length(notes) <= 2000),
    created_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (snippet_id, version)
);

ALTER TABLE snippets ENABLE ROW LEVEL SECURITY;
CREATE POLICY snippets_all ON snippets FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
ALTER TABLE snippet_versions ENABLE ROW LEVEL SECURITY;
CREATE POLICY snippet_versions_all ON snippet_versions FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- Folders hold snippets too.
ALTER TABLE folders DROP CONSTRAINT folders_kind_check;
ALTER TABLE folders ADD CONSTRAINT folders_kind_check
    CHECK (kind IN ('workflow', 'form', 'script', 'dataset', 'snippet'));

UPDATE roles SET permissions = permissions || '{snippet:read}'
 WHERE key IN ('technician', 'read_only') AND is_system;
