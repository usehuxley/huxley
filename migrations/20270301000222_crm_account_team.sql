-- Account teams (sc-126): provider staff assigned to a client with a role,
-- such as Account Manager or Primary Technician. The roles are one list
-- for the instance, kept under Settings and seeded with the usual ones.
-- A person may hold several roles at a client, and a role several people.

CREATE TABLE crm_team_roles (
    id          uuid PRIMARY KEY,
    name        text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 60),
    position    integer NOT NULL DEFAULT 0,
    version     integer NOT NULL DEFAULT 1,
    created_at  timestamptz NOT NULL DEFAULT now(),
    archived_at timestamptz
);
CREATE UNIQUE INDEX crm_team_roles_name ON crm_team_roles (lower(name)) WHERE archived_at IS NULL;
INSERT INTO crm_team_roles (id, name, position) VALUES
    (gen_random_uuid(), 'Account Manager', 1),
    (gen_random_uuid(), 'Primary Technician', 2),
    (gen_random_uuid(), 'Backup Technician', 3),
    (gen_random_uuid(), 'vCIO', 4);

CREATE TABLE crm_account_team (
    id          uuid PRIMARY KEY,
    -- The client.
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    user_id     uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    role_id     uuid NOT NULL REFERENCES crm_team_roles (id),
    created_at  timestamptz NOT NULL DEFAULT now(),
    created_by  uuid,
    CONSTRAINT crm_account_team_one UNIQUE (org_id, user_id, role_id)
);
CREATE INDEX crm_account_team_user ON crm_account_team (user_id);
ALTER TABLE crm_account_team ENABLE ROW LEVEL SECURITY;
CREATE POLICY crm_account_team_all ON crm_account_team FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
