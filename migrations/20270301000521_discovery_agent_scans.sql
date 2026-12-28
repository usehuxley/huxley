-- Network discovery through agents (ADR-158, slice D3): signed scan jobs,
-- what collectors report, and their results as they arrive.

-- The provider's switch for the next policy draft: discovery at all. Off
-- until an admin turns it on and the root signs a policy that says so.
ALTER TABLE agent_policy_rules ADD COLUMN discovery_enabled boolean NOT NULL DEFAULT false;

-- One row per device whose local config has [discovery], made by the
-- gateway the first time the device reports it: what it allows (sizes
-- only, never the networks) and what its scan process can do.
CREATE TABLE agent_discovery (
    device_id        uuid PRIMARY KEY REFERENCES agent_devices (id) ON DELETE CASCADE,
    org_id           uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    enabled          boolean NOT NULL DEFAULT false,
    allow_count      integer NOT NULL DEFAULT 0 CHECK (allow_count >= 0),
    exclude_count    integer NOT NULL DEFAULT 0 CHECK (exclude_count >= 0),
    max_hosts        integer NOT NULL DEFAULT 0 CHECK (max_hosts >= 0),
    max_rate_pps     integer NOT NULL DEFAULT 0 CHECK (max_rate_pps >= 0),
    icmp             boolean NOT NULL DEFAULT false,
    methods          text[] NOT NULL DEFAULT '{}' CHECK (cardinality(methods) <= 16),
    running_scan_id  uuid,
    scanner          boolean NOT NULL DEFAULT false,
    first_seen_at    timestamptz NOT NULL DEFAULT now(),
    last_seen_at     timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX agent_discovery_org ON agent_discovery (org_id);
ALTER TABLE agent_discovery ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_discovery_scope ON agent_discovery FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
GRANT SELECT, INSERT (device_id, org_id, enabled, allow_count, exclude_count, max_hosts,
    max_rate_pps, icmp, methods, running_scan_id, scanner),
    UPDATE (enabled, allow_count, exclude_count, max_hosts, max_rate_pps, icmp, methods,
    running_scan_id, scanner, last_seen_at)
    ON agent_discovery TO huxley_agent_gateway;
CREATE POLICY agent_discovery_gateway ON agent_discovery FOR ALL TO huxley_agent_gateway
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- A collector's scan: the signed job it was sent, and how its results
-- are arriving.
ALTER TABLE discovery_scans
    -- huxley_agent_crypto::Signed `discovery v1` (none for ingested scans).
    ADD COLUMN job            jsonb,
    ADD COLUMN ranges         text[] NOT NULL DEFAULT '{}' CHECK (cardinality(ranges) <= 64),
    ADD COLUMN methods        text[] NOT NULL DEFAULT '{}' CHECK (cardinality(methods) <= 16),
    -- What the device's own config didn't allow (never probed).
    ADD COLUMN refused_ranges text[] NOT NULL DEFAULT '{}' CHECK (cardinality(refused_ranges) <= 256),
    ADD COLUMN expires_at     timestamptz,
    -- The job's own limit: a scan quiet for longer than this after it was
    -- due has stopped.
    ADD COLUMN max_duration_secs integer CHECK (max_duration_secs BETWEEN 1 AND 86400),
    ADD COLUMN delivered_at   timestamptz,
    -- The last results piece's number, once it has arrived.
    ADD COLUMN last_seq       integer CHECK (last_seq BETWEEN 0 AND 255),
    ADD COLUMN chunks         integer NOT NULL DEFAULT 0 CHECK (chunks BETWEEN 0 AND 256),
    ADD COLUMN hosts          integer NOT NULL DEFAULT 0 CHECK (hosts >= 0),
    -- When `discovery.scan_finished` was raised (once).
    ADD COLUMN announced_at   timestamptz,
    ADD COLUMN created_by     uuid REFERENCES users (id) ON DELETE SET NULL;
ALTER TABLE discovery_scans DROP CONSTRAINT discovery_scans_status_check;
ALTER TABLE discovery_scans ADD CONSTRAINT discovery_scans_status_check
    CHECK (status IN ('queued', 'delivered', 'accepted', 'running', 'succeeded', 'failed',
                      'timed_out', 'rejected', 'expired'));
CREATE INDEX discovery_scans_device_open ON discovery_scans (device_id, created_at)
    WHERE status IN ('queued', 'delivered', 'accepted', 'running');

-- The gateway hands out a device's queued jobs and records what the device
-- says. It can't make or change a job, and it can only add results.
GRANT SELECT (id, org_id, site_id, profile_id, device_id, status, reason, job, expires_at, last_seq,
    chunks, hosts, announced_at, finished_at, picked_up_at, stats, refused_ranges, created_at)
    ON discovery_scans TO huxley_agent_gateway;
GRANT UPDATE (status, reason, stats, refused_ranges, picked_up_at, delivered_at, finished_at,
    last_seq, chunks, hosts, announced_at)
    ON discovery_scans TO huxley_agent_gateway;
CREATE POLICY discovery_scans_gateway_select ON discovery_scans FOR SELECT TO huxley_agent_gateway
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
CREATE POLICY discovery_scans_gateway_update ON discovery_scans FOR UPDATE TO huxley_agent_gateway
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
GRANT INSERT ON discovery_scan_chunks TO huxley_agent_gateway;
CREATE POLICY discovery_scan_chunks_gateway ON discovery_scan_chunks FOR INSERT TO huxley_agent_gateway
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- Whether the client still allows discovery, so the gateway tells a
-- device to stop polling, and holds back jobs once it's switched off.
GRANT SELECT (org_id, enabled) ON discovery_settings TO huxley_agent_gateway;
CREATE POLICY discovery_settings_gateway ON discovery_settings FOR SELECT TO huxley_agent_gateway
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
GRANT SELECT (org_id, discovery_allowed) ON agent_client_controls TO huxley_agent_gateway;
CREATE POLICY agent_client_controls_gateway ON agent_client_controls FOR SELECT TO huxley_agent_gateway
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- The gateway announces a scan's start and end, besides agent.* events.
DROP POLICY events_outbox_agent_gateway ON events_outbox;
CREATE POLICY events_outbox_agent_gateway ON events_outbox FOR INSERT TO huxley_agent_gateway
    WITH CHECK ((event_type LIKE 'agent.%' OR event_type IN ('discovery.scan_started', 'discovery.scan_finished'))
                AND org_id IS NOT NULL
                AND ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[])));
