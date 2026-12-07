-- Ad-hoc scripts (design §6.10.3.4): a passkey tap per run.
--
-- An ad-hoc run is a script that isn't a library version: its approval
-- covers this source, these parameters, these devices, once, before it
-- expires. The server stores the exact statement approvers sign; devices
-- check everything again.
--
-- Rules for the next policy draft. The root signs every change, and
-- `huxley-root sign` marks turning ad-hoc scripts on as security-relevant;
-- these only say what the draft proposes.
CREATE TABLE agent_policy_rules (
    -- The provider organization.
    org_id         uuid PRIMARY KEY REFERENCES organizations (id) ON DELETE CASCADE,
    adhoc_enabled  boolean NOT NULL DEFAULT false,
    updated_by     uuid REFERENCES users (id) ON DELETE SET NULL,
    updated_at     timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE agent_adhoc_runs (
    id               uuid PRIMARY KEY,
    -- The organization whose devices run it (one client, or the provider).
    org_id           uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    provider_org_id  uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    -- What people see it as (not part of what's approved: the source is).
    title            text NOT NULL CHECK (length(title) BETWEEN 1 AND 200),
    language         text NOT NULL CHECK (language IN ('pwsh', 'python')),
    source           text NOT NULL CHECK (length(source) <= 262144),
    parameters       jsonb NOT NULL CHECK (pg_column_size(parameters) <= 65536),
    device_ids       uuid[] NOT NULL CHECK (cardinality(device_ids) BETWEEN 1 AND 1000),
    timeout_secs     integer NOT NULL CHECK (timeout_secs > 0),
    -- huxley_agent_proto::task::AdHocStatement, the exact bytes approved.
    statement        bytea NOT NULL CHECK (length(statement) <= 262144),
    -- awaiting_approval → dispatched, or cancelled.
    status           text NOT NULL DEFAULT 'awaiting_approval'
                     CHECK (status IN ('awaiting_approval', 'dispatched', 'cancelled')),
    expires_at       timestamptz NOT NULL,
    created_by       uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at       timestamptz NOT NULL DEFAULT now(),
    dispatched_at    timestamptz
);
CREATE INDEX agent_adhoc_runs_org ON agent_adhoc_runs (org_id, created_at DESC);

CREATE TABLE agent_adhoc_approvals (
    id            uuid PRIMARY KEY,
    -- The run's organization (for row-level security).
    org_id        uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    run_id        uuid NOT NULL REFERENCES agent_adhoc_runs (id) ON DELETE CASCADE,
    approver_id   uuid NOT NULL REFERENCES agent_approvers (id) ON DELETE CASCADE,
    -- huxley_agent_crypto::approval::Approval.
    approval      jsonb NOT NULL,
    post_quantum  boolean NOT NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    UNIQUE (run_id, approver_id)
);

-- A task runs a script version or an ad-hoc run, never both.
ALTER TABLE agent_tasks
    ALTER COLUMN script_id DROP NOT NULL,
    ALTER COLUMN version DROP NOT NULL,
    ADD COLUMN adhoc_run_id uuid REFERENCES agent_adhoc_runs (id) ON DELETE CASCADE,
    ADD CONSTRAINT agent_tasks_one_kind CHECK (
        (script_id IS NOT NULL AND version IS NOT NULL AND adhoc_run_id IS NULL)
        OR (script_id IS NULL AND version IS NULL AND adhoc_run_id IS NOT NULL));
CREATE INDEX agent_tasks_adhoc ON agent_tasks (adhoc_run_id) WHERE adhoc_run_id IS NOT NULL;

ALTER TABLE agent_policy_rules ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_policy_rules_scope ON agent_policy_rules FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
ALTER TABLE agent_adhoc_runs ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_adhoc_runs_scope ON agent_adhoc_runs FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
ALTER TABLE agent_adhoc_approvals ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_adhoc_approvals_scope ON agent_adhoc_approvals FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
