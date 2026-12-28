# Network discovery

Network discovery finds the devices on your clients' networks that can't run the [Huxley Agent](agents.md): switches, firewalls, access points, printers, UPSes, NAS boxes, cameras, phones and other IoT devices. It works out what each one is, matches it to the [assets](assets.md) you already have, and keeps new ones waiting for you to review. The design is [ADR-158](adr/0158-network-discovery.md).

Discovery is part of **Assets and CMDB**: it needs that module on.

## Where devices come from

- **Agents' scans.** An agent whose local config allows it scans the ranges it's allowed to, when Huxley asks. Scanning from agents arrives in a later release. Huxley can never switch it on for a device: that takes the device's own config.
- **Imports.** A workflow can feed in devices from elsewhere, such as a Windows DHCP server's leases or a vendor's API, with the `core.discovery.ingest` step.

## What Huxley does with them

### One device, however many addresses

A router that answers on five addresses is one device. Records are merged when they share an SNMP engine ID, a MAC address seen first-hand, or the same name and serial number.

### What kind of device it is

Each device gets a suggested asset type and a confidence from 0 to 100, with the reasons kept so you can check them. Huxley looks at:

- LLDP and CDP capabilities, the device's own and what its neighbours report about it (a switch that reports a phone on a port, for example);
- SNMP: the services it says it offers, its maker's identifier (Cisco, Fortinet, APC and so on), and whether it answers the printer or UPS tables;
- open ports (9100 for printers, 554 for cameras, 5060 for phones);
- the services it announces over mDNS and SSDP, and its web page's title;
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

## In workflows

| Step | What it does |
|---|---|
| `core.discovery.ingest` | Feeds in devices from elsewhere and matches them. |
| `core.discovery.reconcile` | Matches a scan's devices again. |
| `core.discovery.list_devices` | Lists the devices found, by status, site, type or missing. |

[Workflows](workflows.md#assets-and-the-huxley-agent) has their settings and output.

Trigger events:

| Event | When |
|---|---|
| `discovery.device_found` | A device was seen for the first time. With `deviceId`, `scanId`, `siteId`, `displayName`, `suggestedType`, `confidence`, `ips`, `status` and `assetId`. |
| `discovery.device_changed` | A device's addresses, hostname or firmware changed. With `changes` (a list of `ips`, `hostname`, `firmware`). |
| `discovery.review_needed` | A scan found new devices waiting for review. Raised once per scan, with `scanId`, `siteId`, `new` and `deviceIds`. |

## Permissions

| Permission | Allows |
|---|---|
| `discovery:read` | Seeing what discovery found. Technicians and read-only users have it. |
| `discovery:review` | Approving, merging and ignoring found devices. Technicians have it. |
| `discovery:manage` | Setting discovery up. Admins have it. |

## For administrators

Huxley's register of MAC address makers comes from the IEEE Registration Authority's public listings, and ships with Huxley. Developers refresh it with `just oui-update`.
