-- Signed per-client secret bindings (sc-229, ADR-123 third amendment): a
-- script version can mark a secret slot as bound; each client's item for
-- it then comes from a binding `{script, slot, client, item}` that
-- approvers sign apart from versions (the provider's approvers, or the
-- client's own). Devices check the binding's approvals against the
-- root-signed policy.

CREATE TABLE agent_secret_bindings (
    id                uuid PRIMARY KEY,
    -- The client (or the provider) whose devices it's for: scope.
    org_id            uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    -- The provider whose policy lists the approvers.
    provider_org_id   uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    script_id         uuid NOT NULL REFERENCES scripts (id) ON DELETE CASCADE,
    slot              text NOT NULL CHECK (length(slot) BETWEEN 1 AND 64),
    item_id           uuid NOT NULL REFERENCES vault_items (id) ON DELETE CASCADE,
    -- huxley_agent_proto::task::BindingStatement, its exact bytes (what
    -- approvers sign).
    statement         bytea NOT NULL CHECK (length(statement) <= 4096),
    created_by        uuid REFERENCES users (id) ON DELETE SET NULL,
    created_by_portal uuid REFERENCES portal_accounts (id) ON DELETE SET NULL,
    created_at        timestamptz NOT NULL DEFAULT now(),
    -- When its approvals first reached the quorum: from then on runs use it.
    active_at         timestamptz,
    revoked_at        timestamptz,
    revoked_by        uuid REFERENCES users (id) ON DELETE SET NULL,
    revoked_by_portal uuid REFERENCES portal_accounts (id) ON DELETE SET NULL,
    -- Why: revoked by someone, or replaced by a newer binding.
    revoked_reason    text CHECK (length(revoked_reason) <= 200)
);
-- One live binding per script, slot and client, and one waiting for approvals.
CREATE UNIQUE INDEX agent_secret_bindings_active ON agent_secret_bindings (script_id, slot, org_id)
    WHERE revoked_at IS NULL AND active_at IS NOT NULL;
CREATE UNIQUE INDEX agent_secret_bindings_pending ON agent_secret_bindings (script_id, slot, org_id)
    WHERE revoked_at IS NULL AND active_at IS NULL;
CREATE INDEX agent_secret_bindings_script ON agent_secret_bindings (script_id, created_at DESC);
CREATE INDEX agent_secret_bindings_org ON agent_secret_bindings (org_id, created_at DESC);
CREATE INDEX agent_secret_bindings_provider ON agent_secret_bindings (provider_org_id)
    WHERE revoked_at IS NOT NULL;

CREATE TABLE agent_secret_binding_approvals (
    id           uuid PRIMARY KEY,
    -- The binding's organization (for scope).
    org_id       uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    binding_id   uuid NOT NULL REFERENCES agent_secret_bindings (id) ON DELETE CASCADE,
    approver_id  uuid NOT NULL REFERENCES agent_approvers (id) ON DELETE CASCADE,
    -- huxley_agent_crypto::approval::Approval, verified when stored.
    approval     jsonb NOT NULL CHECK (pg_column_size(approval) <= 524288),
    post_quantum boolean NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    UNIQUE (binding_id, approver_id)
);

ALTER TABLE agent_secret_bindings ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_secret_bindings_scope ON agent_secret_bindings FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
ALTER TABLE agent_secret_binding_approvals ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_secret_binding_approvals_scope ON agent_secret_binding_approvals FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- Which bindings a task carries, so revoking one stops its queued tasks.
ALTER TABLE agent_tasks ADD COLUMN binding_ids uuid[] NOT NULL DEFAULT '{}';
CREATE INDEX agent_tasks_bindings ON agent_tasks USING gin (binding_ids) WHERE status = 'queued';
