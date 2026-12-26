-- Tunnels through agents for database steps (ADR-151).

-- One row per device whose local config has [tunnels], made by the gateway
-- the first time the device reports it. Huxley can switch a device's
-- tunnels off (and back on), never on by itself: only the local config
-- turns them on.
CREATE TABLE agent_tunnels (
    device_id        uuid PRIMARY KEY REFERENCES agent_devices (id) ON DELETE CASCADE,
    org_id           uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    enabled          boolean NOT NULL DEFAULT true,
    changed_by       uuid REFERENCES users (id) ON DELETE SET NULL,
    changed_at       timestamptz,
    -- What the device last reported: whether any target is allowed, the
    -- sizes of its allowlists (never the entries), and its counters.
    allows_any       boolean NOT NULL DEFAULT false,
    local_entries    integer NOT NULL DEFAULT 0 CHECK (local_entries >= 0),
    pushed_entries   integer NOT NULL DEFAULT 0 CHECK (pushed_entries >= 0),
    pushed_version   bigint NOT NULL DEFAULT 0 CHECK (pushed_version >= 0),
    max_tunnels      integer NOT NULL DEFAULT 0 CHECK (max_tunnels >= 0),
    open_tunnels     integer NOT NULL DEFAULT 0 CHECK (open_tunnels >= 0),
    -- Since the device's network process started.
    opened           bigint NOT NULL DEFAULT 0 CHECK (opened >= 0),
    refused          bigint NOT NULL DEFAULT 0 CHECK (refused >= 0),
    first_seen_at    timestamptz NOT NULL DEFAULT now(),
    last_seen_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX agent_tunnels_org ON agent_tunnels (org_id);

ALTER TABLE agent_tunnels ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_tunnels_scope ON agent_tunnels FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- The gateway records what devices report, but can't switch tunnels on or
-- off.
GRANT SELECT, INSERT (device_id, org_id, allows_any, local_entries, pushed_entries,
    pushed_version, max_tunnels, open_tunnels, opened, refused),
    UPDATE (allows_any, local_entries, pushed_entries, pushed_version, max_tunnels,
    open_tunnels, opened, refused, last_seen_at)
    ON agent_tunnels TO huxley_agent_gateway;
CREATE POLICY agent_tunnels_gateway ON agent_tunnels FOR ALL TO huxley_agent_gateway
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- Which gateway replica holds each device's tunnel control stream, so the
-- engine dials the one that can reach it. A replica refreshes its rows
-- while the streams last; rows it didn't refresh lately are stale.
CREATE TABLE agent_tunnel_presence (
    device_id   uuid PRIMARY KEY REFERENCES agent_devices (id) ON DELETE CASCADE,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    -- The replica's internal broker address (host:port).
    replica     text NOT NULL CHECK (length(replica) BETWEEN 1 AND 255),
    -- Tells one control stream from the next on the same replica.
    stream_id   uuid NOT NULL,
    since       timestamptz NOT NULL DEFAULT now(),
    seen_at     timestamptz NOT NULL DEFAULT now()
);

ALTER TABLE agent_tunnel_presence ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_tunnel_presence_scope ON agent_tunnel_presence FOR SELECT TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
GRANT SELECT ON agent_tunnel_presence TO huxley_app;
GRANT SELECT, INSERT, UPDATE, DELETE ON agent_tunnel_presence TO huxley_agent_gateway;
CREATE POLICY agent_tunnel_presence_gateway ON agent_tunnel_presence FOR ALL TO huxley_agent_gateway
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- A client's tunnel allowlist, signed by its provider's root with
-- huxley-root (ADR-151). `draft` is what Huxley asks the root to sign;
-- `signed` is the newest the root signed, which devices of `org_id` fetch
-- and verify themselves. The version only goes up.
CREATE TABLE agent_tunnel_allowlists (
    org_id          uuid PRIMARY KEY REFERENCES organizations (id) ON DELETE CASCADE,
    provider_org_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    draft           jsonb,
    drafted_by      uuid REFERENCES users (id) ON DELETE SET NULL,
    drafted_at      timestamptz,
    version         bigint NOT NULL DEFAULT 0 CHECK (version >= 0),
    signed          jsonb,
    -- The signed list's entries (null: the list is lifted), for showing.
    allow           text[],
    uploaded_by     uuid REFERENCES users (id) ON DELETE SET NULL,
    uploaded_at     timestamptz
);
CREATE INDEX agent_tunnel_allowlists_provider ON agent_tunnel_allowlists (provider_org_id);

ALTER TABLE agent_tunnel_allowlists ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_tunnel_allowlists_scope ON agent_tunnel_allowlists FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[])
           OR provider_org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR provider_org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
GRANT SELECT (org_id, version, signed) ON agent_tunnel_allowlists TO huxley_agent_gateway;
CREATE POLICY agent_tunnel_allowlists_gateway ON agent_tunnel_allowlists FOR SELECT TO huxley_agent_gateway
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- Organizations below a device's whose steps may use its tunnels too
-- (ADR-151: by default only the device's own organization's may). Managed
-- with agent:manage at the device's organization; the gateway and the
-- engine check it, and the signed allowlist carries it to the device.
CREATE TABLE agent_tunnel_shares (
    device_id     uuid NOT NULL REFERENCES agent_devices (id) ON DELETE CASCADE,
    device_org_id uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    org_id        uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    created_by    uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at    timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (device_id, org_id),
    CHECK (org_id <> device_org_id)
);
CREATE INDEX agent_tunnel_shares_device_org ON agent_tunnel_shares (device_org_id);

ALTER TABLE agent_tunnel_shares ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_tunnel_shares_scope ON agent_tunnel_shares FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR device_org_id = ANY ((SELECT huxley_scope_ids())::uuid[])
           OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR device_org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- The gateway asks only whether a device is shared with an organization
-- that is still below the device's: no rows of shares or organizations.
CREATE FUNCTION huxley_tunnel_shared(device uuid, org uuid) RETURNS boolean
LANGUAGE sql STABLE SECURITY DEFINER SET search_path = public, pg_temp AS $$
    SELECT EXISTS (
        SELECT 1 FROM agent_tunnel_shares s, organizations c, organizations a
         WHERE s.device_id = device AND s.org_id = org
           AND c.id = s.org_id AND a.id = s.device_org_id
           AND c.path <@ a.path AND c.id <> a.id)
$$;
REVOKE EXECUTE ON FUNCTION huxley_tunnel_shared(uuid, uuid) FROM PUBLIC;
GRANT EXECUTE ON FUNCTION huxley_tunnel_shared(uuid, uuid) TO huxley_agent_gateway;
