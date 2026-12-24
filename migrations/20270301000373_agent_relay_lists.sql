-- Relay lists pushed to agents (sc-249): per client, the relays its devices
-- try after the ones in their own agent.toml. The gateway sends the list in
-- each heartbeat answer; the device's core keeps it, so it still has it
-- after a restart when the gateway is out of reach.
CREATE TABLE agent_relay_lists (
    org_id     uuid PRIMARY KEY REFERENCES organizations (id) ON DELETE CASCADE,
    -- host:port, tried in order.
    relays     text[] NOT NULL CHECK (cardinality(relays) BETWEEN 1 AND 16),
    changed_by uuid REFERENCES users (id) ON DELETE SET NULL,
    changed_at timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE agent_relay_lists ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_relay_lists_scope ON agent_relay_lists FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- The gateway only reads them.
GRANT SELECT ON agent_relay_lists TO huxley_agent_gateway;
CREATE POLICY agent_relay_lists_gateway ON agent_relay_lists FOR SELECT TO huxley_agent_gateway
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
