//! The inventory a device reports (§6.10.4.7), shared by the agent, which
//! builds it, and the gateway, which parses it as hostile input (§6.10.5.3):
//! unknown fields are refused, and every list and string is capped.

use serde::{Deserialize, Serialize};

/// Format version, so the gateway can tell old agents from new.
pub const VERSION: u32 = 1;
/// The largest inventory accepted, as JSON.
pub const MAX_BYTES: usize = 768 * 1024;

const MAX_TEXT: usize = 512;
const MAX_DISKS: usize = 64;
const MAX_INTERFACES: usize = 64;
const MAX_ADDRESSES: usize = 32;
const MAX_SOFTWARE: usize = 5000;
const MAX_USERS: usize = 256;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Inventory {
    pub version: u32,
    /// `server` or `workstation`: which asset type it becomes.
    pub role: String,
    pub hostname: String,
    pub os: Os,
    pub hardware: Hardware,
    #[serde(default)]
    pub disks: Vec<Disk>,
    #[serde(default)]
    pub network: Vec<Interface>,
    #[serde(default)]
    pub software: Vec<Software>,
    /// Local accounts with administrator rights.
    #[serde(default)]
    pub local_admins: Vec<String>,
    #[serde(default)]
    pub uptime_seconds: Option<u64>,
    #[serde(default)]
    pub pending_reboot: Option<bool>,
    #[serde(default)]
    pub last_user: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Os {
    /// `windows`, `macos` or `linux`.
    pub family: String,
    /// e.g. "Debian GNU/Linux 13 (trixie)".
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub kernel: Option<String>,
    pub arch: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hardware {
    #[serde(default)]
    pub manufacturer: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub serial: Option<String>,
    #[serde(default)]
    pub cpu: Option<String>,
    #[serde(default)]
    pub cpu_cores: Option<u32>,
    #[serde(default)]
    pub memory_bytes: Option<u64>,
    /// Running in a virtual machine, as far as the firmware says.
    #[serde(default)]
    pub virtual_machine: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Disk {
    pub mount: String,
    #[serde(default)]
    pub filesystem: Option<String>,
    pub size_bytes: u64,
    pub free_bytes: u64,
    /// Full-disk encryption (`BitLocker`, `FileVault` or LUKS); unknown is `None`.
    #[serde(default)]
    pub encrypted: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Interface {
    pub name: String,
    #[serde(default)]
    pub mac: Option<String>,
    #[serde(default)]
    pub addresses: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Software {
    pub name: String,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub publisher: Option<String>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum InventoryError {
    #[error("inventory larger than {MAX_BYTES} bytes")]
    TooLarge,
    #[error("inventory isn't valid: {0}")]
    Malformed(String),
    #[error("{0}")]
    Invalid(String),
}

fn text(field: &str, value: &str) -> Result<(), InventoryError> {
    if value.len() > MAX_TEXT {
        return Err(InventoryError::Invalid(format!("{field} is too long")));
    }
    if value.chars().any(char::is_control) {
        return Err(InventoryError::Invalid(format!(
            "{field} has control characters"
        )));
    }
    Ok(())
}

fn opt(field: &str, value: Option<&String>) -> Result<(), InventoryError> {
    value.map_or(Ok(()), |v| text(field, v))
}

fn at_most<T>(field: &str, items: &[T], max: usize) -> Result<(), InventoryError> {
    if items.len() > max {
        return Err(InventoryError::Invalid(format!("more than {max} {field}")));
    }
    Ok(())
}

impl Inventory {
    /// Parses and checks an inventory from the network.
    pub fn parse(bytes: &[u8]) -> Result<Self, InventoryError> {
        if bytes.len() > MAX_BYTES {
            return Err(InventoryError::TooLarge);
        }
        let inventory: Self =
            serde_json::from_slice(bytes).map_err(|e| InventoryError::Malformed(e.to_string()))?;
        inventory.check()?;
        Ok(inventory)
    }

    /// Checks sizes, characters and known values.
    pub fn check(&self) -> Result<(), InventoryError> {
        if self.version != VERSION {
            return Err(InventoryError::Invalid(format!(
                "unsupported inventory version {}",
                self.version
            )));
        }
        if !matches!(self.role.as_str(), "server" | "workstation") {
            return Err(InventoryError::Invalid(
                "role must be server or workstation".into(),
            ));
        }
        if !matches!(self.os.family.as_str(), "windows" | "macos" | "linux") {
            return Err(InventoryError::Invalid("unknown OS family".into()));
        }
        text("hostname", &self.hostname)?;
        text("os.name", &self.os.name)?;
        text("os.arch", &self.os.arch)?;
        opt("os.version", self.os.version.as_ref())?;
        opt("os.kernel", self.os.kernel.as_ref())?;
        let h = &self.hardware;
        for (field, value) in [
            ("hardware.manufacturer", &h.manufacturer),
            ("hardware.model", &h.model),
            ("hardware.serial", &h.serial),
            ("hardware.cpu", &h.cpu),
        ] {
            opt(field, value.as_ref())?;
        }
        at_most("disks", &self.disks, MAX_DISKS)?;
        for d in &self.disks {
            text("disks.mount", &d.mount)?;
            opt("disks.filesystem", d.filesystem.as_ref())?;
        }
        at_most("network interfaces", &self.network, MAX_INTERFACES)?;
        for n in &self.network {
            text("network.name", &n.name)?;
            opt("network.mac", n.mac.as_ref())?;
            at_most("addresses", &n.addresses, MAX_ADDRESSES)?;
            for a in &n.addresses {
                text("network.addresses", a)?;
            }
        }
        at_most("software", &self.software, MAX_SOFTWARE)?;
        for s in &self.software {
            text("software.name", &s.name)?;
            opt("software.version", s.version.as_ref())?;
            opt("software.publisher", s.publisher.as_ref())?;
        }
        at_most("local admins", &self.local_admins, MAX_USERS)?;
        for u in &self.local_admins {
            text("local_admins", u)?;
        }
        opt("last_user", self.last_user.as_ref())?;
        Ok(())
    }

    /// The first IPv4 address, for the asset's `ip_address`.
    pub fn primary_ipv4(&self) -> Option<&str> {
        self.network
            .iter()
            .flat_map(|n| n.addresses.iter())
            .map(String::as_str)
            .find(|a| {
                a.parse::<std::net::Ipv4Addr>()
                    .is_ok_and(|ip| !ip.is_loopback())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn sample() -> Inventory {
        Inventory {
            version: VERSION,
            role: "server".into(),
            hostname: "web-01".into(),
            os: Os {
                family: "linux".into(),
                name: "Debian GNU/Linux 13 (trixie)".into(),
                version: Some("13".into()),
                kernel: Some("6.12.0".into()),
                arch: "x86_64".into(),
            },
            hardware: Hardware {
                manufacturer: Some("Dell Inc.".into()),
                model: Some("PowerEdge R650".into()),
                serial: Some("ABC1234".into()),
                cpu: Some("Intel Xeon".into()),
                cpu_cores: Some(16),
                memory_bytes: Some(64 << 30),
                virtual_machine: Some(false),
            },
            network: vec![Interface {
                name: "eth0".into(),
                mac: Some("aa:bb:cc:dd:ee:ff".into()),
                addresses: vec!["127.0.0.1".into(), "fe80::1".into(), "10.0.0.5".into()],
            }],
            ..Inventory::default()
        }
    }

    #[test]
    fn round_trips_and_checks() {
        let inv = sample();
        let bytes = serde_json::to_vec(&inv).unwrap();
        assert_eq!(Inventory::parse(&bytes).unwrap(), inv);
        assert_eq!(inv.primary_ipv4(), Some("10.0.0.5"));
    }

    #[test]
    fn hostile_inventories_are_refused() {
        let mut v = serde_json::to_value(sample()).unwrap();
        v["surprise"] = serde_json::json!(1);
        assert!(matches!(
            Inventory::parse(&serde_json::to_vec(&v).unwrap()),
            Err(InventoryError::Malformed(_))
        ));
        let mut long = sample();
        long.hostname = "x".repeat(MAX_TEXT + 1);
        assert!(long.check().is_err());
        let mut ctl = sample();
        ctl.os.name = "Debian\u{1b}[2J".into();
        assert!(ctl.check().is_err());
        let mut many = sample();
        many.software = vec![Software::default(); MAX_SOFTWARE + 1];
        assert!(many.check().is_err());
        let mut role = sample();
        role.role = "domain-controller".into();
        assert!(role.check().is_err());
        assert_eq!(
            Inventory::parse(&vec![b' '; MAX_BYTES + 1]),
            Err(InventoryError::TooLarge)
        );
    }
}
