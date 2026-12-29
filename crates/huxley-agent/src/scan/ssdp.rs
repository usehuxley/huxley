//! SSDP (ADR-158): one `M-SEARCH ssdp:all` per link in range, from an
//! ephemeral port, then each answering host's device description, fetched
//! only from that host and only over plain HTTP to its own address. The
//! parsing is [`huxley_agent_proto::lan::ssdp`]'s.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use huxley_agent_proto::discovery::Ssdp;
use huxley_agent_proto::lan::ssdp::{self, Answer, Description, Location};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::services::Lan;

/// How long answers are waited for after the search: its `MX`, and a
/// second more.
const LISTEN: Duration = Duration::from_secs(ssdp::MX_SECS as u64 + 1);
/// Answer datagrams read in one scan, at most.
const MAX_ANSWERS: usize = 4096;
/// Hosts whose description is fetched, at most.
const MAX_FETCHES: usize = 512;
/// Description fetches at once.
const FETCHES_AT_ONCE: usize = 4;
/// How long one fetch may take, connect included.
const FETCH_TIMEOUT: Duration = Duration::from_secs(4);

/// Searches each link in range. `Err`: why it couldn't.
pub async fn search(lan: &Lan) -> Result<Vec<(IpAddr, Ssdp)>, String> {
    let links: Vec<Ipv4Addr> = lan
        .links()
        .iter()
        .filter_map(|o| match o.ip {
            IpAddr::V4(v4) => Some(v4),
            IpAddr::V6(_) => None,
        })
        .collect();
    if links.is_empty() {
        return Ok(Vec::new());
    }
    let mut sockets = Vec::new();
    let mut errors = Vec::new();
    for ip in links {
        match socket(ip) {
            Ok(s) => sockets.push(s),
            Err(e) => errors.push(format!("{ip}: {e}")),
        }
    }
    if sockets.is_empty() {
        return Err(format!(
            "SSDP: couldn't open a socket ({}); skipped",
            errors.join(", ")
        ));
    }
    let search = ssdp::msearch();
    let group = SocketAddr::from((ssdp::GROUP, ssdp::PORT));
    for s in &sockets {
        lan.limiter.take().await;
        if let Err(e) = s.send_to(search.as_bytes(), group).await {
            tracing::debug!(error = %e, "SSDP search not sent");
        }
    }
    let answers = listen(lan, &sockets).await;
    drop(sockets);
    Ok(describe(lan, answers).await)
}

/// A UDP socket on `ip`, sending multicast out of that interface only, one
/// hop, without hearing itself.
fn socket(ip: Ipv4Addr) -> std::io::Result<tokio::net::UdpSocket> {
    let s = socket2::Socket::new(
        socket2::Domain::IPV4,
        socket2::Type::DGRAM,
        Some(socket2::Protocol::UDP),
    )?;
    s.set_multicast_if_v4(&ip)?;
    s.set_multicast_ttl_v4(1)?;
    s.set_multicast_loop_v4(false)?;
    s.set_nonblocking(true)?;
    s.bind(&SocketAddr::from((ip, 0)).into())?;
    tokio::net::UdpSocket::from_std(s.into())
}

/// Every answer from a host the job covers, until [`LISTEN`] is up.
async fn listen(lan: &Lan, sockets: &[tokio::net::UdpSocket]) -> BTreeMap<IpAddr, Vec<Answer>> {
    let mut by_host: BTreeMap<IpAddr, Vec<Answer>> = BTreeMap::new();
    let mut read = 0usize;
    let deadline = tokio::time::Instant::now() + LISTEN;
    let mut buf = vec![0u8; ssdp::MAX_DATAGRAM];
    // One socket is the usual case; with several, take turns briefly.
    let slice = Duration::from_millis(100);
    'outer: loop {
        for s in sockets {
            if tokio::time::Instant::now() >= deadline || lan.stop.is_cancelled() {
                break 'outer;
            }
            let wait = slice.min(deadline - tokio::time::Instant::now());
            let Ok(Ok((n, from))) = tokio::time::timeout(wait, s.recv_from(&mut buf)).await else {
                continue;
            };
            read += 1;
            if read > MAX_ANSWERS {
                break 'outer;
            }
            if !lan.permits(from.ip()) {
                continue;
            }
            if let Some(answer) = ssdp::parse_response(&buf[..n]) {
                let list = by_host.entry(from.ip()).or_default();
                if list.len() < super::services::MAX_RECORDS {
                    list.push(answer);
                }
            }
        }
    }
    by_host
}

/// The answers as records, each host's description fetched once (from its
/// own address only).
async fn describe(lan: &Lan, answers: BTreeMap<IpAddr, Vec<Answer>>) -> Vec<(IpAddr, Ssdp)> {
    let slots = Arc::new(tokio::sync::Semaphore::new(FETCHES_AT_ONCE));
    let mut fetches = tokio::task::JoinSet::new();
    for (ip, list) in answers.iter().take(MAX_FETCHES) {
        let Some((url, at)) = list.iter().find_map(|a| {
            let url = a.location.as_ref()?;
            let at = ssdp::location(url)?;
            (at.ip == *ip).then(|| (url.clone(), at))
        }) else {
            continue;
        };
        let Ok(permit) = slots.clone().acquire_owned().await else {
            break;
        };
        lan.limiter.take().await;
        let ip = *ip;
        fetches.spawn(async move {
            let _permit = permit;
            (ip, url, fetch(&at).await)
        });
    }
    let mut descriptions: BTreeMap<IpAddr, (String, Description)> = BTreeMap::new();
    while let Some(done) = fetches.join_next().await {
        if let Ok((ip, url, Some(d))) = done {
            descriptions.insert(ip, (url, d));
        }
    }
    let mut out = Vec::new();
    for (ip, list) in answers {
        for a in list {
            let d = descriptions
                .get(&ip)
                .filter(|(url, _)| a.location.as_ref() == Some(url))
                .map_or_default(|(_, d)| d.clone());
            out.push((
                ip,
                Ssdp {
                    st: a.st,
                    server: a.server,
                    friendly_name: d.friendly_name,
                    manufacturer: d.manufacturer,
                    model_name: d.model_name,
                    device_type: d.device_type,
                },
            ));
        }
    }
    out
}

/// Fetches and reads a description: `GET` over plain HTTP, at most
/// [`ssdp::MAX_DESCRIPTION`] bytes of body, within [`FETCH_TIMEOUT`].
async fn fetch(at: &Location) -> Option<Description> {
    let work = async {
        let mut stream = tokio::net::TcpStream::connect(SocketAddr::new(at.ip, at.port))
            .await
            .ok()?;
        stream
            .write_all(ssdp::get_request(at).as_bytes())
            .await
            .ok()?;
        let cap = ssdp::MAX_DESCRIPTION + 8 * 1024;
        let mut buf = Vec::with_capacity(16 * 1024);
        let mut chunk = [0u8; 8192];
        while buf.len() < cap {
            let n = stream.read(&mut chunk).await.ok()?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n.min(cap - buf.len())]);
        }
        let body = ssdp::http_body(&buf)?;
        match ssdp::parse_description(&body) {
            Ok(d) => Some(d),
            Err(e) => {
                tracing::debug!(ip = %at.ip, refused = ?e, "SSDP description not read");
                None
            }
        }
    };
    tokio::time::timeout(FETCH_TIMEOUT, work)
        .await
        .ok()
        .flatten()
}
