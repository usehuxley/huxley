//! What a device's SNMP answers say, as discovery results (ADR-158 §5).
//!
//! Pure, so it's fuzzed (`crates/huxley-agent/fuzz`) and tested without a
//! device: [`rows`] turns a response's variable bindings into owned
//! [`Val`]s, and [`decode`] turns the rows a walk gathered into
//! [`discovery::Snmp`]. Every value is the device's, so hostile: text is
//! cleaned and capped, lists are capped at what the results schema takes,
//! and anything that doesn't fit is left out rather than refused, so one
//! odd device can't spoil a scan's results.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use huxley_agent_proto::discovery::{
    self, ArpEntry, Entity, FdbEntry, Mac, Neighbour, Printer, SnmpInterface, Storage, Ups,
};

/// An SNMP value, owned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Val {
    Int(i64),
    /// Counter32, Gauge32/Unsigned32 or Counter64.
    Uint(u64),
    Ticks(u32),
    Bytes(Vec<u8>),
    Oid(Vec<u32>),
    Ip([u8; 4]),
    /// noSuchObject, noSuchInstance or endOfMibView.
    Absent,
}

/// What a walk gathered: OID to value, in OID order.
pub type Rows = BTreeMap<Vec<u32>, Val>;

/// The most bytes kept of one octet string.
pub const MAX_BYTES: usize = 1024;
/// The most characters of text the results take.
const MAX_TEXT: usize = 512;

const MAX_INTERFACES: usize = 256;
const MAX_TABLE: usize = 2048;
const MAX_NEIGHBOURS: usize = 256;
const MAX_ENTITIES: usize = 64;
const MAX_STORAGE: usize = 64;

/// The OIDs asked for, and nothing else.
pub mod oids {
    /// One GET: the system group, the engine ID and LLDP's own
    /// capabilities.
    pub const SCALARS: &[&[u32]] = &[
        SYS_DESCR,
        SYS_OBJECT_ID,
        SYS_UPTIME,
        SYS_CONTACT,
        SYS_NAME,
        SYS_LOCATION,
        SYS_SERVICES,
        ENGINE_ID,
        LLDP_LOC_CAPS,
    ];
    pub const SYS_DESCR: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 1, 0];
    pub const SYS_OBJECT_ID: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 2, 0];
    pub const SYS_UPTIME: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 3, 0];
    pub const SYS_CONTACT: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 4, 0];
    pub const SYS_NAME: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 5, 0];
    pub const SYS_LOCATION: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 6, 0];
    pub const SYS_SERVICES: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 7, 0];
    /// SNMP-FRAMEWORK-MIB snmpEngineID.0.
    pub const ENGINE_ID: &[u32] = &[1, 3, 6, 1, 6, 3, 10, 2, 1, 1, 0];
    /// LLDP-MIB lldpLocSysCapEnabled.0.
    pub const LLDP_LOC_CAPS: &[u32] = &[1, 0, 8802, 1, 1, 2, 1, 3, 6, 0];

    /// IF-MIB ifEntry and ifXEntry.
    pub const IF_ENTRY: &[u32] = &[1, 3, 6, 1, 2, 1, 2, 2, 1];
    pub const IFX_ENTRY: &[u32] = &[1, 3, 6, 1, 2, 1, 31, 1, 1, 1];
    /// IP-MIB ipNetToMediaPhysAddress and ipNetToPhysicalPhysAddress.
    pub const IP_NET_TO_MEDIA: &[u32] = &[1, 3, 6, 1, 2, 1, 4, 22, 1, 2];
    pub const IP_NET_TO_PHYSICAL: &[u32] = &[1, 3, 6, 1, 2, 1, 4, 35, 1, 4];
    /// ENTITY-MIB entPhysicalEntry.
    pub const ENT_PHYSICAL: &[u32] = &[1, 3, 6, 1, 2, 1, 47, 1, 1, 1, 1];
    /// Printer-MIB prtMarkerLifeCount, prtMarkerSuppliesEntry; HOST-RESOURCES
    /// hrPrinterStatus.
    pub const PRT_MARKER_LIFE_COUNT: &[u32] = &[1, 3, 6, 1, 2, 1, 43, 10, 2, 1, 4];
    pub const PRT_SUPPLIES: &[u32] = &[1, 3, 6, 1, 2, 1, 43, 11, 1, 1];
    pub const HR_PRINTER_STATUS: &[u32] = &[1, 3, 6, 1, 2, 1, 25, 3, 5, 1, 1];
    /// UPS-MIB (RFC 1628): upsIdent, upsBattery, upsOutputPercentLoad.
    pub const UPS_IDENT: &[u32] = &[1, 3, 6, 1, 2, 1, 33, 1, 1];
    pub const UPS_BATTERY: &[u32] = &[1, 3, 6, 1, 2, 1, 33, 1, 2];
    pub const UPS_OUTPUT_LOAD: &[u32] = &[1, 3, 6, 1, 2, 1, 33, 1, 4, 4, 1, 5];
    /// HOST-RESOURCES hrStorageEntry; hrStorageFixedDisk.
    pub const HR_STORAGE: &[u32] = &[1, 3, 6, 1, 2, 1, 25, 2, 3, 1];
    pub const HR_STORAGE_FIXED_DISK: &[u32] = &[1, 3, 6, 1, 2, 1, 25, 2, 1, 4];
    /// LLDP-MIB lldpLocPortEntry, lldpRemEntry, lldpRemManAddrEntry.
    pub const LLDP_LOC_PORT: &[u32] = &[1, 0, 8802, 1, 1, 2, 1, 3, 7, 1];
    pub const LLDP_REM: &[u32] = &[1, 0, 8802, 1, 1, 2, 1, 4, 1, 1];
    pub const LLDP_REM_MAN_ADDR: &[u32] = &[1, 0, 8802, 1, 1, 2, 1, 4, 2, 1];
    /// CISCO-CDP-MIB cdpCacheEntry.
    pub const CDP_CACHE: &[u32] = &[1, 3, 6, 1, 4, 1, 9, 9, 23, 1, 2, 1, 1];
    /// BRIDGE-MIB dot1dBasePortIfIndex and dot1dTpFdbPort; Q-BRIDGE-MIB
    /// dot1qTpFdbPort.
    pub const DOT1D_BASE_PORT_IF_INDEX: &[u32] = &[1, 3, 6, 1, 2, 1, 17, 1, 4, 1, 2];
    pub const DOT1D_TP_FDB_PORT: &[u32] = &[1, 3, 6, 1, 2, 1, 17, 4, 3, 1, 2];
    pub const DOT1Q_TP_FDB_PORT: &[u32] = &[1, 3, 6, 1, 2, 1, 17, 7, 1, 2, 2, 1, 2];
}

/// A group of columns walked together: the first column says whether
/// the device has the table at all; the rest are walked only if it does.
#[derive(Debug, Clone, Copy)]
pub struct Group {
    pub base: &'static [u32],
    pub columns: &'static [u32],
}

impl Group {
    /// The subtrees to walk, in order: each column, or the whole base.
    pub fn walks(&self) -> Vec<Vec<u32>> {
        if self.columns.is_empty() {
            return vec![self.base.to_vec()];
        }
        self.columns
            .iter()
            .map(|c| {
                let mut oid = self.base.to_vec();
                oid.push(*c);
                oid
            })
            .collect()
    }
}

/// Whole subtrees walked as one column (`columns` empty).
const WHOLE: &[u32] = &[];

/// What's walked, in order, after the scalars.
pub const GROUPS: &[Group] = &[
    // ifDescr first: every agent has it.
    Group {
        base: oids::IF_ENTRY,
        columns: &[2, 3, 5, 6, 7, 8],
    },
    Group {
        base: oids::IFX_ENTRY,
        columns: &[1, 15, 18],
    },
    Group {
        base: oids::ENT_PHYSICAL,
        columns: &[5, 2, 7, 9, 10, 11, 12, 13],
    },
    Group {
        base: oids::LLDP_REM,
        columns: &[5, 4, 6, 7, 8, 9, 10, 12],
    },
    Group {
        base: oids::LLDP_LOC_PORT,
        columns: &[3, 4],
    },
    Group {
        base: oids::LLDP_REM_MAN_ADDR,
        columns: &[3],
    },
    Group {
        base: oids::CDP_CACHE,
        columns: &[6, 3, 4, 7, 8, 9],
    },
    Group {
        base: oids::DOT1Q_TP_FDB_PORT,
        columns: WHOLE,
    },
    Group {
        base: oids::DOT1D_TP_FDB_PORT,
        columns: WHOLE,
    },
    Group {
        base: oids::DOT1D_BASE_PORT_IF_INDEX,
        columns: WHOLE,
    },
    Group {
        base: oids::IP_NET_TO_MEDIA,
        columns: WHOLE,
    },
    Group {
        base: oids::IP_NET_TO_PHYSICAL,
        columns: WHOLE,
    },
    Group {
        base: oids::PRT_MARKER_LIFE_COUNT,
        columns: WHOLE,
    },
    Group {
        base: oids::PRT_SUPPLIES,
        columns: &[9, 8],
    },
    Group {
        base: oids::HR_PRINTER_STATUS,
        columns: WHOLE,
    },
    Group {
        base: oids::UPS_IDENT,
        columns: WHOLE,
    },
    Group {
        base: oids::UPS_BATTERY,
        columns: WHOLE,
    },
    Group {
        base: oids::UPS_OUTPUT_LOAD,
        columns: WHOLE,
    },
    Group {
        base: oids::HR_STORAGE,
        columns: &[2, 3, 4, 5, 6],
    },
];

/// Whether `oid` is at or under one of the OIDs asked for: what a walk
/// keeps (an agent's answer outside them is dropped).
pub fn allowed(oid: &[u32]) -> bool {
    oids::SCALARS.contains(&oid)
        || GROUPS.iter().any(|g| {
            oid.starts_with(g.base)
                && oid
                    .get(g.base.len())
                    .is_some_and(|c| g.columns.is_empty() || g.columns.contains(c))
        })
}

/// A response's variable bindings, owned. Values the results never use
/// (opaque, null, booleans, nested types) are left out; octet strings are
/// cut at [`MAX_BYTES`].
pub fn rows<'a>(
    varbinds: impl Iterator<Item = (snmp2::Oid<'a>, snmp2::Value<'a>)>,
) -> Vec<(Vec<u32>, Val)> {
    let mut out = Vec::new();
    for (oid, value) in varbinds {
        let Some(oid) = oid_arcs(&oid) else { continue };
        let value = match value {
            snmp2::Value::Integer(n) => Val::Int(n),
            snmp2::Value::Counter32(n) | snmp2::Value::Unsigned32(n) => Val::Uint(u64::from(n)),
            snmp2::Value::Counter64(n) => Val::Uint(n),
            snmp2::Value::Timeticks(n) => Val::Ticks(n),
            snmp2::Value::OctetString(b) => Val::Bytes(b[..b.len().min(MAX_BYTES)].to_vec()),
            snmp2::Value::ObjectIdentifier(o) => match oid_arcs(&o) {
                Some(arcs) => Val::Oid(arcs),
                None => continue,
            },
            snmp2::Value::IpAddress(ip) => Val::Ip(ip),
            snmp2::Value::EndOfMibView
            | snmp2::Value::NoSuchObject
            | snmp2::Value::NoSuchInstance => Val::Absent,
            _ => continue,
        };
        out.push((oid, value));
    }
    out
}

/// An OID's arcs, if each fits in 32 bits (SNMP's limit) and there are at
/// most 128 of them.
pub fn oid_arcs(oid: &snmp2::Oid<'_>) -> Option<Vec<u32>> {
    let mut arcs = Vec::new();
    for arc in oid.iter()? {
        if arcs.len() >= 128 {
            return None;
        }
        arcs.push(u32::try_from(arc).ok()?);
    }
    (!arcs.is_empty()).then_some(arcs)
}

/// The rows of a v1 or v2c response message, for the fuzz target: what
/// parsing an answer from the network yields.
pub fn message_rows(bytes: &[u8]) -> Option<Rows> {
    let pdu = snmp2::Pdu::from_bytes(bytes).ok()?;
    Some(rows(pdu.varbinds.clone()).into_iter().collect())
}

/// The rows of a v3 response message, authenticated and decrypted with a
/// fixed test user (SHA-256, AES-128), for the fuzz target: what
/// parsing an answer to a v3 request yields.
pub fn v3_message_rows(bytes: &[u8]) -> Option<Rows> {
    // Localizing the keys hashes a megabyte: once.
    static SECURITY: std::sync::OnceLock<Option<snmp2::v3::Security>> = std::sync::OnceLock::new();
    let mut security = SECURITY
        .get_or_init(|| {
            snmp2::v3::Security::new(b"fuzz", b"fuzz-auth-key")
                .with_auth_protocol(snmp2::v3::AuthProtocol::Sha256)
                .with_auth(snmp2::v3::Auth::AuthPriv {
                    cipher: snmp2::v3::Cipher::Aes128,
                    privacy_password: b"fuzz-priv-key".to_vec(),
                })
                .with_engine_id(&[0x80, 0, 0, 0x09, 0x03, 1, 2, 3, 4, 5, 6])
                .ok()
        })
        .clone()?;
    let pdu = snmp2::Pdu::from_bytes_with_security(bytes, Some(&mut security)).ok()?;
    Some(rows(pdu.varbinds.clone()).into_iter().collect())
}

/// What the rows say about the device.
pub fn decode(rows: &Rows) -> discovery::Snmp {
    let interfaces = interfaces(rows);
    let if_names: BTreeMap<u32, String> = interfaces
        .iter()
        .filter_map(|i| Some((i.index, i.name.clone().or_else(|| i.descr.clone())?)))
        .collect();
    discovery::Snmp {
        credential: None,
        engine_id: bytes(rows, oids::ENGINE_ID)
            .filter(|b| !b.is_empty() && b.len() <= 64)
            .map(hex),
        sys_descr: text_at(rows, oids::SYS_DESCR),
        sys_object_id: match rows.get(oids::SYS_OBJECT_ID) {
            Some(Val::Oid(arcs)) if !arcs.is_empty() => {
                Some(dotted(arcs)).filter(|d| d.len() <= MAX_TEXT)
            }
            _ => None,
        },
        sys_name: text_at(rows, oids::SYS_NAME),
        sys_services: int(rows.get(oids::SYS_SERVICES))
            .and_then(|n| u8::try_from(n).ok())
            .filter(|n| *n < 128),
        sys_uptime_secs: match rows.get(oids::SYS_UPTIME) {
            Some(Val::Ticks(t)) => Some(u64::from(*t) / 100),
            _ => None,
        },
        sys_location: text_at(rows, oids::SYS_LOCATION),
        sys_contact: text_at(rows, oids::SYS_CONTACT),
        local_caps: bytes(rows, oids::LLDP_LOC_CAPS).map_or_default(lldp_caps),
        entity: entities(rows),
        lldp: lldp(rows, &interfaces, &if_names),
        cdp: cdp(rows, &if_names),
        fdb: fdb(rows, &if_names),
        arp: arp(rows),
        printer: printer(rows),
        ups: ups(rows),
        storage: storage(rows),
        interfaces,
    }
}

/// The most one host's SNMP values take as JSON, so a piece of results
/// with it stays under [`discovery::MAX_CHUNK_BYTES`].
pub const MAX_HOST_BYTES: usize = 192 * 1024;

/// Cuts `snmp` down to `max` bytes of JSON: halves its longest table
/// until it fits (a big switch's forwarding table goes first).
pub fn fit(snmp: &mut discovery::Snmp, max: usize) {
    let size = |s: &discovery::Snmp| serde_json::to_vec(s).map_or(usize::MAX, |b| b.len());
    while size(snmp) > max {
        let lens = [
            snmp.fdb.len(),
            snmp.arp.len(),
            snmp.interfaces.len(),
            snmp.lldp.len(),
            snmp.cdp.len(),
            snmp.entity.len(),
            snmp.storage.len(),
        ];
        let Some((longest, n)) = lens.iter().enumerate().max_by_key(|(_, n)| **n) else {
            return;
        };
        if *n == 0 {
            return;
        }
        let keep = n / 2;
        match longest {
            0 => snmp.fdb.truncate(keep),
            1 => snmp.arp.truncate(keep),
            2 => snmp.interfaces.truncate(keep),
            3 => snmp.lldp.truncate(keep),
            4 => snmp.cdp.truncate(keep),
            5 => snmp.entity.truncate(keep),
            _ => snmp.storage.truncate(keep),
        }
    }
}

/// The rows of the subtree `base`, by the arcs after it (its index).
fn tree<'a>(rows: &'a Rows, base: &[u32]) -> BTreeMap<Vec<u32>, &'a Val> {
    rows.range(base.to_vec()..)
        .take_while(|(oid, _)| oid.starts_with(base))
        .filter(|(oid, v)| **v != Val::Absent && oid.len() > base.len())
        .map(|(oid, v)| (oid[base.len()..].to_vec(), v))
        .collect()
}

/// The rows of column `col` of the table entry `entry`, by index.
fn sub<'a>(rows: &'a Rows, entry: &[u32], col: u32) -> BTreeMap<Vec<u32>, &'a Val> {
    let mut base = entry.to_vec();
    base.push(col);
    tree(rows, &base)
}

fn int(v: Option<&Val>) -> Option<i64> {
    match v? {
        Val::Int(n) => Some(*n),
        Val::Uint(n) => i64::try_from(*n).ok(),
        Val::Ticks(n) => Some(i64::from(*n)),
        _ => None,
    }
}

fn uint(v: Option<&Val>) -> Option<u64> {
    match v? {
        Val::Int(n) => u64::try_from(*n).ok(),
        Val::Uint(n) => Some(*n),
        Val::Ticks(n) => Some(u64::from(*n)),
        _ => None,
    }
}

fn bytes<'a>(rows: &'a Rows, oid: &[u32]) -> Option<&'a [u8]> {
    match rows.get(oid)? {
        Val::Bytes(b) => Some(b),
        _ => None,
    }
}

fn text_at(rows: &Rows, oid: &[u32]) -> Option<String> {
    text(rows.get(oid))
}

/// An octet string as text: control characters dropped, trimmed, at most
/// 512 bytes; none when empty or not mostly text.
fn text(v: Option<&Val>) -> Option<String> {
    let Some(Val::Bytes(b)) = v else { return None };
    let b = b.strip_suffix(&[0]).unwrap_or(b);
    let s = String::from_utf8_lossy(b);
    if s.chars()
        .filter(|c| *c == char::REPLACEMENT_CHARACTER)
        .count()
        * 4
        > s.chars().count().max(1)
    {
        return None;
    }
    clean(&s)
}

fn clean(s: &str) -> Option<String> {
    let mut out = String::new();
    for c in s.chars().filter(|c| !c.is_control()) {
        if out.len() + c.len_utf8() > MAX_TEXT {
            break;
        }
        out.push(c);
    }
    let out = out.trim();
    (!out.is_empty()).then(|| out.to_owned())
}

/// Text, or hex when it isn't text (a binary ID).
fn text_or_hex(v: Option<&Val>) -> Option<String> {
    match v? {
        Val::Bytes(b) if b.iter().all(|c| c.is_ascii_graphic() || *c == b' ') => text(v),
        Val::Bytes(b) if !b.is_empty() => clean(&hex(&b[..b.len().min(64)])),
        _ => None,
    }
}

fn hex(b: &[u8]) -> String {
    let mut s = String::with_capacity(b.len() * 2);
    for x in b {
        let _ = write!(s, "{x:02x}");
    }
    s
}

fn dotted(arcs: &[u32]) -> String {
    arcs.iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

fn mac(v: Option<&Val>) -> Option<String> {
    match v? {
        Val::Bytes(b) => mac_of(b),
        _ => None,
    }
}

/// Six bytes as a MAC address, unless they're all zero.
fn mac_of(b: &[u8]) -> Option<String> {
    let octets: [u8; 6] = b.try_into().ok()?;
    (octets != [0; 6]).then(|| Mac(octets).to_string())
}

fn mac_index(arcs: &[u32]) -> Option<String> {
    let octets: Vec<u8> = arcs
        .iter()
        .map(|a| u8::try_from(*a).ok())
        .collect::<Option<_>>()?;
    mac_of(&octets)
}

/// An address from an index's arcs (each a byte), or from the bytes of a
/// value: four for IPv4, sixteen for IPv6.
fn ip_of(b: &[u8]) -> Option<IpAddr> {
    match b.len() {
        4 => Some(IpAddr::V4(Ipv4Addr::new(b[0], b[1], b[2], b[3]))),
        16 => {
            let octets: [u8; 16] = b.try_into().ok()?;
            Some(IpAddr::V6(Ipv6Addr::from(octets)))
        }
        _ => None,
    }
}

fn arcs_bytes(arcs: &[u32]) -> Option<Vec<u8>> {
    arcs.iter().map(|a| u8::try_from(*a).ok()).collect()
}

fn interfaces(rows: &Rows) -> Vec<SnmpInterface> {
    let descr = sub(rows, oids::IF_ENTRY, 2);
    let kind = sub(rows, oids::IF_ENTRY, 3);
    let speed = sub(rows, oids::IF_ENTRY, 5);
    let phys = sub(rows, oids::IF_ENTRY, 6);
    let admin = sub(rows, oids::IF_ENTRY, 7);
    let oper = sub(rows, oids::IF_ENTRY, 8);
    let name = sub(rows, oids::IFX_ENTRY, 1);
    let high = sub(rows, oids::IFX_ENTRY, 15);
    let alias = sub(rows, oids::IFX_ENTRY, 18);
    let mut indexes: Vec<&Vec<u32>> = descr.keys().chain(name.keys()).collect();
    indexes.sort();
    indexes.dedup();
    let up = |v: Option<&&Val>| match int(v.copied()) {
        Some(1) => Some(true),
        Some(2) => Some(false),
        _ => None,
    };
    indexes
        .into_iter()
        .filter(|i| i.len() == 1)
        .take(MAX_INTERFACES)
        .map(|i| SnmpInterface {
            index: i[0],
            name: text(name.get(i).copied()),
            descr: text(descr.get(i).copied()),
            alias: text(alias.get(i).copied()),
            mac: mac(phys.get(i).copied()),
            speed_mbps: uint(high.get(i).copied())
                .filter(|s| *s > 0)
                .or_else(|| uint(speed.get(i).copied()).map(|s| s / 1_000_000))
                .filter(|s| *s > 0),
            oper_up: up(oper.get(i)),
            admin_up: up(admin.get(i)),
            if_type: uint(kind.get(i).copied()).and_then(|t| u32::try_from(t).ok()),
        })
        .collect()
}

const ENTITY_CLASSES: &[&str] = &[
    "other",
    "unknown",
    "chassis",
    "backplane",
    "container",
    "powerSupply",
    "fan",
    "sensor",
    "module",
    "port",
    "stack",
    "cpu",
];

fn entities(rows: &Rows) -> Vec<Entity> {
    let class = sub(rows, oids::ENT_PHYSICAL, 5);
    let descr = sub(rows, oids::ENT_PHYSICAL, 2);
    let name = sub(rows, oids::ENT_PHYSICAL, 7);
    let firmware = sub(rows, oids::ENT_PHYSICAL, 9);
    let software = sub(rows, oids::ENT_PHYSICAL, 10);
    let serial = sub(rows, oids::ENT_PHYSICAL, 11);
    let maker = sub(rows, oids::ENT_PHYSICAL, 12);
    let model = sub(rows, oids::ENT_PHYSICAL, 13);
    let mut out: Vec<(usize, Entity)> = class
        .iter()
        .map(|(i, c)| {
            let class = int(Some(*c))
                .and_then(|n| usize::try_from(n).ok())
                .and_then(|n| ENTITY_CLASSES.get(n.wrapping_sub(1)))
                .map(|c| (*c).to_owned());
            // Chassis, stacks and modules first: they carry the serials.
            let rank = match class.as_deref() {
                Some("chassis") => 0,
                Some("stack") => 1,
                Some("module") => 2,
                Some("powerSupply") => 3,
                _ => 4,
            };
            let at = |m: &BTreeMap<Vec<u32>, &Val>| text(m.get(i).copied());
            (
                rank,
                Entity {
                    class,
                    name: at(&name),
                    descr: at(&descr),
                    serial: at(&serial),
                    model: at(&model),
                    firmware: at(&firmware),
                    software: at(&software),
                    manufacturer: at(&maker),
                },
            )
        })
        // Ports, sensors and fans with nothing to say are left out.
        .filter(|(rank, e)| *rank < 4 || e.serial.is_some() || e.model.is_some())
        .collect();
    out.sort_by_key(|(rank, _)| *rank);
    out.into_iter().take(MAX_ENTITIES).map(|(_, e)| e).collect()
}

/// LLDP capability bits (most significant first) and their names.
const LLDP_CAPS: &[&str] = &[
    "other",
    "repeater",
    "bridge",
    "wlan_ap",
    "router",
    "telephone",
    "docsis",
    "station",
    "c_vlan",
    "s_vlan",
    "two_port_mac_relay",
];

fn lldp_caps(b: &[u8]) -> Vec<String> {
    LLDP_CAPS
        .iter()
        .enumerate()
        .filter(|(bit, _)| {
            b.get(bit / 8)
                .is_some_and(|byte| byte & (0x80 >> (bit % 8)) != 0)
        })
        .map(|(_, c)| (*c).to_owned())
        .collect()
}

/// CDP capability bits (RFC-less: Cisco's) and the LLDP names they match.
const CDP_CAPS: &[(u32, &str)] = &[
    (0x01, "router"),
    (0x02, "bridge"),
    (0x04, "bridge"),
    (0x08, "bridge"),
    (0x10, "host"),
    (0x20, "igmp"),
    (0x40, "repeater"),
    (0x80, "telephone"),
    (0x400, "two_port_mac_relay"),
];

fn cdp_caps(b: &[u8]) -> Vec<String> {
    let Ok(word) = <[u8; 4]>::try_from(b) else {
        return Vec::new();
    };
    let word = u32::from_be_bytes(word);
    let mut caps: Vec<String> = Vec::new();
    for (bit, name) in CDP_CAPS {
        if word & bit != 0 && !caps.iter().any(|c| c == name) {
            caps.push((*name).to_owned());
        }
    }
    caps
}

/// An LLDP local port as the same text the forwarding table and CDP use
/// (the interface's ifName, else its ifDescr): the interface whose name
/// or description is the port's ID or description, else the one whose
/// ifIndex is the port number (as on most switches); else the port's own
/// text.
fn lldp_local_port(
    num: u32,
    id: Option<String>,
    descr: Option<String>,
    interfaces: &[SnmpInterface],
    if_names: &BTreeMap<u32, String>,
) -> Option<String> {
    let said: Vec<&String> = id.iter().chain(descr.iter()).collect();
    interfaces
        .iter()
        .find(|i| {
            said.iter()
                .any(|s| i.name.as_ref() == Some(*s) || i.descr.as_ref() == Some(*s))
        })
        .and_then(|i| if_names.get(&i.index).cloned())
        .or_else(|| if_names.get(&num).cloned())
        .or(id)
        .or(descr)
}

fn lldp(
    rows: &Rows,
    interfaces: &[SnmpInterface],
    if_names: &BTreeMap<u32, String>,
) -> Vec<Neighbour> {
    let chassis_kind = sub(rows, oids::LLDP_REM, 4);
    let chassis = sub(rows, oids::LLDP_REM, 5);
    let port_kind = sub(rows, oids::LLDP_REM, 6);
    let port = sub(rows, oids::LLDP_REM, 7);
    let port_descr = sub(rows, oids::LLDP_REM, 8);
    let name = sub(rows, oids::LLDP_REM, 9);
    let descr = sub(rows, oids::LLDP_REM, 10);
    let caps = sub(rows, oids::LLDP_REM, 12);
    let loc_id = sub(rows, oids::LLDP_LOC_PORT, 3);
    let loc_descr = sub(rows, oids::LLDP_LOC_PORT, 4);
    // lldpRemManAddrEntry's index: timeMark, localPort, remIndex, then the
    // address's type, length and bytes.
    let mut mgmt: BTreeMap<Vec<u32>, IpAddr> = BTreeMap::new();
    for index in sub(rows, oids::LLDP_REM_MAN_ADDR, 3).keys() {
        if index.len() > 5
            && let Some(addr) = arcs_bytes(&index[5..]).as_deref().and_then(ip_of)
        {
            mgmt.entry(index[..3].to_vec()).or_insert(addr);
        }
    }
    let mut keys: Vec<&Vec<u32>> = chassis.keys().chain(name.keys()).collect();
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .filter(|i| i.len() == 3)
        .take(MAX_NEIGHBOURS)
        .map(|i| {
            let local = vec![i[1]];
            let id = |kind: &BTreeMap<Vec<u32>, &Val>, mac_kind: i64, v: Option<&&Val>| {
                if int(kind.get(i).copied()) == Some(mac_kind) {
                    mac(v.copied()).or_else(|| text_or_hex(v.copied()))
                } else {
                    text_or_hex(v.copied())
                }
            };
            Neighbour {
                local_port: lldp_local_port(
                    i[1],
                    text(loc_id.get(&local).copied()),
                    text(loc_descr.get(&local).copied()),
                    interfaces,
                    if_names,
                ),
                chassis_id: id(&chassis_kind, 4, chassis.get(i)),
                port_id: id(&port_kind, 3, port.get(i)),
                port_descr: text(port_descr.get(i).copied()),
                sys_name: text(name.get(i).copied()),
                sys_descr: text(descr.get(i).copied()),
                mgmt_ip: mgmt.get(i.as_slice()).map(ToString::to_string),
                caps: match caps.get(i) {
                    Some(Val::Bytes(b)) => lldp_caps(b),
                    _ => Vec::new(),
                },
            }
        })
        .collect()
}

fn cdp(rows: &Rows, if_names: &BTreeMap<u32, String>) -> Vec<Neighbour> {
    let kind = sub(rows, oids::CDP_CACHE, 3);
    let address = sub(rows, oids::CDP_CACHE, 4);
    let device = sub(rows, oids::CDP_CACHE, 6);
    let port = sub(rows, oids::CDP_CACHE, 7);
    let platform = sub(rows, oids::CDP_CACHE, 8);
    let caps = sub(rows, oids::CDP_CACHE, 9);
    device
        .iter()
        .filter(|(i, _)| i.len() == 2)
        .take(MAX_NEIGHBOURS)
        .map(|(i, d)| Neighbour {
            local_port: if_names.get(&i[0]).cloned(),
            chassis_id: text_or_hex(Some(*d)),
            port_id: text(port.get(i).copied()),
            port_descr: None,
            sys_name: text(Some(*d)),
            sys_descr: text(platform.get(i).copied()),
            // cdpCacheAddressType 1 is IP (and absent is taken as IP).
            mgmt_ip: match (int(kind.get(i).copied()), address.get(i)) {
                (None | Some(1), Some(Val::Bytes(b))) => ip_of(b).map(|a| a.to_string()),
                _ => None,
            },
            caps: match caps.get(i) {
                Some(Val::Bytes(b)) => cdp_caps(b),
                _ => Vec::new(),
            },
        })
        .collect()
}

fn fdb(rows: &Rows, if_names: &BTreeMap<u32, String>) -> Vec<FdbEntry> {
    let base_ports: BTreeMap<u64, u32> = tree(rows, oids::DOT1D_BASE_PORT_IF_INDEX)
        .into_iter()
        .filter_map(|(i, v)| Some((u64::from(*i.first()?), u32::try_from(uint(Some(v))?).ok()?)))
        .collect();
    let port_name = |v: &Val| {
        let port = uint(Some(v))?;
        let if_index = base_ports
            .get(&port)
            .copied()
            .or_else(|| u32::try_from(port).ok())?;
        if_names
            .get(&if_index)
            .cloned()
            .or_else(|| Some(port.to_string()))
    };
    let mut out: Vec<FdbEntry> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    // Q-BRIDGE: dot1qFdbId, then the MAC.
    for (i, v) in tree(rows, oids::DOT1Q_TP_FDB_PORT) {
        if out.len() >= MAX_TABLE {
            break;
        }
        let Some((fdb_id, mac)) = i.split_first() else {
            continue;
        };
        let Some(mac) = mac_index(mac) else { continue };
        let vlan = u16::try_from(*fdb_id)
            .ok()
            .filter(|v| (1..=4095).contains(v));
        if seen.insert((mac.clone(), vlan)) {
            out.push(FdbEntry {
                mac,
                port: port_name(v),
                vlan,
            });
        }
    }
    // BRIDGE-MIB, when there's no Q-BRIDGE table.
    if out.is_empty() {
        for (i, v) in tree(rows, oids::DOT1D_TP_FDB_PORT) {
            if out.len() >= MAX_TABLE {
                break;
            }
            let Some(mac) = mac_index(&i) else { continue };
            if seen.insert((mac.clone(), None)) {
                out.push(FdbEntry {
                    mac,
                    port: port_name(v),
                    vlan: None,
                });
            }
        }
    }
    out
}

fn arp(rows: &Rows) -> Vec<ArpEntry> {
    let mut out: BTreeMap<IpAddr, String> = BTreeMap::new();
    // ipNetToMedia: ifIndex, then the IPv4 address.
    for (i, v) in tree(rows, oids::IP_NET_TO_MEDIA) {
        if let (Some(ip), Some(mac)) = (
            i.get(1..).and_then(arcs_bytes).as_deref().and_then(ip_of),
            mac(Some(v)),
        ) {
            out.entry(ip).or_insert(mac);
        }
    }
    // ipNetToPhysical: ifIndex, the address type, its length and bytes.
    for (i, v) in tree(rows, oids::IP_NET_TO_PHYSICAL) {
        if let (Some(ip), Some(mac)) = (
            i.get(3..).and_then(arcs_bytes).as_deref().and_then(ip_of),
            mac(Some(v)),
        ) {
            out.entry(ip).or_insert(mac);
        }
    }
    out.into_iter()
        .take(MAX_TABLE)
        .map(|(ip, mac)| ArpEntry {
            ip: ip.to_string(),
            mac,
        })
        .collect()
}

fn printer(rows: &Rows) -> Option<Printer> {
    let counts = tree(rows, oids::PRT_MARKER_LIFE_COUNT);
    if counts.is_empty() {
        return None;
    }
    let level = sub(rows, oids::PRT_SUPPLIES, 9);
    let max = sub(rows, oids::PRT_SUPPLIES, 8);
    // A level or maximum below zero means "unknown" or "some left".
    let mut toner_low = None;
    for (i, l) in &level {
        if let (Some(l), Some(m)) = (int(Some(*l)), int(max.get(i).copied()))
            && l >= 0
            && m > 0
        {
            let low = l.saturating_mul(100) / m <= 10;
            toner_low = Some(toner_low.unwrap_or(false) || low);
        }
    }
    let status = tree(rows, oids::HR_PRINTER_STATUS)
        .values()
        .find_map(|v| int(Some(v)))
        .and_then(|s| match s {
            1 => Some("other"),
            2 => Some("unknown"),
            3 => Some("idle"),
            4 => Some("printing"),
            5 => Some("warmup"),
            _ => None,
        })
        .map(str::to_owned);
    Some(Printer {
        page_count: counts.values().find_map(|v| uint(Some(v))),
        toner_low,
        status,
    })
}

/// Scalar `n` (`n.0`) of a group.
fn scalar<'a>(m: &BTreeMap<Vec<u32>, &'a Val>, n: u32) -> Option<&'a Val> {
    m.get([n, 0].as_slice()).copied()
}

fn ups(rows: &Rows) -> Option<Ups> {
    let ident = tree(rows, oids::UPS_IDENT);
    let battery = tree(rows, oids::UPS_BATTERY);
    if ident.is_empty() && battery.is_empty() {
        return None;
    }
    Some(Ups {
        battery_status: int(scalar(&battery, 1)).and_then(|s| match s {
            1 => Some("unknown".to_owned()),
            2 => Some("normal".to_owned()),
            3 => Some("low".to_owned()),
            4 => Some("depleted".to_owned()),
            _ => None,
        }),
        runtime_minutes: uint(scalar(&battery, 3)).and_then(|m| u32::try_from(m).ok()),
        load_percent: tree(rows, oids::UPS_OUTPUT_LOAD)
            .values()
            .find_map(|v| uint(Some(v)))
            .and_then(|l| u8::try_from(l).ok())
            .filter(|l| *l <= 100),
        manufacturer: text(scalar(&ident, 1)),
        model: text(scalar(&ident, 2)),
        firmware: text(scalar(&ident, 3)),
    })
}

fn storage(rows: &Rows) -> Vec<Storage> {
    let kind = sub(rows, oids::HR_STORAGE, 2);
    let descr = sub(rows, oids::HR_STORAGE, 3);
    let units = sub(rows, oids::HR_STORAGE, 4);
    let size = sub(rows, oids::HR_STORAGE, 5);
    let used = sub(rows, oids::HR_STORAGE, 6);
    kind.iter()
        .filter(|(_, k)| matches!(k, Val::Oid(o) if o == oids::HR_STORAGE_FIXED_DISK))
        .take(MAX_STORAGE)
        .map(|(i, _)| {
            let unit = uint(units.get(i).copied()).filter(|u| *u > 0);
            let times = |v: Option<&&Val>| uint(v.copied())?.checked_mul(unit?);
            Storage {
                descr: text(descr.get(i).copied()),
                size_bytes: times(size.get(i)),
                used_bytes: times(used.get(i)),
            }
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use proptest::prelude::*;

    /// A switch with every table full and every text as long as it goes,
    /// cut to fit.
    pub(crate) fn big_switch() -> discovery::Snmp {
        let long = "x".repeat(MAX_TEXT);
        let mut s = discovery::Snmp {
            sys_descr: Some(long.clone()),
            interfaces: (0..256)
                .map(|i| SnmpInterface {
                    index: i,
                    name: Some(long.clone()),
                    descr: Some(long.clone()),
                    alias: Some(long.clone()),
                    ..SnmpInterface::default()
                })
                .collect(),
            fdb: (0..2048u16)
                .map(|i| FdbEntry {
                    mac: Mac([2, 0, 0, 0, i.to_be_bytes()[0], i.to_be_bytes()[1]]).to_string(),
                    port: Some(long.clone()),
                    vlan: Some(1),
                })
                .collect(),
            lldp: (0..256)
                .map(|_| Neighbour {
                    sys_descr: Some(long.clone()),
                    port_descr: Some(long.clone()),
                    ..Neighbour::default()
                })
                .collect(),
            ..discovery::Snmp::default()
        };
        fit(&mut s, MAX_HOST_BYTES);
        s
    }

    #[test]
    fn a_big_switch_is_cut_to_fit() {
        let s = big_switch();
        assert!(serde_json::to_vec(&s).unwrap().len() <= MAX_HOST_BYTES);
        assert!(!s.fdb.is_empty() && !s.interfaces.is_empty() && !s.lldp.is_empty());
    }

    /// An snmpsim `.snmprec` recording as rows: `oid|type|value`.
    pub(crate) fn snmprec(text: &str) -> Rows {
        let arcs = |s: &str| {
            s.split('.')
                .map(|a| a.parse().unwrap())
                .collect::<Vec<u32>>()
        };
        text.lines()
            .filter(|l| !l.is_empty())
            .map(|l| {
                let mut parts = l.splitn(3, '|');
                let (oid, kind, value) = (
                    parts.next().unwrap(),
                    parts.next().unwrap(),
                    parts.next().unwrap_or(""),
                );
                let value = match kind {
                    "2" => Val::Int(value.parse().unwrap()),
                    "4" => Val::Bytes(value.as_bytes().to_vec()),
                    "4x" => Val::Bytes(
                        (0..value.len())
                            .step_by(2)
                            .map(|i| u8::from_str_radix(&value[i..i + 2], 16).unwrap())
                            .collect(),
                    ),
                    "6" => Val::Oid(arcs(value)),
                    "64" => {
                        let ip: Ipv4Addr = value.parse().unwrap();
                        Val::Ip(ip.octets())
                    }
                    "65" | "66" | "70" => Val::Uint(value.parse().unwrap()),
                    "67" => Val::Ticks(value.parse().unwrap()),
                    other => panic!("type {other}"),
                };
                (arcs(oid), value)
            })
            .collect()
    }

    /// The lab's switch (`scripts/discovery-lab/lab-switch.snmprec`).
    #[test]
    fn a_switch_says_what_it_is_and_what_it_sees() {
        let rows = snmprec(include_str!(
            "../../../../scripts/discovery-lab/lab-switch.snmprec"
        ));
        let s = decode(&rows);
        assert_eq!(s.sys_name.as_deref(), Some("lab-switch"));
        assert_eq!(s.sys_object_id.as_deref(), Some("1.3.6.1.4.1.9.1.1208"));
        assert_eq!(s.sys_services, Some(6));
        assert_eq!(s.sys_uptime_secs, Some(1_234_567));
        assert_eq!(s.engine_id.as_deref(), Some("800000090300001122334400"));
        assert_eq!(s.local_caps, ["bridge", "router"]);
        assert_eq!(s.interfaces.len(), 2);
        let up = &s.interfaces[0];
        assert_eq!(up.name.as_deref(), Some("Gi1/0/1"));
        assert_eq!(up.alias.as_deref(), Some("Uplink"));
        assert_eq!(up.mac.as_deref(), Some("00:11:22:33:44:a1"));
        assert_eq!(up.speed_mbps, Some(1000));
        assert_eq!((up.oper_up, up.admin_up), (Some(true), Some(true)));
        assert_eq!(s.interfaces[1].oper_up, Some(false));
        let chassis = &s.entity[0];
        assert_eq!(chassis.class.as_deref(), Some("chassis"));
        assert_eq!(chassis.serial.as_deref(), Some("FOC1234X0AB"));
        assert_eq!(chassis.model.as_deref(), Some("WS-C2960X-48FPD-L"));
        assert_eq!(chassis.firmware, None, "empty is none");
        assert_eq!(chassis.software.as_deref(), Some("15.2(7)E8"));
        let lldp = &s.lldp[0];
        // The same text as the forwarding table and CDP: the ifName.
        assert_eq!(lldp.local_port.as_deref(), Some("Gi1/0/2"));
        assert_eq!(lldp.chassis_id.as_deref(), Some("00:aa:bb:cc:dd:02"));
        assert_eq!(lldp.sys_name.as_deref(), Some("office-ap"));
        assert_eq!(lldp.mgmt_ip.as_deref(), Some("10.157.0.20"));
        assert_eq!(lldp.caps, ["wlan_ap"]);
        let cdp = &s.cdp[0];
        assert_eq!(cdp.local_port.as_deref(), Some("Gi1/0/1"));
        assert_eq!(cdp.sys_name.as_deref(), Some("core-router.example.com"));
        assert_eq!(cdp.mgmt_ip.as_deref(), Some("10.157.0.1"));
        assert_eq!(cdp.caps, ["router", "bridge", "igmp"]);
        assert_eq!(
            s.fdb,
            [FdbEntry {
                mac: "02:aa:bb:cc:dd:10".into(),
                port: Some("Gi1/0/1".into()),
                vlan: Some(10),
            }]
        );
        assert_eq!(
            s.arp,
            [ArpEntry {
                ip: "10.157.0.10".into(),
                mac: "02:aa:bb:cc:dd:10".into(),
            }]
        );
        assert_eq!((s.printer, s.ups), (None, None));
        assert_eq!(s.storage, Vec::<Storage>::new());
    }

    /// The switch's answers as a device sends them (v2c responses, made
    /// with pysnmp: the fuzz target's seeds).
    #[test]
    fn answers_off_the_wire_parse() {
        let rows: Rows = [
            &include_bytes!("../../fuzz/seeds/v2c-response-0")[..],
            &include_bytes!("../../fuzz/seeds/v2c-response-1")[..],
            &include_bytes!("../../fuzz/seeds/v2c-response-2")[..],
        ]
        .into_iter()
        .flat_map(|m| message_rows(m).expect("a v2c response"))
        .collect();
        let from_file = snmprec(include_str!(
            "../../../../scripts/discovery-lab/lab-switch.snmprec"
        ));
        assert_eq!(decode(&rows), decode(&from_file));
    }

    #[test]
    fn printers_upses_and_nas_volumes_are_read() {
        let rows = snmprec(
            "1.3.6.1.2.1.25.2.3.1.2.1|6|1.3.6.1.2.1.25.2.1.4
1.3.6.1.2.1.25.2.3.1.2.2|6|1.3.6.1.2.1.25.2.1.2
1.3.6.1.2.1.25.2.3.1.3.1|4|/volume1
1.3.6.1.2.1.25.2.3.1.4.1|2|4096
1.3.6.1.2.1.25.2.3.1.5.1|2|1000000
1.3.6.1.2.1.25.2.3.1.6.1|2|250000
1.3.6.1.2.1.25.3.5.1.1.1|2|3
1.3.6.1.2.1.33.1.1.1.0|4|APC
1.3.6.1.2.1.33.1.1.2.0|4|Smart-UPS 1500
1.3.6.1.2.1.33.1.2.1.0|2|3
1.3.6.1.2.1.33.1.2.3.0|2|42
1.3.6.1.2.1.33.1.4.4.1.5.1|2|250
1.3.6.1.2.1.43.10.2.1.4.1.1|65|123456
1.3.6.1.2.1.43.11.1.1.8.1.1|2|100
1.3.6.1.2.1.43.11.1.1.8.1.2|2|-2
1.3.6.1.2.1.43.11.1.1.9.1.1|2|7
1.3.6.1.2.1.43.11.1.1.9.1.2|2|-3",
        );
        let s = decode(&rows);
        assert_eq!(
            s.storage,
            [Storage {
                descr: Some("/volume1".into()),
                size_bytes: Some(4_096_000_000),
                used_bytes: Some(1_024_000_000),
            }],
            "fixed disks only"
        );
        assert_eq!(
            s.printer,
            Some(Printer {
                page_count: Some(123_456),
                toner_low: Some(true),
                status: Some("idle".into()),
            })
        );
        let ups = s.ups.unwrap();
        assert_eq!(ups.battery_status.as_deref(), Some("low"));
        assert_eq!(ups.runtime_minutes, Some(42));
        assert_eq!(ups.load_percent, None, "over 100 is nonsense");
        assert_eq!(ups.manufacturer.as_deref(), Some("APC"));
    }

    #[test]
    fn text_from_a_device_is_cleaned() {
        let t = |b: &[u8]| text(Some(&Val::Bytes(b.to_vec())));
        assert_eq!(t(b"  ok\r\n\0").as_deref(), Some("ok"));
        assert_eq!(t(b"a\x1b[31mb").as_deref(), Some("a[31mb"));
        assert_eq!(t(&[0xff, 0xfe, 0xfd]), None, "binary isn't text");
        assert_eq!(t(&[b'x'; 2000]).map(|s| s.len()), Some(MAX_TEXT));
        assert_eq!(t(b""), None);
        assert_eq!(
            text_or_hex(Some(&Val::Bytes(vec![0, 1, 0xab]))).as_deref(),
            Some("0001ab")
        );
    }

    #[test]
    fn only_the_allowlist_is_kept() {
        assert!(allowed(oids::SYS_NAME));
        assert!(allowed(&[1, 3, 6, 1, 2, 1, 2, 2, 1, 2, 7]));
        assert!(
            !allowed(&[1, 3, 6, 1, 2, 1, 2, 2, 1, 10, 7]),
            "ifInOctets isn't asked for"
        );
        assert!(!allowed(&[1, 3, 6, 1, 4, 1, 9, 2, 1]));
        assert!(!allowed(oids::IF_ENTRY), "a table's base isn't a value");
    }

    /// Found by the proptest: an empty or overlong sysObjectID.
    #[test]
    fn odd_object_ids_are_left_out() {
        let at = |v: Val| {
            decode(&[(oids::SYS_OBJECT_ID.to_vec(), v)].into_iter().collect()).sys_object_id
        };
        assert_eq!(at(Val::Oid(Vec::new())), None);
        assert_eq!(at(Val::Oid(vec![u32::MAX; 100])), None);
        assert_eq!(at(Val::Oid(vec![1, 3, 6])).as_deref(), Some("1.3.6"));
    }

    fn arb_val() -> impl Strategy<Value = Val> {
        prop_oneof![
            any::<i64>().prop_map(Val::Int),
            any::<u64>().prop_map(Val::Uint),
            any::<u32>().prop_map(Val::Ticks),
            proptest::collection::vec(any::<u8>(), 0..80).prop_map(Val::Bytes),
            proptest::collection::vec(any::<u32>(), 0..20).prop_map(Val::Oid),
            any::<[u8; 4]>().prop_map(Val::Ip),
            Just(Val::Absent),
        ]
    }

    /// An OID under one of the walked groups or a scalar, with a random
    /// index.
    fn arb_oid() -> impl Strategy<Value = Vec<u32>> {
        let bases: Vec<Vec<u32>> = oids::SCALARS
            .iter()
            .map(|s| s.to_vec())
            .chain(GROUPS.iter().flat_map(Group::walks))
            .collect();
        (
            proptest::sample::select(bases),
            proptest::collection::vec(prop_oneof![0u32..300, any::<u32>()], 0..24),
        )
            .prop_map(|(mut base, index)| {
                base.extend(index);
                base
            })
    }

    proptest! {
        /// Whatever a device answers, the results are ones the server
        /// takes.
        #[test]
        fn any_answer_makes_valid_results(rows in proptest::collection::btree_map(arb_oid(), arb_val(), 0..400)) {
            let mut snmp = decode(&rows);
            snmp.credential = Some("snmp-1".into());
            fit(&mut snmp, MAX_HOST_BYTES);
            prop_assert!(serde_json::to_vec(&snmp).unwrap().len() <= MAX_HOST_BYTES);
            let results = discovery::ScanResults {
                version: discovery::VERSION,
                hosts: vec![discovery::Host {
                    ip: "10.0.0.1".into(),
                    snmp: Some(snmp),
                    ..discovery::Host::default()
                }],
                ..discovery::ScanResults::default()
            };
            let json = serde_json::to_vec(&results).unwrap();
            prop_assert!(discovery::ScanResults::parse(&json).is_ok(), "{:?}", discovery::ScanResults::parse(&json));
        }
    }
}
