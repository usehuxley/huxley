//! ICMP echo without privilege (ADR-158): datagram ICMP sockets, which
//! Linux allows to the groups in `net.ipv4.ping_group_range` and macOS to
//! everyone, and on Windows `IcmpSendEcho2` (in `huxley-agent-netwin`,
//! sc-379), which needs no privilege either. Where the system refuses,
//! ICMP is reported unavailable and the other methods go on.

use std::collections::HashMap;
use std::net::IpAddr;
#[cfg(not(windows))]
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A tag in every echo's payload, so replies to other programs' pings
/// aren't taken for ours.
const TAG: &[u8; 8] = huxley_agent_netwin::TAG;

/// An echo request: type 8 (IPv4) or 128 (IPv6), code 0, our sequence and
/// tag. The IPv4 checksum is filled in (the kernel does IPv6's).
pub fn echo(v6: bool, seq: u16) -> Vec<u8> {
    let mut p = vec![if v6 { 128 } else { 8 }, 0, 0, 0, 0, 0];
    p.extend_from_slice(&seq.to_be_bytes());
    p.extend_from_slice(TAG);
    if !v6 {
        let sum = checksum(&p);
        p[2..4].copy_from_slice(&sum.to_be_bytes());
    }
    p
}

/// The internet checksum (RFC 1071).
pub fn checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = data
        .chunks(2)
        .map(|c| u32::from(u16::from_be_bytes([c[0], c.get(1).copied().unwrap_or(0)])))
        .sum();
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !u16::try_from(sum).unwrap_or(0)
}

/// The sequence number of an echo reply of ours, if `packet` is one. An
/// IPv4 header in front (macOS hands it over) is skipped.
pub fn reply_seq(v6: bool, packet: &[u8]) -> Option<u16> {
    let p = if !v6 && packet.first().is_some_and(|b| b >> 4 == 4) {
        let ihl = usize::from(packet[0] & 0x0f) * 4;
        packet.get(ihl..)?
    } else {
        packet
    };
    let reply = if v6 { 129 } else { 0 };
    if p.len() < 16 || p[0] != reply || p[1] != 0 || &p[8..16] != TAG {
        return None;
    }
    Some(u16::from_be_bytes([p[6], p[7]]))
}

/// How the echoes go out: a datagram ICMP socket (Linux, macOS), or
/// blocking `IcmpSendEcho2` calls on the blocking pool, at most
/// [`WINDOWS_IN_FLIGHT`] at once (Windows).
#[cfg(not(windows))]
type Channel = Arc<tokio::net::UdpSocket>;
#[cfg(windows)]
type Channel = Arc<tokio::sync::Semaphore>;

/// Echoes waiting for their reply at once, on Windows.
#[cfg(windows)]
const WINDOWS_IN_FLIGHT: usize = 64;
/// How long each echo waits for its reply, on Windows (well inside
/// [`Pinger::GRACE`]).
#[cfg(windows)]
const WINDOWS_TIMEOUT: Duration = Duration::from_secs(1);

/// The sockets, when the system allows them.
pub struct Pinger {
    v4: Option<Channel>,
    v6: Option<Channel>,
    /// Why ICMP isn't there, when it isn't.
    pub unavailable: Option<String>,
    /// When each echo went out (Windows times its own).
    #[cfg_attr(windows, allow(dead_code))]
    sent: Arc<Mutex<HashMap<(IpAddr, u16), Instant>>>,
    replies: Arc<Mutex<HashMap<IpAddr, u32>>>,
}

impl std::fmt::Debug for Pinger {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pinger")
            .field("v4", &self.v4.is_some())
            .field("v6", &self.v6.is_some())
            .field("unavailable", &self.unavailable)
            .finish_non_exhaustive()
    }
}

#[cfg(unix)]
fn open(v6: bool) -> std::io::Result<Channel> {
    use socket2::{Domain, Protocol, Socket, Type};
    let (domain, protocol) = if v6 {
        (Domain::IPV6, Protocol::ICMPV6)
    } else {
        (Domain::IPV4, Protocol::ICMPV4)
    };
    let socket = Socket::new(domain, Type::DGRAM, Some(protocol))?;
    socket.set_nonblocking(true)?;
    Ok(Arc::new(tokio::net::UdpSocket::from_std(
        std::net::UdpSocket::from(socket),
    )?))
}

#[cfg(windows)]
fn open(v6: bool) -> std::io::Result<Channel> {
    huxley_agent_netwin::icmp_available(v6).map_err(std::io::Error::other)?;
    Ok(Arc::new(tokio::sync::Semaphore::new(WINDOWS_IN_FLIGHT)))
}

#[cfg(not(any(unix, windows)))]
fn open(_v6: bool) -> std::io::Result<Channel> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "unprivileged ICMP isn't supported on this platform",
    ))
}

impl Pinger {
    /// Opens what the system allows. Needs a Tokio runtime.
    pub fn new() -> Self {
        let v4 = open(false);
        let v6 = open(true);
        let unavailable = match &v4 {
            Ok(_) => None,
            Err(e) if cfg!(target_os = "linux") => Some(format!(
                "ICMP isn't available: {e} (net.ipv4.ping_group_range doesn't cover the scan process's group)"
            )),
            Err(e) => Some(format!("ICMP isn't available: {e}")),
        };
        Self {
            v4: v4.ok(),
            v6: v6.ok(),
            unavailable,
            sent: Arc::default(),
            replies: Arc::default(),
        }
    }

    pub fn available(&self) -> bool {
        self.v4.is_some()
    }

    /// Listens for replies until `stop`. (On Windows each echo waits for
    /// its own reply: nothing to listen to.)
    #[cfg(not(windows))]
    pub fn listen(&self, stop: &tokio_util::sync::CancellationToken) {
        for (socket, v6) in [(self.v4.clone(), false), (self.v6.clone(), true)] {
            let Some(socket) = socket else { continue };
            let (sent, replies, stop) = (self.sent.clone(), self.replies.clone(), stop.clone());
            tokio::spawn(async move {
                let mut buf = [0u8; 1500];
                loop {
                    let got = tokio::select! {
                        () = stop.cancelled() => return,
                        got = socket.recv_from(&mut buf) => got,
                    };
                    let Ok((n, from)) = got else { continue };
                    let Some(seq) = reply_seq(v6, &buf[..n]) else {
                        continue;
                    };
                    let ip = from.ip().to_canonical();
                    let at = sent.lock().ok().and_then(|mut s| s.remove(&(ip, seq)));
                    if let (Some(at), Ok(mut r)) = (at, replies.lock()) {
                        let ms = u32::try_from(at.elapsed().as_millis()).unwrap_or(u32::MAX);
                        r.entry(ip).or_insert(ms.max(1));
                    }
                }
            });
        }
    }

    #[cfg(windows)]
    pub fn listen(&self, _stop: &tokio_util::sync::CancellationToken) {}

    /// Sends one echo to `ip` (whose turn the caller has taken).
    #[cfg(not(windows))]
    pub async fn send(&self, ip: IpAddr, seq: u16) -> bool {
        let (socket, v6) = match ip {
            IpAddr::V4(_) => (self.v4.as_ref(), false),
            IpAddr::V6(_) => (self.v6.as_ref(), true),
        };
        let Some(socket) = socket else { return false };
        if let Ok(mut s) = self.sent.lock() {
            s.insert((ip, seq), Instant::now());
        }
        socket
            .send_to(&echo(v6, seq), SocketAddr::new(ip, 0))
            .await
            .is_ok()
    }

    /// Sends one echo to `ip` (whose turn the caller has taken), once one
    /// of the slots is free; its reply is waited for on the blocking pool.
    #[cfg(windows)]
    pub async fn send(&self, ip: IpAddr, _seq: u16) -> bool {
        let slots = match ip {
            IpAddr::V4(_) => self.v4.as_ref(),
            IpAddr::V6(_) => self.v6.as_ref(),
        };
        let Some(slots) = slots else { return false };
        let Ok(permit) = slots.clone().acquire_owned().await else {
            return false;
        };
        let replies = self.replies.clone();
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            if let Ok(Some(ms)) = huxley_agent_netwin::ping(ip, WINDOWS_TIMEOUT)
                && let Ok(mut r) = replies.lock()
            {
                r.entry(ip).or_insert(ms);
            }
        });
        true
    }

    /// Who answered, with the round trip in milliseconds.
    pub fn replies(&self) -> HashMap<IpAddr, u32> {
        self.replies.lock().map_or_default(|r| r.clone())
    }

    /// How long to wait after the last echo for late replies.
    pub const GRACE: Duration = Duration::from_secs(2);
}

impl Default for Pinger {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echoes_and_replies() {
        let e = echo(false, 513);
        assert_eq!(e[0], 8);
        assert_eq!(&e[6..8], &[2, 1]);
        // A packet with its checksum in place sums to zero.
        assert_eq!(checksum(&e), 0);
        // The reply: type 0, the same body; with or without an IPv4 header.
        let mut reply = e.clone();
        reply[0] = 0;
        assert_eq!(reply_seq(false, &reply), Some(513));
        let mut with_header = vec![0x45; 1];
        with_header.extend_from_slice(&[0; 19]);
        with_header.extend_from_slice(&reply);
        assert_eq!(reply_seq(false, &with_header), Some(513));
        // Our own request echoed back, someone else's ping, a short packet:
        // not ours.
        assert_eq!(reply_seq(false, &e), None);
        let mut other = reply.clone();
        other[8] = b'X';
        assert_eq!(reply_seq(false, &other), None);
        assert_eq!(reply_seq(false, &reply[..10]), None);
        let mut v6 = echo(true, 7);
        assert_eq!(v6[0], 128);
        v6[0] = 129;
        assert_eq!(reply_seq(true, &v6), Some(7));
    }

    /// Pinging this host, where the system lets us (CI's Linux runners
    /// cover every group, and Windows always does; elsewhere it's
    /// skipped).
    #[tokio::test]
    async fn loopback_answers_where_icmp_is_allowed() {
        let pinger = Pinger::new();
        if !pinger.available() {
            #[cfg(windows)]
            panic!("{:?}", pinger.unavailable);
            #[cfg(not(windows))]
            {
                eprintln!("skipped: {:?}", pinger.unavailable);
                return;
            }
        }
        let stop = tokio_util::sync::CancellationToken::new();
        pinger.listen(&stop);
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        assert!(pinger.send(ip, 1).await);
        for _ in 0..50 {
            if pinger.replies().contains_key(&ip) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        stop.cancel();
        assert!(pinger.replies().contains_key(&ip));
    }
}
