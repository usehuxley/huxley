-- The Huxley agent's gateway side (design §6.10.4.4, §6.10.5, ADR-117,
-- ADR-123): its own CA, enrolment tokens and devices, and a database role
-- for the agent gateway that reaches only these tables.
--
-- The gateway connects with a login that is a member of
-- huxley_agent_gateway and nothing else. It can read the CA (to issue
-- device certificates), the one data key that seals the CA's key, and the
-- agent tables. It can't read secrets, workflows or anything else.

DO $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'huxley_agent_gateway') THEN
        CREATE ROLE huxley_agent_gateway NOLOGIN;
    END IF;
END
$$;
-- The migrating user may act as the gateway (tests, `huxley admin`); the
-- gateway's own login should be a member of this role only.
GRANT huxley_agent_gateway TO CURRENT_USER;

-- The agent CA: separate from the runner CA (§6.10.5.2). ECDSA P-384.
-- Rotates like the runner CA: two-year CAs, a new one after one year, the
-- old one trusted for the overlap.
CREATE TABLE agent_ca (
    id          uuid PRIMARY KEY,
    -- The organization whose data key seals the key (the root).
    org_id      uuid NOT NULL REFERENCES organizations (id),
    cert_pem    text NOT NULL,
    key_sealed  bytea NOT NULL,
    not_after   timestamptz NOT NULL,
    retire_at   timestamptz,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX agent_ca_created ON agent_ca (created_at DESC);

-- Enrolment tokens: per client organization, expiring, with a use limit.
-- Devices enrolled with one wait in `pending` unless its auto-approval rule
-- matches (§6.10.4.4).
CREATE TABLE agent_enrollment_tokens (
    id                uuid PRIMARY KEY,
    org_id            uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    name              text NOT NULL CHECK (length(name) BETWEEN 1 AND 200),
    token_hash        bytea NOT NULL UNIQUE,
    expires_at        timestamptz NOT NULL,
    max_uses          integer NOT NULL CHECK (max_uses BETWEEN 1 AND 100000),
    uses              integer NOT NULL DEFAULT 0 CHECK (uses >= 0),
    -- Auto-approve devices while uses <= auto_approve_max and the hostname
    -- matches (a glob such as ACME-*); null means every device is pending.
    auto_approve_max  integer CHECK (auto_approve_max IS NULL OR auto_approve_max >= 0),
    hostname_pattern  text CHECK (hostname_pattern IS NULL OR length(hostname_pattern) <= 200),
    revoked_at        timestamptz,
    created_by        uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at        timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX agent_enrollment_tokens_org ON agent_enrollment_tokens (org_id);

CREATE TYPE agent_device_status AS ENUM ('pending', 'active', 'quarantined', 'revoked');

CREATE TABLE agent_devices (
    id                   uuid PRIMARY KEY,
    org_id               uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    status               agent_device_status NOT NULL DEFAULT 'pending',
    -- Why it's quarantined (clone, hardware changed) or revoked.
    status_reason        text,
    hostname             text NOT NULL CHECK (length(hostname) BETWEEN 1 AND 255),
    os                   text NOT NULL CHECK (os IN ('windows', 'macos', 'linux')),
    os_version           text CHECK (length(os_version) <= 200),
    arch                 text CHECK (length(arch) <= 32),
    serial               text CHECK (length(serial) <= 200),
    -- SHA-384 over the hardware facts given at enrolment, for clone and
    -- re-image detection.
    hardware_hash        bytea,
    -- SHA-256 of the TPM endorsement key, when the device has one.
    tpm_ek_hash          bytea,
    -- The device's hybrid KEM public key (x25519+ml-kem-1024) and its
    -- fingerprint, for secrets sealed to it (§6.10.3.8).
    kem_public           bytea NOT NULL,
    kem_fingerprint      text NOT NULL,
    -- SHA-256 of the identity key's SubjectPublicKeyInfo: renewals must
    -- use the same key (it's hardware-backed where possible).
    identity_key_hash    bytea NOT NULL,
    -- The CSR sent at enrolment, kept until the first certificate is issued.
    pending_csr          text,
    -- Hash of the secret the agent polls its enrolment status with.
    poll_secret_hash     bytea,
    -- Only the latest certificate works (like runners).
    cert_serial          text,
    cert_expires_at      timestamptz,
    agent_version        text CHECK (length(agent_version) <= 64),
    -- What the agent reports its local ceiling to be (informational: the
    -- agent enforces it, §6.10.3.6).
    ceiling              text CHECK (ceiling IN ('inventory', 'scripts', 'scripts+adhoc')),
    -- The suites the agent supports, so a policy can't strand it.
    suites               text[] NOT NULL DEFAULT '{}',
    enrollment_token_id  uuid REFERENCES agent_enrollment_tokens (id) ON DELETE SET NULL,
    last_seen_at         timestamptz,
    last_ip              inet,
    approved_by          uuid REFERENCES users (id) ON DELETE SET NULL,
    approved_at          timestamptz,
    created_at           timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX agent_devices_org ON agent_devices (org_id, status);
CREATE UNIQUE INDEX agent_devices_cert_serial ON agent_devices (cert_serial) WHERE cert_serial IS NOT NULL;
CREATE INDEX agent_devices_hardware ON agent_devices (hardware_hash) WHERE hardware_hash IS NOT NULL;

-- What happened to devices, written by the gateway (which has no access to
-- the audit log); the engine copies these into the audit log and events.
CREATE TABLE agent_device_events (
    id          uuid PRIMARY KEY,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    device_id   uuid REFERENCES agent_devices (id) ON DELETE CASCADE,
    kind        text NOT NULL CHECK (kind ~ '^[a-z_.]{1,64}$'),
    detail      jsonb NOT NULL DEFAULT '{}' CHECK (pg_column_size(detail) <= 16384),
    ip          inet,
    forwarded_at timestamptz,
    created_at  timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX agent_device_events_unforwarded ON agent_device_events (created_at) WHERE forwarded_at IS NULL;
CREATE INDEX agent_device_events_device ON agent_device_events (device_id, created_at DESC);

-- Row security. The app sees agent rows in its scope; the CA only in the
-- system scope.
ALTER TABLE agent_ca ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_ca_system ON agent_ca FOR ALL TO huxley_app
    USING (current_setting('huxley.org_scope', true) = '*')
    WITH CHECK (current_setting('huxley.org_scope', true) = '*');

ALTER TABLE agent_enrollment_tokens ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_enrollment_tokens_scope ON agent_enrollment_tokens FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

ALTER TABLE agent_devices ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_devices_scope ON agent_devices FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

ALTER TABLE agent_device_events ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_device_events_scope ON agent_device_events FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- The gateway: least privilege, still scoped by org.
GRANT SELECT ON agent_ca TO huxley_agent_gateway;
CREATE POLICY agent_ca_gateway ON agent_ca FOR SELECT TO huxley_agent_gateway USING (true);

-- Only the data keys that seal agent CA keys.
GRANT SELECT ON data_keys TO huxley_agent_gateway;
CREATE POLICY data_keys_agent_gateway ON data_keys FOR SELECT TO huxley_agent_gateway
    USING (org_id IN (SELECT org_id FROM agent_ca));

GRANT SELECT, UPDATE (uses) ON agent_enrollment_tokens TO huxley_agent_gateway;
CREATE POLICY agent_enrollment_tokens_gateway ON agent_enrollment_tokens FOR ALL TO huxley_agent_gateway
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- No UPDATE of status: approving, quarantining and revoking are the
-- server's (audited) decisions.
GRANT SELECT, INSERT, UPDATE (pending_csr, poll_secret_hash, cert_serial,
    cert_expires_at, agent_version, ceiling, suites, last_seen_at, last_ip, hostname, os_version)
    ON agent_devices TO huxley_agent_gateway;
CREATE POLICY agent_devices_gateway ON agent_devices FOR ALL TO huxley_agent_gateway
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

GRANT SELECT, INSERT ON agent_device_events TO huxley_agent_gateway;
CREATE POLICY agent_device_events_gateway ON agent_device_events FOR ALL TO huxley_agent_gateway
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
