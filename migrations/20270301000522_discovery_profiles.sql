-- Network discovery profiles, collectors and schedules (ADR-158, slice D4).

-- What a profile's scans do, beyond D1's columns: how long a collector has
-- to take a job before the next one gets it, and whether to read web
-- pages' titles. Sizes match what a signed job may carry.
ALTER TABLE discovery_profiles
    ADD COLUMN pickup_secs integer NOT NULL DEFAULT 120 CHECK (pickup_secs BETWEEN 30 AND 3600),
    ADD COLUMN http_head   boolean NOT NULL DEFAULT false,
    ADD COLUMN updated_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    ADD COLUMN updated_at  timestamptz NOT NULL DEFAULT now(),
    ADD CONSTRAINT discovery_profiles_sizes CHECK (
        cardinality(ranges) <= 64 AND cardinality(exclude) <= 64
        AND cardinality(methods) <= 16 AND cardinality(tcp_ports) <= 64
        AND cardinality(collectors) <= 8);

-- A profile's scan, and the ones it was handed on to when a collector
-- didn't take it in time.
ALTER TABLE discovery_scans
    -- What was asked for (huxley_agent_gateway::scans::NewScan), to hand
    -- the same scan to the next collector.
    ADD COLUMN request    jsonb CHECK (request IS NULL OR jsonb_typeof(request) = 'object'),
    -- Hand it to the next collector if it isn't taken by then.
    ADD COLUMN pickup_by  timestamptz,
    -- The first scan of the chain (itself for the first).
    ADD COLUMN chain_id   uuid,
    ADD COLUMN reissued_as uuid REFERENCES discovery_scans (id) ON DELETE SET NULL;
CREATE INDEX discovery_scans_pickup ON discovery_scans (pickup_by)
    WHERE pickup_by IS NOT NULL AND status IN ('queued', 'delivered');
CREATE INDEX discovery_scans_chain ON discovery_scans (chain_id) WHERE chain_id IS NOT NULL;
CREATE INDEX discovery_scans_step ON discovery_scans (run_id, step_key, attempt) WHERE run_id IS NOT NULL;
CREATE INDEX discovery_scans_profile ON discovery_scans (profile_id, created_at DESC) WHERE profile_id IS NOT NULL;

-- `core.discovery.missing_devices` announces each device once.
CREATE INDEX discovered_devices_last_seen ON discovered_devices (org_id, last_seen)
    WHERE missing_since IS NULL AND status <> 'ignored';
