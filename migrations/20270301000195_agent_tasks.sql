-- Dispatch keys and tasks (design §6.10.3.4, §6.10.5.4).
--
-- The dispatch key signs one envelope per run. Its seeds are encrypted
-- with the provider's data key (KEK-wrapped); the gateway can't read them,
-- so a compromised gateway can't sign a task. Agents accept it only while
-- the root-signed policy lists it.
--
-- A task is one run on one device. The gateway hands it out and records
-- what the device reports; it can't create or change one.

CREATE TABLE agent_dispatch_keys (
    id            uuid PRIMARY KEY,
    -- The provider organization whose policy lists the key.
    org_id        uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    -- `<suite>:<base64url>`.
    public_key    text NOT NULL,
    fingerprint   text NOT NULL,
    -- The key's seeds, encrypted (huxley_crypto, purpose agent_dispatch_key).
    sealed_seeds  bytea NOT NULL,
    not_after     timestamptz NOT NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    retired_at    timestamptz
);
CREATE INDEX agent_dispatch_keys_org ON agent_dispatch_keys (org_id) WHERE retired_at IS NULL;

CREATE TABLE agent_tasks (
    id                uuid PRIMARY KEY,
    -- The device's organization.
    org_id            uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    provider_org_id   uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    device_id         uuid NOT NULL REFERENCES agent_devices (id) ON DELETE CASCADE,
    script_id         uuid NOT NULL,
    version           integer NOT NULL,
    -- huxley_agent_proto::task::Task, as the device receives it.
    task              jsonb NOT NULL CHECK (pg_column_size(task) <= 1048576),
    status            text NOT NULL DEFAULT 'queued' CHECK (status IN
        ('queued', 'delivered', 'accepted', 'rejected', 'running',
         'succeeded', 'failed', 'timed_out', 'expired')),
    -- Why a device refused it, or why it failed.
    reason            text CHECK (length(reason) <= 2000),
    exit_code         integer,
    -- What the script printed, as reported (hostile input: shown as text).
    stdout            text CHECK (length(stdout) <= 524288),
    stderr            text CHECK (length(stderr) <= 524288),
    output_truncated  boolean NOT NULL DEFAULT false,
    expires_at        timestamptz NOT NULL,
    created_by        uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at        timestamptz NOT NULL DEFAULT now(),
    delivered_at      timestamptz,
    accepted_at       timestamptz,
    finished_at       timestamptz,
    FOREIGN KEY (script_id, version) REFERENCES script_versions (script_id, version) ON DELETE CASCADE
);
CREATE INDEX agent_tasks_queued ON agent_tasks (device_id, created_at) WHERE status = 'queued';
CREATE INDEX agent_tasks_device ON agent_tasks (device_id, created_at DESC);
CREATE INDEX agent_tasks_script ON agent_tasks (script_id, version, created_at DESC);

ALTER TABLE agent_dispatch_keys ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_dispatch_keys_scope ON agent_dispatch_keys FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
ALTER TABLE agent_tasks ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_tasks_scope ON agent_tasks FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- The gateway delivers tasks and records results: only those columns.
GRANT SELECT, UPDATE (status, reason, exit_code, stdout, stderr, output_truncated,
    delivered_at, accepted_at, finished_at)
    ON agent_tasks TO huxley_agent_gateway;
CREATE POLICY agent_tasks_gateway ON agent_tasks FOR ALL TO huxley_agent_gateway
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
