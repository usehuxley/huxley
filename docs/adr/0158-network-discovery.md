# ADR-158: Network discovery through Huxley Agents

- **Status:** Accepted
- **Date:** 2026-12-27 (proposed 2026-12-26, sc-357)
- **Extends:** ADR-117, ADR-123, ADR-138, ADR-151, ADR-011 (required packs), ADR-120 (hybrid signatures)

## Context

sc-357 asks for network discovery and inventory through endpoint agents, similar to Domotz, Auvik and Hudu Radar. The goal is to find the devices that can't run an agent (switches, firewalls, APs, printers, UPSes, NAS boxes, cameras, IoT), put them in the CMDB, and draw how they connect.

The existing pieces that shape this design:

- **Agent processes** (`docs/agents.md` § The agent's processes): `core` (root/SYSTEM, holds keys, **no network** enforced by seccomp, Landlock and the firewall), `net` (unprivileged, holds the gateway connection, can ask core to sign TLS handshakes), `exec` (root, runs verified scripts), and `relay` (its own unprivileged account, LAN-facing, can't reach core). The workspace has `unsafe_code = "forbid"`. FFI is allowed only in three named crates (`huxley-agent-tpm-win`, `huxley-agent-gss`, `huxley-agent-macos`); `huxley-agent-netwin` became the fourth (Q6, sc-379).
- **Work model** (`crates/huxley-agent-proto/src/task.rs`, `proto/agent.proto`): every RPC is unary. `net` polls `NextTask` every 30 s and reports with `ReportTask`. A `Task` is a script run: a dispatch-signed `Envelope` (Ed25519 + ML-DSA), an approved `Statement` (`script` or `adhoc`) with an approval quorum, and optional `Sealed` secrets for the device's x25519+ML-KEM key. Core verifies everything against the **root-signed policy** (`policy.rs`: dispatch keys, approvers, `Ceilings`, `AdHoc { enabled, per_client }`). The root is kept offline (`huxley-root`, FIDO2), so every policy change is an offline signing ceremony.
- **Local-consent precedent:** relays (ADR-138) and tunnels (ADR-151) are switched on **only by the device's local config**. Huxley can only switch them off. Tunnels use a dispatch-signed `tunnel v1` object (no approval quorum), checked by core, with a local `allow` list of `cidr:port` that has the final say.
- **Inventory → CMDB:** `PushInventory` (strict JSON, `deny_unknown_fields`, capped) goes into `agent_inventory`. The gateway raises `agent.inventory_changed`. The required pack `huxley/agent-inventory` (`crates/huxley-packs/builtin/agent-inventory`) runs `core.agent.sync_inventory`. That step uses `huxley_cmdb::mappings` with source `huxley_agent`, match keys external_id → serial → hostname, `manual_wins`, and creates Server or Workstation assets (`crates/huxley-agent-gateway/src/cmdb_sync.rs`, `crates/huxley-engine/src/agent.rs`).
- **CMDB** (`migrations/20261129000080_cmdb.sql`): `cmdb_asset_types` (key, fields jsonb, is_system). The system types are workstation, server, network_device (with a `device_role` select: firewall/switch/router/AP), printer, mobile_device, saas_tenant, license, domain, certificate, application and other. `assets` has serial_number, hostname, manufacturer, model, site_id, attributes, `external_ids` (gin) and **no MAC column**. `cmdb_relationships(from, to, kind ∈ runs_on|depends_on|connects_to|hosts|licensed_by|backs_up)` has no source or port detail. `DependencyMap.svelte` and `map.ts` draw asset maps.
- **Sites:** a device's site is `agent_devices.asset_id → assets.site_id` (sc-288, `agent_site_relay_lists`).
- **Secrets:** `huxley-vault` seals items with the org data key. Kinds are `login, api_key, wifi, note, other`. Script runs name vault items by ID, the caller needs `vault:reveal`, and each device gets the values sealed to its own KEM key (`dispatch.rs`). Items must belong to the device's client or the provider.
- **Automations are packs** (ADR-011 and its amendments): modules raise events, and required packs react (`crates/huxley-api/src/required_packs.rs`). Finder steps take `days`, and notices go through `core.notify` `permission:<key>`.
- **Event naming** is `<module>.<thing>_<verb>` (`agent.inventory_changed`, `vault.secret_revealed`). The story's `network.device.discovered` therefore becomes `discovery.device_found`.

## Options

### Where the scanning runs on the device

- **A. A new unprivileged `scan` process, the fifth service (chosen).** It is modelled on `relay`: its own account, started only when the local config has `[discovery]`. It parses hostile LAN input (SNMP BER, mDNS, SSDP, NetBIOS) and can't ask core to sign anything. A parser bug there can't get TLS handshakes signed or open sealed secrets beyond the job it was handed.
- **B. Inside `net`.** Rejected. `net` can get handshakes signed, and adding LAN parsers to it widens what a LAN attacker can reach.
- **C. Inside `exec` (root, has the network).** Rejected. Raw sockets would be easy, but hostile-input parsers would run as root.
- **D. As approved PowerShell or Python scripts.** Rejected for the core methods: every MSP would need approvers, scripts per OS, and output parsing within the 512 KiB cap. Kept for **DHCP lease import** from Windows DHCP servers (a pack script, below).

### Where devices are classified and matched

On the **server** (new crate `huxley-discovery`). The agent sends raw facts only: MACs, IPs, open ports, SNMP values, mDNS/SSDP records. That keeps the agent small, lets classification improve without agent updates, and keeps the OUI vendor table off devices.

### Who authorises a scan

A dispatch-signed `discovery v1` job **without an approval quorum**, like `tunnel v1`. A scan runs no code and is read-only. Three independent gates bound it:

1. local `[discovery]` config with an `allow` list (the client's consent; Huxley can't widen it);
2. the root-signed policy's new `discovery` section (provider switch plus per-client off);
3. the server-side org opt-in, off by default.

## Decision

### 1. Discovery methods

| Method | v1 | How | Privilege |
|---|---|---|---|
| Neighbour tables (ARP/NDP) | yes | Linux: `/proc/net/arp` + netlink neighbour dump (`rtnetlink`). macOS: `arp -an` / `ndp -an` parsed like `macos_parse.rs`. Windows: WMI `MSFT_NetNeighbor` (`root/StandardCimv2`, existing `wmi` crate) | none |
| ARP "nudge" sweep | yes | one UDP datagram to port 9 of each in-range address on **directly attached** subnets, then reread the neighbour table. Finds hosts that drop ICMP, without raw sockets | none |
| ICMP echo sweep | yes (Linux/macOS); Windows see Q6 | `surge-ping` over `SOCK_DGRAM` ICMP (macOS always; Linux when `net.ipv4.ping_group_range` covers the scan user, the systemd default since v243); otherwise skipped and reported | none / sysctl |
| TCP connect probe | yes | full connect then close, on the job's port list (default ~20: 22, 23, 80, 443, 445, 515, 554, 631, 3389, 5000, 5001, 8080, 8443, 9100, 161/udp via SNMP, …). **No banners and no payloads**, except an optional `HEAD /` for the HTTP `Server` header and page title on 80/443/8080/8443 | none |
| mDNS / DNS-SD | slice 6 | `mdns-sd` querier: `_services._dns-sd._udp` then PTR/SRV/TXT for found types (`_ipp`, `_printer`, `_airplay`, `_googlecast`, `_hap`, `_smb`, `_axis-video`, …) | none |
| SSDP | slice 6 | one `M-SEARCH ssdp:all` per interface; fetch `LOCATION` XML only if it's in range (size-capped, no external entities) | none |
| NetBIOS NBSTAT | slice 6 | UDP 137 node-status query per live IPv4 host (name, workgroup, MAC) | none |
| SNMP v2c / v3 | slice 5 | `snmp2` (GET/GETNEXT/GETBULK only; **no SET** is wrapped) over a fixed OID allowlist: system (sysDescr, sysObjectID, sysName, sysServices, sysUpTime), IF-MIB/ifX (interfaces, MACs, speeds, status), IP-MIB (ipNetToMedia = router ARP), ENTITY-MIB (serial, model, firmware), LLDP-MIB, CISCO-CDP-MIB, BRIDGE-MIB/Q-BRIDGE-MIB (FDB, VLANs), Printer-MIB, UPS-MIB (RFC 1628), HOST-RESOURCES (hrDevice, storage), snmpEngineID | none |
| DHCP lease import | slice 7 | Windows DHCP Server: an approved pack script (`Get-DhcpServerv4Lease`) via `core.agent.run_script`, fed to `core.discovery.ingest` | approved script |
| Vendor APIs (UniFi, Meraki, Fortinet, Aruba Central, Omada) | later | integrations plus pack workflows calling `core.discovery.ingest`; no agent code | n/a |

Not in scope: OS fingerprinting by packet crafting, SYN or UDP port scanning, banner grabbing beyond the above, vulnerability checks, Wi-Fi scanning, passive packet capture.

### 2. Which agent scans: collectors

- A **discovery profile** belongs to an organization (a client) and usually a CRM site. It names its **collectors**: up to 8 ordered agent devices of **that organization only** (amended in D4: a provider's device is never a client's collector, shared or not, so nobody at a client can point a scan at the provider's network; the device's signed job also names its own organization, which the core checks). Each collector must report discovery as enabled in its heartbeat.
- `core.discovery.scan` sends the job to the first collector that is online (heartbeat within 3 minutes) and has discovery enabled. If the job isn't picked up within `pickup_secs` (default 120), it is reissued to the next collector, with a new job ID. The old one expires on the device anyway.
  - D4: the server's agent upkeep does the reissuing (so scans started with `wait: false` and from the API fail over too), once per collector in a chain (`discovery_scans.chain_id`). The old scan is marked `expired` with `reissued_as`, isn't announced, and takes no more reports or results.
- One running scan per collector. Profiles at a site with no collector show "No collector" in the UI.
- Suggested collector: the site's agent devices with `[discovery]` on, a server preferred over a workstation, and always on.

### 3. On the device

**Local config, required.** Huxley can't turn discovery on remotely.

```toml
[discovery]
allow = ["192.168.10.0/24", "10.20.0.0/16"]  # ranges it may probe; required, no default
exclude = ["10.20.99.0/24"]                 # never probed
max_hosts = 4096          # addresses in one job, after allow/exclude
max_rate_pps = 50         # probes per second, all methods together
max_concurrency = 64      # probes in flight
max_duration_secs = 1800  # a job longer than this stops and reports what it has
snmp = true               # false: never send SNMP even with credentials
allow_public = false      # only private, CGNAT, ULA and link-local ranges unless true
```

- Installers get a matching option (`--discovery-allow=…` / MSI property), so RMMs can deploy it.
- **Range rules:** a job's ranges are intersected with `allow` minus `exclude`. Anything outside is dropped and reported as `refused_ranges`. These are never probed: multicast, broadcast, network and broadcast addresses, the loopback range, the device's own addresses, and public addresses (unless `allow_public = true` **and** the allow entry is an explicit CIDR).
- **Smallest prefix:** allow entries narrower than `/16` (IPv4) and `/112` (IPv6 sweeps) only. IPv6 is found through NDP, mDNS and SNMP, never by sweeping /64s.
- **Rate limiting:** a token bucket shared by every method, plus at most 3 attempts per address for each method. SNMP: at most 4 outstanding requests per agent and GETBULK `max-repetitions` ≤ 25. A table walk stops at 10 000 varbinds per host.
- **Fixed behaviour, no options:** no exploits, no default credentials or credential guessing (SNMP uses only the communities or users in the job, and never tries `public` on its own), no SNMP SET, no writes of any kind.
- **The process:** `huxley-agent scan`, user `huxley-agent-scan` (Linux), `_huxleyagentscan` (macOS), `NT SERVICE\HuxleyAgentScan` (Windows). It refuses to run as root, as `huxley-agent` or as the relay user. Linux: Landlock filesystem rules (read `/proc/net`, nothing else) and a seccomp filter that allows only `AF_INET`, `AF_INET6`, `AF_NETLINK` and `AF_UNIX`. It runs idle unless `[discovery]` exists.
- **Flow:**
  1. `net` polls `NextScan` (only while the heartbeat says discovery is on).
  2. `net` passes the signed job to core over the existing IPC.
  3. Core verifies it: signature by a policy dispatch key, device, org, `not_before`/`expires_at` (≤ 1 h), nonce, and the policy's `discovery` switch for this org. It also intersects ranges with the local config.
  4. Core opens the sealed SNMP credentials and sends the job and credentials to `scan` over a new socket, `/run/huxley-agent/scan.sock` (0600, owned by core, admits only the scan user).
  5. `scan` streams result chunks to `net` over `/run/huxley-agent-scan/results.sock`. `net` uploads them with `PushScanResults`.
  6. Core logs the job in the local audit log (ranges, methods, counts; never credentials).
- **Heartbeat** gains `DiscoveryStatus { enabled, allow_count, max_rate_pps, icmp: bool, methods[], running_scan_id }`. As with tunnels, the allow list itself isn't sent, only its size.

### 4. Protocol

```proto
// Only polled by agents whose heartbeat reports discovery on.
rpc NextScan(NextScanRequest) returns (NextScanResponse);        // job JSON or empty
rpc ReportScan(ReportScanRequest) returns (ReportScanResponse);  // accepted|rejected|running|succeeded|failed|timed_out + reason, stats
rpc PushScanResults(ScanResultsChunk) returns (ScanResultsAck);  // scan_id, seq, final, json (≤ 512 KiB)
```

`discovery v1` job (dispatch-signed, same hybrid suite as envelopes):

```json
{ "v": 1, "kind": "discovery", "scanId": "…", "nonce": "…", "orgId": "…", "deviceId": "…",
  "profileId": "…", "ranges": ["192.168.10.0/24"], "exclude": [],
  "methods": ["neighbours", "nudge", "icmp", "tcp", "snmp", "mdns", "ssdp", "netbios"],
  "tcpPorts": [22, 80, 443, 9100], "ratePps": 25, "maxDurationSecs": 900,
  "snmp": [{ "slot": "snmp-1", "version": "v3" }],
  "secretsSha384": "…", "notBefore": 0, "expiresAt": 0 }
```

The task's sealed secrets carry the SNMP values by slot (the same `Sealed` type).

Results schema: `huxley_agent_proto::discovery::ScanResults`, `deny_unknown_fields`, capped like inventory. The caps are 4096 hosts per scan, 64 ports, 256 interfaces and 2048 FDB entries per host, and strings ≤ 512. Each host carries: `ip`, `macs[{mac, via: neighbour|snmp_if|fdb|nbstat}]`, `l2_adjacent: bool`, `rtt_ms`, `open_tcp[]`, `http{server,title}`, `snmp{engine_id, sys_*, entity[], interfaces[], lldp[], cdp[], fdb[], arp[], printer{}, ups{}, storage[]}`, `mdns[]`, `ssdp[]`, `netbios{}`. The gateway validates chunks as hostile input, stores them in `discovery_scan_chunks`, and raises `discovery.scan_finished` on the final chunk or report.

### 5. Credentials

- New vault kind **`snmp`** with structured fields:
  - v2c: community;
  - v3: username, security level, auth protocol (SHA-1, SHA-224/256/384/512), auth key, privacy protocol (AES-128/192/256; no DES unless the user says so), privacy key, optional context.
  - Shown masked, revealed and audited like other items.
- A profile names up to 4 SNMP vault items, tried in order per host. The first that answers is remembered per discovered device (`snmp_item_id`), so later scans try it first.
- Delivery uses the existing script path: `dispatch.rs` fetches the values (audited as reveals by the run's actor or the pack's service actor), seals them to the collector's KEM key, and puts `secretsSha384` in the job. Items must belong to the profile's org or the provider (the existing rule). Values never pass through the workflow (`core.discovery.scan` takes only profile IDs).
- On the device, credentials live only in core (briefly) and `scan` memory (`zeroize`), never on disk or in logs.
- **Server-side SNMP is out of scope.** The engine never sends SNMP itself, so nothing needs an egress exception.
- *Amended in D5:* an `snmp` item keeps its settings (version, level, protocols, context) unsealed in `vault_items.snmp`, so they can be shown and changed without the keys, and its community or keys as the sealed secret (JSON). Adding an item to a profile needs `vault:reveal` where it is. Each scan reveals the items with the scan's actor (the system's when it's handed on), seals them as `huxley_agent_proto::scan::ScanSecrets` bound to the scan id, keeps them on the scan until the device takes the job, then clears them. The job's `snmpKnown` (address → slot) carries "try this one first" from `discovered_devices.snmp_item_id`. A direct scan (`POST /discovery/scans`) names its own `snmpItems` instead, with the same checks as a profile (*amended in sc-402*). On the device (D5b), `snmp2` runs with `heap_buffers` too (no 64 KiB stack buffers) and without `mibs`. It has no timeouts or retries of its own, so the scan process wraps each request in a timeout and makes a new session for each retry, so a late reply can't be taken for the next request's answer. AES-192/256 keys longer than the hash use Blumenthal's extension. The engine ID comes from a GET of `snmpEngineID.0`, because the session's discovered one is private. The lab (`scripts/discovery-lab.sh`) runs snmpsim as a v2c and a v3-only switch, and as an IPv6-only one, and `crates/huxley-agent/fuzz` fuzzes response parsing in CI.

### 6. Data model (migrations)

**New asset types** (system, `is_system = true`). Each has `ip_address`, `mac_address` and `firmware`, plus:

| key | name | extra fields |
|---|---|---|
| `switch` | Switch | port_count, management_url, stack_members |
| `router` | Router | wan_ip, management_url |
| `firewall` | Firewall | wan_ip, management_url, ha_role |
| `access_point` | Access Point | controller, ssids |
| `ups` | UPS | battery_status, runtime_minutes, load_percent, battery_replaced_on (date) |
| `nas` | NAS | capacity_tb, raid_level |
| `camera` | Camera | nvr |
| `voip_phone` | VoIP Phone | extension, sip_server |
| `iot_device` | IoT Device | category (select: smart TV, speaker, building control, sensor, other) |
| `unknown_device` | Unidentified Device | — (the default for devices that can't be classified) |

- `printer` gains `mac_address`, `firmware`, `page_count` and `toner_low` (boolean).
- `network_device` becomes "Other Network Device" and loses its `device_role` select. Existing assets with a role move to the new type for it (Q4). The other built-in types' names move to Title Case too (Mobile Device, SaaS Tenant).
- `cmdb_asset_types` gains `icon` (lucide name) so the map and lists can show types.

**Identity:** `cmdb_asset_identifiers (asset_id, org_id, kind ∈ mac|snmp_engine_id, value, source, last_seen)`, unique per `(org_id, kind, value)`. It is filled by `core.agent.sync_inventory` too (the agent inventory's interface MACs, backfilled in the migration), so a discovered host with an agent matches the agent's asset instead of becoming a duplicate.

**Relationships:** `cmdb_relationships` gains `source text NULL` (null means manual) and `details jsonb` (`{ fromPort, toPort, vlan, via: lldp|cdp|fdb }`). Discovery creates and removes only rows with `source = 'huxley_discovery'`. Manual edges are never touched.

**Discovery tables** (RLS org-scoped like everything else; the gateway role gets INSERT on chunks and scans only):

- `discovery_settings (org_id PK, enabled bool DEFAULT false, changed_by, changed_at)`: the MSP's per-client opt-in.
- `agent_client_controls` gains `discovery_allowed bool DEFAULT true`, which the client can switch off in the portal.
- `discovery_profiles (id, org_id, site_id, name, ranges cidr[], exclude cidr[], methods text[], tcp_ports int[], snmp_items uuid[], rate_pps, max_duration_secs, collectors uuid[], create_missing ∈ review|auto|never, enabled, version)`
- `discovery_scans (id, org_id, profile_id, device_id, status, reason, stats jsonb, run_id, step_key, attempt, created_at, picked_up_at, finished_at)`
- `discovery_scan_chunks (scan_id, seq, data jsonb, received_at)`, pruned after 30 days.
- `discovered_devices (id, org_id, site_id, status ∈ new|approved|ignored|managed, asset_id, display_name, hostname, ips inet[], primary_mac macaddr, vendor, sys_name, sys_descr, sys_object_id, snmp_engine_id, serial, model, firmware, suggested_type, confidence smallint, evidence jsonb, services jsonb, snmp_item_id, first_seen, last_seen, last_scan_id, missing_since, ignored_reason)`
  - `managed` means the device is an agent's own asset.
- `discovered_device_macs (device_id, org_id, mac, via, last_seen)`, unique `(org_id, mac)` for universally administered MACs.
- `network_links (id, org_id, site_id, a_device, a_port, b_device NULL, b_mac, b_port, via, vlan, first_seen, last_seen)`

**Matching and de-duplication** (`huxley-discovery::reconcile`, one transaction per scan):

1. **Within the scan**, merge host records that share the same snmpEngineID, a shared universally administered MAC, or the same (sysName, serial). A router answering on 5 IPs becomes one device with 5 IPs.
2. **Against `discovered_devices` in the org:** snmpEngineID → serial (ignoring junk such as `0`, `N/A`, `To be filled by O.E.M.`, `Default string`) → universally administered MAC (only from L2-adjacent observations: the collector's own neighbour table on attached subnets, or a switch's FDB) → otherwise new.
   - MACs seen through a router (every off-subnet IP shows the router's MAC) are never used as identity.
   - Locally administered (randomised) MACs are kept but never matched on.
   - A device with none of these (no engine ID, serial or first-hand universal MAC, for example a host behind a router) matches a device at the same site with the same IP that has none either, so rescans don't duplicate it.
3. **Against assets**, with `huxley_cmdb::mappings` and source `huxley_discovery`:
   - `external_ids.huxley_discovery` → serial → `cmdb_asset_identifiers` (mac, engine id).
   - A match on an agent device's asset marks the device `managed`. Discovery then only adds what the agent doesn't report (switch port, open ports), and never overwrites fields sourced from `huxley_agent`. This needs a source-precedence rule in `mappings`: an automated source doesn't overwrite another automated source's field unless it is listed as higher. (`SourceRule.yields_to`; discovery yields to every other source, `*`.)
   - A match on any other asset by a stable identity (its discovery id, serial, MAC or engine ID) links the device and marks it `approved`.
   - **Hostname alone never auto-merges.** It is offered as "Possible match: ACME-PRN-01" in the review queue.
4. **Classification** (pure function, table-tested): weighted signals produce a type and a confidence, with the evidence kept for the UI ("sysServices has bridge+router; LLDP caps: Bridge, Router; Cisco OID 1.3.6.1.4.1.9.1.*").
   - Signals: LLDP/CDP capabilities, sysServices bits, sysObjectID enterprise prefix (a built-in table: Cisco, Juniper, HPE/Aruba, Ubiquiti, MikroTik, Fortinet, Palo Alto, SonicWall, WatchGuard, Synology, QNAP, APC, Eaton, CyberPower, HP/Brother/Canon/Ricoh/Xerox, Hikvision, Axis, Dahua, Yealink, Polycom), Printer-MIB/UPS-MIB presence, ports (9100/515/631 → printer, 554 + ONVIF → camera, 5000/5001 + vendor → NAS), mDNS/SSDP types, and the OUI vendor.
   - Below a confidence threshold the result is `unknown_device`.
5. **Outcome:**
   - `create_missing: review` (the default): new devices wait in the review queue.
   - `auto`: devices with confidence ≥ 80 and a stable identity (serial, engine id or UAA MAC) become assets at once; the rest go to review.
   - `never`: only devices already linked are updated.
   - Approved devices update their asset each scan with `manual_wins`.
   - A device not seen for `missing_days` gets `missing_since`; finding missing devices is a finder step in the pack.
6. **Topology:** build `network_links` from the LLDP/CDP neighbour tables and from FDB entries.
   - From FDB: a MAC learned on an access port is an edge only if that port has ≤ 2 MACs and isn't an uplink (LLDP neighbour, or present on many switches).
   - Mirror links between approved assets into `cmdb_relationships (connects_to, source huxley_discovery, details)`, and remove mirrored edges not seen for 7 days.
   - As built in D6 (`huxley-discovery::topology`): an uplink is a port with an LLDP/CDP neighbour that's a bridge, router or AP (or says no capabilities); a MAC on access ports of several switches goes with the port that has the fewest MACs. A router's ARP table, and the org's known universal MACs, resolve FDB MACs to devices. A reporter's links of one kind that its newest table no longer shows are deleted; links unseen for 30 days are pruned. Mirroring runs after each reconcile and each approve/ignore/restore. A pair that already has a manual `connects_to` (either direction) is skipped; manual rows are never written. The map is a Topology tab on `/assets/discovery` (`?org=&site=&tab=topology`), and end devices collapse per device (more than six), not per port.
   - *Amended (sc-393):* deleting a discovery `connects_to` keeps a block (`cmdb_relationship_blocks`: the pair either way round, kind and source), and mirroring skips blocked pairs until someone allows them again (`DELETE /discovery/topology/blocks/{id}`, `asset:write`; listed under the map, and links are flagged `blocked`). Each mirror that adds or removes relationships writes one `discovery.relationships_changed` audit record (counts, and the first 50 changes by name), targeting the scan or the device decision.

**OUI vendor table:** generated from the IEEE MA-L/MA-M/MA-S registry CSVs by `scripts/update-oui.py` and committed as `crates/huxley-discovery/data/oui.tsv.gz` (prefix and organization, gzipped without a timestamp), server-side only. Nothing is fetched at build time; `just oui-update` refreshes it. (Wireshark's `manuf` is GPL-2.0, so don't use it.)

### 7. Workflows, events, steps (pack `huxley/network-discovery`)

The pack is a required pack for `cmdb` (installed at the top org). It does nothing until an org opts in and has a profile.

| Workflow | Trigger | Steps |
|---|---|---|
| `scan-sites` | cron daily 02:00 (schedule editable in the overlay) | `core.discovery.list_profiles {enabled: true}` → for each, `core.discovery.scan {profile_id, wait: false}` |
| `reconcile-scan` | event `discovery.scan_finished` | `core.discovery.reconcile {scan_id, create_missing: "{{profile default}}"}` |
| `notify-review` | event `discovery.review_needed` (once per scan with ≥ 1 new device) | `core.notify {to: permission:discovery:review, …}` |
| `missing-devices` | cron weekly | `core.discovery.missing_devices {days: 14}` (announces each once, as `discovery.device_missing`) → notify |
| `import-dhcp-leases` (slice 7) | cron daily, off by default | `core.agent.run_script {script: huxley-dhcp-leases}` → `core.discovery.ingest {source: dhcp, …}` |

**Steps** (HWF model in `crates/huxley-hwf/src/model.rs`, implementations in `crates/huxley-engine/src/discovery.rs`):

- `core.discovery.scan`: profile_id, optional collector, optional ranges/methods (narrower than the profile's only), `wait`, `timeout`. Output: `{scanId, deviceId, status, stats}`.
- `core.discovery.reconcile`
- `core.discovery.ingest`: lets vendor APIs and DHCP feed the same pipeline; it takes the results schema minus the SNMP internals.
- `core.discovery.approve`: device_ids, asset type override, or `merge_into` an asset_id. It re-checks `discovery:review` for the actor.
- `core.discovery.ignore`
- `core.discovery.list_devices`
- `core.discovery.list_profiles`
- `core.discovery.missing_devices`

**Events** (subject `discovered_device` or `discovery_scan`):

- `discovery.scan_started`
- `discovery.scan_finished` (`{scanId, profileId, siteId, deviceId, status, found, new, changed, refusedRanges}`)
- `discovery.review_needed`
- `discovery.device_found` (each new device: the story's `network.device.discovered`)
- `discovery.device_changed` (IP, firmware or hostname changed)
- `discovery.device_approved`
- `discovery.device_ignored`
- `discovery.device_missing`

**Permissions:**

- `discovery:read` and `discovery:review` go to technicians.
- `discovery:manage` (profiles, collectors, opt-in, scan now) goes to admins.
- `portal.agent:read` / `portal.agent:manage` cover the client's view and their off switch.

### 8. Policy

`Policy` gains `discovery: Discovery { enabled: bool, per_client: BTreeMap<Uuid, bool> }`, shaped exactly like `AdHoc`. It is off by default, and it is new signed bytes, so existing policies need re-signing to turn it on.

- Enabling at the provider level is one root ceremony.
- Per-client opt-in is enforced **server-side at once** (`discovery_settings`, no ceremony).
- A client switching discovery off is enforced server-side at once, and by devices from the next signed policy, like ceilings.
- A device refuses a job when `!policy.discovery.enabled || per_client[org] == false`.

Without a newer agent, old policies parse fine (`#[serde(default)]`).

### 9. UI (apps/web)

- **Assets → Discovery** (`/assets/discovery`), with tabs:
  - **Review:** the new-device queue, grouped by site. Each row shows suggested type, confidence, evidence, vendor, IPs, MACs, services and a possible match. Actions: Approve (with type picker), Merge Into Asset…, Ignore (with reason); bulk Approve or Ignore.
  - **Devices:** all discovered devices, with filters for status, type, site, last seen and missing.
  - **Scans:** history, per-scan stats, refused ranges, errors, the collector used, and a link to the run.
  - **Profiles:** ranges, exclusions, methods, ports, SNMP vault items, collectors (ordered, each with discovery status from its heartbeat), and create-missing mode. Each profile has **Scan Now**.
  - **Topology**
- **Topology map** (`/assets/discovery/topology?site=`): layered layout (gateway/firewall → core switches → access switches → APs → endpoints). Endpoints on one switch port collapse into a count chip that expands on click. Edge labels show ports and VLAN. Unknown neighbours (a MAC with no device) appear as ghost nodes. Built on the existing `lib/assets/map.ts` and DependencyMap layout. A node click opens the asset or the discovered device.
- **Asset page:** a **Network** card with last seen, IPs, MACs, open ports and services, "Connected to SW-CORE-01 · Gi1/0/12 · VLAN 20", and its neighbours.
- **Settings → Huxley Agent → device:** a **Discovery** card (local status from the heartbeat: on/off, allow-list size, ICMP available, running scan).
- **Clients → client → Settings:** the **Network Discovery** opt-in switch (`discovery:manage`).
- **Client portal → Huxley Agent:** a Discovery section (on/off, scans list, devices found) and an **off switch** (`portal.agent:manage`).
- **Docs:** `docs/discovery.md` (new), plus `docs/agents.md` (config, the fifth process, threat notes) and `docs/agent-threat-model.md` (new boundary: the LAN probing that Huxley requests).

### 10. Cross-platform constraints

| | Linux | macOS | Windows |
|---|---|---|---|
| Process / account | `huxley-agent-scan.service`, sysusers `huxley-agent-scan`; Landlock + seccomp | `com.usehuxley.agent.scan`, `_huxleyagentscan` | `HuxleyAgentScan`, `NT SERVICE\HuxleyAgentScan` |
| Neighbours | `/proc/net/arp`, netlink (`rtnetlink`) | `arp -an`, `ndp -an` (subprocess, parsed) | WMI `MSFT_NetNeighbor` |
| ICMP | DGRAM ICMP if `ping_group_range` covers the user; otherwise off (or `AmbientCapabilities=CAP_NET_RAW`, opt-in in the unit) | DGRAM ICMP (unprivileged) | Needs `IcmpSendEcho2` (FFI) or raw sockets (admin): see Q6. Until then, TCP probes plus the ARP nudge |
| mDNS 5353 | `SO_REUSEPORT` alongside avahi | alongside mDNSResponder (reuseport) | the installer adds an inbound firewall rule for the service SID, UDP 5353/1900 from the local subnet only (D6: UDP 5353 only. SSDP answers come back to the search's own port, which the stateful firewall lets through) |
| SNMP / TCP / SSDP / NBSTAT | plain UDP/TCP sockets, no privilege | same | same; outbound replies pass the stateful firewall |
| Packaging | `packaging/linux` (nfpm), unit file and sysusers | `packaging/macos` plist, pkg postinstall | `packaging/windows/huxley-agent.wxs` service, firewall rule |

The agent's per-process ICMP availability is reported in the heartbeat, so the UI can tell an MSP why ping results are missing.

### 11. Testing

- **Unit (proto and agent):**
  - range intersection: allow/exclude, public refusal, prefix limits, own-address exclusion;
  - token-bucket rate under a fake clock (asserting ≤ `max_rate_pps`);
  - `discovery v1` checks: wrong device, wrong org, expired, replayed nonce, unknown key, policy off, client off;
  - results schema caps and `deny_unknown_fields`;
  - parsers against recorded fixtures: `/proc/net/arp`, `arp -an`/`ndp -an` output, WMI rows, NBSTAT, SSDP headers and XML (XXE refused), mDNS records;
  - SNMP decoding of malformed and oversized BER (proptest/fuzz target with `cargo fuzz` in `huxley-agent-proto`).
- **Classification and matching (`huxley-discovery`, test DB):** table tests from recorded walks (Cisco Catalyst, Aruba CX, UniFi switch and AP, MikroTik, FortiGate, SonicWall, HP and Brother printers, APC UPS, Synology, Hikvision, Yealink). They cover dedupe of multi-IP routers, randomised-MAC phones staying unmatched, an agent device's MAC linking to its asset, junk serials, hostname-only offered rather than merged, `manual_wins`, and agent-source precedence.
- **SNMP integration in CI:** an `snmpsim` service container (BSD-2-Clause, test-only, not shipped) with `.snmprec` fixtures, v2c and v3 (SHA-256/AES-128) users. Tested against the `scan` process directly (localhost targets with a test-only allowlist).
- **Agent lab (Linux CI, sudo):** an `ip netns` + veth bridge lab script (`scripts/discovery-lab.sh`) with 5 namespaces running TCP listeners, an snmpsim agent and an mDNS responder. A full agent (core, net, scan) and in-process gateway scan `10.99.0.0/24`. It asserts:
  - hosts found;
  - nothing sent outside the range (tcpdump count on the bridge);
  - rate respected;
  - the job is refused when the policy is off or the range isn't allowed.
- **Gateway and engine:**
  - chunked uploads (out of order, duplicate, oversize, after `final`);
  - `core.discovery.scan` failover to the second collector;
  - `reconcile-scan` from the pack (`hidden_automations`-style test);
  - required pack install.
- **Web e2e (`@usehuxley/e2e`):** seed a scan through a test-only API, approve from the review queue to create a Switch asset, merge into an existing asset, ignore, view the topology, the asset Network card, and the portal off switch.
- **Windows/macOS:** CI builds and parser unit tests. The services themselves get a manual smoke test on real machines before release.

### 12. Licenses (crates.io, checked 2026-12-26)

All are permissive and already allowed in `deny.toml`. None needs an exception.

| Crate | Version | License | Use |
|---|---|---|---|
| `snmp2` | 0.5.3 | MIT OR Apache-2.0 | SNMP v1/v2c/v3. Use the `tokio` + `crypto-rust` features (pure-Rust MD5/SHA/AES/DES, **no OpenSSL**). Leave `mibs` off: it pulls `snmptools`, which isn't needed |
| `rasn-snmp` | 0.30.0 | MIT OR Apache-2.0 | alternative: encoding only, so we'd write USM ourselves. Fallback if `snmp2` disappoints |
| `csnmp` | 0.6.0 | CC0-1.0 | **not chosen**: v2c only, stale since 2024, and CC0 isn't in the allow list |
| `mdns-sd` | 0.23.1 | Apache-2.0 OR MIT | mDNS/DNS-SD querier |
| `surge-ping` | 0.9.1 | MIT | ICMP echo over DGRAM sockets (Linux/macOS) |
| `rtnetlink` / `netlink-packet-route` | 1.0.0-rc | MIT | Linux neighbour dump (pin once 1.0 is final; otherwise parse `/proc/net/arp` + `ip -j neigh`) |
| `ipnet` | 2.12 | MIT OR Apache-2.0 | CIDR math |
| `socket2` | 0.6 | MIT OR Apache-2.0 | already in the lockfile |
| `windows-sys` | 0.61 | MIT OR Apache-2.0 | only if Q6 is yes (`Win32_NetworkManagement_IpHelper`); already used by `huxley-agent-tpm-win` |

Hand-written (small, fuzzed): SSDP, NBSTAT, and the HTTP `HEAD` reading on top of existing `hyper`/`reqwest` (rustls).

**Data:** the IEEE OUI registry CSVs are freely downloadable public listings, with no licence file. They are bundled as facts (vendor names), which is the common practice. Don't use Wireshark's `manuf` (GPL-2.0).

**Test-only:** `snmpsim` (BSD-2-Clause) in CI containers, not distributed.

### 13. Slices (each independently mergeable)

1. **D1 — Data model, asset types and server pipeline.**
   - ADR-158, plus the migration: new asset types and `icon`, `network_device` handling per Q4, `cmdb_asset_identifiers` (with backfill from `agent_inventory` MACs and the change to `core.agent.sync_inventory`), `cmdb_relationships.source/details`, the discovery tables, and permissions.
   - `huxley_agent_proto::discovery` results schema.
   - `huxley-discovery` crate: OUI table, classification, matching and reconcile.
   - Steps `core.discovery.ingest`, `core.discovery.reconcile`, `core.discovery.list_devices`; the events.
   - Testable end to end through `ingest` with fixtures, with no agent changes.
2. **D2 — Review queue and device UI.**
   - `/assets/discovery` Review and Devices tabs; approve, merge and ignore (API and steps `core.discovery.approve`/`ignore`).
   - Asset Network card; `discovery.device_*` events; the `notify-review` workflow in a first version of `huxley/network-discovery`.
   - Docs: `docs/discovery.md` (review part).
3. **D3 — Agent scan process (no SNMP).**
   - `[discovery]` config, the `scan` process and accounts (Linux/macOS/Windows packaging), the `Policy.discovery` section, and the `discovery v1` job with core checks.
   - `NextScan`/`ReportScan`/`PushScanResults`; gateway storage plus `discovery.scan_finished`; heartbeat `DiscoveryStatus`.
   - Methods: neighbours, ARP nudge, ICMP (Linux/macOS), TCP connect.
   - The threat model update; the netns lab in CI.
   - A minimal `POST /api/v1/discovery/scans` (device and ranges, `discovery:manage`) so it can be exercised before D4.
4. **D4 — Profiles, collectors, opt-in and scheduling.**
   - Profiles API and UI, collector ordering and failover, `core.discovery.scan`/`list_profiles`/`missing_devices`.
   - `discovery_settings` opt-in (off by default) and the client portal off switch (`agent_client_controls.discovery_allowed`).
   - Scans tab; the full `huxley/network-discovery` pack (`scan-sites`, `reconcile-scan`, `missing-devices`) as a required pack for `cmdb`.
   - Device page Discovery card.
5. **D5 — SNMP v2c/v3.**
   - Vault kind `snmp` (UI and validation), sealed delivery, `snmp2` in `scan`, and the OID allowlist walks (system, IF-MIB, IP-MIB, ENTITY, Printer, UPS, HOST-RESOURCES, LLDP, CDP, BRIDGE/Q-BRIDGE).
   - Engine-id identity; classification upgrades.
   - snmpsim CI tests and a fuzz target.
6. **D6 — mDNS, SSDP, NetBIOS and topology.**
   - The three protocol probes plus the Windows firewall rule.
   - `network_links` building, mirroring to `cmdb_relationships`, and the Topology tab/map.
   - "Connected to" on the asset card.
7. **D7 (later, optional) — Imports.**
   - Windows DHCP lease pack script plus `import-dhcp-leases`.
   - Vendor API packs (UniFi, Meraki first) feeding `core.discovery.ingest`.
   - If Q6 is yes: `huxley-agent-netwin` (Windows ICMP and `GetIpNetTable2`).
   - Follow-ups (sc-406, sc-408): the client's portal off switch also stops imports (`core.discovery.ingest` fails with `discovery_off`), so it means "no network discovery for us", whatever the source. A host ingest can't take is left out with a warning instead of failing the import. An import's links are kept as `via = api`. UniFi reads its classic API (`stat/device`, `stat/sta`, with the same API key on UniFi OS) for serials and ports; Meraki reads each device's `lldpCdp`. Per-client imports from the MSP: `core.discovery.connected_clients` lists the clients below with their own connection, and the import runs again in each one's organization as a `subworkflow` with `org_id` (found from the caller's organization, never one below).

D1 and D2 need no agent changes. D3 can merge before D4 (it is tested through the minimal API). D5 and D6 each depend only on D3 and D4.

## Consequences

- MSPs get agentless devices into the CMDB, with a review step, through the agents they already deploy, and through relays and proxies, because everything rides the existing gateway connection.
- A device with `[discovery]` probes its allowed ranges when Huxley asks. A compromised server that holds a dispatch key could make it scan those ranges (read-only, rate-limited) and receive results. SNMP credentials sent to it are exposed to that device's `scan` process. The threat model must say so.
- A fifth agent service: more packaging, and one more account per OS.
- New identity data (MACs) on assets also improves agent-to-asset matching.
- `cmdb_relationships` gains an automated source, so manual and discovered edges coexist.

## Decisions on the open questions

The product owner took the recommendation on all six (2026-12-27):

1. **Turning it on at a device: local config only.** Discovery needs `[discovery] allow = [...]` in the agent's local config, like relays and tunnels, so Huxley can never switch it on or widen its ranges remotely. Installers get `--discovery-allow`, so RMM deployment stays one step.
2. **No approval quorum for scans.** Scans are dispatch-signed only, like ADR-151 tunnels: they run no code, and three gates bound them (local allow list, signed policy switch, org opt-in). Profile changes are audited.
3. **New devices go to a review queue by default**, per profile. An `auto` mode creates assets for devices with confidence 80 or more and a stable identity (serial, SNMP engine ID or a universally administered MAC). Phones and guests with randomised MACs never auto-create.
4. **Asset types:** Switch, Router, Firewall, Access Point, UPS, NAS, Camera, VoIP Phone, IoT Device and Unidentified Device are added. `network_device` stays as "Other Network Device", and existing assets with a `device_role` move into the new types. No back-compat is needed before 1.0.
5. **Client control and visibility:** a client's portal admins can switch discovery off for their organization, and see its scans and the devices it found. The MSP's opt-in per client stays off by default.
6. **Windows ping and ARP:** the `huxley-agent-netwin` FFI crate is approved, in D7. Windows starts with TCP probes, the ARP nudge and WMI neighbours.
   - *Amended (sc-379):* built after D6. `huxley-agent-netwin` (`windows-sys`, `unsafe` only behind SAFETY comments, like `huxley-agent-tpm-win`) gives the scan process `IcmpSendEcho2`/`Icmp6SendEcho2` (blocking calls on Tokio's blocking pool, at most 64 at once, 1 s each), `GetIpNetTable2` and `GetUnicastIpAddressTable` in place of WMI, and `SIO_TCP_INITIAL_RTO` with no SYN retransmissions, so a refused connect fails at once instead of being retried for about two seconds (closed ports looked silent). The HTTP probe became a bounded `GET /` (32 KiB, 3 s, redirects not followed) so it can read the page title as well as `Server`. *Amended (sc-409):* the `GET /` also goes over TLS on HTTPS ports (443, 4443, 5001, 8006, 8443, 9443): rustls on aws-lc-rs, TLS 1.3 or 1.2, any certificate taken, no root store, so no files read in the sandbox. It follows up to 3 redirects, `http` or `https` only, to the same address and the same port or another of the job's ports. A redirect to a host name is never followed: the scan resolves no names, so a name could lead it off the job's ranges. A redirect to another address isn't followed either, even one in range, so a host's title is always its own. *Amended (sc-421):* a redirect to another address is followed when the scan probes that address anyway (its ranges as the device's config cut them down, without the device's own addresses), on the same port or another of the job's ports; anything else is still refused. `Http` gained `url`, the last URL asked when redirects were followed, so a title from another address isn't taken as this host's (classification skips it), and `legacy_tls`, set when TLS failed because the device offers only versions older than 1.2 (an older `ServerHello` or a `protocol_version` alert). No other TLS stack is added for those devices. Both fields are left out when empty; the gateway refuses unknown fields, so it must be deployed before agents that send them. The core also stopped holding a change in memory after `state.json` failed to save: it puts back what it had, so memory always matches the file. *Amended (sc-427):* `Host.http` is a list, one `Http` for each web port that gave a title, a `Server` header or legacy TLS (at most 64, in port order), so legacy TLS on one port is no longer hidden by a title on another. The server still reads a single object (what older agents send, and chunks stored before) as a one-page list, so the gateway must be deployed before agents that send lists. Classification uses each address's own page that says the most (`Host::best_page`: a title and a `Server` header, then a title, then a `Server` header, the lowest port on a tie). A device's `services.http` keeps every page, with the address it was on, and the asset's Network card lists them as the Discovery page does.
