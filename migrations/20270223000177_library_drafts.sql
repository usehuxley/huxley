-- Drafts for snippets, scripts and forms (ADR-122), like workflows: the
-- item holds an editable draft; publishing makes it the next immutable
-- version, which is what runs, fills and `snippet()` read. Nothing is
-- published until it's published (`current_version` NULL). What's there
-- today is already published: its draft starts as its current version.

-- Snippets: the draft content.
ALTER TABLE snippets
    ADD COLUMN draft text CHECK (length(draft) <= 262144),
    ADD COLUMN revision integer NOT NULL DEFAULT 1,
    ALTER COLUMN current_version DROP DEFAULT,
    ALTER COLUMN current_version DROP NOT NULL;
UPDATE snippets s SET draft = v.content
  FROM snippet_versions v
 WHERE v.snippet_id = s.id AND v.version = s.current_version;
UPDATE snippets SET draft = '' WHERE draft IS NULL;
ALTER TABLE snippets ALTER COLUMN draft SET NOT NULL;

-- Scripts: the draft source and parameters.
ALTER TABLE scripts
    ADD COLUMN draft_source text CHECK (length(draft_source) <= 262144),
    ADD COLUMN draft_parameters jsonb,
    ADD COLUMN revision integer NOT NULL DEFAULT 1,
    ALTER COLUMN current_version DROP DEFAULT,
    ALTER COLUMN current_version DROP NOT NULL;
UPDATE scripts s SET draft_source = v.source, draft_parameters = v.parameters
  FROM script_versions v
 WHERE v.script_id = s.id AND v.version = s.current_version;
UPDATE scripts SET draft_source = '' WHERE draft_source IS NULL;
UPDATE scripts SET draft_parameters = '{"type": "object"}' WHERE draft_parameters IS NULL;
ALTER TABLE scripts
    ALTER COLUMN draft_source SET NOT NULL,
    ALTER COLUMN draft_parameters SET NOT NULL;

-- Forms: the fields (schema and UI hints) are versioned; the name,
-- description and where it's offered aren't. The row's schema and ui become
-- the draft; each existing form is published as version 1.
ALTER TABLE forms RENAME COLUMN schema TO draft_schema;
ALTER TABLE forms RENAME COLUMN ui TO draft_ui;
ALTER TABLE forms
    ADD COLUMN current_version integer,
    ADD COLUMN revision integer NOT NULL DEFAULT 1;

CREATE TABLE form_versions (
    form_id     uuid NOT NULL REFERENCES forms (id) ON DELETE CASCADE,
    version     integer NOT NULL CHECK (version > 0),
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    schema      jsonb NOT NULL,
    ui          jsonb NOT NULL DEFAULT '{}',
    notes       text CHECK (length(notes) <= 2000),
    created_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    -- The pack this version came from, if it did.
    pack        jsonb,
    PRIMARY KEY (form_id, version)
);
ALTER TABLE form_versions ENABLE ROW LEVEL SECURITY;
CREATE POLICY form_versions_all ON form_versions FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

INSERT INTO form_versions (form_id, version, org_id, schema, ui, created_by, created_at)
SELECT id, 1, org_id, draft_schema, draft_ui, created_by, updated_at FROM forms;
UPDATE forms SET current_version = 1;

-- Which version a submission answered.
ALTER TABLE form_submissions ADD COLUMN form_version integer;
UPDATE form_submissions SET form_version = 1;
