//! What kind of device something is (ADR-158 §6, step 4): weighted
//! signals add points to asset types, and the evidence is kept so people
//! can see why. A pure function, table-tested.
//!
//! Signals: LLDP/CDP capabilities (the device's own and what neighbours
//! say about it), sysServices layer bits, the sysObjectID enterprise,
//! Printer-MIB and UPS-MIB answers, open ports, mDNS and SSDP service
//! types, web page titles, and the MAC's vendor.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::observe::Observed;
use huxley_agent_proto::discovery::Host;

/// Below this, a device is an Unidentified Device.
pub const THRESHOLD: u8 = 40;
/// The type for devices nothing identifies.
pub const UNKNOWN: &str = "unknown_device";

/// One reason for a type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = DiscoveryEvidence)]
pub struct Evidence {
    /// What was looked at: `lldp`, `sys_services`, `sys_object_id`,
    /// `snmp_mib`, `port`, `mdns`, `ssdp`, `http`, `vendor`, `interfaces`.
    pub signal: String,
    /// What it said, e.g. "LLDP capabilities: bridge, router".
    pub detail: String,
    /// The asset type it points to.
    #[serde(rename = "type")]
    pub type_key: String,
    pub weight: u8,
}

/// The type a device most likely is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classification {
    pub type_key: String,
    /// 0 to 100.
    pub confidence: u8,
    pub evidence: Vec<Evidence>,
}

/// Signals only SNMP gives.
pub const SNMP_SIGNALS: &[&str] = &[
    "sys_services",
    "sys_object_id",
    "sys_descr",
    "snmp_mib",
    "interfaces",
    "entity",
    "storage",
];

impl Classification {
    /// Whether SNMP backs it.
    pub fn from_snmp(&self) -> bool {
        self.evidence
            .iter()
            .any(|e| SNMP_SIGNALS.contains(&e.signal.as_str()))
    }

    /// What to keep for a device seen again: a scan that heard no SNMP
    /// (its credentials failed, or the profile left SNMP out) doesn't
    /// downgrade a classification SNMP made more sure. Anything else, the
    /// new scan's.
    #[must_use]
    pub fn keep_over(self, before: Option<Self>, answered_snmp: bool) -> Self {
        match before {
            Some(b) if !answered_snmp && b.from_snmp() && b.confidence > self.confidence => b,
            _ => self,
        }
    }
}

/// A private enterprise number's vendor, and the type its devices usually
/// are (if they're mostly one kind).
#[derive(Debug, Clone, Copy)]
pub struct Enterprise {
    pub number: u32,
    pub vendor: &'static str,
    pub usual: Option<&'static str>,
}

const ENTERPRISES: &[Enterprise] = &[
    Enterprise {
        number: 9,
        vendor: "Cisco",
        usual: None,
    },
    Enterprise {
        number: 11,
        vendor: "HP",
        usual: None,
    },
    Enterprise {
        number: 171,
        vendor: "D-Link",
        usual: Some("switch"),
    },
    Enterprise {
        number: 253,
        vendor: "Xerox",
        usual: Some("printer"),
    },
    Enterprise {
        number: 318,
        vendor: "APC",
        usual: Some("ups"),
    },
    Enterprise {
        number: 367,
        vendor: "Ricoh",
        usual: Some("printer"),
    },
    Enterprise {
        number: 368,
        vendor: "Axis",
        usual: Some("camera"),
    },
    Enterprise {
        number: 534,
        vendor: "Eaton",
        usual: Some("ups"),
    },
    Enterprise {
        number: 641,
        vendor: "Lexmark",
        usual: Some("printer"),
    },
    Enterprise {
        number: 705,
        vendor: "Eaton (MGE)",
        usual: Some("ups"),
    },
    Enterprise {
        number: 1248,
        vendor: "Epson",
        usual: Some("printer"),
    },
    Enterprise {
        number: 1347,
        vendor: "Kyocera",
        usual: Some("printer"),
    },
    Enterprise {
        number: 1602,
        vendor: "Canon",
        usual: Some("printer"),
    },
    Enterprise {
        number: 2435,
        vendor: "Brother",
        usual: Some("printer"),
    },
    Enterprise {
        number: 2620,
        vendor: "Check Point",
        usual: Some("firewall"),
    },
    Enterprise {
        number: 2636,
        vendor: "Juniper",
        usual: None,
    },
    Enterprise {
        number: 3097,
        vendor: "WatchGuard",
        usual: Some("firewall"),
    },
    Enterprise {
        number: 3808,
        vendor: "CyberPower",
        usual: Some("ups"),
    },
    Enterprise {
        number: 4526,
        vendor: "Netgear",
        usual: Some("switch"),
    },
    Enterprise {
        number: 6574,
        vendor: "Synology",
        usual: Some("nas"),
    },
    Enterprise {
        number: 8741,
        vendor: "SonicWall",
        usual: Some("firewall"),
    },
    Enterprise {
        number: 11863,
        vendor: "TP-Link",
        usual: Some("switch"),
    },
    Enterprise {
        number: 12356,
        vendor: "Fortinet",
        usual: Some("firewall"),
    },
    Enterprise {
        number: 13885,
        vendor: "Polycom",
        usual: Some("voip_phone"),
    },
    Enterprise {
        number: 14823,
        vendor: "Aruba",
        usual: Some("access_point"),
    },
    Enterprise {
        number: 14988,
        vendor: "MikroTik",
        usual: Some("router"),
    },
    Enterprise {
        number: 24681,
        vendor: "QNAP",
        usual: Some("nas"),
    },
    Enterprise {
        number: 25053,
        vendor: "Ruckus",
        usual: Some("access_point"),
    },
    Enterprise {
        number: 25461,
        vendor: "Palo Alto Networks",
        usual: Some("firewall"),
    },
    Enterprise {
        number: 29671,
        vendor: "Cisco Meraki",
        usual: None,
    },
    Enterprise {
        number: 39165,
        vendor: "Hikvision",
        usual: Some("camera"),
    },
    Enterprise {
        number: 41112,
        vendor: "Ubiquiti",
        usual: None,
    },
    Enterprise {
        number: 47196,
        vendor: "Aruba (HPE)",
        usual: Some("switch"),
    },
    Enterprise {
        number: 1_004_849,
        vendor: "Dahua",
        usual: Some("camera"),
    },
];

/// The enterprise of a sysObjectID (`1.3.6.1.4.1.<number>...`).
pub fn enterprise(sys_object_id: &str) -> Option<&'static Enterprise> {
    let rest = sys_object_id
        .trim_start_matches('.')
        .strip_prefix("1.3.6.1.4.1.")?;
    let number: u32 = rest.split('.').next()?.parse().ok()?;
    ENTERPRISES.iter().find(|e| e.number == number)
}

/// Words in a vendor's name, and the type they suggest (weakly).
const VENDOR_HINTS: &[(&str, &str)] = &[
    ("hikvision", "camera"),
    ("axis communications", "camera"),
    ("dahua", "camera"),
    ("hanwha", "camera"),
    ("yealink", "voip_phone"),
    ("polycom", "voip_phone"),
    ("grandstream", "voip_phone"),
    ("snom", "voip_phone"),
    ("mitel", "voip_phone"),
    ("avaya", "voip_phone"),
    ("synology", "nas"),
    ("qnap", "nas"),
    ("american power conversion", "ups"),
    ("eaton", "ups"),
    ("cyber power", "ups"),
    ("cyberpower", "ups"),
    ("brother", "printer"),
    ("lexmark", "printer"),
    ("xerox", "printer"),
    ("kyocera", "printer"),
    ("ricoh", "printer"),
    ("seiko epson", "printer"),
    ("zebra technologies", "printer"),
    ("fortinet", "firewall"),
    ("palo alto", "firewall"),
    ("sonicwall", "firewall"),
    ("watchguard", "firewall"),
    ("check point", "firewall"),
    ("mikrotik", "router"),
    ("routerboard", "router"),
    ("ruckus", "access_point"),
    ("aerohive", "access_point"),
    ("sonos", "iot_device"),
    ("roku", "iot_device"),
    ("philips lighting", "iot_device"),
    ("signify", "iot_device"),
    ("ecobee", "iot_device"),
    ("nest labs", "iot_device"),
    ("espressif", "iot_device"),
    ("tuya", "iot_device"),
    ("raspberry pi", "iot_device"),
];

/// Words in an SNMP sysDescr or web page title, and the type they mean.
const TEXT_HINTS: &[(&str, &str, u8)] = &[
    ("adaptive security appliance", "firewall", 50),
    ("firepower", "firewall", 50),
    ("fortigate", "firewall", 50),
    ("fortios", "firewall", 40),
    ("pan-os", "firewall", 50),
    ("sonicos", "firewall", 50),
    ("fireware", "firewall", 50),
    ("pfsense", "firewall", 50),
    ("opnsense", "firewall", 50),
    ("catalyst", "switch", 40),
    ("switch", "switch", 30),
    ("procurve", "switch", 40),
    ("arubaos-cx", "switch", 40),
    ("edgeswitch", "switch", 40),
    ("usw-", "switch", 40),
    ("aironet", "access_point", 50),
    ("access point", "access_point", 40),
    ("uap-", "access_point", 40),
    ("u6-", "access_point", 40),
    ("routeros", "router", 40),
    ("edgerouter", "router", 40),
    ("isr", "router", 40),
    ("router", "router", 25),
    ("laserjet", "printer", 50),
    ("officejet", "printer", 50),
    ("printer", "printer", 35),
    ("web image monitor", "printer", 40),
    ("diskstation", "nas", 50),
    ("rackstation", "nas", 50),
    ("qts", "nas", 30),
    ("network management card", "ups", 50),
    ("smart-ups", "ups", 50),
    ("ups", "ups", 25),
    ("network camera", "camera", 45),
    ("ip camera", "camera", 45),
    ("nvr", "camera", 25),
    ("sip-t", "voip_phone", 45),
    ("ip phone", "voip_phone", 45),
    ("vvx", "voip_phone", 40),
];

/// DNS-SD service types and what they mean.
const MDNS_HINTS: &[(&str, &str, u8)] = &[
    ("_ipp._tcp", "printer", 40),
    ("_ipps._tcp", "printer", 40),
    ("_printer._tcp", "printer", 40),
    ("_pdl-datastream._tcp", "printer", 40),
    ("_scanner._tcp", "printer", 20),
    ("_axis-video._tcp", "camera", 50),
    ("_rtsp._tcp", "camera", 20),
    ("_googlecast._tcp", "iot_device", 45),
    ("_airplay._tcp", "iot_device", 30),
    ("_raop._tcp", "iot_device", 25),
    ("_hap._tcp", "iot_device", 45),
    ("_hue._tcp", "iot_device", 45),
    ("_sonos._tcp", "iot_device", 45),
    ("_spotify-connect._tcp", "iot_device", 30),
    ("_sip._udp", "voip_phone", 30),
    ("_companion-link._tcp", "workstation", 20),
    ("_workstation._tcp", "workstation", 20),
];

/// TCP ports and what they suggest.
const PORT_HINTS: &[(u16, &str, u8)] = &[
    (9100, "printer", 30),
    (515, "printer", 15),
    (631, "printer", 15),
    (554, "camera", 25),
    (8000, "camera", 5),
    (5060, "voip_phone", 20),
    (5061, "voip_phone", 20),
    (3389, "workstation", 20),
    (445, "workstation", 10),
    (139, "workstation", 5),
];

/// Whether `text` has `word` as a word of its own (or, for words ending
/// in `-`, as the start of one): "ups" isn't in "groups".
fn mentions(text: &str, word: &str) -> bool {
    let boundary = |c: Option<char>| c.is_none_or(|c| !c.is_ascii_alphanumeric());
    text.match_indices(word).any(|(at, _)| {
        boundary(text[..at].chars().next_back())
            && (word.ends_with('-') || boundary(text[at + word.len()..].chars().next()))
    })
}

#[derive(Default)]
struct Score {
    points: BTreeMap<&'static str, u32>,
    evidence: Vec<Evidence>,
}

impl Score {
    fn add(&mut self, type_key: &'static str, weight: u8, signal: &str, detail: impl Into<String>) {
        *self.points.entry(type_key).or_default() += u32::from(weight);
        self.evidence.push(Evidence {
            signal: signal.to_owned(),
            detail: detail.into(),
            type_key: type_key.to_owned(),
            weight,
        });
    }
}

fn caps(score: &mut Score, caps: &[String], signal: &str, whose: &str) {
    let has = |c: &str| caps.iter().any(|x| x == c);
    if caps.is_empty() {
        return;
    }
    let detail = format!("{whose}: {}", caps.join(", "));
    if has("telephone") {
        score.add("voip_phone", 50, signal, detail);
    } else if has("wlan_ap") {
        score.add("access_point", 50, signal, detail);
    } else if has("router") && has("bridge") {
        // A layer-3 switch.
        score.add("switch", 40, signal, detail);
    } else if has("bridge") {
        score.add("switch", 45, signal, detail);
    } else if has("router") {
        score.add("router", 40, signal, detail);
    } else if has("docsis") {
        score.add("router", 30, signal, detail);
    }
}

/// Classifies one device from everything a scan saw.
#[allow(clippy::too_many_lines)] // one block per signal
pub fn classify(o: &Observed) -> Classification {
    let mut score = Score::default();
    let local: Vec<String> = o
        .snmp()
        .flat_map(|s| s.local_caps.iter().cloned())
        .collect();
    caps(&mut score, &local, "lldp", "LLDP capabilities");
    let reported: Vec<String> = o.neighbour_caps.iter().cloned().collect();
    caps(
        &mut score,
        &reported,
        "lldp",
        "Neighbours report capabilities",
    );

    if let Some(services) = o.snmp().find_map(|s| s.sys_services) {
        let bridge = services & 0b10 != 0;
        let router = services & 0b100 != 0;
        let detail = format!("sysServices {services}");
        match (bridge, router) {
            (true, true) => score.add(
                "switch",
                20,
                "sys_services",
                format!("{detail}: bridge and router"),
            ),
            (true, false) => score.add("switch", 25, "sys_services", format!("{detail}: bridge")),
            (false, true) => score.add("router", 25, "sys_services", format!("{detail}: router")),
            _ => {}
        }
    }

    if let Some(oid) = o.sys_object_id()
        && let Some(e) = enterprise(oid)
        && let Some(usual) = e.usual
    {
        score.add(usual, 35, "sys_object_id", format!("{} ({oid})", e.vendor));
    }

    let snmp_text = o.sys_descr().unwrap_or_default().to_lowercase();
    // Each address's own page that says the most (sc-427), never one a
    // redirect led to on another address: that one's title is the other
    // device's (sc-421).
    let titles: Vec<String> = o
        .hosts
        .iter()
        .filter_map(Host::best_page)
        .flat_map(|h| [h.title.clone(), h.server.clone()])
        .flatten()
        .map(|t| t.to_lowercase())
        .collect();
    let mut text_hit = |text: &str, signal: &str| {
        if let Some((word, ty, weight)) = TEXT_HINTS.iter().find(|(w, ..)| mentions(text, w)) {
            score.add(ty, *weight, signal, format!("mentions \"{word}\""));
        }
    };
    if !snmp_text.is_empty() {
        text_hit(&snmp_text, "sys_descr");
    }
    for t in &titles {
        text_hit(t, "http");
    }

    if o.snmp().any(|s| s.printer.is_some()) {
        score.add("printer", 60, "snmp_mib", "answers the Printer MIB");
    }
    if o.snmp().any(|s| s.ups.is_some()) {
        score.add("ups", 60, "snmp_mib", "answers the UPS MIB");
    }

    // ENTITY-MIB: what the chassis says it is.
    let chassis: Vec<String> = o
        .snmp()
        .flat_map(|s| s.entity.iter())
        .filter(|e| e.class.as_deref() == Some("chassis"))
        .flat_map(|e| [e.descr.clone(), e.model.clone(), e.name.clone()])
        .flatten()
        .map(|t| t.to_lowercase())
        .collect();
    if let Some((word, ty, weight)) = chassis.iter().find_map(|t| {
        TEXT_HINTS
            .iter()
            .find(|(w, ..)| mentions(t, w))
            .map(|(w, ty, weight)| (*w, *ty, *weight))
    }) {
        score.add(
            ty,
            weight,
            "entity",
            format!("its chassis mentions \"{word}\""),
        );
    }

    // HOST-RESOURCES: a box that answers it with large volumes and no
    // printer or switch signs is a NAS (or a server, which the agent
    // covers).
    let volumes: u64 = o
        .snmp()
        .flat_map(|s| s.storage.iter())
        .filter_map(|v| v.size_bytes)
        .filter(|b| *b >= 100 * 1024 * 1024 * 1024)
        .count()
        .try_into()
        .unwrap_or(u64::MAX);
    if volumes > 0
        && (o.open_tcp.contains(&445) || o.open_tcp.contains(&2049) || o.open_tcp.contains(&5000))
    {
        score.add(
            "nas",
            30,
            "storage",
            format!("{volumes} large volume(s) and file sharing"),
        );
    }

    for (port, ty, weight) in PORT_HINTS {
        if o.open_tcp.contains(port) {
            score.add(ty, *weight, "port", format!("TCP {port} open"));
        }
    }

    let mut services: Vec<&str> = o
        .hosts
        .iter()
        .flat_map(|h| h.mdns.iter().map(|m| m.service.as_str()))
        .collect();
    services.sort_unstable();
    services.dedup();
    for s in services {
        if let Some((_, ty, weight)) = MDNS_HINTS.iter().find(|(t, ..)| s.eq_ignore_ascii_case(t)) {
            score.add(ty, *weight, "mdns", format!("offers {s}"));
        }
    }

    for s in o.hosts.iter().flat_map(|h| h.ssdp.iter()) {
        let kind = s
            .device_type
            .as_deref()
            .or(s.st.as_deref())
            .unwrap_or_default()
            .to_lowercase();
        let hint = if kind.contains("internetgatewaydevice") || kind.contains("wanconnectiondevice")
        {
            Some(("router", 40))
        } else if kind.contains("mediarenderer") || kind.contains("dial-multiscreen") {
            Some(("iot_device", 35))
        } else if kind.contains("printer") {
            Some(("printer", 35))
        } else if kind.contains("networkcamera") || kind.contains("digitalsecuritycamera") {
            Some(("camera", 40))
        } else {
            None
        };
        if let Some((ty, weight)) = hint {
            score.add(ty, weight, "ssdp", format!("UPnP {kind}"));
            break;
        }
    }

    if let Some(vendor) = &o.vendor {
        let lower = vendor.to_lowercase();
        if let Some((_, ty)) = VENDOR_HINTS.iter().find(|(w, _)| lower.contains(w)) {
            score.add(ty, 20, "vendor", vendor.clone());
        }
        // Synology and QNAP's web ports.
        if (lower.contains("synology") || lower.contains("qnap"))
            && (o.open_tcp.contains(&5000) || o.open_tcp.contains(&5001))
        {
            score.add(
                "nas",
                30,
                "port",
                "TCP 5000/5001 open on a NAS maker's device",
            );
        }
    }

    let interfaces: Vec<_> = o.snmp().flat_map(|s| s.interfaces.iter()).collect();
    let ethernet = interfaces.iter().filter(|i| i.if_type == Some(6)).count();
    if ethernet >= 8 {
        score.add(
            "switch",
            25,
            "interfaces",
            format!("{ethernet} Ethernet ports"),
        );
    }
    if interfaces.iter().any(|i| i.if_type == Some(71)) && ethernet <= 4 {
        score.add(
            "access_point",
            20,
            "interfaces",
            "has a Wi-Fi radio interface",
        );
    }

    let mut ranked: Vec<(&str, u32)> = score.points.iter().map(|(k, v)| (*k, *v)).collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let (top, top_points) = ranked.first().copied().unwrap_or((UNKNOWN, 0));
    let runner_up = ranked.get(1).map_or(0, |r| r.1);
    // Close competitors make it less sure.
    let confidence = top_points.saturating_sub(runner_up / 2).min(100);
    let confidence = u8::try_from(confidence).unwrap_or(100);
    let mut evidence = score.evidence;
    evidence.sort_by_key(|e| std::cmp::Reverse(e.weight));
    if confidence < THRESHOLD {
        return Classification {
            type_key: UNKNOWN.into(),
            confidence,
            evidence,
        };
    }
    Classification {
        type_key: top.to_owned(),
        confidence,
        evidence,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(type_key: &str, confidence: u8, signal: &str) -> Classification {
        Classification {
            type_key: type_key.into(),
            confidence,
            evidence: vec![Evidence {
                signal: signal.into(),
                detail: String::new(),
                type_key: type_key.into(),
                weight: confidence,
            }],
        }
    }

    #[test]
    fn snmp_classifications_are_not_downgraded_by_quiet_scans() {
        let sure = class("switch", 90, "sys_object_id");
        let weak = class("unknown_device", 20, "port");
        assert_eq!(
            weak.clone().keep_over(Some(sure.clone()), false).type_key,
            "switch"
        );
        // A scan that heard SNMP decides afresh.
        assert_eq!(
            weak.clone().keep_over(Some(sure.clone()), true).type_key,
            "unknown_device"
        );
        // A guess that wasn't SNMP's gives way.
        let guess = class("printer", 60, "port");
        assert_eq!(
            weak.clone().keep_over(Some(guess), false).type_key,
            "unknown_device"
        );
        // Surer news wins.
        let better = class("router", 95, "port");
        assert_eq!(better.keep_over(Some(sure), false).type_key, "router");
        assert_eq!(weak.keep_over(None, false).type_key, "unknown_device");
    }
}
