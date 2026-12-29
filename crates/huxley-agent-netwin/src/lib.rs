//! The network scanner's Windows system calls (ADR-158, sc-379).
//!
//! Like `huxley-agent-tpm-win`, `huxley-agent-gss` and `huxley-agent-macos`,
//! this crate holds `unsafe` code: a few IP Helper and Winsock calls, each
//! in its own block with a SAFETY comment. It does three things for the
//! scan process, which runs unprivileged as `NT SERVICE\HuxleyAgentScan`:
//!
//! - **ICMP echo** ([`ping`]) through `IcmpSendEcho2` and `Icmp6SendEcho2`,
//!   which need no privilege (a raw socket would need an administrator).
//! - **The neighbour and address tables** ([`neighbours`], [`addresses`])
//!   through `GetIpNetTable2` and `GetUnicastIpAddressTable`, quicker than
//!   WMI and with no COM.
//! - **Refused connects that fail at once** ([`fail_fast_on_refusal`]):
//!   Windows retries a refused TCP connect for about two seconds, longer
//!   than the scanner waits, so closed ports would look silent.
//!
//! Choosing what to probe, normalising MACs and filtering entries stay in
//! `huxley-agent`, in safe code. Elsewhere the crate is just the types and
//! the address parser, which is tested on every platform.

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::{addresses, fail_fast_on_refusal, icmp_available, neighbours, ping};

/// A failed call: what was being done, and its Win32 error code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub doing: &'static str,
    pub code: u32,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} failed (error {})", self.doing, self.code)
    }
}

impl std::error::Error for Error {}

/// A row of the neighbour table (ARP and NDP).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Neighbour {
    pub ip: IpAddr,
    /// The link-layer address, as long as the row says (six bytes for
    /// Ethernet; none for an unresolved entry).
    pub mac: Vec<u8>,
    /// `NL_NEIGHBOR_STATE`: 0 unreachable, 1 incomplete, 2 probe, 3 delay,
    /// 4 stale, 5 reachable, 6 permanent.
    pub state: i32,
}

/// One of the device's own unicast addresses, with its on-link prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Address {
    pub ip: IpAddr,
    pub prefix: u8,
}

/// `AF_INET` and `AF_INET6` as Winsock numbers them.
const AF_INET: u16 = 2;
const AF_INET6: u16 = 23;

/// The address in a `SOCKADDR_INET` (28 bytes: a native-endian family,
/// then `SOCKADDR_IN` or `SOCKADDR_IN6`). `None` for other families and
/// short input.
pub fn sockaddr_inet(bytes: &[u8]) -> Option<IpAddr> {
    let family = u16::from_ne_bytes([*bytes.first()?, *bytes.get(1)?]);
    match family {
        AF_INET => {
            let a: [u8; 4] = bytes.get(4..8)?.try_into().ok()?;
            Some(IpAddr::V4(Ipv4Addr::from(a)))
        }
        AF_INET6 => {
            let a: [u8; 16] = bytes.get(8..24)?.try_into().ok()?;
            Some(IpAddr::V6(Ipv6Addr::from(a)))
        }
        _ => None,
    }
}

/// The tag in every echo's payload (the same as the other platforms').
pub const TAG: &[u8; 8] = b"huxleyD3";

#[cfg(test)]
mod tests {
    use super::*;

    fn sockaddr(family: u16, at: usize, addr: &[u8]) -> Vec<u8> {
        let mut b = vec![0u8; 28];
        b[..2].copy_from_slice(&family.to_ne_bytes());
        b[at..at + addr.len()].copy_from_slice(addr);
        b
    }

    #[test]
    fn sockaddr_inet_reads_both_families() {
        assert_eq!(
            sockaddr_inet(&sockaddr(AF_INET, 4, &[192, 168, 10, 1])),
            Some("192.168.10.1".parse().unwrap())
        );
        let v6: Ipv6Addr = "fe80::1:2".parse().unwrap();
        assert_eq!(
            sockaddr_inet(&sockaddr(AF_INET6, 8, &v6.octets())),
            Some(IpAddr::V6(v6))
        );
        assert_eq!(sockaddr_inet(&sockaddr(0, 4, &[1, 2, 3, 4])), None);
        assert_eq!(sockaddr_inet(&sockaddr(AF_INET6, 8, &[1])[..12]), None);
        assert_eq!(sockaddr_inet(&[]), None);
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn tables_read() {
        let own = addresses().unwrap();
        assert!(!own.is_empty(), "no addresses at all");
        assert!(own.iter().any(|a| a.ip.is_loopback()), "{own:?}");
        // The neighbour table may be empty on a fresh runner, but reads.
        neighbours().unwrap();
    }

    #[test]
    fn loopback_answers_pings() {
        icmp_available(false).unwrap();
        let ms = ping("127.0.0.1".parse().unwrap(), Duration::from_secs(2)).unwrap();
        assert!(ms.is_some(), "no echo reply from 127.0.0.1");
        if icmp_available(true).is_ok() {
            let ms = ping("::1".parse().unwrap(), Duration::from_secs(2)).unwrap();
            assert!(ms.is_some(), "no echo reply from ::1");
        }
        // TEST-NET-1 (RFC 5737): nobody answers.
        let none = ping("192.0.2.1".parse().unwrap(), Duration::from_millis(300)).unwrap();
        assert_eq!(none, None);
    }

    /// The ioctl takes on a TCP socket. (That a refused connect then fails
    /// at once is tested in `huxley-agent`'s probes.)
    #[test]
    fn fail_fast_takes() {
        use std::os::windows::io::AsSocket as _;
        let socket =
            socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
        fail_fast_on_refusal(socket.as_socket()).unwrap();
    }
}
