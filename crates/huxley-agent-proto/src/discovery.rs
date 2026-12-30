//! Network discovery results (ADR-158 §4): what a collector found on its
//! LAN, shared by the agent's `scan` process, which builds them, and the
//! server, which parses them as hostile input. Unknown fields are refused,
//! and every list and string is capped.
//!
//! The agent sends raw facts only (addresses, open ports, SNMP values,
//! service records). The server classifies and matches them
//! (`huxley-discovery`), so classification can improve without agent
//! updates. `core.discovery.ingest` feeds the same shape in from DHCP
//! servers and vendor APIs.

use std::fmt;
use std::net::IpAddr;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// Format version, so the server can tell old agents from new.
pub const VERSION: u32 = 1;
/// The largest results chunk accepted, as JSON.
pub const MAX_CHUNK_BYTES: usize = 512 * 1024;
/// Most hosts in one scan (all chunks together).
pub const MAX_HOSTS: usize = 4096;

const MAX_TEXT: usize = 512;
/// The longest `http.url`: a 1 KiB path, and the scheme and address.
const MAX_URL: usize = 1100;
const MAX_MACS: usize = 32;
const MAX_PORTS: usize = 64;
const MAX_INTERFACES: usize = 256;
const MAX_FDB: usize = 2048;
const MAX_ARP: usize = 2048;
const MAX_NEIGHBOURS: usize = 256;
const MAX_ENTITIES: usize = 64;
const MAX_RECORDS: usize = 64;
const MAX_TXT: usize = 32;
const MAX_NOTES: usize = 64;

/// One chunk of a scan's results (or one ingested batch).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScanResults {
    pub version: u32,
    #[serde(default)]
    pub hosts: Vec<Host>,
    /// Ranges the job asked for that the device's local config doesn't
    /// allow (never probed).
    #[serde(default)]
    pub refused_ranges: Vec<String>,
    /// Methods that couldn't run, and why (e.g. ICMP without permission).
    #[serde(default)]
    pub notes: Vec<String>,
}

/// One address that answered, and what it told us.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Host {
    pub ip: String,
    #[serde(default)]
    pub macs: Vec<MacSeen>,
    /// On a subnet the collector is attached to, so its neighbour-table
    /// MAC is the host's own (not a router's).
    #[serde(default)]
    pub l2_adjacent: bool,
    #[serde(default)]
    pub rtt_ms: Option<u32>,
    /// A name for it from DNS or a DHCP lease.
    #[serde(default)]
    pub hostname: Option<String>,
    #[serde(default)]
    pub open_tcp: Vec<u16>,
    /// The web pages found, one per web port that answered, in port
    /// order (sc-427). A single object (what agents sent before) is read
    /// as one page.
    #[serde(default, deserialize_with = "one_or_many")]
    pub http: Vec<Http>,
    #[serde(default)]
    pub snmp: Option<Snmp>,
    #[serde(default)]
    pub mdns: Vec<Mdns>,
    #[serde(default)]
    pub ssdp: Vec<Ssdp>,
    #[serde(default)]
    pub netbios: Option<Netbios>,
}

/// A MAC address and where it was seen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MacSeen {
    pub mac: String,
    pub via: MacVia,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MacVia {
    /// The collector's ARP/NDP neighbour table.
    Neighbour,
    /// The device's own interface, over SNMP.
    SnmpIf,
    /// A switch's forwarding table.
    Fdb,
    /// A `NetBIOS` node-status answer.
    Nbstat,
    /// A DHCP server's lease.
    Dhcp,
    /// A vendor's API (a controller that knows its devices).
    Api,
}

impl MacVia {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Neighbour => "neighbour",
            Self::SnmpIf => "snmp_if",
            Self::Fdb => "fdb",
            Self::Nbstat => "nbstat",
            Self::Dhcp => "dhcp",
            Self::Api => "api",
        }
    }
}

/// Reads a list, or one value (or `null`) as a list of it.
fn one_or_many<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrMany<T> {
        Many(Vec<T>),
        One(T),
    }
    Ok(match Option::<OneOrMany<T>>::deserialize(d)? {
        None => Vec::new(),
        Some(OneOrMany::Many(v)) => v,
        Some(OneOrMany::One(t)) => vec![t],
    })
}

/// From a `GET /` on a web port: its `Server` header and page title.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Http {
    /// The port probed.
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub server: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    /// The last URL asked, when redirects were followed, e.g.
    /// `https://192.168.1.20:8443/login` (sc-421). Its host is always an
    /// IP address, and may be another host's: the title is then that
    /// page's, not this host's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The last page asked offers only TLS older than 1.2, which the
    /// agent doesn't speak, so it has no title (sc-421).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub legacy_tls: bool,
}

impl Http {
    /// The address in [`Self::url`], if there's one.
    pub fn url_ip(&self) -> Option<IpAddr> {
        let url = self.url.as_deref()?;
        let rest = url
            .strip_prefix("http://")
            .or_else(|| url.strip_prefix("https://"))?;
        let authority = &rest[..rest.find('/').unwrap_or(rest.len())];
        if let Some(v6) = authority.strip_prefix('[') {
            v6.split_once(']')?.0.parse().ok()
        } else {
            authority.split(':').next()?.parse().ok()
        }
    }

    /// Whether the title and server are another address's than `ip`
    /// (a redirect led there).
    pub fn elsewhere(&self, ip: &str) -> bool {
        self.url_ip()
            .is_some_and(|u| ip.parse::<IpAddr>().is_ok_and(|ip| ip != u))
    }
}

impl Host {
    /// The page that says most about this host itself, for classifying
    /// it: its own (not one a redirect led to on another address), with a
    /// title if one has, else with a `Server` header; the lowest port on
    /// a tie.
    pub fn best_page(&self) -> Option<&Http> {
        let says = |h: &Http| u8::from(h.title.is_some()) * 2 + u8::from(h.server.is_some());
        self.http
            .iter()
            .filter(|h| !h.elsewhere(&self.ip) && says(h) > 0)
            .fold(None, |best: Option<&Http>, h| match best {
                Some(b) if says(b) >= says(h) => Some(b),
                _ => Some(h),
            })
    }
}

/// Read-only SNMP values from a fixed OID allowlist.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snmp {
    /// The job's credential slot that answered (e.g. `snmp-1`), so the
    /// server can try it first next time.
    #[serde(default)]
    pub credential: Option<String>,
    /// snmpEngineID, as hex.
    #[serde(default)]
    pub engine_id: Option<String>,
    #[serde(default)]
    pub sys_descr: Option<String>,
    /// Dotted, e.g. `1.3.6.1.4.1.9.1.2066`.
    #[serde(default)]
    pub sys_object_id: Option<String>,
    #[serde(default)]
    pub sys_name: Option<String>,
    /// The sysServices layer bits (1 physical, 2 datalink/bridge,
    /// 4 internet/router, 8 end-to-end, 64 applications).
    #[serde(default)]
    pub sys_services: Option<u8>,
    #[serde(default)]
    pub sys_uptime_secs: Option<u64>,
    #[serde(default)]
    pub sys_location: Option<String>,
    #[serde(default)]
    pub sys_contact: Option<String>,
    /// The device's own enabled LLDP capabilities (lldpLocSysCapEnabled):
    /// see [`CAPABILITIES`].
    #[serde(default)]
    pub local_caps: Vec<String>,
    #[serde(default)]
    pub entity: Vec<Entity>,
    #[serde(default)]
    pub interfaces: Vec<SnmpInterface>,
    #[serde(default)]
    pub lldp: Vec<Neighbour>,
    #[serde(default)]
    pub cdp: Vec<Neighbour>,
    #[serde(default)]
    pub fdb: Vec<FdbEntry>,
    /// A router's ARP table (ipNetToMedia).
    #[serde(default)]
    pub arp: Vec<ArpEntry>,
    #[serde(default)]
    pub printer: Option<Printer>,
    #[serde(default)]
    pub ups: Option<Ups>,
    #[serde(default)]
    pub storage: Vec<Storage>,
}

/// An ENTITY-MIB physical entity (chassis, module, power supply).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entity {
    /// entPhysicalClass: `chassis`, `module`, `stack`, `powerSupply`, ...
    #[serde(default)]
    pub class: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub descr: Option<String>,
    #[serde(default)]
    pub serial: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub firmware: Option<String>,
    #[serde(default)]
    pub software: Option<String>,
    #[serde(default)]
    pub manufacturer: Option<String>,
}

/// An IF-MIB interface.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnmpInterface {
    pub index: u32,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub descr: Option<String>,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub mac: Option<String>,
    #[serde(default)]
    pub speed_mbps: Option<u64>,
    #[serde(default)]
    pub oper_up: Option<bool>,
    #[serde(default)]
    pub admin_up: Option<bool>,
    /// ifType, e.g. 6 (ethernetCsmacd), 71 (ieee80211), 24 (softwareLoopback).
    #[serde(default)]
    pub if_type: Option<u32>,
}

/// An LLDP or CDP neighbour seen on one of the device's ports.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Neighbour {
    #[serde(default)]
    pub local_port: Option<String>,
    #[serde(default)]
    pub chassis_id: Option<String>,
    #[serde(default)]
    pub port_id: Option<String>,
    #[serde(default)]
    pub port_descr: Option<String>,
    #[serde(default)]
    pub sys_name: Option<String>,
    #[serde(default)]
    pub sys_descr: Option<String>,
    #[serde(default)]
    pub mgmt_ip: Option<String>,
    /// Enabled capabilities: see [`CAPABILITIES`].
    #[serde(default)]
    pub caps: Vec<String>,
}

/// LLDP/CDP capability names.
pub const CAPABILITIES: &[&str] = &[
    "other",
    "repeater",
    "bridge",
    "wlan_ap",
    "router",
    "telephone",
    "docsis",
    "station",
    "host",
    "igmp",
    "two_port_mac_relay",
    "s_vlan",
    "c_vlan",
];

/// A MAC a switch learned on a port.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FdbEntry {
    pub mac: String,
    #[serde(default)]
    pub port: Option<String>,
    #[serde(default)]
    pub vlan: Option<u16>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArpEntry {
    pub ip: String,
    pub mac: String,
}

/// Printer-MIB values.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Printer {
    #[serde(default)]
    pub page_count: Option<u64>,
    #[serde(default)]
    pub toner_low: Option<bool>,
    #[serde(default)]
    pub status: Option<String>,
}

/// UPS-MIB (RFC 1628) values.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ups {
    /// `normal`, `low`, `depleted` or `unknown`.
    #[serde(default)]
    pub battery_status: Option<String>,
    #[serde(default)]
    pub runtime_minutes: Option<u32>,
    #[serde(default)]
    pub load_percent: Option<u8>,
    #[serde(default)]
    pub manufacturer: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub firmware: Option<String>,
}

/// HOST-RESOURCES storage (a NAS's volumes).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Storage {
    #[serde(default)]
    pub descr: Option<String>,
    #[serde(default)]
    pub size_bytes: Option<u64>,
    #[serde(default)]
    pub used_bytes: Option<u64>,
}

/// A DNS-SD service instance.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mdns {
    /// e.g. `_ipp._tcp`.
    pub service: String,
    #[serde(default)]
    pub instance: Option<String>,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub txt: Vec<String>,
}

/// An SSDP answer, with its description document's fields.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ssdp {
    #[serde(default)]
    pub st: Option<String>,
    #[serde(default)]
    pub server: Option<String>,
    #[serde(default)]
    pub friendly_name: Option<String>,
    #[serde(default)]
    pub manufacturer: Option<String>,
    #[serde(default)]
    pub model_name: Option<String>,
    #[serde(default)]
    pub device_type: Option<String>,
}

/// A `NetBIOS` node-status answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Netbios {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub workgroup: Option<String>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum DiscoveryError {
    #[error("results larger than {MAX_CHUNK_BYTES} bytes")]
    TooLarge,
    #[error("results aren't valid: {0}")]
    Malformed(String),
    #[error("{0}")]
    Invalid(String),
}

fn text(field: &str, value: &str) -> Result<(), DiscoveryError> {
    if value.len() > MAX_TEXT {
        return Err(DiscoveryError::Invalid(format!("{field} is too long")));
    }
    if value.chars().any(char::is_control) {
        return Err(DiscoveryError::Invalid(format!(
            "{field} has control characters"
        )));
    }
    Ok(())
}

fn opt(field: &str, value: Option<&String>) -> Result<(), DiscoveryError> {
    value.map_or(Ok(()), |v| text(field, v))
}

fn at_most<T>(field: &str, items: &[T], max: usize) -> Result<(), DiscoveryError> {
    if items.len() > max {
        return Err(DiscoveryError::Invalid(format!("more than {max} {field}")));
    }
    Ok(())
}

fn ip(field: &str, value: &str) -> Result<(), DiscoveryError> {
    value
        .parse::<IpAddr>()
        .map(|_| ())
        .map_err(|_| DiscoveryError::Invalid(format!("{field} isn't an IP address")))
}

fn mac(field: &str, value: &str) -> Result<(), DiscoveryError> {
    value
        .parse::<Mac>()
        .map(|_| ())
        .map_err(|()| DiscoveryError::Invalid(format!("{field} isn't a MAC address")))
}

impl ScanResults {
    /// Parses and checks a results chunk from the network.
    pub fn parse(bytes: &[u8]) -> Result<Self, DiscoveryError> {
        if bytes.len() > MAX_CHUNK_BYTES {
            return Err(DiscoveryError::TooLarge);
        }
        let results: Self =
            serde_json::from_slice(bytes).map_err(|e| DiscoveryError::Malformed(e.to_string()))?;
        results.check()?;
        Ok(results)
    }

    /// Checks sizes, characters and known values.
    pub fn check(&self) -> Result<(), DiscoveryError> {
        if self.version != VERSION {
            return Err(DiscoveryError::Invalid(format!(
                "unsupported results version {}",
                self.version
            )));
        }
        at_most("hosts", &self.hosts, MAX_HOSTS)?;
        at_most("refused ranges", &self.refused_ranges, MAX_NOTES)?;
        at_most("notes", &self.notes, MAX_NOTES)?;
        for r in &self.refused_ranges {
            text("refused_ranges", r)?;
        }
        for n in &self.notes {
            text("notes", n)?;
        }
        for (i, h) in self.hosts.iter().enumerate() {
            h.check()
                .map_err(|e| DiscoveryError::Invalid(format!("hosts/{i}: {e}")))?;
        }
        Ok(())
    }
}

impl Host {
    fn check(&self) -> Result<(), DiscoveryError> {
        ip("ip", &self.ip)?;
        at_most("MACs", &self.macs, MAX_MACS)?;
        for m in &self.macs {
            mac("macs.mac", &m.mac)?;
        }
        opt("hostname", self.hostname.as_ref())?;
        at_most("open ports", &self.open_tcp, MAX_PORTS)?;
        if self.open_tcp.contains(&0) {
            return Err(DiscoveryError::Invalid("open_tcp has port 0".into()));
        }
        at_most("web pages", &self.http, MAX_PORTS)?;
        for h in &self.http {
            if h.port == Some(0) {
                return Err(DiscoveryError::Invalid("http has port 0".into()));
            }
            opt("http.server", h.server.as_ref())?;
            opt("http.title", h.title.as_ref())?;
            if let Some(url) = &h.url
                && (url.len() > MAX_URL
                    || !url.bytes().all(|b| b.is_ascii_graphic())
                    || h.url_ip().is_none())
            {
                return Err(DiscoveryError::Invalid(
                    "http.url isn't an http or https URL to an IP address".into(),
                ));
            }
        }
        if let Some(s) = &self.snmp {
            s.check()?;
        }
        at_most("mDNS records", &self.mdns, MAX_RECORDS)?;
        for m in &self.mdns {
            text("mdns.service", &m.service)?;
            opt("mdns.instance", m.instance.as_ref())?;
            at_most("mDNS TXT strings", &m.txt, MAX_TXT)?;
            for t in &m.txt {
                text("mdns.txt", t)?;
            }
        }
        at_most("SSDP records", &self.ssdp, MAX_RECORDS)?;
        for s in &self.ssdp {
            for (f, v) in [
                ("ssdp.st", &s.st),
                ("ssdp.server", &s.server),
                ("ssdp.friendly_name", &s.friendly_name),
                ("ssdp.manufacturer", &s.manufacturer),
                ("ssdp.model_name", &s.model_name),
                ("ssdp.device_type", &s.device_type),
            ] {
                opt(f, v.as_ref())?;
            }
        }
        if let Some(n) = &self.netbios {
            opt("netbios.name", n.name.as_ref())?;
            opt("netbios.workgroup", n.workgroup.as_ref())?;
        }
        Ok(())
    }
}

impl Snmp {
    #[allow(clippy::too_many_lines)] // one block per table
    fn check(&self) -> Result<(), DiscoveryError> {
        if let Some(c) = &self.credential
            && (c.is_empty()
                || c.len() > 64
                || !c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        {
            return Err(DiscoveryError::Invalid(
                "snmp.credential isn't a slot".into(),
            ));
        }
        if let Some(e) = &self.engine_id
            && (e.is_empty() || e.len() > 128 || !e.chars().all(|c| c.is_ascii_hexdigit()))
        {
            return Err(DiscoveryError::Invalid(
                "snmp.engine_id is hex, at most 64 bytes".into(),
            ));
        }
        for (f, v) in [
            ("snmp.sys_descr", &self.sys_descr),
            ("snmp.sys_object_id", &self.sys_object_id),
            ("snmp.sys_name", &self.sys_name),
            ("snmp.sys_location", &self.sys_location),
            ("snmp.sys_contact", &self.sys_contact),
        ] {
            opt(f, v.as_ref())?;
        }
        if let Some(oid) = &self.sys_object_id
            && !oid
                .split('.')
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        {
            return Err(DiscoveryError::Invalid(
                "snmp.sys_object_id isn't a dotted OID".into(),
            ));
        }
        at_most("capabilities", &self.local_caps, CAPABILITIES.len())?;
        if let Some(c) = self
            .local_caps
            .iter()
            .find(|c| !CAPABILITIES.contains(&c.as_str()))
        {
            return Err(DiscoveryError::Invalid(format!("unknown capability {c:?}")));
        }
        at_most("entities", &self.entity, MAX_ENTITIES)?;
        for e in &self.entity {
            for (f, v) in [
                ("entity.class", &e.class),
                ("entity.name", &e.name),
                ("entity.descr", &e.descr),
                ("entity.serial", &e.serial),
                ("entity.model", &e.model),
                ("entity.firmware", &e.firmware),
                ("entity.software", &e.software),
                ("entity.manufacturer", &e.manufacturer),
            ] {
                opt(f, v.as_ref())?;
            }
        }
        at_most("interfaces", &self.interfaces, MAX_INTERFACES)?;
        for i in &self.interfaces {
            opt("interfaces.name", i.name.as_ref())?;
            opt("interfaces.descr", i.descr.as_ref())?;
            opt("interfaces.alias", i.alias.as_ref())?;
            if let Some(m) = &i.mac {
                mac("interfaces.mac", m)?;
            }
        }
        at_most("LLDP neighbours", &self.lldp, MAX_NEIGHBOURS)?;
        at_most("CDP neighbours", &self.cdp, MAX_NEIGHBOURS)?;
        for n in self.lldp.iter().chain(&self.cdp) {
            for (f, v) in [
                ("neighbour.local_port", &n.local_port),
                ("neighbour.chassis_id", &n.chassis_id),
                ("neighbour.port_id", &n.port_id),
                ("neighbour.port_descr", &n.port_descr),
                ("neighbour.sys_name", &n.sys_name),
                ("neighbour.sys_descr", &n.sys_descr),
            ] {
                opt(f, v.as_ref())?;
            }
            if let Some(m) = &n.mgmt_ip {
                ip("neighbour.mgmt_ip", m)?;
            }
            at_most("capabilities", &n.caps, CAPABILITIES.len())?;
            if let Some(c) = n.caps.iter().find(|c| !CAPABILITIES.contains(&c.as_str())) {
                return Err(DiscoveryError::Invalid(format!("unknown capability {c:?}")));
            }
        }
        at_most("forwarding entries", &self.fdb, MAX_FDB)?;
        for e in &self.fdb {
            mac("fdb.mac", &e.mac)?;
            opt("fdb.port", e.port.as_ref())?;
            if e.vlan.is_some_and(|v| v > 4095) {
                return Err(DiscoveryError::Invalid("fdb.vlan is 0 to 4095".into()));
            }
        }
        at_most("ARP entries", &self.arp, MAX_ARP)?;
        for e in &self.arp {
            ip("arp.ip", &e.ip)?;
            mac("arp.mac", &e.mac)?;
        }
        if let Some(p) = &self.printer {
            opt("printer.status", p.status.as_ref())?;
        }
        if let Some(u) = &self.ups {
            for (f, v) in [
                ("ups.battery_status", &u.battery_status),
                ("ups.manufacturer", &u.manufacturer),
                ("ups.model", &u.model),
                ("ups.firmware", &u.firmware),
            ] {
                opt(f, v.as_ref())?;
            }
            if u.load_percent.is_some_and(|l| l > 100) {
                return Err(DiscoveryError::Invalid(
                    "ups.load_percent is 0 to 100".into(),
                ));
            }
        }
        at_most("storage", &self.storage, MAX_RECORDS)?;
        for s in &self.storage {
            opt("storage.descr", s.descr.as_ref())?;
        }
        Ok(())
    }
}

/// A 48-bit MAC address. Parses `aa:bb:cc:dd:ee:ff`, `aa-bb-cc-dd-ee-ff`,
/// `aabb.ccdd.eeff` and `aabbccddeeff` (any case); shows as lowercase
/// `aa:bb:cc:dd:ee:ff`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Mac(pub [u8; 6]);

impl Mac {
    /// Assigned by its maker (the IEEE registry names who), not randomised
    /// or set by hand.
    pub const fn is_universal(self) -> bool {
        self.0[0] & 0b10 == 0
    }

    pub const fn is_multicast(self) -> bool {
        self.0[0] & 0b1 == 1
    }

    /// Usable as a device's identity: universal, unicast, and not all
    /// zeros or all ones.
    pub fn is_identity(self) -> bool {
        self.is_universal() && !self.is_multicast() && self.0 != [0; 6] && self.0 != [0xff; 6]
    }

    /// Uppercase hex without separators (`AABBCCDDEEFF`), for vendor lookup.
    pub fn hex(self) -> String {
        use std::fmt::Write;
        self.0.iter().fold(String::with_capacity(12), |mut out, b| {
            let _ = write!(out, "{b:02X}");
            out
        })
    }
}

impl fmt::Display for Mac {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let m = self.0;
        write!(
            f,
            "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
            m[0], m[1], m[2], m[3], m[4], m[5]
        )
    }
}

impl FromStr for Mac {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, ()> {
        let s = s.trim();
        let hex: String = match s.len() {
            17 => {
                let sep = s.as_bytes()[2];
                if !matches!(sep, b':' | b'-')
                    || s.bytes().enumerate().any(|(i, b)| i % 3 == 2 && b != sep)
                {
                    return Err(());
                }
                s.chars().filter(|c| *c != char::from(sep)).collect()
            }
            14 => {
                if s.bytes()
                    .enumerate()
                    .any(|(i, b)| (i == 4 || i == 9) != (b == b'.'))
                {
                    return Err(());
                }
                s.chars().filter(|c| *c != '.').collect()
            }
            12 => s.to_owned(),
            _ => return Err(()),
        };
        if hex.len() != 12 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(());
        }
        let mut out = [0u8; 6];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).map_err(|_| ())?;
        }
        Ok(Self(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn macs_parse_in_every_common_form() {
        let want = Mac([0x00, 0x1b, 0x2c, 0x3d, 0x4e, 0x5f]);
        for s in [
            "00:1b:2c:3d:4e:5f",
            "00-1B-2C-3D-4E-5F",
            "001b.2c3d.4e5f",
            "001B2C3D4E5F",
        ] {
            assert_eq!(s.parse::<Mac>(), Ok(want), "{s}");
        }
        assert_eq!(want.to_string(), "00:1b:2c:3d:4e:5f");
        assert_eq!(want.hex(), "001B2C3D4E5F");
        for bad in [
            "00:1b:2c:3d:4e",
            "00:1b-2c:3d:4e:5f",
            "zz1b2c3d4e5f",
            "001b2c.3d4e5f",
            "",
        ] {
            assert!(bad.parse::<Mac>().is_err(), "{bad}");
        }
        assert!(want.is_identity());
        // Locally administered (randomised phones) and multicast aren't.
        assert!(!"da:a1:19:00:00:01".parse::<Mac>().unwrap().is_identity());
        assert!(!"01:00:5e:00:00:fb".parse::<Mac>().unwrap().is_identity());
        assert!(!"00:00:00:00:00:00".parse::<Mac>().unwrap().is_identity());
    }

    fn host() -> serde_json::Value {
        json!({ "ip": "192.168.10.1", "hostname": "sw-01", "macs": [{ "mac": "00:1b:2c:3d:4e:5f", "via": "neighbour" }],
                "l2_adjacent": true, "open_tcp": [22, 443],
                "http": [{ "port": 80, "title": "Switch", "url": "https://[fd00::1]:8443/login", "legacy_tls": true }],
                "snmp": { "engine_id": "80000009030000c1b1f2a3b4", "sys_object_id": "1.3.6.1.4.1.9.1.2066",
                          "sys_services": 6,
                          "lldp": [{ "local_port": "Gi1/0/1", "caps": ["bridge", "router"] }],
                          "fdb": [{ "mac": "00:11:22:33:44:55", "port": "Gi1/0/2", "vlan": 20 }] } })
    }

    fn parse(v: &serde_json::Value) -> Result<ScanResults, DiscoveryError> {
        ScanResults::parse(&serde_json::to_vec(v).unwrap())
    }

    #[test]
    fn results_parse_and_refuse_what_they_should() {
        let ok = parse(&json!({ "version": 1, "hosts": [host()] })).unwrap();
        assert_eq!(ok.hosts[0].snmp.as_ref().unwrap().sys_services, Some(6));
        let http = &ok.hosts[0].http[0];
        assert!(http.legacy_tls);
        assert_eq!(http.url_ip(), Some("fd00::1".parse().unwrap()));
        assert!(http.elsewhere("192.168.10.1"));
        assert!(!http.elsewhere("fd00::1"));
        let own = Http {
            url: Some("http://192.168.10.1:8080/x?y".into()),
            ..Http::default()
        };
        assert_eq!(own.url_ip(), Some("192.168.10.1".parse().unwrap()));
        assert!(!own.elsewhere("192.168.10.1"));
        assert!(!Http::default().elsewhere("192.168.10.1"));
        // The new fields are left out when they say nothing.
        assert_eq!(
            serde_json::to_value(Http::default()).unwrap(),
            json!({ "port": null, "server": null, "title": null })
        );

        // One page per port; a single object (older agents) or null is
        // read as a list too.
        let mut h = host();
        h["http"] = json!({ "port": 443, "title": "One" });
        let one = parse(&json!({ "version": 1, "hosts": [h] })).unwrap();
        assert_eq!(one.hosts[0].http.len(), 1);
        assert_eq!(one.hosts[0].http[0].port, Some(443));
        let mut h = host();
        h["http"] = json!(null);
        assert_eq!(
            parse(&json!({ "version": 1, "hosts": [h] })).unwrap().hosts[0].http,
            Vec::<Http>::new()
        );
        let mut h = host();
        h.as_object_mut().unwrap().remove("http");
        assert_eq!(
            parse(&json!({ "version": 1, "hosts": [h] })).unwrap().hosts[0].http,
            Vec::<Http>::new()
        );
        let mut h = host();
        h["http"] = json!(
            (0..=MAX_PORTS)
                .map(|p| json!({ "port": p + 1 }))
                .collect::<Vec<_>>()
        );
        assert!(parse(&json!({ "version": 1, "hosts": [h] })).is_err());

        let mut h = host();
        h["snmp"]["set"] = json!("1.3.6.1.2.1.1.5.0");
        assert!(matches!(
            parse(&json!({ "version": 1, "hosts": [h] })),
            Err(DiscoveryError::Malformed(_))
        ));
        // A wrong version.
        assert!(parse(&json!({ "version": 2 })).is_err());
        // Bad addresses, control characters, unknown capabilities, port 0.
        for (path, bad) in [
            ("/ip", json!("192.168.10.300")),
            ("/macs/0/mac", json!("not-a-mac")),
            ("/hostname", json!("evil\u{1b}[2J")),
            ("/snmp/lldp/0/caps", json!(["teleporter"])),
            ("/open_tcp", json!([0])),
            ("/snmp/sys_object_id", json!("1.3.6.x")),
            ("/snmp/engine_id", json!("not hex")),
            ("/snmp/fdb/0/vlan", json!(5000)),
            ("/http/0/port", json!(0)),
            ("/http/0/url", json!("https://router.local/")),
            ("/http/0/url", json!("ftp://192.168.10.5/")),
            ("/http/0/url", json!("http://192.168.10.5/a b")),
            (
                "/http/0/url",
                json!(format!("http://192.168.10.5/{}", "a".repeat(MAX_URL))),
            ),
        ] {
            let mut h = host();
            *h.pointer_mut(path).unwrap() = bad;
            assert!(
                parse(&json!({ "version": 1, "hosts": [h] })).is_err(),
                "{path}"
            );
        }
        // Caps on lists and text.
        let many: Vec<_> = (0..=MAX_PORTS).map(|p| p + 1).collect();
        let mut h = host();
        h["open_tcp"] = json!(many);
        assert!(parse(&json!({ "version": 1, "hosts": [h] })).is_err());
        let mut h = host();
        h["hostname"] = json!("x".repeat(MAX_TEXT + 1));
        assert!(parse(&json!({ "version": 1, "hosts": [h] })).is_err());
        assert_eq!(
            ScanResults::parse(&vec![b' '; MAX_CHUNK_BYTES + 1]),
            Err(DiscoveryError::TooLarge)
        );
    }

    /// Classifying uses the host's own page that says the most.
    #[test]
    fn the_best_page_is_its_own_most_informative() {
        let page = |port: u16, server: Option<&str>, title: Option<&str>, url: Option<&str>| Http {
            port: Some(port),
            server: server.map(Into::into),
            title: title.map(Into::into),
            url: url.map(Into::into),
            legacy_tls: false,
        };
        let mut h = Host {
            ip: "192.168.1.20".into(),
            ..Host::default()
        };
        assert_eq!(h.best_page(), None);
        h.http = vec![
            Http {
                port: Some(443),
                legacy_tls: true,
                ..Http::default()
            },
            page(80, Some("lighttpd"), None, None),
            page(8080, None, Some("Away"), Some("http://192.168.1.1/")),
        ];
        assert_eq!(h.best_page().and_then(|p| p.port), Some(80));
        h.http.push(page(8443, None, Some("Router"), None));
        h.http.push(page(9443, Some("nginx"), Some("Later"), None));
        assert_eq!(h.best_page().and_then(|p| p.port), Some(9443));
        h.http.pop();
        h.http.push(page(9443, None, Some("Later"), None));
        assert_eq!(
            h.best_page().and_then(|p| p.port),
            Some(8443),
            "the lowest port on a tie"
        );
    }
}
