-- Knowledge templates: starting points for new articles (a title, text,
-- category, visibility and tags). Like categories, a template belongs to an
-- organization and is for articles there and below; publishers keep them.

CREATE TABLE kb_templates (
    id          uuid PRIMARY KEY,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    name        text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 100),
    description text NOT NULL DEFAULT '' CHECK (length(description) <= 500),
    title       text NOT NULL DEFAULT '' CHECK (length(title) <= 300),
    body        text NOT NULL DEFAULT '' CHECK (length(body) <= 200000),
    category_id uuid REFERENCES kb_categories (id) ON DELETE SET NULL,
    visibility  text NOT NULL DEFAULT 'internal' CHECK (visibility IN ('internal', 'clients', 'public')),
    tags        text[] NOT NULL DEFAULT '{}',
    version     integer NOT NULL DEFAULT 1,
    created_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    updated_at  timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX kb_templates_name ON kb_templates (org_id, lower(name));

ALTER TABLE kb_templates ENABLE ROW LEVEL SECURITY;
CREATE POLICY kb_templates_all ON kb_templates FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
