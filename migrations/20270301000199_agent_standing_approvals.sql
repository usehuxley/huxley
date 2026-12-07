-- Standing approvals (design §6.10.5.4): scheduled and triggered workflows
-- have no person to confirm a large run, so a person confirms ahead of
-- time, with their passkey: this workflow version may run on at most
-- `max_devices` devices across at most `max_clients` clients, per run and
-- per 15 minutes, until `expires_at` (90 days by default). A new workflow
-- version doesn't match, so publishing one cancels it in effect.
CREATE TABLE agent_standing_approvals (
    id                uuid PRIMARY KEY,
    -- The workflow's organization.
    org_id            uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    workflow_id       uuid NOT NULL REFERENCES workflows (id) ON DELETE CASCADE,
    workflow_version  integer NOT NULL,
    max_devices       integer NOT NULL CHECK (max_devices BETWEEN 1 AND 1000),
    max_clients       integer NOT NULL CHECK (max_clients BETWEEN 1 AND 1000),
    approved_by       uuid REFERENCES users (id) ON DELETE SET NULL,
    -- The signed statement and the passkey assertion, kept as evidence.
    statement         text NOT NULL,
    assertion         jsonb NOT NULL,
    expires_at        timestamptz NOT NULL,
    created_at        timestamptz NOT NULL DEFAULT now(),
    revoked_at        timestamptz
);
CREATE INDEX agent_standing_approvals_workflow ON agent_standing_approvals (workflow_id, workflow_version)
    WHERE revoked_at IS NULL;

ALTER TABLE agent_standing_approvals ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_standing_approvals_scope ON agent_standing_approvals FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
