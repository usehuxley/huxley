//! Collecting the device's inventory (§6.10.4.7), in the core. One module
//! per platform; each only reads (files, or local system tools by absolute
//! path), and none runs anything on the server's behalf.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
/// Parsers for macOS tools' output: pure, so they're tested everywhere.
pub mod macos_parse;
#[cfg(windows)]
mod windows;

/// The device's inventory now.
#[cfg(target_os = "linux")]
pub fn collect(hostname: &str) -> huxley_agent_proto::inventory::Inventory {
    linux::collect(hostname)
}

#[cfg(target_os = "macos")]
pub(crate) use macos::{os_name as macos_os_name, platform as macos_platform};

/// The device's inventory now.
#[cfg(target_os = "macos")]
pub fn collect(hostname: &str) -> huxley_agent_proto::inventory::Inventory {
    macos::collect(hostname)
}

#[cfg(windows)]
pub(crate) use windows::platform as windows_platform;

/// The device's inventory now.
#[cfg(windows)]
pub fn collect(hostname: &str) -> huxley_agent_proto::inventory::Inventory {
    windows::collect(hostname)
}

/// The device's inventory now: only the basics until this platform's
/// collector lands.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn collect(hostname: &str) -> huxley_agent_proto::inventory::Inventory {
    basic(hostname)
}

/// The basics, when nothing better can be collected.
#[allow(dead_code)]
pub(crate) fn basic(hostname: &str) -> huxley_agent_proto::inventory::Inventory {
    use huxley_agent_proto::inventory::{Inventory, Os, VERSION};
    Inventory {
        version: VERSION,
        role: "workstation".into(),
        hostname: hostname.to_owned(),
        os: Os {
            family: if cfg!(windows) { "windows" } else { "linux" }.into(),
            name: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            ..Os::default()
        },
        ..Inventory::default()
    }
}
