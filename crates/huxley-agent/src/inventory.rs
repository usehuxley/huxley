//! Collecting the device's inventory (§6.10.4.7), in the core (it reads
//! root-only files such as the DMI serial). Linux first; Windows and macOS
//! collectors come with their builds. Everything here only reads: the
//! inventory ceiling allows no code execution, and this runs none from
//! the server. Installed RPM packages come from running `rpm -qa`
//! locally, the only command it starts.

use huxley_agent_proto::inventory::{Disk, Hardware, Interface, Inventory, Os, Software, VERSION};

fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty() && !s.chars().any(char::is_control) && s.len() <= 512)
}

fn os_release() -> (String, Option<String>) {
    let text = std::fs::read_to_string("/etc/os-release")
        .or_else(|_| std::fs::read_to_string("/usr/lib/os-release"))
        .unwrap_or_default();
    let get = |key: &str| {
        text.lines().find_map(|l| {
            l.strip_prefix(&format!("{key}="))
                .map(|v| v.trim_matches('"').to_owned())
        })
    };
    (
        get("PRETTY_NAME").unwrap_or_else(|| "Linux".into()),
        get("VERSION_ID"),
    )
}

fn cpu() -> (Option<String>, Option<u32>) {
    let text = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let model = text.lines().find_map(|l| {
        l.strip_prefix("model name")
            .and_then(|r| r.split_once(':'))
            .map(|(_, v)| v.trim().to_owned())
    });
    let cores = std::thread::available_parallelism()
        .ok()
        .and_then(|n| u32::try_from(n.get()).ok());
    (model, cores)
}

fn memory_bytes() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    text.lines().find_map(|l| {
        l.strip_prefix("MemTotal:")
            .and_then(|r| r.trim().strip_suffix("kB"))
            .and_then(|kb| kb.trim().parse::<u64>().ok())
            .map(|kb| kb * 1024)
    })
}

/// Real filesystems from /proc/mounts, with sizes from statvfs.
fn disks() -> Vec<Disk> {
    const REAL: &[&str] = &[
        "ext2", "ext3", "ext4", "xfs", "btrfs", "zfs", "vfat", "exfat", "ntfs", "ntfs3", "f2fs",
        "jfs", "reiserfs", "bcachefs",
    ];
    let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for line in mounts.lines() {
        let mut f = line.split_whitespace();
        let (Some(device), Some(mount), Some(fs)) = (f.next(), f.next(), f.next()) else {
            continue;
        };
        if !REAL.contains(&fs) || !seen.insert(device.to_owned()) {
            continue;
        }
        let Ok(stat) = rustix::fs::statvfs(mount) else {
            continue;
        };
        out.push(Disk {
            mount: mount.replace("\\040", " "),
            filesystem: Some(fs.to_owned()),
            size_bytes: stat.f_blocks.saturating_mul(stat.f_frsize),
            free_bytes: stat.f_bavail.saturating_mul(stat.f_frsize),
            encrypted: Some(is_luks(device)),
        });
        if out.len() >= 64 {
            break;
        }
    }
    out
}

/// Whether a block device is a dm-crypt mapping (LUKS), directly or under
/// LVM.
fn is_luks(device: &str) -> bool {
    let Ok(real) = std::fs::canonicalize(device) else {
        return false;
    };
    let Some(name) = real.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let dm_uuid = |dev: &str| read(&format!("/sys/class/block/{dev}/dm/uuid")).unwrap_or_default();
    if dm_uuid(name).starts_with("CRYPT-") {
        return true;
    }
    // An LVM volume on top of a dm-crypt device.
    std::fs::read_dir(format!("/sys/class/block/{name}/slaves"))
        .into_iter()
        .flatten()
        .flatten()
        .any(|slave| {
            slave
                .file_name()
                .to_str()
                .is_some_and(|s| dm_uuid(s).starts_with("CRYPT-"))
        })
}

/// Interfaces with their MAC, and addresses from /proc (IPv4 from the
/// routing trie's local entries, IPv6 from `if_inet6`).
fn network() -> Vec<Interface> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir("/sys/class/net") else {
        return out;
    };
    let v6 = std::fs::read_to_string("/proc/net/if_inet6").unwrap_or_default();
    let v4 = ipv4_by_interface();
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .filter(|n| n != "lo")
        .collect();
    names.sort();
    for name in names.into_iter().take(64) {
        let mut addresses: Vec<String> = v4.get(&name).cloned().unwrap_or_default();
        for line in v6.lines() {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() == 6 && f[5] == name && f[0].len() == 32 {
                let groups: Vec<u16> = (0..8)
                    .filter_map(|i| u16::from_str_radix(&f[0][i * 4..i * 4 + 4], 16).ok())
                    .collect();
                if let Ok(g) = <[u16; 8]>::try_from(groups) {
                    addresses.push(std::net::Ipv6Addr::from(g).to_string());
                }
            }
        }
        addresses.truncate(32);
        out.push(Interface {
            mac: read(&format!("/sys/class/net/{name}/address"))
                .filter(|m| m != "00:00:00:00:00:00"),
            name,
            addresses,
        });
    }
    out
}

/// IPv4 addresses per interface: the local host entries in
/// `/proc/net/fib_trie`, matched to interfaces by `/proc/net/route`'s subnets.
fn ipv4_by_interface() -> std::collections::HashMap<String, Vec<String>> {
    let mut out: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    let trie = std::fs::read_to_string("/proc/net/fib_trie").unwrap_or_default();
    let mut locals = Vec::new();
    let mut last: Option<std::net::Ipv4Addr> = None;
    for line in trie.lines() {
        let t = line.trim_start_matches([' ', '|', '+', '-']).trim();
        if let Ok(ip) = t.parse::<std::net::Ipv4Addr>() {
            last = Some(ip);
        } else if t.starts_with("/32 host LOCAL")
            && let Some(ip) = last.filter(|ip| !ip.is_loopback() && !locals.contains(ip))
        {
            locals.push(ip);
        }
    }
    let routes = std::fs::read_to_string("/proc/net/route").unwrap_or_default();
    for ip in locals {
        let found = routes.lines().skip(1).find_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            let hex = |s: &str| u32::from_str_radix(s, 16).ok().map(u32::from_be);
            let (dest, mask) = (hex(f.get(1)?)?, hex(f.get(7)?)?);
            (dest != 0 && u32::from(ip) & mask == dest).then(|| f[0].to_owned())
        });
        if let Some(iface) = found {
            out.entry(iface).or_default().push(ip.to_string());
        }
    }
    out
}

/// Installed packages: dpkg's status file, or `rpm -qa`.
fn software() -> Vec<Software> {
    let mut out = Vec::new();
    if let Ok(status) = std::fs::read_to_string("/var/lib/dpkg/status") {
        for block in status.split("\n\n") {
            let field = |k: &str| {
                block
                    .lines()
                    .find_map(|l| l.strip_prefix(&format!("{k}: ")).map(str::to_owned))
            };
            if field("Status").is_some_and(|s| s.ends_with(" installed"))
                && let Some(name) = field("Package")
            {
                out.push(Software {
                    name,
                    version: field("Version"),
                    publisher: None,
                });
            }
        }
    } else if let Ok(output) = std::process::Command::new("rpm")
        .args([
            "-qa",
            "--qf",
            "%{NAME}\\t%{VERSION}-%{RELEASE}\\t%{VENDOR}\\n",
        ])
        .output()
    {
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            let mut f = line.split('\t');
            if let Some(name) = f.next().filter(|n| !n.is_empty()) {
                out.push(Software {
                    name: name.to_owned(),
                    version: f.next().map(str::to_owned),
                    publisher: f.next().filter(|v| *v != "(none)").map(str::to_owned),
                });
            }
        }
    }
    out.retain(|s| !s.name.chars().any(char::is_control) && s.name.len() <= 512);
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.truncate(5000);
    out
}

/// Members of the sudo, wheel and admin groups.
fn local_admins() -> Vec<String> {
    let groups = std::fs::read_to_string("/etc/group").unwrap_or_default();
    let mut out: Vec<String> = groups
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            (f.len() == 4 && matches!(f[0], "sudo" | "wheel" | "admin")).then(|| f[3])
        })
        .flat_map(|members| members.split(','))
        .filter(|m| !m.is_empty())
        .map(str::to_owned)
        .collect();
    out.sort();
    out.dedup();
    out.truncate(256);
    out
}

/// What the firmware says about virtualisation.
fn virtual_machine() -> Option<bool> {
    let vendor = read("/sys/class/dmi/id/sys_vendor").unwrap_or_default();
    let product = read("/sys/class/dmi/id/product_name").unwrap_or_default();
    if vendor.is_empty() && product.is_empty() {
        return None;
    }
    let text = format!("{vendor} {product}").to_lowercase();
    Some(
        [
            "qemu",
            "kvm",
            "vmware",
            "virtualbox",
            "xen",
            "bochs",
            "parallels",
            "amazon ec2",
            "google compute",
            "openstack",
        ]
        .iter()
        .any(|v| text.contains(v))
            || (vendor.contains("Microsoft") && product.contains("Virtual Machine")),
    )
}

fn uptime() -> Option<u64> {
    read("/proc/uptime")?
        .split_whitespace()
        .next()?
        .split('.')
        .next()?
        .parse::<u64>()
        .ok()
}

/// A desktop session on the machine makes it a workstation.
fn role() -> &'static str {
    let graphical = ["/usr/share/xsessions", "/usr/share/wayland-sessions"]
        .iter()
        .any(|d| std::fs::read_dir(d).is_ok_and(|mut e| e.next().is_some()));
    if graphical { "workstation" } else { "server" }
}

/// The device's inventory now.
pub fn collect(hostname: &str) -> Inventory {
    let (name, version) = os_release();
    let (cpu, cpu_cores) = cpu();
    Inventory {
        version: VERSION,
        role: role().into(),
        hostname: hostname.to_owned(),
        os: Os {
            family: "linux".into(),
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
            manufacturer: read("/sys/class/dmi/id/sys_vendor"),
            model: read("/sys/class/dmi/id/product_name"),
            serial: read("/sys/class/dmi/id/product_serial"),
            cpu,
            cpu_cores,
            memory_bytes: memory_bytes(),
            virtual_machine: virtual_machine(),
        },
        disks: disks(),
        network: network(),
        software: software(),
        local_admins: local_admins(),
        uptime_seconds: uptime(),
        pending_reboot: Some(std::path::Path::new("/var/run/reboot-required").exists()),
        last_user: None,
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    #[test]
    fn this_machine_s_inventory_passes_the_gateway_s_checks() {
        let inv = super::collect("test-host");
        inv.check().expect("the collected inventory is valid");
        let bytes = serde_json::to_vec(&inv).unwrap();
        assert!(bytes.len() <= huxley_agent_proto::inventory::MAX_BYTES);
        assert_ne!(inv.os.name, "");
        assert!(inv.hardware.memory_bytes.unwrap_or(0) > 0);
        assert!(!inv.disks.is_empty(), "at least one real filesystem");
    }
}
