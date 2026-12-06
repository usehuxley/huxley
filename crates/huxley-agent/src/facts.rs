//! Device facts for enrolment and heartbeats. Collected by the core (it can
//! read root-only files such as the DMI serial). Linux first; Windows and
//! macOS facts come with their builds.

use std::collections::BTreeMap;

#[derive(Debug, Clone, Default)]
pub struct Facts {
    pub hostname: String,
    pub os: String,
    pub os_version: String,
    pub arch: String,
    pub serial: String,
    /// For clone and re-image detection (§6.10.4.4).
    pub hardware: BTreeMap<String, String>,
}

#[cfg_attr(any(target_os = "macos", windows), allow(dead_code))]
fn read_trimmed(path: &str) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty() && s.len() <= 200 && !s.chars().any(char::is_control))
}

fn hostname() -> String {
    #[cfg(unix)]
    {
        if let Ok(name) = rustix::system::uname().nodename().to_str() {
            return name.to_owned();
        }
    }
    std::env::var("COMPUTERNAME").unwrap_or_else(|_| "unknown".into())
}

/// `PRETTY_NAME` from os-release.
#[cfg_attr(any(target_os = "macos", windows), allow(dead_code))]
fn os_release() -> Option<String> {
    let text = std::fs::read_to_string("/etc/os-release")
        .or_else(|_| std::fs::read_to_string("/usr/lib/os-release"))
        .ok()?;
    text.lines().find_map(|line| {
        line.strip_prefix("PRETTY_NAME=")
            .map(|v| v.trim_matches('"').to_owned())
    })
}

#[cfg(target_os = "macos")]
pub fn collect() -> Facts {
    let (serial, uuid) = crate::inventory::macos_platform();
    let mut hardware = BTreeMap::new();
    if let Some(uuid) = uuid {
        hardware.insert("platform_uuid".to_owned(), uuid);
    }
    Facts {
        hostname: hostname(),
        os: "macos".into(),
        os_version: crate::inventory::macos_os_name().0,
        arch: std::env::consts::ARCH.to_owned(),
        serial: serial.unwrap_or_default(),
        hardware,
    }
}

#[cfg(windows)]
pub fn collect() -> Facts {
    let (serial, uuid) = crate::inventory::windows_platform();
    let mut hardware = BTreeMap::new();
    if let Some(uuid) = uuid {
        hardware.insert("product_uuid".to_owned(), uuid);
    }
    Facts {
        hostname: hostname(),
        os: "windows".into(),
        os_version: String::new(),
        arch: std::env::consts::ARCH.to_owned(),
        serial: serial.unwrap_or_default(),
        hardware,
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn collect() -> Facts {
    let os = match std::env::consts::OS {
        "windows" => "windows",
        "macos" => "macos",
        _ => "linux",
    };
    let mut hardware = BTreeMap::new();
    for (key, path) in [
        ("product_uuid", "/sys/class/dmi/id/product_uuid"),
        ("board_serial", "/sys/class/dmi/id/board_serial"),
        ("machine_id", "/etc/machine-id"),
    ] {
        if let Some(value) = read_trimmed(path) {
            hardware.insert(key.to_owned(), value);
        }
    }
    Facts {
        hostname: hostname(),
        os: os.to_owned(),
        os_version: os_release().unwrap_or_default(),
        arch: std::env::consts::ARCH.to_owned(),
        serial: read_trimmed("/sys/class/dmi/id/product_serial").unwrap_or_default(),
        hardware,
    }
}
