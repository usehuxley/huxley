-- Relay lists per site (sc-288). A device belongs to a site through the CRM
-- asset it's linked to (agent_devices.asset_id → assets.site_id). A device
-- at a site with a list gets that list instead of its organization's.
CREATE TABLE agent_site_relay_lists (
    site_id    uuid PRIMARY KEY REFERENCES crm_sites (id) ON DELETE CASCADE,
    -- The site's organization, for row-level security.
    org_id     uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    -- host:port, tried in order.
    relays     text[] NOT NULL CHECK (cardinality(relays) BETWEEN 1 AND 16),
    changed_by uuid REFERENCES users (id) ON DELETE SET NULL,
    changed_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX agent_site_relay_lists_org ON agent_site_relay_lists (org_id);

ALTER TABLE agent_site_relay_lists ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_site_relay_lists_scope ON agent_site_relay_lists FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- The gateway only reads them, and finds a device's site through its asset.
GRANT SELECT ON agent_site_relay_lists TO huxley_agent_gateway;
CREATE POLICY agent_site_relay_lists_gateway ON agent_site_relay_lists FOR SELECT TO huxley_agent_gateway
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

GRANT SELECT (id, org_id, site_id) ON assets TO huxley_agent_gateway;
CREATE POLICY assets_agent_gateway ON assets FOR SELECT TO huxley_agent_gateway
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
