-- Home dashboards (sc-263, ADR-134): the staff home page keeps its
-- greeting and shows a dashboard below it, chosen for each person.
--
-- An assignment, set at an organization (for it and those below), names a
-- shared dashboard for one of: a person, a team, a role, or everyone there
-- (`org`, the organization's default). The home page shows the first that
-- applies, in that order: the person's own, their teams', their roles', the
-- nearest organization default at or above them, else the built-in Home
-- dashboard. Within one kind, the assignment set nearest the person's
-- organization wins, then the lower `priority`, then the older one.
--
-- Assignments are this installation's settings: packs and Git sync don't
-- carry them.

CREATE TABLE home_dashboards (
    id            uuid PRIMARY KEY,
    org_id        uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    target        text NOT NULL CHECK (target IN ('org', 'role', 'team', 'user')),
    role_id       uuid REFERENCES roles (id) ON DELETE CASCADE,
    team_id       uuid REFERENCES teams (id) ON DELETE CASCADE,
    user_id       uuid REFERENCES users (id) ON DELETE CASCADE,
    dashboard_id  uuid NOT NULL REFERENCES dashboards (id) ON DELETE CASCADE,
    -- Among one person's teams (or roles): lower comes first.
    priority      integer NOT NULL DEFAULT 0 CHECK (priority BETWEEN 0 AND 1000),
    created_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    updated_at    timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT home_dashboards_one_target CHECK (
        (target = 'org' AND role_id IS NULL AND team_id IS NULL AND user_id IS NULL)
        OR (target = 'role' AND role_id IS NOT NULL AND team_id IS NULL AND user_id IS NULL)
        OR (target = 'team' AND team_id IS NOT NULL AND role_id IS NULL AND user_id IS NULL)
        OR (target = 'user' AND user_id IS NOT NULL AND role_id IS NULL AND team_id IS NULL))
);

-- One assignment for each target at each organization.
CREATE UNIQUE INDEX home_dashboards_target ON home_dashboards
    (org_id, target, coalesce(role_id, team_id, user_id, '00000000-0000-0000-0000-000000000000'::uuid));
CREATE INDEX home_dashboards_dashboard ON home_dashboards (dashboard_id);
CREATE INDEX home_dashboards_user ON home_dashboards (user_id) WHERE user_id IS NOT NULL;

ALTER TABLE home_dashboards ENABLE ROW LEVEL SECURITY;
CREATE POLICY home_dashboards_all ON home_dashboards FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
