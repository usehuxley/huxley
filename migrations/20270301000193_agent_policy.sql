-- The org root key and signed policies (design §6.10.3.2, §6.10.3.5).
-- The root's private key is never here: only its public key, registered
-- once by an admin of the provider organization, and policies the root
-- signed offline. Rotations arrive as a policy signed by both roots.

CREATE TABLE agent_roots (
    -- The provider organization whose devices trust this root.
    org_id         uuid PRIMARY KEY REFERENCES organizations (id) ON DELETE CASCADE,
    -- `<suite>:<base64url>`, as agents pin it.
    public_key     text NOT NULL,
    fingerprint    text NOT NULL,
    -- offline (hardware keys) or kms (§6.10.3.2), shown in the portal.
    custody        text NOT NULL CHECK (custody IN ('offline', 'kms')),
    registered_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    registered_at  timestamptz NOT NULL DEFAULT now(),
    rotated_at     timestamptz
);

CREATE TABLE agent_policies (
    org_id       uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    version      bigint NOT NULL CHECK (version > 0),
    -- The signed object exactly as uploaded (verified on upload).
    signed       jsonb NOT NULL CHECK (pg_column_size(signed) <= 4194304),
    uploaded_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at   timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (org_id, version)
);

-- Which provider's root and policy apply to a device: set by the server
-- when it makes a token (the gateway can't read the organization tree).
ALTER TABLE agent_enrollment_tokens ADD COLUMN provider_org_id uuid REFERENCES organizations (id) ON DELETE CASCADE;
ALTER TABLE agent_devices ADD COLUMN provider_org_id uuid REFERENCES organizations (id) ON DELETE CASCADE;

ALTER TABLE agent_roots ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_roots_scope ON agent_roots FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
ALTER TABLE agent_policies ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_policies_scope ON agent_policies FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- The gateway hands out policies; it can't write them.
GRANT SELECT ON agent_policies TO huxley_agent_gateway;
CREATE POLICY agent_policies_gateway ON agent_policies FOR SELECT TO huxley_agent_gateway
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
