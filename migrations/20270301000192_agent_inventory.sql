-- Device inventory from the Huxley agent (design §6.10.4.7): the latest
-- snapshot per device, written by the gateway after checking it against a
-- strict schema, and turned into CMDB assets by the server (source
-- `huxley_agent`, the same matching and merging as asset sync).

CREATE TABLE agent_inventory (
    device_id     uuid PRIMARY KEY REFERENCES agent_devices (id) ON DELETE CASCADE,
    org_id        uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    data          jsonb NOT NULL CHECK (pg_column_size(data) <= 1048576),
    -- SHA-384 of the JSON as received, to tell when it changed.
    hash          bytea NOT NULL,
    collected_at  timestamptz NOT NULL,
    received_at   timestamptz NOT NULL DEFAULT now(),
    -- When the server last turned it into the CMDB asset.
    synced_at     timestamptz,
    sync_problem  text
);
CREATE INDEX agent_inventory_unsynced ON agent_inventory (received_at)
    WHERE synced_at IS NULL OR synced_at < received_at;

-- The CMDB asset a device's inventory is kept on.
ALTER TABLE agent_devices ADD COLUMN asset_id uuid REFERENCES assets (id) ON DELETE SET NULL;

ALTER TABLE agent_inventory ENABLE ROW LEVEL SECURITY;
CREATE POLICY agent_inventory_scope ON agent_inventory FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

GRANT SELECT, INSERT, UPDATE (data, hash, collected_at, received_at) ON agent_inventory TO huxley_agent_gateway;
CREATE POLICY agent_inventory_gateway ON agent_inventory FOR ALL TO huxley_agent_gateway
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));
