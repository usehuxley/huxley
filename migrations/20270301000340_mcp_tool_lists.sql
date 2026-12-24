-- The tools an MCP server offers through a connection (ADR-137), as last
-- fetched with tools/list: for the workflow editor's tool picker and the
-- integration's page. Runs never read it, so a stale list can't break one.
CREATE TABLE mcp_tool_lists (
    connection_id     uuid PRIMARY KEY REFERENCES connections (id) ON DELETE CASCADE,
    org_id            uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    -- [{name, title, description, inputSchema, outputSchema, annotations}]
    tools             jsonb NOT NULL DEFAULT '[]',
    -- The server's serverInfo (name, version) and the protocol version agreed.
    server_info       jsonb NOT NULL DEFAULT '{}',
    protocol_version  text,
    fetched_at        timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE mcp_tool_lists ENABLE ROW LEVEL SECURITY;
CREATE POLICY mcp_tool_lists_all ON mcp_tool_lists FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
