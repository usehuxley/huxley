-- Network discovery (ADR-158, sc-357 slice D1): the asset types devices
-- that can't run an agent become, how assets are recognised by their MAC
-- addresses, discovered relationships, and the tables discovery keeps
-- what it found in.

-- ---------------------------------------------------------------------------
-- Asset types
-- ---------------------------------------------------------------------------

-- A Lucide icon name for each type, so lists and maps can show it.
ALTER TABLE cmdb_asset_types ADD COLUMN icon text NOT NULL DEFAULT 'box'
    CHECK (icon ~ '^[a-z0-9-]{1,40}$');

UPDATE cmdb_asset_types SET name = n.name, icon = n.icon
  FROM (VALUES
      ('workstation', 'Workstation', 'monitor'),
      ('server', 'Server', 'server'),
      ('network_device', 'Other Network Device', 'network'),
      ('printer', 'Printer', 'printer'),
      ('mobile_device', 'Mobile Device', 'smartphone'),
      ('saas_tenant', 'SaaS Tenant', 'cloud'),
      ('license', 'License', 'key-round'),
      ('domain', 'Domain', 'globe'),
      ('certificate', 'Certificate', 'shield-check'),
      ('application', 'Application', 'app-window'),
      ('other', 'Other', 'box')
  ) AS n (key, name, icon)
 WHERE cmdb_asset_types.key = n.key AND cmdb_asset_types.is_system;

-- Devices discovery finds. Each has an IP address, a MAC address and
-- firmware, plus its own fields.
INSERT INTO cmdb_asset_types (id, key, name, icon, fields, is_system, position) VALUES
    (gen_random_uuid(), 'switch', 'Switch', 'ethernet-port', '[
        {"key":"ip_address","label":"Management IP","fieldType":"text"},
        {"key":"mac_address","label":"MAC address","fieldType":"text"},
        {"key":"firmware","label":"Firmware","fieldType":"text"},
        {"key":"port_count","label":"Ports","fieldType":"number"},
        {"key":"management_url","label":"Management URL","fieldType":"text"},
        {"key":"stack_members","label":"Stack members","fieldType":"number"}]', true, 31),
    (gen_random_uuid(), 'router', 'Router', 'router', '[
        {"key":"ip_address","label":"Management IP","fieldType":"text"},
        {"key":"mac_address","label":"MAC address","fieldType":"text"},
        {"key":"firmware","label":"Firmware","fieldType":"text"},
        {"key":"wan_ip","label":"WAN IP","fieldType":"text"},
        {"key":"management_url","label":"Management URL","fieldType":"text"}]', true, 32),
    (gen_random_uuid(), 'firewall', 'Firewall', 'brick-wall', '[
        {"key":"ip_address","label":"Management IP","fieldType":"text"},
        {"key":"mac_address","label":"MAC address","fieldType":"text"},
        {"key":"firmware","label":"Firmware","fieldType":"text"},
        {"key":"wan_ip","label":"WAN IP","fieldType":"text"},
        {"key":"management_url","label":"Management URL","fieldType":"text"},
        {"key":"ha_role","label":"HA role","fieldType":"select","options":[
            {"value":"standalone","label":"Standalone"},{"value":"primary","label":"Primary"},
            {"value":"secondary","label":"Secondary"}]}]', true, 33),
    (gen_random_uuid(), 'access_point', 'Access Point', 'wifi', '[
        {"key":"ip_address","label":"IP address","fieldType":"text"},
        {"key":"mac_address","label":"MAC address","fieldType":"text"},
        {"key":"firmware","label":"Firmware","fieldType":"text"},
        {"key":"controller","label":"Controller","fieldType":"text"},
        {"key":"ssids","label":"SSIDs","fieldType":"text"}]', true, 34),
    (gen_random_uuid(), 'ups', 'UPS', 'battery-charging', '[
        {"key":"ip_address","label":"IP address","fieldType":"text"},
        {"key":"mac_address","label":"MAC address","fieldType":"text"},
        {"key":"firmware","label":"Firmware","fieldType":"text"},
        {"key":"battery_status","label":"Battery status","fieldType":"text"},
        {"key":"runtime_minutes","label":"Runtime (minutes)","fieldType":"number"},
        {"key":"load_percent","label":"Load (%)","fieldType":"number"},
        {"key":"battery_replaced_on","label":"Battery replaced on","fieldType":"date"}]', true, 41),
    (gen_random_uuid(), 'nas', 'NAS', 'hard-drive', '[
        {"key":"ip_address","label":"IP address","fieldType":"text"},
        {"key":"mac_address","label":"MAC address","fieldType":"text"},
        {"key":"firmware","label":"Firmware","fieldType":"text"},
        {"key":"capacity_tb","label":"Capacity (TB)","fieldType":"number"},
        {"key":"raid_level","label":"RAID level","fieldType":"text"}]', true, 42),
    (gen_random_uuid(), 'camera', 'Camera', 'cctv', '[
        {"key":"ip_address","label":"IP address","fieldType":"text"},
        {"key":"mac_address","label":"MAC address","fieldType":"text"},
        {"key":"firmware","label":"Firmware","fieldType":"text"},
        {"key":"nvr","label":"Recorder (NVR)","fieldType":"text"}]', true, 43),
    (gen_random_uuid(), 'voip_phone', 'VoIP Phone', 'phone', '[
        {"key":"ip_address","label":"IP address","fieldType":"text"},
        {"key":"mac_address","label":"MAC address","fieldType":"text"},
        {"key":"firmware","label":"Firmware","fieldType":"text"},
        {"key":"extension","label":"Extension","fieldType":"text"},
        {"key":"sip_server","label":"SIP server","fieldType":"text"}]', true, 44),
    (gen_random_uuid(), 'iot_device', 'IoT Device', 'cpu', '[
        {"key":"ip_address","label":"IP address","fieldType":"text"},
        {"key":"mac_address","label":"MAC address","fieldType":"text"},
        {"key":"firmware","label":"Firmware","fieldType":"text"},
        {"key":"category","label":"Category","fieldType":"select","options":[
            {"value":"smart_tv","label":"Smart TV"},{"value":"speaker","label":"Speaker"},
            {"value":"building_control","label":"Building control"},{"value":"sensor","label":"Sensor"},
            {"value":"other","label":"Other"}]}]', true, 45),
    (gen_random_uuid(), 'unknown_device', 'Unidentified Device', 'circle-question-mark', '[
        {"key":"ip_address","label":"IP address","fieldType":"text"},
        {"key":"mac_address","label":"MAC address","fieldType":"text"},
        {"key":"firmware","label":"Firmware","fieldType":"text"}]', true, 990);

-- Printers gain what discovery reads from them.
UPDATE cmdb_asset_types SET fields = fields || '[
        {"key":"mac_address","label":"MAC address","fieldType":"text"},
        {"key":"firmware","label":"Firmware","fieldType":"text"},
        {"key":"page_count","label":"Page count","fieldType":"number"},
        {"key":"toner_low","label":"Toner low","fieldType":"boolean"}]'::jsonb,
       version = version + 1
 WHERE key = 'printer' AND is_system;

-- "Other network device" no longer has a role: assets that had one move to
-- the type for it (no back-compat before 1.0, ADR-158 Q4).
UPDATE assets a
   SET type_id = t.id,
       attributes = a.attributes - 'device_role',
       field_sources = a.field_sources - 'attributes.device_role',
       updated_at = now(),
       version = a.version + 1
  FROM cmdb_asset_types old, cmdb_asset_types t
 WHERE old.key = 'network_device' AND a.type_id = old.id
   AND t.key = a.attributes ->> 'device_role'
   AND t.key IN ('firewall', 'switch', 'router', 'access_point');
UPDATE assets a
   SET attributes = a.attributes - 'device_role',
       field_sources = a.field_sources - 'attributes.device_role'
  FROM cmdb_asset_types old
 WHERE old.key = 'network_device' AND a.type_id = old.id AND a.attributes ? 'device_role';
UPDATE cmdb_asset_types SET fields = '[
        {"key":"ip_address","label":"Management IP","fieldType":"text"},
        {"key":"mac_address","label":"MAC address","fieldType":"text"},
        {"key":"firmware","label":"Firmware","fieldType":"text"}]'::jsonb,
       version = version + 1
 WHERE key = 'network_device' AND is_system;

-- Replacement forecasts for the new hardware (like Network device's).
INSERT INTO adv_lifecycle_rules (asset_type_id, replace_after_years)
SELECT id, CASE key WHEN 'ups' THEN 5 WHEN 'voip_phone' THEN 5 WHEN 'camera' THEN 5
                    WHEN 'iot_device' THEN 5 WHEN 'nas' THEN 5 ELSE 7 END
  FROM cmdb_asset_types
 WHERE key IN ('switch', 'router', 'firewall', 'access_point', 'ups', 'nas', 'camera', 'voip_phone', 'iot_device')
ON CONFLICT (asset_type_id) DO NOTHING;

-- ---------------------------------------------------------------------------
-- Identity: what else recognises an asset besides its serial and hostname
-- ---------------------------------------------------------------------------

-- MAC addresses (universally administered ones only) and SNMP engine IDs
-- seen on an asset, and who saw them. One asset per value per
-- organization, so a discovered device with an agent matches the agent's
-- asset instead of becoming a second one.
CREATE TABLE cmdb_asset_identifiers (
    asset_id   uuid NOT NULL REFERENCES assets (id) ON DELETE CASCADE,
    org_id     uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    kind       text NOT NULL CHECK (kind IN ('mac', 'snmp_engine_id')),
    -- MACs as `aa:bb:cc:dd:ee:ff`; engine IDs as lowercase hex.
    value      text NOT NULL CHECK (length(value) BETWEEN 1 AND 128),
    -- `huxley_agent`, `huxley_discovery` or `manual`.
    source     text NOT NULL CHECK (source ~ '^[a-z][a-z0-9_]{0,31}$'),
    last_seen  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (org_id, kind, value)
);
CREATE INDEX cmdb_asset_identifiers_asset ON cmdb_asset_identifiers (asset_id);
ALTER TABLE cmdb_asset_identifiers ENABLE ROW LEVEL SECURITY;
CREATE POLICY cmdb_asset_identifiers_all ON cmdb_asset_identifiers FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- The MACs agents already reported, for devices that have an asset.
INSERT INTO cmdb_asset_identifiers (asset_id, org_id, kind, value, source, last_seen)
SELECT DISTINCT ON (a.org_id, m.mac) a.id, a.org_id, 'mac', m.mac, 'huxley_agent', i.received_at
  FROM agent_inventory i
  JOIN agent_devices d ON d.id = i.device_id
  JOIN assets a ON a.id = d.asset_id
 CROSS JOIN LATERAL (
       SELECT h::macaddr::text AS mac
         FROM jsonb_array_elements(CASE WHEN jsonb_typeof(i.data -> 'network') = 'array'
                                        THEN i.data -> 'network' ELSE '[]'::jsonb END) n,
              LATERAL (SELECT lower(regexp_replace(coalesce(n ->> 'mac', ''), '[^0-9A-Fa-f]', '', 'g')) AS h) x
        WHERE length(h) = 12
          AND h <> '000000000000'
          -- Universally administered and unicast: the low two bits of the
          -- first octet are clear.
          AND (('x' || substr(h, 1, 2))::bit(8) & b'00000011') = b'00000000'
       ) m
 ORDER BY a.org_id, m.mac, i.received_at DESC
ON CONFLICT DO NOTHING;

-- ---------------------------------------------------------------------------
-- Relationships discovery finds
-- ---------------------------------------------------------------------------

-- Who made an edge: NULL is a person; `huxley_discovery` edges are made
-- and removed by discovery only, and people's edges are never touched.
-- details: {fromPort, toPort, vlan, via: lldp|cdp|fdb}.
ALTER TABLE cmdb_relationships
    ADD COLUMN source text CHECK (source IS NULL OR source ~ '^[a-z][a-z0-9_]{0,31}$'),
    ADD COLUMN details jsonb CHECK (details IS NULL OR jsonb_typeof(details) = 'object'),
    ADD COLUMN last_seen timestamptz;

-- ---------------------------------------------------------------------------
-- Discovery
-- ---------------------------------------------------------------------------

-- The MSP's opt-in for each client, off by default (ADR-158 §8).
CREATE TABLE discovery_settings (
    org_id      uuid PRIMARY KEY REFERENCES organizations (id) ON DELETE CASCADE,
    enabled     boolean NOT NULL DEFAULT false,
    changed_by  uuid REFERENCES users (id) ON DELETE SET NULL,
    changed_at  timestamptz NOT NULL DEFAULT now()
);
ALTER TABLE discovery_settings ENABLE ROW LEVEL SECURITY;
CREATE POLICY discovery_settings_all ON discovery_settings FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- The client's own off switch, from the portal.
ALTER TABLE agent_client_controls ADD COLUMN discovery_allowed boolean NOT NULL DEFAULT true;

-- What to scan at a site, and with which agents (collectors, in order).
CREATE TABLE discovery_profiles (
    id                 uuid PRIMARY KEY,
    org_id             uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    site_id            uuid REFERENCES crm_sites (id) ON DELETE SET NULL,
    name               text NOT NULL CHECK (length(btrim(name)) BETWEEN 1 AND 100),
    ranges             cidr[] NOT NULL DEFAULT '{}',
    exclude            cidr[] NOT NULL DEFAULT '{}',
    methods            text[] NOT NULL DEFAULT '{neighbours,nudge,icmp,tcp}',
    tcp_ports          integer[] NOT NULL DEFAULT '{}',
    snmp_items         uuid[] NOT NULL DEFAULT '{}' CHECK (cardinality(snmp_items) <= 4),
    rate_pps           integer NOT NULL DEFAULT 25 CHECK (rate_pps BETWEEN 1 AND 1000),
    max_duration_secs  integer NOT NULL DEFAULT 900 CHECK (max_duration_secs BETWEEN 30 AND 86400),
    collectors         uuid[] NOT NULL DEFAULT '{}',
    -- New devices: wait for review, become assets when sure, or never.
    create_missing     text NOT NULL DEFAULT 'review' CHECK (create_missing IN ('review', 'auto', 'never')),
    enabled            boolean NOT NULL DEFAULT true,
    created_by         uuid REFERENCES users (id) ON DELETE SET NULL,
    created_at         timestamptz NOT NULL DEFAULT now(),
    version            integer NOT NULL DEFAULT 1
);
CREATE INDEX discovery_profiles_org ON discovery_profiles (org_id);
ALTER TABLE discovery_profiles ENABLE ROW LEVEL SECURITY;
CREATE POLICY discovery_profiles_all ON discovery_profiles FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- One scan by a collector, or one batch fed in by `core.discovery.ingest`
-- (a DHCP server's leases, a vendor's API).
CREATE TABLE discovery_scans (
    id            uuid PRIMARY KEY,
    org_id        uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    site_id       uuid REFERENCES crm_sites (id) ON DELETE SET NULL,
    profile_id    uuid REFERENCES discovery_profiles (id) ON DELETE SET NULL,
    -- The collector (none for ingested results).
    device_id     uuid REFERENCES agent_devices (id) ON DELETE SET NULL,
    -- `agent` for a collector's scan; otherwise what fed it in (e.g. dhcp).
    source        text NOT NULL DEFAULT 'agent' CHECK (source ~ '^[a-z][a-z0-9_]{0,31}$'),
    status        text NOT NULL DEFAULT 'queued'
                  CHECK (status IN ('queued', 'accepted', 'running', 'succeeded', 'failed', 'timed_out', 'rejected', 'expired')),
    reason        text CHECK (length(reason) <= 2000),
    stats         jsonb NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(stats) = 'object'),
    -- What reconciling it did: {found, new, changed, linked, created}.
    result        jsonb CHECK (result IS NULL OR jsonb_typeof(result) = 'object'),
    run_id        uuid,
    step_key      text,
    attempt       integer,
    created_at    timestamptz NOT NULL DEFAULT now(),
    picked_up_at  timestamptz,
    finished_at   timestamptz,
    reconciled_at timestamptz
);
CREATE INDEX discovery_scans_org ON discovery_scans (org_id, created_at DESC);
ALTER TABLE discovery_scans ENABLE ROW LEVEL SECURITY;
CREATE POLICY discovery_scans_all ON discovery_scans FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- A scan's results as they arrived (huxley_agent_proto::discovery
-- ScanResults), kept 30 days.
CREATE TABLE discovery_scan_chunks (
    scan_id      uuid NOT NULL REFERENCES discovery_scans (id) ON DELETE CASCADE,
    org_id       uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    seq          integer NOT NULL CHECK (seq >= 0),
    data         jsonb NOT NULL,
    received_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (scan_id, seq)
);
CREATE INDEX discovery_scan_chunks_received ON discovery_scan_chunks (received_at);
ALTER TABLE discovery_scan_chunks ENABLE ROW LEVEL SECURITY;
CREATE POLICY discovery_scan_chunks_all ON discovery_scan_chunks FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- Every device discovery has found: waiting for review (`new`), kept as an
-- asset (`approved`), set aside (`ignored`), or an agent's own asset
-- (`managed`).
CREATE TABLE discovered_devices (
    id                uuid PRIMARY KEY,
    org_id            uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    site_id           uuid REFERENCES crm_sites (id) ON DELETE SET NULL,
    status            text NOT NULL DEFAULT 'new' CHECK (status IN ('new', 'approved', 'ignored', 'managed')),
    asset_id          uuid REFERENCES assets (id) ON DELETE SET NULL,
    -- An asset with the same hostname, offered in review (never merged by itself).
    possible_asset_id uuid REFERENCES assets (id) ON DELETE SET NULL,
    display_name      text NOT NULL CHECK (length(btrim(display_name)) BETWEEN 1 AND 200),
    hostname          text CHECK (length(hostname) <= 255),
    ips               inet[] NOT NULL DEFAULT '{}',
    primary_mac       macaddr,
    vendor            text CHECK (length(vendor) <= 200),
    sys_name          text CHECK (length(sys_name) <= 512),
    sys_descr         text CHECK (length(sys_descr) <= 512),
    sys_object_id     text CHECK (length(sys_object_id) <= 512),
    snmp_engine_id    text CHECK (length(snmp_engine_id) <= 128),
    serial            text CHECK (length(serial) <= 200),
    model             text CHECK (length(model) <= 200),
    firmware          text CHECK (length(firmware) <= 200),
    suggested_type    text NOT NULL DEFAULT 'unknown_device' CHECK (suggested_type ~ '^[a-z][a-z0-9_]{0,62}$'),
    confidence        smallint NOT NULL DEFAULT 0 CHECK (confidence BETWEEN 0 AND 100),
    -- Why it's that type: [{signal, detail, weight}].
    evidence          jsonb NOT NULL DEFAULT '[]' CHECK (jsonb_typeof(evidence) = 'array'),
    -- What it offers: {openTcp, http, mdns, ssdp, netbios, snmp}.
    services          jsonb NOT NULL DEFAULT '{}' CHECK (jsonb_typeof(services) = 'object'),
    snmp_item_id      uuid,
    first_seen        timestamptz NOT NULL DEFAULT now(),
    last_seen         timestamptz NOT NULL DEFAULT now(),
    last_scan_id      uuid REFERENCES discovery_scans (id) ON DELETE SET NULL,
    missing_since     timestamptz,
    ignored_reason    text CHECK (length(ignored_reason) <= 500),
    decided_by        uuid REFERENCES users (id) ON DELETE SET NULL,
    decided_at        timestamptz,
    version           integer NOT NULL DEFAULT 1
);
CREATE INDEX discovered_devices_org ON discovered_devices (org_id, status, last_seen DESC);
CREATE INDEX discovered_devices_asset ON discovered_devices (asset_id) WHERE asset_id IS NOT NULL;
CREATE UNIQUE INDEX discovered_devices_engine ON discovered_devices (org_id, snmp_engine_id)
    WHERE snmp_engine_id IS NOT NULL;
CREATE INDEX discovered_devices_serial ON discovered_devices (org_id, lower(serial)) WHERE serial IS NOT NULL;
ALTER TABLE discovered_devices ENABLE ROW LEVEL SECURITY;
CREATE POLICY discovered_devices_all ON discovered_devices FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- The MACs seen on each device. A universally administered MAC belongs to
-- one device per organization; randomised (locally administered) ones are
-- kept but never matched on.
CREATE TABLE discovered_device_macs (
    device_id  uuid NOT NULL REFERENCES discovered_devices (id) ON DELETE CASCADE,
    org_id     uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    mac        macaddr NOT NULL,
    universal  boolean NOT NULL,
    -- neighbour, snmp_if, fdb, nbstat, dhcp or api.
    via        text NOT NULL CHECK (via ~ '^[a-z][a-z0-9_]{0,31}$'),
    last_seen  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (device_id, mac)
);
CREATE UNIQUE INDEX discovered_device_macs_universal ON discovered_device_macs (org_id, mac) WHERE universal;
ALTER TABLE discovered_device_macs ENABLE ROW LEVEL SECURITY;
CREATE POLICY discovered_device_macs_all ON discovered_device_macs FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- Layer-2 links from LLDP, CDP and switch forwarding tables: a device's
-- port to another device (or to a MAC with no device yet).
CREATE TABLE network_links (
    id          uuid PRIMARY KEY,
    org_id      uuid NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    site_id     uuid REFERENCES crm_sites (id) ON DELETE SET NULL,
    a_device    uuid NOT NULL REFERENCES discovered_devices (id) ON DELETE CASCADE,
    a_port      text CHECK (length(a_port) <= 200),
    b_device    uuid REFERENCES discovered_devices (id) ON DELETE CASCADE,
    b_mac       macaddr,
    b_port      text CHECK (length(b_port) <= 200),
    via         text NOT NULL CHECK (via IN ('lldp', 'cdp', 'fdb')),
    vlan        integer CHECK (vlan BETWEEN 0 AND 4095),
    first_seen  timestamptz NOT NULL DEFAULT now(),
    last_seen   timestamptz NOT NULL DEFAULT now(),
    CHECK (b_device IS NOT NULL OR b_mac IS NOT NULL)
);
CREATE INDEX network_links_a ON network_links (a_device);
CREATE INDEX network_links_b ON network_links (b_device) WHERE b_device IS NOT NULL;
ALTER TABLE network_links ENABLE ROW LEVEL SECURITY;
CREATE POLICY network_links_all ON network_links FOR ALL TO huxley_app
    USING ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]))
    WITH CHECK ((SELECT huxley_scope_all()) OR org_id = ANY ((SELECT huxley_scope_ids())::uuid[]));

-- Technicians see what discovery found and review it; read-only users see
-- it. Admins (who hold everything) manage profiles, collectors and the
-- opt-in (discovery:manage).
UPDATE roles SET permissions = permissions || '{discovery:read,discovery:review}'
 WHERE key = 'technician' AND is_system;
UPDATE roles SET permissions = permissions || '{discovery:read}'
 WHERE key = 'read_only' AND is_system;
