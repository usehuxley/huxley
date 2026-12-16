-- Project QC/QA (sc-139): a checklist on a project (optionally per phase,
-- laid out from its template) that technicians check off, recording who
-- confirmed each item, when, and an optional note. By default a project
-- can't be marked completed until every item is checked.

ALTER TABLE prj_projects
    ADD COLUMN qc_required boolean NOT NULL DEFAULT true;

CREATE TABLE prj_qc_items (
    id          uuid PRIMARY KEY,
    project_id  uuid NOT NULL REFERENCES prj_projects (id) ON DELETE CASCADE,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    -- The phase it checks (none: the project as a whole).
    phase_id    uuid REFERENCES prj_phases (id) ON DELETE SET NULL,
    title       text NOT NULL CHECK (length(btrim(title)) BETWEEN 1 AND 300),
    position    integer NOT NULL,
    checked_at  timestamptz,
    checked_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    note        text CHECK (note IS NULL OR length(note) <= 2000),
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX prj_qc_items_project ON prj_qc_items (project_id, position);

ALTER TABLE prj_qc_items ENABLE ROW LEVEL SECURITY;
CREATE POLICY prj_qc_items_all ON prj_qc_items FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
