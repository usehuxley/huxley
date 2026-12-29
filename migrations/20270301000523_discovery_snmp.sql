-- SNMP for network discovery (ADR-158 §5, slice D5).

-- A vault item of kind `snmp`: its settings, which aren't secret (the
-- version, security level and protocols), next to the sealed secret (the
-- community, or the v3 keys). The v3 user name is the item's username.
ALTER TABLE vault_items DROP CONSTRAINT vault_items_kind_check;
ALTER TABLE vault_items
    ADD CONSTRAINT vault_items_kind_check CHECK (kind IN ('login', 'api_key', 'wifi', 'note', 'other', 'snmp')),
    ADD COLUMN snmp jsonb CHECK (snmp IS NULL OR jsonb_typeof(snmp) = 'object'),
    ADD CONSTRAINT vault_items_snmp_kind CHECK ((kind = 'snmp') = (snmp IS NOT NULL));

-- A scan's SNMP credentials: which vault item fills each slot of the job
-- (`{"snmp-1": item}`), to remember per device which one answered, and the
-- values sealed to the collector's key until it takes the job (then
-- cleared).
ALTER TABLE discovery_scans
    ADD COLUMN snmp_slots jsonb CHECK (snmp_slots IS NULL OR jsonb_typeof(snmp_slots) = 'object'),
    ADD COLUMN secrets    jsonb CHECK (secrets IS NULL OR jsonb_typeof(secrets) = 'object');
-- The gateway hands the sealed values over with the job, then clears them;
-- it can't open them (only the device's key can) and never sees the slots.
GRANT SELECT (secrets), UPDATE (secrets) ON discovery_scans TO huxley_agent_gateway;

-- The SNMP credential that last answered for a device is tried first.
CREATE INDEX discovered_devices_snmp_item ON discovered_devices (snmp_item_id) WHERE snmp_item_id IS NOT NULL;
