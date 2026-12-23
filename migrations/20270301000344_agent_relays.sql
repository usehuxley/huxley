-- Agent relays (ADR-138): enrolled agents with [relay] in their local
-- config, forwarding CONNECT tunnels to the gateway for devices without
-- internet access. One row per relay device, made by the gateway the first
-- time the device reports itself as a relay.
CREATE TABLE agent_relays (
    device_id            uuid PRIMARY KEY REFERENCES agent_devices (id) ON DELETE CASCADE,
    org_id               uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    -- Switched off by an administrator (the relay stops forwarding at its
    -- next heartbeat). Huxley can switch a relay off, never on: relaying is
    -- turned on only in the device's local config.
    enabled              boolean NOT NULL DEFAULT true,
    changed_by           uuid REFERENCES users (id) ON DELETE SET NULL,
    changed_at           timestamptz,
    -- What the relay last reported.
    listen               text NOT NULL CHECK (length(listen) BETWEEN 1 AND 255),
    max_connections      integer NOT NULL CHECK (max_connections >= 0),
    max_per_source       integer NOT NULL CHECK (max_per_source >= 0),
    idle_timeout_secs    integer NOT NULL CHECK (idle_timeout_secs >= 0),
    active_connections   integer NOT NULL DEFAULT 0 CHECK (active_connections >= 0),
    -- Since the relay process started.
    accepted_connections bigint NOT NULL DEFAULT 0 CHECK (accepted_connections >= 0),
    refused_connections  bigint NOT NULL DEFAULT 0 CHECK (refused_connections >= 0),
    first_seen_at        timestamptz NOT NULL DEFAULT now(),
    last_seen_at         timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX agent_relays_org ON agent_relays (org_id);

-- Which relay a device last connected through, as the device reports it
-- (attribution only: the relay names itself). Not a foreign key: a device
-- may name a relay in another organization, or one that's gone.
ALTER TABLE agent_devices
    ADD COLUMN via_relay_id uuid,
    ADD COLUMN via_relay_at timestamptz;
CREATE INDEX agent_devices_via_relay ON agent_devices (via_relay_id) WHERE via_relay_id IS NOT NULL;

ALTER TABLE agent_relays ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_relays_scope ON agent_relays FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- The gateway records what relays report, but can't switch them on or off.
GRANT SELECT, INSERT (device_id, org_id, listen, max_connections, max_per_source,
    idle_timeout_secs, active_connections, accepted_connections, refused_connections),
    UPDATE (listen, max_connections, max_per_source, idle_timeout_secs,
    active_connections, accepted_connections, refused_connections, last_seen_at)
    ON agent_relays TO huxley_agent_gateway;
CREATE POLICY agent_relays_gateway ON agent_relays FOR ALL TO huxley_agent_gateway
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

GRANT UPDATE (via_relay_id, via_relay_at) ON agent_devices TO huxley_agent_gateway;
