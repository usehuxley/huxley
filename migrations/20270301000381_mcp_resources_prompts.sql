-- An MCP server's resources, resource templates and prompts, listed with
-- its tools (ADR-141), for the workflow editor. Like the tools, runs never
-- read them.
ALTER TABLE mcp_tool_lists
    -- [{uri, name, title, description, mimeType}]
    ADD COLUMN resources jsonb NOT NULL DEFAULT '[]',
    -- [{uriTemplate, name, title, description, mimeType}]
    ADD COLUMN resource_templates jsonb NOT NULL DEFAULT '[]',
    -- [{name, title, description, arguments: [{name, description, required}]}]
    ADD COLUMN prompts jsonb NOT NULL DEFAULT '[]';
