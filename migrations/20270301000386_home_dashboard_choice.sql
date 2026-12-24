-- Home dashboards (sc-284): people may choose their own Home dashboard,
-- where an admin allows it.
--
-- `home_dashboard_settings` says, at an organization (for it and those
-- below, unless one nearer says otherwise), whether people there may
-- choose. A person is governed by the nearest setting at or above their
-- home organization; with none, they may not.
--
-- `home_dashboard_choices` is each person's own pick. Like
-- user_ui_preferences, a row belongs to a user rather than an
-- organization: the API only reads and writes the signed-in person's own
-- (or, for the admin preview, reads one person's after checking
-- `dashboard:manage` at their organization). A choice comes before every
-- assignment while choosing is allowed; when it's no longer allowed it's
-- kept but not used.

CREATE TABLE home_dashboard_settings (
    org_id       uuid PRIMARY KEY REFERENCES organizations (id) ON DELETE CASCADE,
    self_choice  boolean NOT NULL,
    updated_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    updated_at   timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE home_dashboard_settings ENABLE ROW LEVEL SECURITY;
CREATE POLICY home_dashboard_settings_all ON home_dashboard_settings FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

CREATE TABLE home_dashboard_choices (
    user_id       uuid PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
    dashboard_id  uuid NOT NULL REFERENCES dashboards (id) ON DELETE CASCADE,
    chosen_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX home_dashboard_choices_dashboard ON home_dashboard_choices (dashboard_id);
