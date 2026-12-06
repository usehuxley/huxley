-- Approvers and hybrid approvals of script versions (design §6.10.3.3,
-- ADR-123). An approver is a user with a passkey and an ML-DSA-87 key whose
-- seed is wrapped under that passkey's PRF output: the server stores the
-- wrapped seed and can't use it. Every approval is a passkey assertion and
-- an ML-DSA-87 signature over the same statement digest; agents check them
-- offline against the approvers listed in the root-signed policy.

CREATE TABLE agent_approvers (
    id             uuid PRIMARY KEY,
    -- The provider organization whose policy lists the approver.
    org_id         uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    user_id        uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    name           text NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
    -- huxley_agent_crypto::approval::ApproverKey (passkey + ML-DSA-87 public key).
    key            jsonb NOT NULL CHECK (pg_column_size(key) <= 16384),
    fingerprint    text NOT NULL,
    -- huxley_agent_crypto::wrap::Wrapped: the seed under the passkey's PRF.
    wrapped_seed   jsonb NOT NULL CHECK (pg_column_size(wrapped_seed) <= 4096),
    created_at     timestamptz NOT NULL DEFAULT now(),
    revoked_at     timestamptz
);
-- One live approver key per person per provider.
CREATE UNIQUE INDEX agent_approvers_live ON agent_approvers (org_id, user_id) WHERE revoked_at IS NULL;

-- Single-use nonces for approver enrolment (10 minutes).
CREATE TABLE agent_approver_enrolments (
    nonce       text PRIMARY KEY,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    user_id     uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    expires_at  timestamptz NOT NULL
);

CREATE TABLE agent_script_approvals (
    id           uuid PRIMARY KEY,
    -- The script's organization (for scope); the approver's provider is above it.
    org_id       uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    script_id    uuid NOT NULL,
    version      integer NOT NULL,
    approver_id  uuid NOT NULL REFERENCES agent_approvers (id) ON DELETE CASCADE,
    -- huxley_agent_crypto::approval::Approval, verified when stored.
    approval     jsonb NOT NULL CHECK (pg_column_size(approval) <= 524288),
    post_quantum boolean NOT NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    FOREIGN KEY (script_id, version) REFERENCES script_versions (script_id, version) ON DELETE CASCADE,
    UNIQUE (script_id, version, approver_id)
);
CREATE INDEX agent_script_approvals_version ON agent_script_approvals (script_id, version);

ALTER TABLE agent_approvers ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_approvers_scope ON agent_approvers FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
ALTER TABLE agent_approver_enrolments ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_approver_enrolments_scope ON agent_approver_enrolments FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
ALTER TABLE agent_script_approvals ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_script_approvals_scope ON agent_script_approvals FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
