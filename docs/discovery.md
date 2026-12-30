# Network discovery

Network discovery finds the devices on your clients' networks that can't run the [Huxley Agent](agents.md): switches, firewalls, access points, printers, UPSes, NAS boxes, cameras, phones and other IoT devices. It works out what each one is, matches it to the [assets](assets.md) you already have, and keeps new ones waiting for you to review. The design is [ADR-158](adr/0158-network-discovery.md).

Discovery is part of **Assets and CMDB**: it needs that module on.

## Where devices come from

- **Agents' scans.** An agent whose local config allows it scans the ranges it's allowed to, when Huxley asks (see [Scanning through an agent](#scanning-through-an-agent)). Huxley can never switch it on for a device: that takes the device's own config.
- **Imports.** A workflow can feed in devices from elsewhere with the `core.discovery.ingest` step: a Windows DHCP server's leases, or the devices a UniFi or Meraki controller knows (see [Imports](#imports)).

## What Huxley does with them

### One device, however many addresses

A router that answers on five addresses is one device. Records are merged when they share an SNMP engine ID, a MAC address seen first-hand, or the same name and serial number.

### What kind of device it is

Each device gets a suggested asset type and a confidence from 0 to 100, with the reasons kept so you can check them. Huxley looks at:

- LLDP and CDP capabilities, the device's own and what its neighbours report about it (a switch that reports a phone on a port, for example);
- SNMP: the services it says it offers, its maker's identifier (Cisco, Fortinet, APC and so on), and whether it answers the printer or UPS tables;
- open ports (9100 for printers, 554 for cameras, 5060 for phones);
- the services it announces over mDNS and SSDP, and its web pages' titles (one for each web port);
- who made its network card, from the IEEE's public register of MAC address blocks.

Below a confidence of 40, the suggestion is **Unidentified Device**.

### Matching

Huxley matches each device, in order:

1. **To a device found before:** SNMP engine ID, then serial number, then a MAC address. A device with none of those, such as a host behind a router, is matched by its IP address at the same site.
2. **To an asset:** the discovery ID kept on the asset, then serial number, then a MAC address or SNMP engine ID the asset is known by. Agents record their devices' MAC addresses, so a discovered computer that runs the agent matches the agent's asset instead of becoming a second one. Discovery marks it **Has an agent**.

Some things are never used to match:

- **Randomised MAC addresses**, the kind phones and laptops make up for privacy. Huxley keeps them, but never matches on them.
- **A router's MAC address seen on other subnets.** Every address behind a router shows the router's MAC, so it says nothing about the device.
- **A hostname on its own.** Names repeat and change, so a device with the same hostname as an asset is offered as a possible match for you to review, never merged.
- **Placeholder serial numbers** such as `0`, `N/A` or `To be filled by O.E.M.`.

### Assets

What discovery learns updates the device's asset: its IP and MAC address, firmware, and for printers and UPSes their page count, toner, battery and load. Values someone typed by hand are kept. Values from another source, such as the agent or an RMM sync, are never overwritten.

How new devices are handled is set per scan (or per import):

| Setting | New devices |
|---|---|
| **Wait for review** (the default) | Wait in the review queue. |
| **Make assets when sure** | Become assets at once when the confidence is 80 or more and the device has a stable identity (a serial number, SNMP engine ID or real MAC address). The rest wait for review. |
| **Only update linked assets** | Are recorded, but only devices already linked to assets update them. |

## Reviewing found devices

Go to **Assets → Discovery**. You need `discovery:read` to see it, and `discovery:review` to decide.

**Review** lists the devices waiting for review, newest first. Each one shows what it looks like (its suggested asset type and how sure Huxley is), its addresses and maker. Open **Why?** to see the evidence. When an asset has the same name, it says **Might be** that asset. Huxley never merges on a name by itself.

For each device:

- **Approve** makes it an asset of its client, of the type shown. Pick another type first if it's wrong. Later scans keep the asset up to date.
- **Merge Into Asset** keeps it as an asset you already have: find the asset, and Huxley links the device to it. Values someone set by hand on the asset stay, and discovery fills in what's missing.
- **Ignore** sets it aside, with a reason if you like (a guest's phone, a lab device). It leaves the queue, and later scans don't bring it back or update its asset.

Pick several devices to **Approve Picked** (each as its suggested type) or **Ignore Picked** at once. Devices that can't be done are listed, and the rest go ahead.

**Devices** lists everything found, with filters for status, type and devices not seen lately. Click a device with an asset to open the asset. An ignored device has **Restore**: it goes back to review, or, if it had an asset, is kept as that asset again.

People who can review get a notification when a scan finds new devices waiting. The **Network discovery** pack (`huxley/network-discovery`) sends it. It's installed with Assets and CMDB; change who's told in its workflow.

An asset that discovery or the agent knows shows a **Network** card, with its addresses, maker, its **Web pages** (each web port's title or `Server` header, where a redirect led, and **legacy TLS only**, as on the Discovery page), when it was last seen, and the MAC addresses and SNMP engine IDs that recognise it. **Connected To** lists what it's plugged into (or, for a switch, what's plugged into it): the device at the other end, the ports at both ends, the VLAN, and how Huxley knows (LLDP, CDP, FDB, or API for a link a UniFi or Meraki controller reported).

## Topology

**Topology** in **Assets → Discovery** maps one client's network: firewalls and routers at the top, then switches, access points and everything else, each under what it's connected to. Pick the client with **Organization** first (and a **Site**, when it has several). Each link shows the ports at its ends and its VLAN. A device with more than six end devices on it shows them as one chip: click it to show them all. Click a device to open its asset, or, if it isn't an asset yet, to find it in **Devices**. Devices with no known link are listed under the map.

Links come from what scans read from switches and routers over SNMP:

- **LLDP and CDP neighbours.** A device's neighbour on a port is linked to that port. The neighbour is recognised by its chassis MAC address, its management address or its name.
- **Forwarding tables.** A MAC address a switch learned on a port is linked to that port, but only on an access port: one with at most two MAC addresses and no switch, router or access point behind it (by LLDP or CDP). When several switches have the address on an access port, the one with the fewest addresses on that port wins. A router's ARP table tells Huxley which device a MAC address belongs to when the device was found by its IP address.

A MAC address no scan has found as a device yet shows as a dashed box, with the maker its address is registered to. Links a switch's newest table no longer shows are dropped. Links not seen for 30 days are dropped as well.

Without SNMP there are no links: scans that only ping and listen see devices, not the cables between them. [UniFi and Meraki imports](#imports) add links from what their controllers know. They're shown as **API** links, whether the controller gave them as LLDP neighbours or as the switch port a client is on, and the same rules apply to them (a client's switch port is linked only on an access port). An import drops the links its devices' newest import no longer shows.

### In the CMDB

Links between two devices that are both assets become **connects to** relationships on the assets, marked **Found by discovery**, with the ports, VLAN and how the link was seen. Huxley keeps them up to date. They're added when a scan sees the link or a device is approved, and removed when the link hasn't been seen for 7 days or a device is ignored.

Relationships people make are never changed. If someone has already related two assets with **connects to**, in either direction, discovery leaves that pair alone.

Deleting a relationship discovery made is lasting: discovery doesn't add that pair back, even while switches still report the link. On the map the link is drawn dotted and labelled **Not in CMDB**, and the pair is listed under **Removed From the CMDB** below the map. **Allow Again** there (with `asset:write` at the client) lets discovery relate them again, at once if the link is still seen.

Each time discovery adds or removes relationships, the audit log gets one `discovery.relationships_changed` record: how many were added and removed, how many linked pairs were left out because someone removed them, and the first 50 changes by asset name. It names the scan or the device decision that caused them. Deleting a discovery relationship is audited as `asset.unrelated` with `"blocked": true`, and allowing it again as `asset.relationship_allowed`.

## Imports

Imports feed devices in from somewhere other than a scan. Each one is kept as a scan of its own (its **source** says where it came from: `dhcp`, `unifi` or `meraki`), and its devices are matched, reviewed and turned into assets exactly like a scan's. A MAC address from a DHCP lease or a vendor's API counts as the device's own, so imports match the devices scans found, and the assets agents keep, by MAC address.

A record Huxley can't take, such as a device whose address isn't an IP address, is left out and the rest are imported. The import's output says how many were left out (`skipped`) and why (`warnings`, the first 50).

A client that has [switched network discovery off](#the-clients-off-switch) in the portal gets no imports either: the import fails with `discovery_off` and nothing is kept.

Each import workflow takes the client (**Client**, the organization; default the run's), optionally a **Site**, and **New devices**: `review` (the default), `auto` or `never`, as in [Assets](#assets). Run them by hand, or turn on their daily schedule (off when installed) and set the inputs on the schedule.

### Windows DHCP leases

The **Network discovery** pack's *Import DHCP leases* workflow reads a Windows DHCP server's leases through the [Huxley Agent](agents.md) on the server, and imports them for the server's client: each lease's address, its client's MAC address and the host name the client gave. It reads active leases and reservations in use, from every IPv4 scope (or the **IPv4 scopes** you list) and, unless you turn it off, the IPv6 ones. An IPv6 lease gives a MAC address only when the client's DUID carries one. A computer's IPv4 and IPv6 leases are one device.

To set it up:

1. Install the Huxley Agent on the DHCP server.
2. Approve the *Read DHCP leases for network discovery* script (`huxley-dhcp-leases`, a PowerShell 7 script the pack adds to the script library) under **Engine → Scripts**, with your policy's approvals (see [Approve a script version](agents.md#approve-a-script-version)). It only reads: it runs `Get-DhcpServerv4Scope`, `Get-DhcpServerv4Lease`, `Get-DhcpServerv6Scope` and `Get-DhcpServerv6Lease` from the `DhcpServer` module and prints what it found. It runs as SYSTEM.
3. Run *Import DHCP leases* with the server's device ID as **DHCP Server** (the ID is on the device's page under **Settings → Huxley Agent → Devices**). For a nightly import, turn on its schedule and set `device_id` in the schedule's inputs. Add a schedule for each DHCP server.

The run fails, and imports nothing, if the device isn't a Windows agent device at the run's organization or below, or if the script doesn't succeed (its error is in the run's error). A scope the script can't read is left out, and the run's `notes` output says which. At most 4096 leases are read; the rest are left out, with a note.

### UniFi

The **UniFi** pack (`huxley/unifi`, in the community [pack registry](packs.md#integration-packs)) adds the `unifi` integration, for the official UniFi Network API (UniFi Network 9.0 and later), and the *Import UniFi devices* workflow.

1. In UniFi, make an API key: **Settings → Control Plane → Integrations → Create API Key**.
2. Install the pack, then add a connection to the **UniFi Network** integration with the console's address (such as `unifi.example.com`) and the API key. Huxley must be able to reach the console, with a certificate it can check. A console on a client's private network needs the operator to allow it (`HUXLEY_ENGINE__EGRESS__PRIVATE_HOSTS`; see [Configuration](configuration.md)).
3. Run *Import UniFi devices*. Leave **UniFi Site** empty for every site on the console (each is kept as its own import), and leave **Include Clients** on to import the clients connected now as well.

What comes from UniFi:

| UniFi | Discovery |
|---|---|
| A device's MAC and IP address, and name | Its MAC (`api`), address and name |
| Its model and firmware version | Model and firmware, with Ubiquiti as the maker |
| Its features: `gateway`, `accessPoint`, `switching` | Router, access point or switch (in that order) |
| The device it connects up to | A link to that device, shown in [Topology](#topology) |
| A client's MAC and IP address, and name | A device of its own. VPN clients, which have no MAC address, are left out. |
| From the classic API: a device's serial number | Its serial number |
| From the classic API: the port a device connects up through, and the port at the other end | The ports at both ends of its link |
| From the classic API: the LLDP neighbours a device sees that aren't UniFi devices (`lldp_table`), such as another maker's switch or a phone | A link from that port to the neighbour: to the device with that MAC address if discovery knows it, otherwise to the MAC address alone |
| From the classic API: the switch port each wired client is on | A link from that port to the client (only on an access port: at most two clients) |

UniFi's official API doesn't give serial numbers or switch ports, so the workflow also reads UniFi's classic API (`stat/device` and `stat/sta`), which also lists the LLDP neighbours each device sees,, which a UniFi OS console answers with the same API key. Turn **Serial Numbers and Switch Ports** off to leave it out. A console that doesn't answer it (an older one, say) is imported without them: the devices match by MAC address and their links show no ports.

### Meraki

The **Cisco Meraki** pack (`huxley/meraki`, in the community registry) adds the `meraki` integration, for the Meraki Dashboard API (v1), and the *Import Meraki devices* workflow.

1. In the Meraki dashboard, turn on **Organization → Settings → Dashboard API access**, then make an API key under **My Profile → API keys**, as a user who can read the organizations you'll import (read-only is enough).
2. Install the pack, then add a connection to the **Cisco Meraki Dashboard** integration with the key. Change **host** only if your dashboard isn't on `api.meraki.com` (for example `api.meraki.ca`).
3. Run *Import Meraki devices* with a **Meraki Network** ID, or a **Meraki Organization** ID for all of its networks (each kept as its own import). With a client's own key, **Every Meraki Organization** imports every network the key reaches instead. **Clients Seen in the Last (days)** (default 1, at most 31; 0 for none) says which clients come too.

What comes from Meraki:

| Meraki | Discovery |
|---|---|
| A device's MAC, LAN IP (an appliance's WAN IP if it has none), and name | Its MAC (`api`), address and name. A device with neither address is left out. |
| Its model, serial number and firmware | Model, serial number and firmware, with Cisco Meraki as the maker |
| Its model family: MS (and Catalyst C9), MR and CW, MX, Z and MG, MV | Switch, access point, router or camera |
| The LLDP and CDP neighbours on each port of a switch, security appliance or access point | A link from that port to the neighbour: how Meraki devices connect to each other (and to others that speak LLDP or CDP). Turn **Links Between Devices** off to skip it (it's one call a device). |
| The switch port each wired client was last seen on | A link from that port to the client, as from a switch's forwarding table (only on an access port: at most two clients) |
| A client's MAC and IP address, and its DHCP, mDNS or given name | A device of its own. Clients with no IPv4 address are left out. |

### Which connection

The UniFi and Meraki workflows use the connection to their integration nearest the run's organization. A run at your MSP uses your MSP's connection, with **Client** saying whose devices they are.

To keep one per client, add each client's connection at the client's organization. Then either run the workflow in the client's organization, or run it at your MSP with **Every Client** on (and on its schedule, set `every_client: true` in the inputs). It then finds each client below with its own connection to the integration, and runs the import again in that client's organization, with its own connection: every site on a UniFi console, every Meraki organization a client's key reaches. **New Devices** and the client settings carry over. Clients that have switched discovery off are skipped, and the run's `skipped` output names them; a client whose import fails doesn't stop the others, and its `error` is in the run's `clients` output.

## In workflows

| Step | What it does |
|---|---|
| `core.discovery.ingest` | Feeds in devices from elsewhere and matches them. |
| `core.discovery.reconcile` | Matches a scan's devices again. |
| `core.discovery.list_devices` | Lists the devices found, by status, site, type or missing. |
| `core.discovery.approve` | Approves devices as assets, or merges one into an asset. |
| `core.discovery.ignore` | Ignores devices. |
| `core.discovery.scan` | Scans a profile with its first ready collector, and (by default) waits for the results. |
| `core.discovery.list_profiles` | Lists profiles: `enabled` ones, at a `site_id`, or `allowed` ones (where scans may run now). |
| `core.discovery.connected_clients` | Lists the clients below with their own connection to an `integration`, leaving out those that switched discovery off. |
| `core.discovery.missing_devices` | Marks devices not seen for `days` (default 14) as missing, and announces each once. |

A workflow can scan only profiles at its own organization or below, through the same gates as any scan. Approving and ignoring in a workflow happens as the run's identity: the person who started it, or the workflow's run-as service account. That identity needs `discovery:review` where the devices are.

[Workflows](workflows.md#assets-and-the-huxley-agent) has their settings and output.

Trigger events:

| Event | When |
|---|---|
| `discovery.device_found` | A device was seen for the first time. With `deviceId`, `scanId`, `siteId`, `displayName`, `suggestedType`, `confidence`, `ips`, `status` and `assetId`. |
| `discovery.device_changed` | A device's addresses, hostname or firmware changed. With `changes` (a list of `ips`, `hostname`, `firmware`). |
| `discovery.review_needed` | A scan found new devices waiting for review. Raised once per scan, with `scanId`, `siteId`, `new` and `deviceIds`. |
| `discovery.device_approved` | A device was approved or merged. With `deviceId`, `displayName`, `siteId`, `assetId`, `merged` and `typeKey`. |
| `discovery.device_ignored` | A device was ignored. With `deviceId`, `displayName`, `siteId` and `reason`. |
| `discovery.device_missing` | No scan has seen a device for the days `core.discovery.missing_devices` was given. Raised once per device, with `deviceId`, `siteId`, `displayName`, `status`, `assetId`, `ips`, `lastSeen` and `days`. |
| `discovery.scan_started` | A collector started a scan. With `scanId` and `deviceId`. |
| `discovery.scan_finished` | A scan ended and its results are in. With `scanId`, `profileId`, `siteId`, `deviceId`, `status`, `found`, `refusedRanges` and `stats`. A scan handed on to the next collector isn't announced; the one that ends the chain is. |

## Scanning through an agent

A scan runs on one of the client's agent devices, its **collector**, only when all of these are on:

1. **The device's own config.** Its `agent.toml` has a `[discovery]` section with an `allow` list of the networks it may scan (see [Network discovery from a device](agents.md#network-discovery-from-a-device); the installers can write it). Huxley can't add to the list or switch it on.
2. **The signed agent policy.** In **Settings → Huxley Agent**, tick **Allow network discovery** under the provider's policy rules, then sign the new policy with `huxley-root` and upload it. A client that switches discovery off is left out of the next policy.
3. **The client's opt-in**, off by default. Switch **Network Discovery** on in the client's **Assets** tab (`discovery:manage`), or `PUT /api/v1/discovery/settings/{orgId}` with `{"enabled": true}`. The card also says when the client has switched it off in the portal.
4. **The client hasn't switched it off.** A client's portal admins can switch discovery off for their organization (see [The client's off switch](#the-clients-off-switch)). That wins over everything above.

The device scans only the parts of a scan's ranges its own config allows, and reports the rest as **refused** (never probed). It finds hosts in its ARP and neighbour tables, nudges the subnets it's attached to with one UDP datagram per address, pings (where the system lets unprivileged programs ping), tries a TCP connection to each port, and asks the subnets it's attached to what devices offer over mDNS, SSDP and NetBIOS. It never sends exploits, guesses passwords or changes anything. Each scan sends at most its rate in probes a second (never more than the device's own `max_rate_pps`), and stops after its longest run time.

When the scan has finished and its results are in, Huxley raises `discovery.scan_finished`, and the **Network discovery** pack's *Match what a network scan found* workflow matches what it found, as above. New devices wait in the review queue, unless the scan's profile says otherwise.

### Profiles

A **profile** says what to scan for a client, usually at one of its sites. They're under **Assets → Discovery → Profiles**: **New Profile** makes one (`discovery:manage`), and each profile has **Scan Now**, **Edit** and **Delete**. A profile whose client isn't opted in, or has switched discovery off, says so. In the editor, add collectors from the client's agent devices and put them in order; each shows whether it's ready, offline, busy or has no `[discovery]` in its config.

| Setting | What it does |
|---|---|
| **Ranges** | Up to 64 networks to scan, such as `192.168.10.0/24`. **Exclude** lists networks inside them to leave alone. |
| **Methods** | Neighbour tables, the ARP nudge, ping, TCP ports, mDNS (Bonjour) services, SSDP (UPnP) devices and NetBIOS names (all by default; the last three ask only on the collector's own subnets), and SNMP (see [SNMP](#snmp)). |
| **TCP ports** | Up to 64 ports to try. None: the usual 14 (remote access, the web, file sharing and printing). **Read web page titles** reads the `Server` header and title of open web ports, over HTTP or HTTPS. Each web port that answered has its own record. It follows redirects on the same address and to other addresses in the scan's ranges, and shows where it ended up; a device that offers only TLS 1.1 or older shows **legacy TLS only** ([what the scan does](agents.md#network-discovery-from-a-device)). |
| **Rate** | Probes a second, 1 to 1000 (default 25). The device's own limit may be lower. |
| **Longest run** | 30 seconds to a day (default 15 minutes). |
| **Collectors** | Up to 8 of the client's own agent devices, in order. |
| **SNMP credentials** | With SNMP on: up to 4 SNMP items from the vault, in order. |
| **Hand on after** | How long a collector has to take a scan before the next one gets it (default 2 minutes). |
| **New devices** | Wait for review (default), make assets when sure, or only update linked assets (see [Assets](#assets)). |
| **On** | Off: the nightly scans skip it, and it can't be scanned now. |

A profile's collectors are always its client's own agent devices: a device of the provider's is never a client's collector. A scan goes to the first collector that's **ready**: active, checked in within the last 3 minutes, with `[discovery]` in its config, and not busy with another scan. If it doesn't take the scan within the profile's hand-on time, the scan goes to the next ready collector that hasn't had it, and the first one's is marked expired. When none is left, the scan waits for its collector until it expires (10 minutes after it was made).

The best collector is a server that's always on, at the site, with the site's networks in its allow list.

**Assets → Discovery → Scans** lists the latest scans: the profile and client, the collector, the ranges and any the device refused, the status (a scan passed to the next collector shows **Handed On**), and how many hosts it found. While a scan is waiting or running the tab updates itself. An endpoint's page (**Endpoints → device**) has a **Discovery** card: whether its config allows scanning, how many networks and how fast, whether it can ping, and its latest scans.

Every change to a profile is audited (`discovery.profile_created`, `discovery.profile_updated` with what changed, `discovery.profile_deleted`).

### SNMP

With **SNMP** ticked in a profile, its collector asks each host it found the read-only questions SNMP can answer: its name, maker's identifier, description and uptime, its interfaces and their MAC addresses, the serial number, model and firmware of its chassis, its LLDP and CDP neighbours, a switch's forwarding table and VLANs, a router's ARP table, a printer's page count and toner, a UPS's battery, and a NAS's volumes. It never changes anything on a device (no SNMP `SET`), and asks only those tables.

SNMP needs credentials, and Huxley never guesses one (not even `public`):

1. On the client's **Passwords** tab, click **Add**, choose the kind **SNMP**, and fill in either a **v2c** community, or a **v3** user, security level, authentication (SHA-1 or SHA-2) and privacy (AES) protocols and keys. Keep credentials the MSP uses everywhere in the MSP's own vault instead. See [SNMP credentials](vault.md#snmp-credentials).
2. In the profile, tick **SNMP** and add up to 4 of them under **SNMP Credentials**, in the order to try them. You need `vault:reveal` where each one is, because every scan uses it.

Each host is tried with the credentials in order. The one that answered is remembered for the device, and later scans try it first there.

Each scan reveals the profile's credentials (each reveal is in the vault's reveal log, with the scan and the collector as the reason) and encrypts them for its collector's own key, bound to that scan. Huxley forgets them once the device has taken the job. On the device, only the core can decrypt them, and it hands them to the scan process for that scan only. They're never in the device's logs or the scan's results, and a collector that doesn't take the scan in time doesn't get them: the next one gets its own copy. A device whose config says `snmp = false` in `[discovery]` never sends SNMP.

What SNMP says about a device makes its classification surer. A later scan that hears no SNMP from it (its credential stopped working, or the scan left SNMP out) doesn't make it less sure. A device's SNMP engine ID recognises it from scan to scan, whatever its addresses, unless it's one many devices share (all zeros, for example).

### Schedules

The **Network discovery** pack's *Scan clients' networks* workflow scans every turned-on profile at 2:00 each night, for the clients you opted in that haven't switched discovery off. A profile whose collectors are all offline or busy is skipped, and the rest still scan. Change the time in the workflow's schedule, or run it by hand.

*Tell reviewers about missing devices* runs every Monday at 7:00. It marks devices no scan has seen for 14 days as missing, each one once, and tells the people who can review discovered devices how many there are. A device that's seen again is no longer missing. Ignored devices and agents' own devices (which report going offline themselves) are left out.

### The client's off switch

A client's portal admins (`portal.agent:manage`) can switch network discovery off for their organization, under **Huxley Agent → Network Discovery** in the portal (`PUT /api/portal/v1/agents/discovery` with `{"allowed": false}`). It means no network discovery for them, whatever the source. Off wins over the MSP's opt-in, its profiles, its imports and its schedules:

- scans not yet started are cancelled at once, and no new ones are made;
- [imports](#imports) (DHCP leases, UniFi, Meraki, or any workflow's `core.discovery.ingest`) into the client's organization fail with `discovery_off`, and import nothing;
- the client's devices stop asking for scans;
- the next signed policy turns discovery off for the client, so its devices refuse scans themselves.

A scan already running finishes. What was found before stays. Switching it back on only lifts the client's own veto: the MSP's opt-in still decides scans (imports don't need it).

Client admins with `portal.agent:read` see whether discovery is on, which of their devices can scan, the latest scans and the devices found (`GET /api/portal/v1/agents/discovery`).

## Permissions

| Permission | Allows |
|---|---|
| `discovery:read` | Seeing what discovery found. Technicians and read-only users have it. |
| `discovery:review` | Approving, merging and ignoring found devices. Technicians have it. |
| `discovery:manage` | Setting discovery up: a client's opt-in, profiles and their collectors, and scanning now. Admins have it. |

## In the API

| Endpoint | What it does |
|---|---|
| `GET /api/v1/discovery/devices` | The devices you can see, with counts by status. Filter by `status`, `orgId`, `siteId`, `type`, `missing` and `q`. |
| `GET /api/v1/discovery/devices/{id}` | One device. |
| `POST /api/v1/discovery/devices/{id}/approve` | Approve it: `typeKey` (default: suggested), or `mergeInto` an asset's id. Send the `version` you read. |
| `POST /api/v1/discovery/devices/{id}/ignore` | Ignore it, with an optional `reason`. |
| `POST /api/v1/discovery/devices/{id}/restore` | Bring an ignored device back. |
| `POST /api/v1/discovery/devices/bulk` | Approve or ignore up to 200 devices: `ids`, `action` (`approve` or `ignore`), `typeKey`, `reason`. |
| `GET /api/v1/assets/{id}/network` | An asset's Network card: its discovered devices, identifiers, and the `connections` from links (`asset:read`). |
| `GET /api/v1/discovery/topology?orgId=` | A client's map (`discovery:read` there): its devices that aren't ignored (at most 2,000, most recently seen first), the links between them, a node for each MAC address no device has (`status` `ghost`, id `mac:<address>`), and its sites. Filter by `siteId`. Each link says whether it's `blocked`, and `blocked` lists the client's pairs that discovery leaves out of the CMDB. |
| `DELETE /api/v1/discovery/topology/blocks/{id}` | Lets discovery relate a blocked pair again (`asset:write` at the client). |
| `POST /api/v1/discovery/scans` | Scan now with one collector, without a profile (`discovery:manage` at the device's organization): `deviceId`, `ranges`, and optionally `exclude`, `methods` (`neighbours`, `nudge`, `icmp`, `tcp`, `mdns`, `ssdp`, `netbios`, `snmp`), `snmpItems` (with `snmp`: up to 4 SNMP vault items of the client or its provider, in order; each needs `vault:reveal` where it is, as in a profile), `tcpPorts`, `httpHead`, `ratePps` (default 25), `maxDurationSecs` (default 900). |
| `GET /api/v1/discovery/scans` | Scans you can see, newest first. Filter by `orgId`, `profileId`, `deviceId` and `status`. |
| `GET /api/v1/discovery/scans/{id}` | One scan: its status, stats, refused ranges, and what reconciling it did. `reissuedAs` names the scan it was handed on to. |
| `GET`, `POST /api/v1/discovery/profiles` | List profiles (filter by `orgId`, `siteId`, `enabled`), or make one (`discovery:manage` at its `orgId`; `snmpItems` also needs `vault:reveal` where each item is). |
| `GET`, `PUT`, `DELETE /api/v1/discovery/profiles/{id}` | One profile. Send the `version` you read with `PUT`. |
| `POST /api/v1/discovery/profiles/{id}/scan` | Scan a profile now (`discovery:manage`): optionally a `collector` of its to try first, and only some of its `ranges` or `methods`. |
| `GET /api/v1/discovery/snmp-credentials?orgId=` | The SNMP vault items a client's profiles can use (its own and its provider's that you can see in the vault), never their secrets. |
| `GET /api/v1/discovery/collectors?orgId=` | A client's agent devices as collectors to pick, best first, with whether each has discovery on, is online, can ping and is busy. |
| `GET`, `PUT /api/v1/discovery/settings/{orgId}` | Whether a client is opted in to discovery (`PUT` needs `discovery:manage`). |

## For administrators

Huxley's register of MAC address makers comes from the IEEE Registration Authority's public listings, and ships with Huxley. Developers refresh it with `just oui-update`.
