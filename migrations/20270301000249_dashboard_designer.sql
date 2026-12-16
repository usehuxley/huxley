-- The dashboard designer (ADR-134): a dashboard's spec is a grid of cells
-- (library widgets by key, one-off widgets, text) with the range it opens
-- with, kept as a draft and immutable published versions like other
-- library items. Existing dashboards are converted: each widget becomes a
-- one-off cell, laid out in rows by its width, published as version 1.

-- A dashboard's old range and widgets as a spec.
CREATE FUNCTION huxley_tmp_dashboard_spec(range text, widgets jsonb) RETURNS jsonb
LANGUAGE plpgsql IMMUTABLE AS $$
DECLARE
    w jsonb;
    cells jsonb := '[]'::jsonb;
    x int := 0;
    y int := 0;
    row_h int := 0;
    width int;
    height int;
    viz text;
    inline jsonb;
BEGIN
    FOR w IN SELECT value FROM jsonb_array_elements(coalesce(widgets, '[]'::jsonb)) LOOP
        width := least(12, greatest(1, coalesce((w->>'width')::int, 6)));
        viz := coalesce(w->>'viz', 'table');
        height := CASE WHEN viz = 'number' THEN 2 ELSE 4 END;
        IF x + width > 12 THEN
            y := y + row_h;
            x := 0;
            row_h := 0;
        END IF;
        inline := jsonb_build_object('query', w->'spec', 'visual', jsonb_build_object('type', viz));
        IF coalesce((w->>'fixedRange')::boolean, false) THEN
            inline := inline || '{"fixedRange": true}'::jsonb;
        END IF;
        cells := cells || jsonb_build_array(jsonb_build_object(
            'id', w->>'id', 'x', x, 'y', y, 'w', width, 'h', height,
            'title', w->>'title', 'inline', inline));
        x := x + width;
        row_h := greatest(row_h, height);
    END LOOP;
    RETURN jsonb_build_object('range', coalesce(range, 'last_30_days'), 'cells', cells);
END $$;

ALTER TABLE dashboards
    ADD COLUMN key text,
    ADD COLUMN draft jsonb,
    ADD COLUMN revision integer NOT NULL DEFAULT 1,
    ADD COLUMN current_version integer;

CREATE TABLE dashboard_versions (
    dashboard_id  uuid NOT NULL REFERENCES dashboards (id) ON DELETE CASCADE,
    version       integer NOT NULL CHECK (version > 0),
    org_id        uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    spec          jsonb NOT NULL,
    notes         text CHECK (length(notes) <= 2000),
    pack          jsonb,
    created_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (dashboard_id, version)
);
ALTER TABLE dashboard_versions ENABLE ROW LEVEL SECURITY;
CREATE POLICY dashboard_versions_all ON dashboard_versions FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- Keys from names, unique in each organization.
WITH slugs AS (
    SELECT id, org_id, created_at,
           left(coalesce(nullif(regexp_replace(trim(BOTH '-' FROM regexp_replace(lower(name), '[^a-z0-9]+', '-', 'g')),
                                               '^([^a-z])', 'd-\1'), ''), 'dashboard'), 48) AS slug
      FROM dashboards
), numbered AS (
    SELECT id, slug, row_number() OVER (PARTITION BY org_id, slug ORDER BY created_at, id) AS n FROM slugs
)
UPDATE dashboards d
   SET key = CASE WHEN n.n = 1 THEN n.slug ELSE n.slug || '-' || n.n END
  FROM numbered n WHERE n.id = d.id;

UPDATE dashboards SET draft = huxley_tmp_dashboard_spec(range, widgets), current_version = 1;
INSERT INTO dashboard_versions (dashboard_id, version, org_id, spec, notes, created_by, created_at)
SELECT id, 1, org_id, draft, 'Converted to the dashboard designer', created_by, updated_at FROM dashboards;

UPDATE dashboard_submissions
   SET snapshot = jsonb_build_object(
       'name', snapshot->'name', 'description', snapshot->'description',
       'spec', huxley_tmp_dashboard_spec(snapshot->>'range', snapshot->'widgets'));

DROP FUNCTION huxley_tmp_dashboard_spec(text, jsonb);

ALTER TABLE dashboards
    ALTER COLUMN key SET NOT NULL,
    ALTER COLUMN draft SET NOT NULL,
    ADD CONSTRAINT dashboards_key CHECK (key ~ '^[a-z][a-z0-9-]{0,63}$'),
    ADD CONSTRAINT dashboards_draft_size CHECK (length(draft::text) <= 1048576),
    ADD CONSTRAINT dashboards_org_key UNIQUE (org_id, key),
    DROP COLUMN range,
    DROP COLUMN widgets,
    DROP COLUMN version;
