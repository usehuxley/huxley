-- Passkey confirmations of large runs (design §6.10.5.4, blast-radius
-- guard): runs on more than 25 devices, several clients, or past a
-- person's sliding window need the person's passkey over exactly that run.
-- Each confirmation is single use.
CREATE TABLE agent_run_confirmations (
    nonce       text PRIMARY KEY,
    -- The provider organization the run's script is approved under.
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    user_id     uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    expires_at  timestamptz NOT NULL,
    used_at     timestamptz
);
CREATE INDEX agent_run_confirmations_expiry ON agent_run_confirmations (expires_at);

ALTER TABLE agent_run_confirmations ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_run_confirmations_scope ON agent_run_confirmations FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
