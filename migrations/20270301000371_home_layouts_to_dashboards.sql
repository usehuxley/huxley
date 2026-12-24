-- The home page's widget layouts become Home dashboards (sc-263). Each
-- organization's home layout becomes a shared dashboard there, "Home Page",
-- holding the built-in Home dashboard's panels with the layout's widgets
-- where they showed (below the summary numbers), and is assigned as that
-- organization's default Home dashboard. Page layouts keep only client
-- pages and the portal.

DO $$
DECLARE
    l record;
    new_id uuid;
    new_key text;
    bottom int;
    placed jsonb;
    new_spec jsonb;
BEGIN
    FOR l IN SELECT w.org_id, w.spec, w.updated_by, w.updated_at FROM widget_layouts w WHERE w.place = 'home' LOOP
        SELECT coalesce(max((c->>'y')::int + (c->>'h')::int), 0) INTO bottom
          FROM jsonb_array_elements(coalesce(l.spec->'cells', '[]'::jsonb)) c;
        -- The summary on top, the layout's cells under it, then the lists.
        SELECT coalesce(jsonb_agg(c || jsonb_build_object('y', (c->>'y')::int + 2)), '[]'::jsonb) INTO placed
          FROM jsonb_array_elements(coalesce(l.spec->'cells', '[]'::jsonb)) c;
        placed := jsonb_build_array(
                     jsonb_build_object('id', 'home-summary', 'x', 0, 'y', 0, 'w', 12, 'h', 2, 'panel', 'work-summary'))
              || placed
              || jsonb_build_array(
                     jsonb_build_object('id', 'home-needs-you', 'x', 0, 'y', bottom + 2, 'w', 7, 'h', 6, 'panel', 'needs-you'),
                     jsonb_build_object('id', 'home-get-started', 'x', 0, 'y', bottom + 8, 'w', 7, 'h', 5, 'panel', 'get-started'),
                     jsonb_build_object('id', 'home-runs', 'x', 7, 'y', bottom + 2, 'w', 5, 'h', 4, 'panel', 'my-runs'),
                     jsonb_build_object('id', 'home-approvals', 'x', 7, 'y', bottom + 6, 'w', 5, 'h', 3, 'panel', 'approvals'));
        new_spec := jsonb_build_object('range', coalesce(l.spec->>'range', 'last_30_days'), 'cells', placed);
        new_key := 'home-page';
        IF EXISTS (SELECT 1 FROM dashboards x WHERE x.org_id = l.org_id AND x.key = new_key) THEN
            new_key := 'home-page-' || left(md5(random()::text), 8);
        END IF;
        new_id := gen_random_uuid();
        INSERT INTO dashboards (id, org_id, key, name, description, draft, current_version, created_by, updated_at)
        VALUES (new_id, l.org_id, new_key, 'Home Page',
                'The home page''s widgets, with the Home panels: this organization''s default Home dashboard.',
                new_spec, 1, l.updated_by, l.updated_at);
        INSERT INTO dashboard_versions (dashboard_id, version, org_id, spec, notes, created_by, created_at)
        VALUES (new_id, 1, l.org_id, new_spec, 'Made from the home page''s widgets', l.updated_by, l.updated_at);
        INSERT INTO home_dashboards (id, org_id, target, dashboard_id, created_by)
        VALUES (gen_random_uuid(), l.org_id, 'org', new_id, l.updated_by);
    END LOOP;
END $$;

DELETE FROM widget_layouts WHERE place = 'home';
ALTER TABLE widget_layouts DROP CONSTRAINT widget_layouts_place_check;
ALTER TABLE widget_layouts ADD CONSTRAINT widget_layouts_place_check
    CHECK (place IN ('company', 'portal'));
