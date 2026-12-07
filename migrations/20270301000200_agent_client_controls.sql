-- What a client allows the Huxley agent to do on its devices (design
-- §6.10.8), set by its admins in the portal. A client can only lower what
-- the agent may do, never raise it past the installed ceiling. The server
-- enforces it at once; the next root-signed policy carries it to the
-- devices, which enforce it themselves.
CREATE TABLE agent_client_controls (
    org_id           uuid PRIMARY KEY REFERENCES organizations (id) ON DELETE CASCADE,
    -- The most the agent may do on the client's devices: `inventory` (no
    -- code at all), `scripts` or `scripts+adhoc` (no further limit).
    ceiling          text NOT NULL DEFAULT 'scripts+adhoc'
                     CHECK (ceiling IN ('inventory', 'scripts', 'scripts+adhoc')),
    adhoc_enabled    boolean NOT NULL DEFAULT true,
    -- The portal account that changed it last.
    updated_by       uuid,
    updated_at       timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE agent_client_controls ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_client_controls_scope ON agent_client_controls FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
