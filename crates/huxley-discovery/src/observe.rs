//! One scan's host records merged into devices (ADR-158 §6, matching step
//! 1): records that share an SNMP engine ID, a universally administered
//! MAC seen first-hand, or the same name and serial number are one device.
//! A router answering on five addresses becomes one device with five IPs.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::IpAddr;

use huxley_agent_proto::discovery::{Host, Mac, MacVia, Snmp};

use crate::oui;

/// Most MACs kept per device (a switch has one per port).
const MAX_DEVICE_MACS: usize = 64;

/// Serial numbers that aren't: placeholders firmware fills in.
pub fn real_serial(serial: &str) -> Option<String> {
    let s = serial.trim();
    let lower = s.to_ascii_lowercase();
    let junk = s.len() < 3
        || s.chars().all(|c| c == '0' || c == '-' || c == ' ')
        || [
            "n/a",
            "na",
            "none",
            "null",
            "unknown",
            "default string",
            "to be filled by o.e.m.",
            "to be filled by oem",
            "system serial number",
            "serial number",
            "not specified",
            "not available",
            "0123456789",
            "123456789",
            "chassis serial number",
            "invalid",
        ]
        .contains(&lower.as_str());
    (!junk).then(|| s.to_owned())
}

/// An snmpEngineID that identifies a device: 5 to 32 octets (RFC 3411),
/// lower-case hex, and not all zeros or all ones (agents that never set
/// one). `None` otherwise.
pub fn usable_engine_id(hex: &str) -> Option<String> {
    let hex = hex.trim().to_ascii_lowercase();
    let ok = (10..=64).contains(&hex.len())
        && hex.len().is_multiple_of(2)
        && hex.chars().all(|c| c.is_ascii_hexdigit())
        && !hex.chars().all(|c| c == '0')
        && !hex.chars().all(|c| c == 'f');
    ok.then_some(hex)
}

/// A MAC on a device, and how it was seen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceMac {
    pub mac: Mac,
    pub via: MacVia,
}

/// What one scan says about one device.
#[derive(Debug, Clone, Default)]
pub struct Observed {
    pub ips: BTreeSet<IpAddr>,
    /// MACs that are the device's own (never a router's seen across
    /// subnets), universal ones first.
    pub macs: Vec<DeviceMac>,
    pub hostname: Option<String>,
    pub engine_id: Option<String>,
    pub serial: Option<String>,
    pub model: Option<String>,
    pub firmware: Option<String>,
    pub vendor: Option<String>,
    pub open_tcp: BTreeSet<u16>,
    /// The records merged, for classification and services.
    pub hosts: Vec<Host>,
    /// LLDP/CDP capabilities other devices report for this one.
    pub neighbour_caps: BTreeSet<String>,
}

impl Observed {
    pub fn snmp(&self) -> impl Iterator<Item = &Snmp> {
        self.hosts.iter().filter_map(|h| h.snmp.as_ref())
    }

    /// Universal, unicast MACs: what identifies it.
    pub fn identity_macs(&self) -> impl Iterator<Item = Mac> + '_ {
        self.macs.iter().map(|m| m.mac).filter(|m| m.is_identity())
    }

    pub fn sys_name(&self) -> Option<&str> {
        self.snmp()
            .find_map(|s| s.sys_name.as_deref())
            .filter(|s| !s.is_empty())
    }

    pub fn sys_descr(&self) -> Option<&str> {
        self.snmp().find_map(|s| s.sys_descr.as_deref())
    }

    pub fn sys_object_id(&self) -> Option<&str> {
        self.snmp().find_map(|s| s.sys_object_id.as_deref())
    }

    /// Whether it answered SNMP in this scan.
    pub fn answered_snmp(&self) -> bool {
        self.snmp().next().is_some()
    }

    /// The scan's credential slot that it answered SNMP to.
    pub fn snmp_credential(&self) -> Option<&str> {
        self.snmp().find_map(|s| s.credential.as_deref())
    }

    /// Has an identity that survives an IP change.
    pub fn stable(&self) -> bool {
        self.engine_id.is_some() || self.serial.is_some() || self.identity_macs().next().is_some()
    }

    /// The name people know it by.
    pub fn display_name(&self) -> String {
        let first_text = |it: &mut dyn Iterator<Item = Option<String>>| {
            it.flatten()
                .map(|s| s.trim().to_owned())
                .find(|s| !s.is_empty())
        };
        let name = first_text(
            &mut [self.sys_name().map(str::to_owned), self.hostname.clone()].into_iter(),
        )
        .or_else(|| {
            first_text(
                &mut self
                    .hosts
                    .iter()
                    .map(|h| h.netbios.as_ref().and_then(|n| n.name.clone())),
            )
        })
        .or_else(|| {
            first_text(
                &mut self
                    .hosts
                    .iter()
                    .flat_map(|h| h.mdns.iter().map(|m| m.instance.clone())),
            )
        })
        .or_else(|| {
            first_text(
                &mut self
                    .hosts
                    .iter()
                    .flat_map(|h| h.ssdp.iter().map(|s| s.friendly_name.clone())),
            )
        });
        let ip = self
            .ips
            .iter()
            .next()
            .map_or_else(String::new, ToString::to_string);
        let name = name.unwrap_or_else(|| match &self.vendor {
            Some(v) => format!("{} {ip}", short_vendor(v)),
            None => ip,
        });
        name.chars().take(200).collect()
    }
}

/// A vendor's name without the company suffixes: "Cisco Systems, Inc" →
/// "Cisco Systems".
pub fn short_vendor(vendor: &str) -> String {
    let mut v = vendor.trim().trim_end_matches('.').to_owned();
    for suffix in [
        ", Inc",
        " Inc",
        ", Ltd",
        " Ltd",
        " Co.,Ltd",
        " Co., Ltd",
        " Corporation",
        " Corp",
        " GmbH",
        " LLC",
        " AG",
        " B.V.",
        " S.A.",
        " Limited",
        " Co.",
        ",",
    ] {
        if let Some(stripped) = v.strip_suffix(suffix) {
            v = stripped.trim_end().to_owned();
        }
    }
    v
}

/// The MACs of a record that are the host's own.
fn own_macs(h: &Host) -> Vec<DeviceMac> {
    let mut out: Vec<DeviceMac> = h
        .macs
        .iter()
        // Off-subnet hosts show the router's MAC in the neighbour table.
        .filter(|m| m.via != MacVia::Neighbour || h.l2_adjacent)
        .filter_map(|m| m.mac.parse().ok().map(|mac| DeviceMac { mac, via: m.via }))
        .collect();
    if let Some(s) = &h.snmp {
        out.extend(
            s.interfaces
                .iter()
                .filter_map(|i| i.mac.as_deref()?.parse::<Mac>().ok())
                .map(|mac| DeviceMac {
                    mac,
                    via: MacVia::SnmpIf,
                }),
        );
    }
    out
}

fn chassis_serial(s: &Snmp) -> Option<String> {
    let chassis = s
        .entity
        .iter()
        .filter(|e| e.class.as_deref() == Some("chassis"))
        .chain(s.entity.iter());
    chassis
        .filter_map(|e| e.serial.as_deref())
        .find_map(real_serial)
}

fn first<'a>(it: impl Iterator<Item = Option<&'a String>>) -> Option<String> {
    it.flatten()
        .map(|s| s.trim())
        .find(|s| !s.is_empty())
        .map(str::to_owned)
}

struct Union(Vec<usize>);

impl Union {
    fn find(&mut self, i: usize) -> usize {
        let mut root = i;
        while self.0[root] != root {
            root = self.0[root];
        }
        let mut i = i;
        while self.0[i] != root {
            let next = self.0[i];
            self.0[i] = root;
            i = next;
        }
        root
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[b.max(a)] = a.min(b);
        }
    }
}

/// Merges a scan's host records into devices, in the order they first
/// appear.
pub fn group(hosts: &[Host]) -> Vec<Observed> {
    let mut union = Union((0..hosts.len()).collect());
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (i, h) in hosts.iter().enumerate() {
        let mut keys = Vec::new();
        keys.push(format!("ip:{}", h.ip));
        if let Some(s) = &h.snmp {
            if let Some(e) = s.engine_id.as_deref().and_then(usable_engine_id) {
                keys.push(format!("engine:{e}"));
            }
            if let (Some(name), Some(serial)) = (&s.sys_name, chassis_serial(s)) {
                keys.push(format!(
                    "name+serial:{}:{serial}",
                    name.to_ascii_lowercase()
                ));
            }
        }
        for m in own_macs(h) {
            if m.mac.is_identity() {
                keys.push(format!("mac:{}", m.mac));
            }
        }
        for k in keys {
            match seen.get(&k) {
                Some(&j) => union.join(i, j),
                None => {
                    seen.insert(k, i);
                }
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for i in 0..hosts.len() {
        let root = union.find(i);
        groups.entry(root).or_default().push(i);
    }
    let mut out: Vec<Observed> = groups
        .into_values()
        .map(|members| observe(members.iter().map(|&i| &hosts[i])))
        .collect();
    neighbour_caps(&mut out);
    out
}

fn observe<'a>(hosts: impl Iterator<Item = &'a Host>) -> Observed {
    let hosts: Vec<Host> = hosts.cloned().collect();
    let mut o = Observed::default();
    let mut macs: Vec<DeviceMac> = Vec::new();
    for h in &hosts {
        if let Ok(ip) = h.ip.parse() {
            o.ips.insert(ip);
        }
        for m in own_macs(h) {
            if !macs.iter().any(|x| x.mac == m.mac) {
                macs.push(m);
            }
        }
        o.open_tcp.extend(h.open_tcp.iter().copied());
    }
    // Universal MACs first; the neighbour table's (what the device answers
    // with) before its other interfaces'.
    macs.sort_by_key(|m| {
        (
            !m.mac.is_identity(),
            m.via != MacVia::Neighbour && m.via != MacVia::Dhcp,
        )
    });
    macs.truncate(MAX_DEVICE_MACS);
    o.macs = macs;
    let snmp: Vec<&Snmp> = hosts.iter().filter_map(|h| h.snmp.as_ref()).collect();
    o.engine_id = snmp
        .iter()
        .find_map(|s| s.engine_id.as_deref().and_then(usable_engine_id));
    o.serial = snmp.iter().find_map(|s| chassis_serial(s));
    let entities = || snmp.iter().flat_map(|s| s.entity.iter());
    let chassis = || entities().filter(|e| e.class.as_deref() == Some("chassis"));
    o.model = first(chassis().chain(entities()).map(|e| e.model.as_ref()))
        .or_else(|| {
            first(
                snmp.iter()
                    .map(|s| s.ups.as_ref().and_then(|u| u.model.as_ref())),
            )
        })
        .or_else(|| {
            first(
                hosts
                    .iter()
                    .flat_map(|h| h.ssdp.iter().map(|s| s.model_name.as_ref())),
            )
        })
        .or_else(|| mdns_model(&hosts));
    o.firmware = first(
        chassis()
            .chain(entities())
            .flat_map(|e| [e.firmware.as_ref(), e.software.as_ref()]),
    )
    .or_else(|| {
        first(
            snmp.iter()
                .map(|s| s.ups.as_ref().and_then(|u| u.firmware.as_ref())),
        )
    });
    o.hostname = first(hosts.iter().map(|h| h.hostname.as_ref()));
    o.vendor = first(chassis().map(|e| e.manufacturer.as_ref()))
        .or_else(|| {
            o.macs
                .iter()
                .find_map(|m| oui::vendor(m.mac))
                .map(str::to_owned)
        })
        .or_else(|| {
            first(
                snmp.iter()
                    .map(|s| s.ups.as_ref().and_then(|u| u.manufacturer.as_ref())),
            )
        })
        .or_else(|| {
            first(
                hosts
                    .iter()
                    .flat_map(|h| h.ssdp.iter().map(|s| s.manufacturer.as_ref())),
            )
        })
        .or_else(|| {
            snmp.iter()
                .find_map(|s| s.sys_object_id.as_deref())
                .and_then(crate::classify::enterprise)
                .map(|e| e.vendor.to_owned())
        });
    for s in [&mut o.model, &mut o.firmware, &mut o.vendor]
        .into_iter()
        .flatten()
    {
        *s = s.chars().take(200).collect();
    }
    o.hosts = hosts;
    o
}

/// A printer's `ty=` (or a device's `model=`) TXT value.
fn mdns_model(hosts: &[Host]) -> Option<String> {
    hosts
        .iter()
        .flat_map(|h| h.mdns.iter())
        .flat_map(|m| m.txt.iter())
        .find_map(|t| t.strip_prefix("ty=").or_else(|| t.strip_prefix("model=")))
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

/// What LLDP and CDP neighbours say about each device: a switch reporting
/// a phone (LLDP-MED `telephone`) on a port tells us what that phone is.
fn neighbour_caps(devices: &mut [Observed]) {
    let mut by_ip: HashMap<IpAddr, BTreeSet<String>> = HashMap::new();
    let mut by_mac: HashMap<Mac, BTreeSet<String>> = HashMap::new();
    for d in devices.iter() {
        for s in d.snmp() {
            for n in s.lldp.iter().chain(&s.cdp) {
                if let Some(ip) = n.mgmt_ip.as_deref().and_then(|i| i.parse().ok()) {
                    by_ip.entry(ip).or_default().extend(n.caps.iter().cloned());
                }
                if let Some(mac) = n.chassis_id.as_deref().and_then(|c| c.parse().ok()) {
                    by_mac
                        .entry(mac)
                        .or_default()
                        .extend(n.caps.iter().cloned());
                }
            }
        }
    }
    for d in devices.iter_mut() {
        let mut caps = BTreeSet::new();
        for ip in &d.ips {
            if let Some(c) = by_ip.get(ip) {
                caps.extend(c.iter().cloned());
            }
        }
        for m in &d.macs {
            if let Some(c) = by_mac.get(&m.mac) {
                caps.extend(c.iter().cloned());
            }
        }
        d.neighbour_caps = caps;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn placeholder_engine_ids_are_no_identity() {
        assert_eq!(
            super::usable_engine_id("80000009030001B2C0002"),
            None,
            "an odd number of hex digits"
        );
        assert_eq!(
            super::usable_engine_id(" 800000090300001B2C000002 ").as_deref(),
            Some("800000090300001b2c000002")
        );
        for bad in [
            "",
            "80",
            "0000000000",
            "ffffffffffff",
            "zz00000000",
            &"8".repeat(66),
        ] {
            assert_eq!(super::usable_engine_id(bad), None, "{bad}");
        }
    }

    use super::*;
    use huxley_agent_proto::discovery::MacSeen;

    fn host(ip: &str, mac: Option<&str>, l2: bool) -> Host {
        Host {
            ip: ip.into(),
            macs: mac.map_or_else(Vec::new, |m| {
                vec![MacSeen {
                    mac: m.into(),
                    via: MacVia::Neighbour,
                }]
            }),
            l2_adjacent: l2,
            ..Host::default()
        }
    }

    #[test]
    fn junk_serials_are_ignored() {
        for junk in [
            "0",
            "000000",
            "N/A",
            "To be filled by O.E.M.",
            "Default string",
            "  ",
            "Unknown",
        ] {
            assert_eq!(real_serial(junk), None, "{junk}");
        }
        assert_eq!(real_serial(" FOC1234X0AB ").as_deref(), Some("FOC1234X0AB"));
    }

    #[test]
    fn a_router_on_five_addresses_is_one_device() {
        let engine = |ip: &str| {
            let mut h = host(ip, None, false);
            h.snmp = Some(Snmp {
                engine_id: Some("80000009030000C1B1F2A3B4".into()),
                sys_name: Some("gw-01".into()),
                ..Snmp::default()
            });
            h
        };
        let hosts = vec![
            engine("10.0.0.1"),
            engine("10.0.1.1"),
            engine("10.0.2.1"),
            engine("10.0.3.1"),
            engine("192.168.1.1"),
            host("10.0.0.20", Some("00:1b:2c:3d:4e:5f"), true),
        ];
        let devices = group(&hosts);
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].ips.len(), 5);
        assert_eq!(
            devices[0].engine_id.as_deref(),
            Some("80000009030000c1b1f2a3b4")
        );
        assert_eq!(devices[0].display_name(), "gw-01");
    }

    #[test]
    fn a_routers_mac_across_subnets_identifies_nothing() {
        // Two hosts behind a router both show the router's MAC: they stay
        // two devices, and neither gets the MAC.
        let hosts = vec![
            host("10.9.0.5", Some("00:1b:2c:00:00:01"), false),
            host("10.9.0.6", Some("00:1b:2c:00:00:01"), false),
        ];
        let devices = group(&hosts);
        assert_eq!(devices.len(), 2);
        assert!(devices.iter().all(|d| d.macs.is_empty() && !d.stable()));
    }

    #[test]
    fn a_shared_mac_seen_first_hand_merges_records() {
        let hosts = vec![
            host("192.168.1.10", Some("00:1b:2c:00:00:02"), true),
            host("fe80::21b:2cff:fe00:2", Some("00-1B-2C-00-00-02"), true),
            // Randomised MACs never merge.
            host("192.168.1.11", Some("da:00:00:00:00:01"), true),
            host("192.168.1.12", Some("da:00:00:00:00:01"), true),
        ];
        let devices = group(&hosts);
        assert_eq!(devices.len(), 3);
        assert_eq!(devices[0].ips.len(), 2);
        assert!(devices[0].stable());
        assert!(!devices[1].stable());
    }
}
