//! Windows inventory (§6.10.4.7), from WMI and the registry's uninstall
//! keys, collected in the core (SYSTEM). Only reads.

use std::collections::HashMap;

use huxley_agent_proto::inventory::{Disk, Hardware, Interface, Inventory, Os, Software, VERSION};
use serde::Deserialize;
use wmi::WMIConnection;

#[derive(Deserialize)]
#[serde(rename = "Win32_OperatingSystem", rename_all = "PascalCase")]
struct OperatingSystem {
    caption: Option<String>,
    version: Option<String>,
    build_number: Option<String>,
    product_type: Option<u32>,
    last_boot_up_time: Option<wmi::WMIDateTime>,
}

#[derive(Deserialize)]
#[serde(rename = "Win32_ComputerSystem", rename_all = "PascalCase")]
struct ComputerSystem {
    manufacturer: Option<String>,
    model: Option<String>,
    total_physical_memory: Option<u64>,
    hypervisor_present: Option<bool>,
    user_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename = "Win32_BIOS", rename_all = "PascalCase")]
struct Bios {
    serial_number: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename = "Win32_ComputerSystemProduct", rename_all = "PascalCase")]
struct ComputerSystemProduct {
    #[serde(rename = "UUID")]
    uuid: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename = "Win32_Processor", rename_all = "PascalCase")]
struct Processor {
    name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename = "Win32_LogicalDisk", rename_all = "PascalCase")]
struct LogicalDisk {
    #[serde(rename = "DeviceID")]
    device_id: String,
    file_system: Option<String>,
    size: Option<u64>,
    free_space: Option<u64>,
    drive_type: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename = "Win32_EncryptableVolume", rename_all = "PascalCase")]
struct EncryptableVolume {
    drive_letter: Option<String>,
    protection_status: Option<u32>,
}

#[derive(Deserialize)]
#[serde(
    rename = "Win32_NetworkAdapterConfiguration",
    rename_all = "PascalCase"
)]
struct AdapterConfig {
    description: Option<String>,
    #[serde(rename = "MACAddress")]
    mac_address: Option<String>,
    #[serde(rename = "IPAddress")]
    ip_address: Option<Vec<String>>,
    #[serde(rename = "IPEnabled")]
    ip_enabled: Option<bool>,
}

fn clean(s: Option<String>) -> Option<String> {
    s.map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty() && v.len() <= 512 && !v.chars().any(char::is_control))
}

/// `BitLocker` state per drive letter (needs the security namespace).
fn bitlocker() -> HashMap<String, bool> {
    let Ok(conn) =
        WMIConnection::with_namespace_path(r"ROOT\CIMV2\Security\MicrosoftVolumeEncryption")
    else {
        return HashMap::new();
    };
    conn.query::<EncryptableVolume>()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|v| Some((v.drive_letter?.to_uppercase(), v.protection_status? == 1)))
        .collect()
}

/// Installed programs from the uninstall keys (64- and 32-bit views).
fn software() -> Vec<Software> {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut out = Vec::new();
    for path in [
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
    ] {
        let Ok(root) = hklm.open_subkey(path) else {
            continue;
        };
        for name in root.enum_keys().flatten() {
            let Ok(key) = root.open_subkey(&name) else {
                continue;
            };
            let Some(display) = clean(key.get_value::<String, _>("DisplayName").ok()) else {
                continue;
            };
            // Updates and components hide themselves this way.
            if key.get_value::<u32, _>("SystemComponent").unwrap_or(0) == 1 {
                continue;
            }
            out.push(Software {
                name: display,
                version: clean(key.get_value("DisplayVersion").ok()),
                publisher: clean(key.get_value("Publisher").ok()),
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.dedup_by(|a, b| a.name == b.name && a.version == b.version);
    out.truncate(5000);
    out
}

/// Members of the local Administrators group (by its well-known SID).
fn local_admins(conn: &WMIConnection) -> Vec<String> {
    #[derive(Deserialize)]
    #[serde(rename = "Win32_Group", rename_all = "PascalCase")]
    struct Group {
        name: String,
        domain: String,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "PascalCase")]
    struct Account {
        domain: Option<String>,
        name: Option<String>,
    }
    let Ok(groups) = conn.raw_query::<Group>(
        "SELECT Name, Domain FROM Win32_Group WHERE LocalAccount = TRUE AND SID = 'S-1-5-32-544'",
    ) else {
        return Vec::new();
    };
    let Some(group) = groups.first() else {
        return Vec::new();
    };
    let query = format!(
        "ASSOCIATORS OF {{Win32_Group.Domain='{}',Name='{}'}} WHERE AssocClass = Win32_GroupUser Role = GroupComponent",
        group.domain.replace('\'', ""),
        group.name.replace('\'', "")
    );
    let mut out: Vec<String> = conn
        .raw_query::<Account>(query)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|a| Some(format!("{}\\{}", a.domain?, a.name?)))
        .collect();
    out.sort();
    out.truncate(256);
    out
}

/// The platform serial and UUID, for device facts.
pub fn platform() -> (Option<String>, Option<String>) {
    let Ok(conn) = WMIConnection::new() else {
        return (None, None);
    };
    let serial = conn
        .query::<Bios>()
        .ok()
        .and_then(|b| b.into_iter().next())
        .and_then(|b| clean(b.serial_number));
    let uuid = conn
        .query::<ComputerSystemProduct>()
        .ok()
        .and_then(|p| p.into_iter().next())
        .and_then(|p| clean(p.uuid));
    (serial, uuid)
}

/// The device's inventory from WMI and the registry.
#[allow(clippy::too_many_lines)] // one block per part of the inventory, in order
pub fn collect(hostname: &str) -> Inventory {
    let Ok(conn) = WMIConnection::new() else {
        return super::basic(hostname);
    };
    let os = conn
        .query::<OperatingSystem>()
        .ok()
        .and_then(|v| v.into_iter().next());
    let cs = conn
        .query::<ComputerSystem>()
        .ok()
        .and_then(|v| v.into_iter().next());
    let cpu = conn
        .query::<Processor>()
        .ok()
        .and_then(|v| v.into_iter().next());
    let (serial, _) = platform();
    let encrypted = bitlocker();
    let disks = conn
        .query::<LogicalDisk>()
        .unwrap_or_default()
        .into_iter()
        // 3: local fixed disks.
        .filter(|d| d.drive_type == Some(3))
        .filter_map(|d| {
            Some(Disk {
                encrypted: encrypted.get(&d.device_id.to_uppercase()).copied(),
                mount: d.device_id,
                filesystem: clean(d.file_system),
                size_bytes: d.size?,
                free_bytes: d.free_space.unwrap_or(0),
            })
        })
        .take(64)
        .collect();
    let network = conn
        .query::<AdapterConfig>()
        .unwrap_or_default()
        .into_iter()
        .filter(|a| a.ip_enabled == Some(true))
        .map(|a| Interface {
            name: clean(a.description).unwrap_or_else(|| "adapter".into()),
            mac: clean(a.mac_address).map(|m| m.to_lowercase()),
            addresses: a
                .ip_address
                .unwrap_or_default()
                .into_iter()
                .take(32)
                .collect(),
        })
        .take(64)
        .collect();
    let now = time::OffsetDateTime::now_utc();
    let uptime = os
        .as_ref()
        .and_then(|o| o.last_boot_up_time.as_ref())
        // WMIDateTime wraps a chrono time: compare Unix seconds.
        .and_then(|boot| u64::try_from(now.unix_timestamp() - boot.0.timestamp()).ok());
    // ProductType 1 is a workstation; 2 (domain controller) and 3 servers.
    let role = match os.as_ref().and_then(|o| o.product_type) {
        Some(2 | 3) => "server",
        _ => "workstation",
    };
    let (name, version) = os.as_ref().map_or_else(
        || ("Windows".to_owned(), None),
        |o| {
            (
                clean(o.caption.clone()).unwrap_or_else(|| "Windows".into()),
                clean(o.version.clone()),
            )
        },
    );
    Inventory {
        version: VERSION,
        role: role.into(),
        hostname: hostname.to_owned(),
        os: Os {
            family: "windows".into(),
            name,
            version,
            kernel: os.and_then(|o| clean(o.build_number)),
            arch: std::env::consts::ARCH.into(),
        },
        hardware: Hardware {
            manufacturer: cs.as_ref().and_then(|c| clean(c.manufacturer.clone())),
            model: cs.as_ref().and_then(|c| clean(c.model.clone())),
            serial,
            cpu: cpu.and_then(|c| clean(c.name)),
            cpu_cores: std::thread::available_parallelism()
                .ok()
                .and_then(|n| u32::try_from(n.get()).ok()),
            memory_bytes: cs.as_ref().and_then(|c| c.total_physical_memory),
            virtual_machine: cs.as_ref().and_then(|c| c.hypervisor_present),
        },
        disks,
        network,
        software: software(),
        local_admins: local_admins(&conn),
        uptime_seconds: uptime,
        pending_reboot: Some(
            winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
                .open_subkey(
                    r"SOFTWARE\Microsoft\Windows\CurrentVersion\WindowsUpdate\Auto Update\RebootRequired",
                )
                .is_ok(),
        ),
        last_user: cs.and_then(|c| clean(c.user_name)),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn this_pc_s_inventory_passes_the_gateway_s_checks() {
        let inv = super::collect("test-pc");
        inv.check().expect("the collected inventory is valid");
        assert_eq!(inv.os.family, "windows");
        assert!(inv.hardware.memory_bytes.unwrap_or(0) > 0);
        assert!(!inv.software.is_empty() || inv.disks.len() >= 1);
    }
}
