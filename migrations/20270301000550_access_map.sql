-- The access map (sc-390, ADR-160): an organization's SaaS connections,
-- identities, apps, agents, tenants, systems and data stores, and who can
-- act as or reach what. Scores, hubs, escalation paths and compromise
-- simulations are worked out when read (huxley_grc::access::analysis).

CREATE TABLE grc_access_nodes (
    id                       uuid PRIMARY KEY,
    org_id                   uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    kind                     text NOT NULL
                               CHECK (kind IN ('identity', 'app', 'connection', 'agent', 'tenant', 'system', 'data_store')),
    name                     text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 200),
    description              text CHECK (length(description) <= 2000),
    auth_mechanism           text CHECK (auth_mechanism IN ('oauth_delegated', 'oauth_app_only', 'api_key', 'basic',
                               'bearer_token', 'service_account', 'saml_app', 'oidc_app', 'agent_certificate',
                               'certificate', 'ssh_key', 'password', 'none', 'unknown')),
    privilege                text CHECK (privilege IN ('none', 'read', 'write', 'admin', 'owner')),
    granted_scopes           text[] NOT NULL DEFAULT '{}' CHECK (cardinality(granted_scopes) <= 200),
    -- Empty: not known.
    used_scopes              text[] NOT NULL DEFAULT '{}' CHECK (cardinality(used_scopes) <= 200),
    tenancy                  text CHECK (tenancy IN ('single_client', 'multi_tenant', 'msp_wide')),
    credential_storage       text CHECK (credential_storage IN ('huxley_vault', 'huxley_connection', 'vendor',
                               'local_device', 'hardware_backed', 'none', 'unknown')),
    credential_lifetime_days integer CHECK (credential_lifetime_days BETWEEN 0 AND 36500),
    rotation_days            integer CHECK (rotation_days BETWEEN 1 AND 3650),
    last_rotated_on          date,
    credential_expires_on    date,
    mfa                      text CHECK (mfa IN ('enforced', 'conditional_access', 'not_enforced', 'not_applicable', 'unknown')),
    admin_consent            boolean NOT NULL DEFAULT false,
    data_classification      text CHECK (data_classification IN ('none', 'public', 'internal', 'confidential', 'restricted')),
    criticality              text CHECK (criticality IN ('low', 'medium', 'high', 'critical')),
    internet_exposed         boolean NOT NULL DEFAULT false,
    owner_id                 uuid REFERENCES users (id) ON DELETE SET NULL,
    vendor_id                uuid REFERENCES grc_vendors (id) ON DELETE SET NULL,
    asset_id                 uuid REFERENCES assets (id) ON DELETE SET NULL,
    status                   text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'disabled')),
    last_used_at             timestamptz,
    notes                    text CHECK (length(notes) <= 10000),
    -- Where it came from: by hand, or imported from Huxley's own records.
    source                   text NOT NULL DEFAULT 'manual'
                               CHECK (source IN ('manual', 'huxley', 'connection', 'agent_device', 'vendor', 'asset', 'integration', 'device')),
    -- The record it was imported from (a connection, agent device, …);
    -- for `huxley`, NULL; for `integration` and `device`, the integration
    -- or the agent device.
    source_ref               uuid,
    created_by               uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at               timestamptz NOT NULL DEFAULT now(),
    updated_at               timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX grc_access_nodes_org ON grc_access_nodes (org_id, kind);
CREATE UNIQUE INDEX grc_access_nodes_source ON grc_access_nodes (org_id, source, coalesce(source_ref, '00000000-0000-0000-0000-000000000000'::uuid))
    WHERE source <> 'manual';

CREATE TABLE grc_access_edges (
    id           uuid PRIMARY KEY,
    org_id       uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    from_node    uuid NOT NULL REFERENCES grc_access_nodes (id) ON DELETE CASCADE,
    to_node      uuid NOT NULL REFERENCES grc_access_nodes (id) ON DELETE CASCADE,
    kind         text NOT NULL CHECK (kind IN ('can_act_as', 'has_scope_on', 'stores_credential_for', 'runs_on', 'federates')),
    privilege    text CHECK (privilege IN ('none', 'read', 'write', 'admin', 'owner')),
    scopes       text[] NOT NULL DEFAULT '{}' CHECK (cardinality(scopes) <= 200),
    used_scopes  text[] NOT NULL DEFAULT '{}' CHECK (cardinality(used_scopes) <= 200),
    notes        text CHECK (length(notes) <= 2000),
    -- Imported edges are refreshed on the next import; manual ones aren't touched.
    imported     boolean NOT NULL DEFAULT false,
    created_by   uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now(),
    CHECK (from_node <> to_node),
    UNIQUE (from_node, to_node, kind)
);
CREATE INDEX grc_access_edges_org ON grc_access_edges (org_id);
CREATE INDEX grc_access_edges_to ON grc_access_edges (to_node);

ALTER TABLE grc_access_nodes ENABLE ROW LEVEL SECURITY;
ALTER TABLE grc_access_edges ENABLE ROW LEVEL SECURITY;
DO $$
DECLARE t text;
BEGIN
    FOREACH t IN ARRAY ARRAY['grc_access_nodes', 'grc_access_edges'] LOOP
        EXECUTE format(
            'CREATE POLICY %I ON %I FOR ALL TO huxley_app
               USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
               WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))',
            t || '_all', t);
    END LOOP;
END $$;
