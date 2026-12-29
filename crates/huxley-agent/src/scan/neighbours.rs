//! What the device already knows about its networks (ADR-158): its own
//! addresses and the subnets they're on, and its ARP and NDP neighbour
//! tables.
//!
//! - **Linux:** netlink (`RTM_GETADDR`, `RTM_GETNEIGH`), read by hand over
//!   a plain socket; `/proc/net/arp` if netlink fails.
//! - **macOS:** `ifconfig`, `arp -an` and `ndp -an`, parsed.
//! - **Windows:** IP Helper's `GetUnicastIpAddressTable` and
//!   `GetIpNetTable2`, through `huxley-agent-netwin` (sc-379).
//!
//! The parsers take text or bytes and are tested on every platform.

use std::net::IpAddr;

use ipnet::IpNet;

/// A neighbour-table entry: an address and the MAC it resolved to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Neighbour {
    pub ip: IpAddr,
    /// Lower case, colon-separated, two digits each.
    pub mac: String,
}

/// One of the device's own addresses, and the subnet it's on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Own {
    pub ip: IpAddr,
    pub net: IpNet,
}

/// Every own address and neighbour, best effort: what can't be read is
/// left out, with why.
#[derive(Debug, Clone, Default)]
pub struct Tables {
    pub own: Vec<Own>,
    pub neighbours: Vec<Neighbour>,
    pub notes: Vec<String>,
}

impl Tables {
    pub fn own_ips(&self) -> Vec<IpAddr> {
        self.own.iter().map(|o| o.ip).collect()
    }

    pub fn attached(&self) -> Vec<IpNet> {
        self.own.iter().map(|o| o.net).collect()
    }
}

/// A MAC spelled `0:1a:2b:3c:4d:5e` or `00-1A-2B-3C-4D-5E`, normalised;
/// `None` for anything else, and for all-zero, broadcast and multicast
/// addresses (never a device's own).
pub fn mac(text: &str) -> Option<String> {
    let parts: Vec<&str> = text.trim().split([':', '-']).collect();
    if parts.len() != 6 {
        return None;
    }
    let mut bytes = [0u8; 6];
    for (b, p) in bytes.iter_mut().zip(&parts) {
        if p.is_empty() || p.len() > 2 {
            return None;
        }
        *b = u8::from_str_radix(p, 16).ok()?;
    }
    from_bytes(&bytes)
}

fn from_bytes(bytes: &[u8]) -> Option<String> {
    if bytes.len() != 6 || bytes.iter().all(|b| *b == 0) || bytes[0] & 1 == 1 {
        return None;
    }
    Some(
        bytes
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join(":"),
    )
}

/// An address, without a `%zone` suffix.
fn ip(text: &str) -> Option<IpAddr> {
    text.split('%').next()?.parse().ok()
}

/// `/proc/net/arp`: `IP address  HW type  Flags  HW address  Mask  Device`.
/// Flags `0x0` is an incomplete entry.
pub fn parse_proc_arp(text: &str) -> Vec<Neighbour> {
    text.lines()
        .skip(1)
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() < 4 || f[2] == "0x0" {
                return None;
            }
            Some(Neighbour {
                ip: ip(f[0])?,
                mac: mac(f[3])?,
            })
        })
        .collect()
}

/// macOS `arp -an`: `? (192.168.1.1) at 0:11:22:33:44:55 on en0 ifscope
/// [ethernet]`, or `(incomplete)` where the MAC goes.
pub fn parse_arp_an(text: &str) -> Vec<Neighbour> {
    text.lines()
        .filter_map(|line| {
            let open = line.find('(')?;
            let close = line[open..].find(')')? + open;
            let address = ip(&line[open + 1..close])?;
            let rest = line[close + 1..].trim_start().strip_prefix("at ")?;
            let hw = rest.split_whitespace().next()?;
            Some(Neighbour {
                ip: address,
                mac: mac(hw)?,
            })
        })
        .collect()
}

/// macOS `ndp -an`: a header, then `fe80::1%en0  0:11:22:33:44:55  en0
/// 23h59m58s S R`.
pub fn parse_ndp_an(text: &str) -> Vec<Neighbour> {
    text.lines()
        .filter(|l| !l.starts_with("Neighbor"))
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            let address = ip(f.next()?)?;
            let hw = f.next()?;
            Some(Neighbour {
                ip: address,
                mac: mac(hw)?,
            })
        })
        .collect()
}

/// macOS `ifconfig`: `inet 192.168.1.10 netmask 0xffffff00 …` and `inet6
/// fe80::1%en0 prefixlen 64 …` lines. Loopback is left out.
pub fn parse_ifconfig(text: &str) -> Vec<Own> {
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            match f.as_slice() {
                ["inet", address, "netmask", mask, ..] => {
                    let address = ip(address)?;
                    let mask = u32::from_str_radix(mask.trim_start_matches("0x"), 16).ok()?;
                    own(address, u8::try_from(mask.count_ones()).ok()?)
                }
                ["inet6", address, "prefixlen", len, ..] => own(ip(address)?, len.parse().ok()?),
                _ => None,
            }
        })
        .collect()
}

fn own(address: IpAddr, prefix: u8) -> Option<Own> {
    if address.is_loopback() {
        return None;
    }
    Some(Own {
        ip: address,
        net: IpNet::new(address, prefix).ok()?.trunc(),
    })
}

/// IP Helper's neighbour rows that resolved: probe, delay, stale,
/// reachable and permanent (not unreachable or incomplete).
pub fn from_ip_helper_neighbours(rows: &[huxley_agent_netwin::Neighbour]) -> Vec<Neighbour> {
    rows.iter()
        .filter(|r| r.state >= 2)
        .filter_map(|r| {
            Some(Neighbour {
                ip: r.ip,
                mac: from_bytes(&r.mac)?,
            })
        })
        .collect()
}

pub fn from_ip_helper_addresses(rows: &[huxley_agent_netwin::Address]) -> Vec<Own> {
    rows.iter().filter_map(|r| own(r.ip, r.prefix)).collect()
}

/// Netlink, by hand: just enough of `rtnetlink(7)` to dump addresses and
/// neighbours. Native byte order, as the kernel sends it.
pub mod netlink {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use super::{Neighbour, Own, from_bytes, own};

    pub const RTM_NEWADDR: u16 = 20;
    pub const RTM_GETADDR: u16 = 22;
    pub const RTM_NEWNEIGH: u16 = 28;
    pub const RTM_GETNEIGH: u16 = 30;
    const NLMSG_ERROR: u16 = 2;
    const NLMSG_DONE: u16 = 3;
    const NLM_F_REQUEST: u16 = 1;
    const NLM_F_DUMP: u16 = 0x300;
    const HEADER: usize = 16;
    const IFA_ADDRESS: u16 = 1;
    const IFA_LOCAL: u16 = 2;
    const NDA_DST: u16 = 1;
    const NDA_LLADDR: u16 = 2;
    /// Incomplete and failed entries have no usable MAC; no-ARP ones
    /// (multicast, point-to-point) aren't devices.
    const NUD_UNUSABLE: u16 = 0x01 | 0x20 | 0x40;
    /// Host-scope addresses (loopback).
    const RT_SCOPE_HOST: u8 = 254;

    /// A dump request for `kind` (`RTM_GETADDR` or `RTM_GETNEIGH`), all
    /// families.
    pub fn request(kind: u16, seq: u32) -> Vec<u8> {
        // ifaddrmsg is 8 bytes, ndmsg 12; zeroed means every family and
        // interface.
        let body = if kind == RTM_GETNEIGH { 12 } else { 8 };
        let len = u32::try_from(HEADER + body).unwrap_or(0);
        let mut out = Vec::with_capacity(HEADER + body);
        out.extend_from_slice(&len.to_ne_bytes());
        out.extend_from_slice(&kind.to_ne_bytes());
        out.extend_from_slice(&(NLM_F_REQUEST | NLM_F_DUMP).to_ne_bytes());
        out.extend_from_slice(&seq.to_ne_bytes());
        out.extend_from_slice(&0u32.to_ne_bytes());
        out.resize(HEADER + body, 0);
        out
    }

    fn u16_at(b: &[u8], at: usize) -> Option<u16> {
        Some(u16::from_ne_bytes(b.get(at..at + 2)?.try_into().ok()?))
    }

    fn u32_at(b: &[u8], at: usize) -> Option<u32> {
        Some(u32::from_ne_bytes(b.get(at..at + 4)?.try_into().ok()?))
    }

    const fn align(n: usize) -> usize {
        (n + 3) & !3
    }

    /// One message: its type and body.
    fn messages(buf: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
        let mut at = 0;
        std::iter::from_fn(move || {
            let len = usize::try_from(u32_at(buf, at)?).ok()?;
            if len < HEADER || at + len > buf.len() {
                return None;
            }
            let kind = u16_at(buf, at + 4)?;
            let body = &buf[at + HEADER..at + len];
            at += align(len);
            Some((kind, body))
        })
    }

    /// Attributes after a fixed header of `skip` bytes.
    fn attributes(body: &[u8], skip: usize) -> impl Iterator<Item = (u16, &[u8])> {
        let mut at = skip;
        std::iter::from_fn(move || {
            let len = usize::from(u16_at(body, at)?);
            if len < 4 || at + len > body.len() {
                return None;
            }
            let kind = u16_at(body, at + 2)? & 0x3fff;
            let data = &body[at + 4..at + len];
            at += align(len);
            Some((kind, data))
        })
    }

    fn address(family: u8, data: &[u8]) -> Option<IpAddr> {
        match (family, data.len()) {
            (2, 4) => Some(IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(data).ok()?))),
            (10, 16) => Some(IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(data).ok()?))),
            _ => None,
        }
    }

    /// What a dump said, and whether it's complete (`NLMSG_DONE` seen) or
    /// failed (`NLMSG_ERROR`, with the error number).
    #[derive(Debug, Default, PartialEq, Eq)]
    pub struct Parsed {
        pub own: Vec<Own>,
        pub neighbours: Vec<Neighbour>,
        pub done: bool,
        pub error: Option<i32>,
    }

    /// Parses one buffer of a dump's answer into `out`.
    pub fn parse(buf: &[u8], out: &mut Parsed) {
        for (kind, body) in messages(buf) {
            match kind {
                NLMSG_DONE => out.done = true,
                NLMSG_ERROR => {
                    let code = body
                        .get(..4)
                        .and_then(|b| b.try_into().ok())
                        .map_or(-1, i32::from_ne_bytes);
                    if code != 0 {
                        out.error = Some(-code);
                    }
                    out.done = true;
                }
                RTM_NEWADDR => {
                    let (Some(&family), Some(&prefix), Some(&scope)) =
                        (body.first(), body.get(1), body.get(3))
                    else {
                        continue;
                    };
                    if scope == RT_SCOPE_HOST {
                        continue;
                    }
                    let mut local = None;
                    let mut addr = None;
                    for (a, data) in attributes(body, 8) {
                        match a {
                            IFA_LOCAL => local = address(family, data),
                            IFA_ADDRESS => addr = address(family, data),
                            _ => {}
                        }
                    }
                    if let Some(o) = local.or(addr).and_then(|ip| own(ip, prefix)) {
                        out.own.push(o);
                    }
                }
                RTM_NEWNEIGH => {
                    let (Some(&family), Some(state)) = (body.first(), u16_at(body, 8)) else {
                        continue;
                    };
                    if state & NUD_UNUSABLE != 0 {
                        continue;
                    }
                    let mut dst = None;
                    let mut mac = None;
                    for (a, data) in attributes(body, 12) {
                        match a {
                            NDA_DST => dst = address(family, data),
                            NDA_LLADDR => mac = from_bytes(data),
                            _ => {}
                        }
                    }
                    if let (Some(ip), Some(mac)) = (dst, mac) {
                        out.neighbours.push(Neighbour { ip, mac });
                    }
                }
                _ => {}
            }
        }
    }

    /// Dumps `kind` from the kernel. Blocking, with a timeout.
    #[cfg(target_os = "linux")]
    pub fn dump(kind: u16) -> std::io::Result<Parsed> {
        use std::io::{Read as _, Write as _};

        use socket2::{Domain, Protocol, Socket, Type};
        let mut socket = Socket::new(
            Domain::from(libc::AF_NETLINK),
            Type::RAW,
            Some(Protocol::from(libc::NETLINK_ROUTE)),
        )?;
        socket.set_read_timeout(Some(std::time::Duration::from_secs(3)))?;
        // An unbound netlink socket sends to the kernel and is bound to a
        // port of its own on the way.
        socket.write_all(&request(kind, 1))?;
        let mut out = Parsed::default();
        let mut buf = vec![0u8; 64 * 1024];
        // At most this much of a table: a scan can't need more.
        for _ in 0..256 {
            let n = socket.read(&mut buf)?;
            if n == 0 {
                break;
            }
            parse(&buf[..n], &mut out);
            if out.done {
                break;
            }
        }
        if let Some(errno) = out.error {
            return Err(std::io::Error::from_raw_os_error(errno));
        }
        Ok(out)
    }
}

/// Reads the device's tables now (blocking: run it off the async threads).
#[cfg(target_os = "linux")]
pub fn read() -> Tables {
    let mut t = Tables::default();
    match netlink::dump(netlink::RTM_GETADDR) {
        Ok(p) => t.own = p.own,
        Err(e) => t
            .notes
            .push(format!("couldn't read this device's addresses: {e}")),
    }
    match netlink::dump(netlink::RTM_GETNEIGH) {
        Ok(p) => t.neighbours = p.neighbours,
        Err(e) => match std::fs::read_to_string("/proc/net/arp") {
            Ok(text) => t.neighbours = parse_proc_arp(&text),
            Err(e2) => t.notes.push(format!(
                "couldn't read the neighbour table: {e}; /proc/net/arp: {e2}"
            )),
        },
    }
    t
}

#[cfg(target_os = "macos")]
pub fn read() -> Tables {
    let run = |program: &str, args: &[&str]| {
        std::process::Command::new(program)
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    let mut t = Tables::default();
    match run("/sbin/ifconfig", &[]) {
        Some(text) => t.own = parse_ifconfig(&text),
        None => t.notes.push("couldn't run ifconfig".into()),
    }
    match run("/usr/sbin/arp", &["-an"]) {
        Some(text) => t.neighbours = parse_arp_an(&text),
        None => t.notes.push("couldn't run arp -an".into()),
    }
    match run("/usr/sbin/ndp", &["-an"]) {
        Some(text) => t.neighbours.extend(parse_ndp_an(&text)),
        None => t.notes.push("couldn't run ndp -an".into()),
    }
    t
}

#[cfg(windows)]
pub fn read() -> Tables {
    let mut t = Tables::default();
    match huxley_agent_netwin::addresses() {
        Ok(rows) => t.own = from_ip_helper_addresses(&rows),
        Err(e) => t
            .notes
            .push(format!("couldn't read this device's addresses: {e}")),
    }
    match huxley_agent_netwin::neighbours() {
        Ok(rows) => t.neighbours = from_ip_helper_neighbours(&rows),
        Err(e) => t
            .notes
            .push(format!("couldn't read the neighbour table: {e}")),
    }
    t
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn read() -> Tables {
    Tables {
        notes: vec!["neighbour tables aren't read on this platform".into()],
        ..Tables::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macs_are_normalised_and_odd_ones_dropped() {
        assert_eq!(mac("0:1a:2B:3:44:55").as_deref(), Some("00:1a:2b:03:44:55"));
        assert_eq!(
            mac("00-1A-2B-3C-4D-5E").as_deref(),
            Some("00:1a:2b:3c:4d:5e")
        );
        for bad in [
            "00:00:00:00:00:00",
            "ff:ff:ff:ff:ff:ff",
            "01:00:5e:00:00:fb",
            "00:1a:2b:3c:4d",
            "00:1a:2b:3c:4d:5e:6f",
            "001a.2b3c.4d5e",
            "(incomplete)",
            "00:1a:2b:3c:4d:5g",
            "000:1a:2b:3c:4d:5e",
        ] {
            assert_eq!(mac(bad), None, "{bad}");
        }
    }

    #[test]
    fn proc_net_arp() {
        let text = include_str!("fixtures/proc-net-arp.txt");
        assert_eq!(
            parse_proc_arp(text),
            [
                Neighbour {
                    ip: "192.168.10.1".parse().unwrap(),
                    mac: "00:11:22:33:44:55".into()
                },
                Neighbour {
                    ip: "192.168.10.23".parse().unwrap(),
                    mac: "a4:5e:60:c1:02:9f".into()
                },
            ]
        );
    }

    #[test]
    fn macos_arp_ndp_and_ifconfig() {
        let arp = parse_arp_an(include_str!("fixtures/arp-an.txt"));
        assert_eq!(
            arp.iter().map(|n| n.ip.to_string()).collect::<Vec<_>>(),
            ["192.168.10.1", "192.168.10.40"]
        );
        assert_eq!(arp[0].mac, "00:11:22:33:44:55");
        let ndp = parse_ndp_an(include_str!("fixtures/ndp-an.txt"));
        assert_eq!(
            ndp.iter().map(|n| n.ip.to_string()).collect::<Vec<_>>(),
            ["fe80::1", "fd00:10::40"]
        );
        let own = parse_ifconfig(include_str!("fixtures/ifconfig.txt"));
        assert_eq!(
            own.iter()
                .map(|o| format!("{} {}", o.ip, o.net))
                .collect::<Vec<_>>(),
            [
                "fe80::1c2b:3a4d:5e6f:7081 fe80::/64",
                "192.168.10.5 192.168.10.0/24",
                "fd00:10::5 fd00:10::/64",
            ],
            "loopback is left out"
        );
    }

    #[test]
    fn windows_ip_helper_rows() {
        use huxley_agent_netwin::{Address, Neighbour as Row};
        let row = |ip: &str, mac: &[u8], state| Row {
            ip: ip.parse().unwrap(),
            mac: mac.to_vec(),
            state,
        };
        let rows = [
            row("192.168.10.1", &[0, 0x11, 0x22, 0x33, 0x44, 0x55], 5),
            // Incomplete, unresolved, broadcast and multicast: left out.
            row("192.168.10.2", &[0, 0x11, 0x22, 0x33, 0x44, 0x56], 1),
            row("192.168.10.3", &[], 4),
            row("192.168.10.255", &[0xff; 6], 6),
            row("224.0.0.251", &[1, 0, 0x5e, 0, 0, 0xfb], 6),
            row("fe80::1", &[0, 0x11, 0x22, 0x33, 0x44, 0x57], 4),
        ];
        assert_eq!(
            from_ip_helper_neighbours(&rows),
            [
                Neighbour {
                    ip: "192.168.10.1".parse().unwrap(),
                    mac: "00:11:22:33:44:55".into()
                },
                Neighbour {
                    ip: "fe80::1".parse().unwrap(),
                    mac: "00:11:22:33:44:57".into()
                },
            ]
        );
        let address = |ip: &str, prefix| Address {
            ip: ip.parse().unwrap(),
            prefix,
        };
        assert_eq!(
            from_ip_helper_addresses(&[
                address("192.168.10.20", 24),
                address("127.0.0.1", 8),
                address("fe80::1234", 64),
            ])
            .iter()
            .map(|o| o.net.to_string())
            .collect::<Vec<_>>(),
            ["192.168.10.0/24", "fe80::/64"]
        );
    }

    /// `RTM_GETNEIGH` and `RTM_GETADDR` dumps laid out as the kernel sends
    /// them (little endian), as hex.
    #[test]
    fn netlink_dumps() {
        let bytes = |name: &str| {
            let hex: String = name.split_whitespace().collect();
            (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect::<Vec<u8>>()
        };
        let mut parsed = netlink::Parsed::default();
        netlink::parse(
            &bytes(include_str!("fixtures/rtm-newneigh.hex")),
            &mut parsed,
        );
        assert_eq!(
            parsed.neighbours,
            [Neighbour {
                ip: "192.168.10.1".parse().unwrap(),
                mac: "00:11:22:33:44:55".into()
            }],
            "the incomplete entry and the multicast one are left out"
        );
        assert!(parsed.done);
        let mut parsed = netlink::Parsed::default();
        netlink::parse(
            &bytes(include_str!("fixtures/rtm-newaddr.hex")),
            &mut parsed,
        );
        assert_eq!(
            parsed
                .own
                .iter()
                .map(|o| format!("{} {}", o.ip, o.net))
                .collect::<Vec<_>>(),
            ["192.168.10.5 192.168.10.0/24"],
            "loopback is left out"
        );
        // Truncated and garbage input parse to nothing, without panicking.
        let full = bytes(include_str!("fixtures/rtm-newneigh.hex"));
        for cut in 0..full.len() {
            let mut p = netlink::Parsed::default();
            netlink::parse(&full[..cut], &mut p);
        }
        let mut p = netlink::Parsed::default();
        netlink::parse(&[0xff; 64], &mut p);
        assert_eq!(p, netlink::Parsed::default());
    }

    /// The dump request is what the kernel expects.
    #[test]
    fn netlink_requests() {
        let r = netlink::request(netlink::RTM_GETNEIGH, 7);
        assert_eq!(r.len(), 28);
        assert_eq!(u32::from_ne_bytes(r[..4].try_into().unwrap()), 28);
        assert_eq!(u16::from_ne_bytes(r[4..6].try_into().unwrap()), 30);
        assert_eq!(u16::from_ne_bytes(r[6..8].try_into().unwrap()), 0x301);
        assert_eq!(netlink::request(netlink::RTM_GETADDR, 7).len(), 24);
    }

    /// On Linux and Windows, the real tables read (whatever they hold
    /// here).
    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn this_devices_tables_read() {
        let t = read();
        assert!(t.notes.is_empty(), "{:?}", t.notes);
    }
}
