-- Widgets on other pages (ADR-134): a grid of cells, like a dashboard's,
-- set for a place at an organization and found from an organization up
-- (the nearest one set wins). Places: the staff home page, client
-- (company) pages, and the client portal's home page.

CREATE TABLE widget_layouts (
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    place       text NOT NULL CHECK (place IN ('home', 'company', 'portal')),
    -- { range, cells }: as a dashboard's spec.
    spec        jsonb NOT NULL CHECK (length(spec::text) <= 1048576),
    updated_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    updated_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (org_id, place)
);

ALTER TABLE widget_layouts ENABLE ROW LEVEL SECURITY;
CREATE POLICY widget_layouts_all ON widget_layouts FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
