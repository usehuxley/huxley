//! Parsing macOS system tools' output. Pure functions over text, so they
//! run (and are tested) on every platform.

use huxley_agent_proto::inventory::{Disk, Interface, Software};

/// `ioreg -rd1 -c IOPlatformExpertDevice`: the platform serial and UUID.
pub fn ioreg_platform(text: &str) -> (Option<String>, Option<String>) {
    let value = |key: &str| {
        text.lines().find_map(|l| {
            let l = l.trim();
            l.strip_prefix(&format!("\"{key}\" = \""))
                .and_then(|rest| rest.strip_suffix('"'))
                .map(str::to_owned)
        })
    };
    (value("IOPlatformSerialNumber"), value("IOPlatformUUID"))
}

/// `sysctl -n kern.boottime`: `{ sec = 1700000000, usec = 0 } ...`.
pub fn boottime_secs(text: &str) -> Option<i64> {
    text.split("sec = ")
        .nth(1)?
        .split(',')
        .next()?
        .trim()
        .parse()
        .ok()
}

/// `df -k -P -l`: local disks (device paths under /dev), sizes in bytes.
pub fn df(text: &str) -> Vec<Disk> {
    text.lines()
        .skip(1)
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() < 6 || !f[0].starts_with("/dev/") {
                return None;
            }
            let kb = |s: &str| s.parse::<u64>().ok().map(|v| v.saturating_mul(1024));
            Some(Disk {
                mount: f[5..].join(" "),
                filesystem: None,
                size_bytes: kb(f[1])?,
                free_bytes: kb(f[3])?,
                encrypted: None,
            })
        })
        .take(64)
        .collect()
}

/// `ifconfig`: interfaces with their MAC and addresses (loopback left out).
pub fn ifconfig(text: &str) -> Vec<Interface> {
    let mut out: Vec<Interface> = Vec::new();
    for line in text.lines() {
        if !line.starts_with(['\t', ' ']) {
            let name = line.split(':').next().unwrap_or_default().to_owned();
            if !name.is_empty() {
                out.push(Interface {
                    name,
                    mac: None,
                    addresses: Vec::new(),
                });
            }
            continue;
        }
        let Some(current) = out.last_mut() else {
            continue;
        };
        let f: Vec<&str> = line.split_whitespace().collect();
        match f.as_slice() {
            ["ether", mac, ..] => current.mac = Some((*mac).to_owned()),
            ["inet" | "inet6", addr, ..] => {
                let addr = addr.split('%').next().unwrap_or(addr);
                if current.addresses.len() < 32 {
                    current.addresses.push(addr.to_owned());
                }
            }
            _ => {}
        }
    }
    out.retain(|i| !i.name.starts_with("lo"));
    out.truncate(64);
    out
}

/// `dscl . -read /Groups/admin GroupMembership`.
pub fn admins(text: &str) -> Vec<String> {
    text.lines()
        .find_map(|l| l.trim().strip_prefix("GroupMembership:"))
        .map(|members| members.split_whitespace().map(str::to_owned).collect())
        .unwrap_or_default()
}

/// `system_profiler SPApplicationsDataType -json`: apps under /Applications.
pub fn applications(json: &str) -> Vec<Software> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(json) else {
        return Vec::new();
    };
    let mut out: Vec<Software> = value["SPApplicationsDataType"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| {
            a["path"]
                .as_str()
                .is_some_and(|p| p.starts_with("/Applications/"))
        })
        .filter_map(|a| {
            Some(Software {
                name: a["_name"].as_str()?.to_owned(),
                version: a["version"].as_str().map(str::to_owned),
                publisher: a["obtained_from"]
                    .as_str()
                    .filter(|o| *o == "apple")
                    .map(|_| "Apple".to_owned()),
            })
        })
        .filter(|s| s.name.len() <= 512 && !s.name.chars().any(char::is_control))
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.dedup_by(|a, b| a.name == b.name && a.version == b.version);
    out.truncate(5000);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ioreg_and_boottime() {
        let ioreg = "+-o J314sAP  <class IOPlatformExpertDevice>\n    {\n      \"IOPlatformSerialNumber\" = \"C02XL0GHJGH5\"\n      \"IOPlatformUUID\" = \"8A1B2C3D-0000-1111-2222-333344445555\"\n    }\n";
        assert_eq!(
            ioreg_platform(ioreg),
            (
                Some("C02XL0GHJGH5".into()),
                Some("8A1B2C3D-0000-1111-2222-333344445555".into())
            )
        );
        assert_eq!(
            boottime_secs("{ sec = 1764950400, usec = 123 } Fri Dec  5 12:00:00 2025"),
            Some(1_764_950_400)
        );
        assert_eq!(boottime_secs("nonsense"), None);
    }

    #[test]
    fn parses_df_ifconfig_and_dscl() {
        let df_out = "Filesystem     1024-blocks      Used Available Capacity  Mounted on\n/dev/disk3s1s1   971350180  10651384 633114544     2%    /\ndevfs                  205       205         0   100%    /dev\n/dev/disk3s5     971350180 316571744 633114544    34%    /System/Volumes/Data\n/dev/disk5s1        102400     51200     51200    50%    /Volumes/My Disk\n";
        let disks = df(df_out);
        assert_eq!(disks.len(), 3);
        assert_eq!(disks[0].mount, "/");
        assert_eq!(disks[0].size_bytes, 971_350_180 * 1024);
        assert_eq!(disks[2].mount, "/Volumes/My Disk");

        let ifc = "lo0: flags=8049<UP,LOOPBACK,RUNNING,MULTICAST> mtu 16384\n\tinet 127.0.0.1 netmask 0xff000000\nen0: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500\n\tether a4:83:e7:12:34:56\n\tinet6 fe80::1c2b:3d4e:5f60:7a8b%en0 prefixlen 64 secured scopeid 0xe\n\tinet 192.168.1.20 netmask 0xffffff00 broadcast 192.168.1.255\n";
        let ifaces = ifconfig(ifc);
        assert_eq!(ifaces.len(), 1);
        assert_eq!(ifaces[0].name, "en0");
        assert_eq!(ifaces[0].mac.as_deref(), Some("a4:83:e7:12:34:56"));
        assert_eq!(
            ifaces[0].addresses,
            ["fe80::1c2b:3d4e:5f60:7a8b", "192.168.1.20"]
        );

        assert_eq!(
            admins("GroupMembership: root alice bob\n"),
            ["root", "alice", "bob"]
        );
        assert_eq!(admins("No such key: GroupMembership"), Vec::<String>::new());
    }

    #[test]
    fn parses_applications() {
        let json = r#"{"SPApplicationsDataType":[
            {"_name":"Safari","version":"18.1","obtained_from":"apple","path":"/Applications/Safari.app"},
            {"_name":"Slack","version":"4.41","obtained_from":"identified_developer","path":"/Applications/Slack.app"},
            {"_name":"Helper","version":"1","path":"/System/Library/CoreServices/Helper.app"}
        ]}"#;
        let apps = applications(json);
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].name, "Safari");
        assert_eq!(apps[0].publisher.as_deref(), Some("Apple"));
        assert_eq!(apps[1].publisher, None);
        assert_eq!(applications("not json"), Vec::new());
    }
}
