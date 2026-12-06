//! macOS inventory (§6.10.4.7), collected in the core from the system's own
//! tools, run by absolute path with no shell. Some facts need privacy
//! permissions an MDM profile can pre-grant (§6.10.4.1); without them the
//! agent reports less.

use std::process::Command;

use huxley_agent_proto::inventory::{Hardware, Inventory, Os, VERSION};

use super::macos_parse;

/// Runs a tool and returns its output, or nothing if it fails.
fn run(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn sysctl(name: &str) -> Option<String> {
    run("/usr/sbin/sysctl", &["-n", name])
}

/// The platform serial number and UUID.
pub fn platform() -> (Option<String>, Option<String>) {
    run("/usr/sbin/ioreg", &["-rd1", "-c", "IOPlatformExpertDevice"])
        .map(|t| macos_parse::ioreg_platform(&t))
        .unwrap_or_default()
}

/// e.g. "macOS 15.1".
pub fn os_name() -> (String, Option<String>) {
    let name = run("/usr/bin/sw_vers", &["-productName"]).unwrap_or_else(|| "macOS".into());
    let version = run("/usr/bin/sw_vers", &["-productVersion"]);
    let full = version
        .as_ref()
        .map_or(name.clone(), |v| format!("{name} {v}"));
    (full, version)
}

pub fn collect(hostname: &str) -> Inventory {
    let (name, version) = os_name();
    let (serial, _) = platform();
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let uptime = sysctl("kern.boottime")
        .and_then(|t| macos_parse::boottime_secs(&t))
        .and_then(|boot| u64::try_from(now - boot).ok());
    let mut disks = run("/bin/df", &["-k", "-P", "-l"])
        .map(|t| macos_parse::df(&t))
        .unwrap_or_default();
    // FileVault covers the system volume.
    let filevault = run("/usr/bin/fdesetup", &["isactive"]).map(|t| t == "true");
    for d in &mut disks {
        if d.mount == "/" || d.mount == "/System/Volumes/Data" {
            d.encrypted = filevault;
        }
    }
    Inventory {
        version: VERSION,
        role: "workstation".into(),
        hostname: hostname.to_owned(),
        os: Os {
            family: "macos".into(),
            name,
            version,
            kernel: Some(
                rustix::system::uname()
                    .release()
                    .to_string_lossy()
                    .into_owned(),
            ),
            arch: std::env::consts::ARCH.into(),
        },
        hardware: Hardware {
            manufacturer: Some("Apple Inc.".into()),
            model: sysctl("hw.model"),
            serial,
            cpu: sysctl("machdep.cpu.brand_string"),
            cpu_cores: std::thread::available_parallelism()
                .ok()
                .and_then(|n| u32::try_from(n.get()).ok()),
            memory_bytes: sysctl("hw.memsize").and_then(|m| m.parse().ok()),
            virtual_machine: sysctl("kern.hv_vmm_present").map(|v| v == "1"),
        },
        disks,
        network: run("/sbin/ifconfig", &[])
            .map(|t| macos_parse::ifconfig(&t))
            .unwrap_or_default(),
        software: run(
            "/usr/sbin/system_profiler",
            &["SPApplicationsDataType", "-json", "-detailLevel", "mini"],
        )
        .map(|t| macos_parse::applications(&t))
        .unwrap_or_default(),
        local_admins: run(
            "/usr/bin/dscl",
            &[".", "-read", "/Groups/admin", "GroupMembership"],
        )
        .map(|t| macos_parse::admins(&t))
        .unwrap_or_default(),
        uptime_seconds: uptime,
        pending_reboot: None,
        last_user: None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn this_mac_s_inventory_passes_the_gateway_s_checks() {
        let inv = super::collect("test-mac");
        inv.check().expect("the collected inventory is valid");
        assert_eq!(inv.os.family, "macos");
        assert!(inv.hardware.memory_bytes.unwrap_or(0) > 0);
    }
}
