//! `huxley-agent scan` (ADR-158): the fifth process. It probes the
//! networks the device's own `[discovery]` config allows, when Huxley asks,
//! and nothing else.
//!
//! - Its own unprivileged account, apart from the network and relay
//!   processes'. It never reads the config or the state: it takes verified
//!   jobs from the core's scan socket ([`crate::core::serve_scan`]), already
//!   cut down to the local allow list.
//! - It hands results to the network process over the results socket, which
//!   passes them to the gateway as they are. It never talks to the gateway
//!   itself, and holds no keys.
//! - On Linux it confines itself first ([`crate::sandbox::confine_scan`]):
//!   files under `/proc/net` only, and sockets of the IP, netlink and Unix
//!   families only.
//!
//! Methods ([`METHODS`]): the neighbour tables ([`neighbours`]), the nudge
//! and TCP connects ([`probe`]), ICMP echo where the system allows it
//! ([`icmp`]), what devices say about themselves over mDNS, SSDP and
//! `NetBIOS` ([`services`]), and SNMP with the job's credentials
//! ([`snmp`], read-only, its answers decoded by [`snmp_decode`]). Every
//! probe takes a turn from one budget ([`rate`]).

pub mod icmp;
pub mod link;
pub mod mdns;
pub mod neighbours;
pub mod netbios;
pub mod probe;
pub mod rate;
pub mod services;
pub mod snmp;
pub mod snmp_decode;
pub mod ssdp;

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use huxley_agent_proto::discovery::{self, Host, Http, MacSeen, MacVia, ScanResults};
use huxley_agent_proto::scan::{Method, Plan};
use ipnet::IpNet;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::ipc::{
    self, NetToScan, ScanCounts, ScanItem, ScanJob, ScanRequest, ScanResponse, ScanToNet,
    ScannerStatus,
};

/// The methods this release runs.
pub const METHODS: &[Method] = &[
    Method::Neighbours,
    Method::Nudge,
    Method::Icmp,
    Method::Tcp,
    Method::Mdns,
    Method::Ssdp,
    Method::Netbios,
    Method::Snmp,
];
/// Hosts asked over SNMP at once (each one request at a time).
const SNMP_HOSTS_AT_ONCE: usize = 16;
/// Hosts in one piece of results.
const HOSTS_PER_CHUNK: usize = 200;
/// Ports tried first on an address nothing else has heard from (off the
/// device's own subnets); the rest only once one answers.
const LIVENESS_PORTS: usize = 4;
/// How long to keep trying to hand a scan's results over.
const DELIVERY_PATIENCE: Duration = Duration::from_hours(6);

/// A connection to the core's scan socket.
struct Core {
    stream: crate::transport::Stream,
}

impl Core {
    async fn connect(path: &Path) -> anyhow::Result<Self> {
        let stream = crate::transport::connect(path).await?;
        crate::transport::check_server_is_core(&stream)?;
        Ok(Self { stream })
    }

    async fn call(&mut self, request: &ScanRequest) -> anyhow::Result<ScanResponse> {
        ipc::write_frame(&mut self.stream, request).await?;
        Ok(ipc::read_frame(&mut self.stream).await?)
    }
}

/// The network process's results socket: a connection per message, so
/// either side can restart.
#[derive(Debug, Clone)]
struct Net {
    path: PathBuf,
    uid: Option<u32>,
}

impl Net {
    async fn send(&self, message: &ScanToNet) -> anyhow::Result<NetToScan> {
        let mut stream = crate::transport::connect(&self.path).await?;
        crate::transport::check_server_is_net(&stream, self.uid)?;
        ipc::write_frame(&mut stream, message).await?;
        Ok(ipc::read_frame(&mut stream).await?)
    }

    /// Hands `item` over until the gateway has it (or refuses it for good,
    /// or `patience` runs out). Whether it got there.
    async fn deliver(&self, item: ScanItem, patience: Duration, stop: &CancellationToken) -> bool {
        let start = Instant::now();
        let mut wait = Duration::from_secs(2);
        let message = ScanToNet::Deliver { item };
        loop {
            match self.send(&message).await {
                Ok(NetToScan::Delivered) => return true,
                Ok(NetToScan::Refused { reason }) => {
                    tracing::warn!(reason, "the gateway refused part of a scan's results");
                    return false;
                }
                Ok(NetToScan::Retry { reason }) => tracing::debug!(reason, "results wait"),
                Ok(NetToScan::Ok) => {}
                Err(e) => tracing::debug!(error = %e, "the network process isn't there"),
            }
            if start.elapsed() > patience || crate::net::sleep_or_stop(wait, stop).await {
                return false;
            }
            wait = (wait * 2).min(Duration::from_secs(60));
        }
    }
}

/// What the scan process can do, shared with the status reports.
#[derive(Debug, Clone)]
struct Abilities {
    icmp: bool,
    icmp_note: Option<String>,
    running: Arc<Mutex<Option<Uuid>>>,
}

impl Abilities {
    fn status(&self) -> ScannerStatus {
        ScannerStatus {
            icmp: self.icmp,
            methods: METHODS
                .iter()
                .filter(|m| **m != Method::Icmp || self.icmp)
                .map(|m| m.as_str().to_owned())
                .collect(),
            running: self.running.lock().ok().and_then(|r| *r),
        }
    }
}

/// Runs until `stop`: takes jobs from the core and scans. Without
/// `[discovery]` the core has no scan socket, and this waits quietly.
pub async fn run(socket: PathBuf, stop: CancellationToken) -> anyhow::Result<()> {
    let pinger = icmp::Pinger::new();
    let abilities = Abilities {
        icmp: pinger.available(),
        icmp_note: pinger.unavailable.clone(),
        running: Arc::default(),
    };
    drop(pinger);
    if let Some(note) = &abilities.icmp_note {
        tracing::info!("{note}");
    }
    let mut said_waiting = false;
    while !stop.is_cancelled() {
        let outcome = async {
            let mut core = Core::connect(&socket).await?;
            said_waiting = false;
            let ScanResponse::Hello {
                results_socket,
                net_uid,
            } = core.call(&ScanRequest::Hello).await?
            else {
                anyhow::bail!("the core didn't say where results go");
            };
            let net = Net {
                path: results_socket,
                uid: net_uid,
            };
            let status_stop = stop.child_token();
            let _status_guard = status_stop.clone().drop_guard();
            tokio::spawn(report_status(net.clone(), abilities.clone(), status_stop));
            tracing::info!("ready for discovery jobs");
            loop {
                let response = tokio::select! {
                    () = stop.cancelled() => return Ok(()),
                    r = core.call(&ScanRequest::Next) => r?,
                };
                match response {
                    ScanResponse::Job { job } => {
                        let finished = scan(*job, &net, &abilities, &stop).await;
                        if let Err(e) = core.call(&finished).await {
                            tracing::warn!(error = %e, "couldn't tell the core a scan ended");
                        }
                    }
                    ScanResponse::Idle => {}
                    ScanResponse::Error { message } => anyhow::bail!("the core said: {message}"),
                    other => anyhow::bail!("unexpected answer from the core: {other:?}"),
                }
            }
        }
        .await;
        if let Err(e) = outcome {
            if said_waiting {
                tracing::debug!(error = %e, "no scan socket yet");
            } else {
                tracing::info!(
                    error = %e,
                    "waiting for the core's scan socket (there's none without [discovery] in agent.toml)"
                );
                said_waiting = true;
            }
        }
        if crate::net::sleep_or_stop(Duration::from_secs(30), &stop).await {
            break;
        }
    }
    Ok(())
}

/// Tells the network process what this process can do, every 30 seconds,
/// for the heartbeat.
async fn report_status(net: Net, abilities: Abilities, stop: CancellationToken) {
    loop {
        let status = abilities.status();
        if let Err(e) = net.send(&ScanToNet::Status { status }).await {
            tracing::debug!(error = %e, "couldn't reach the network process");
        }
        if crate::net::sleep_or_stop(Duration::from_secs(30), &stop).await {
            return;
        }
    }
}

/// What's known about one address.
#[derive(Debug, Default, Clone)]
struct Seen {
    macs: BTreeSet<String>,
    rtt_ms: Option<u32>,
    open: BTreeSet<u16>,
    /// Refused a connection: something's there.
    answered: bool,
    /// The web pages that said something, by port (sc-427: one each).
    pages: BTreeMap<u16, probe::Page>,
    /// What it said about itself over mDNS, SSDP or `NetBIOS`.
    heard: services::Heard,
    snmp: Option<discovery::Snmp>,
}

impl Seen {
    fn alive(&self) -> bool {
        !self.macs.is_empty()
            || self.rtt_ms.is_some()
            || !self.open.is_empty()
            || self.answered
            || self.snmp.is_some()
            || !self.heard.is_empty()
    }
}

/// Everything a scan found, shared by its probes.
#[derive(Debug, Default)]
struct Found {
    seen: BTreeMap<IpAddr, Seen>,
    capped: bool,
}

impl Found {
    fn with(&mut self, ip: IpAddr, f: impl FnOnce(&mut Seen)) {
        let new = !self.seen.contains_key(&ip);
        if new && self.seen.len() >= discovery::MAX_HOSTS {
            self.capped = true;
            return;
        }
        f(self.seen.entry(ip).or_default());
    }
}

/// Runs one verified job and hands its results over. What to tell the core.
#[allow(clippy::too_many_lines)] // the methods in order, then the hand-over
async fn scan(
    job: ScanJob,
    net: &Net,
    abilities: &Abilities,
    stop: &CancellationToken,
) -> ScanRequest {
    let start = Instant::now();
    let scan_id = job.scan_id;
    if let Ok(mut r) = abilities.running.lock() {
        *r = Some(scan_id);
    }
    tracing::info!(%scan_id, nets = ?job.nets, "scan started");
    let patience = DELIVERY_PATIENCE;
    net.deliver(
        ScanItem::Report {
            scan_id,
            status: "running".into(),
            reason: String::new(),
            counts: ScanCounts::default(),
        },
        Duration::from_secs(120),
        stop,
    )
    .await;
    let mut notes: Vec<String> = Vec::new();
    let limiter = Arc::new(rate::Limiter::new(
        job.rate_pps,
        Box::new(rate::SystemClock::default()),
    ));
    let nets: Vec<IpNet> = job.nets.iter().filter_map(|n| n.parse().ok()).collect();
    let plan = Plan {
        nets,
        refused: job.refused_ranges.clone(),
        addresses: 0,
        allow_public: job.allow_public,
    };
    let methods: BTreeSet<Method> = job
        .methods
        .iter()
        .filter_map(|m| Method::parse(m))
        .collect();
    let mut ran: Vec<String> = Vec::new();
    let mut skipped: Vec<String> = Vec::new();
    let found = Arc::new(Mutex::new(Found::default()));
    let deadline =
        tokio::time::Instant::now() + Duration::from_secs(u64::from(job.max_duration_secs));
    let probe_stop = stop.child_token();
    let _probe_guard = probe_stop.clone().drop_guard();

    let tables = tokio::task::spawn_blocking(neighbours::read)
        .await
        .unwrap_or_default();
    notes.extend(tables.notes.iter().cloned());
    let own = tables.own_ips();
    let attached = tables.attached();
    let targets = plan.targets(&own, &attached);
    let on_attached = |ip: &IpAddr| attached.iter().any(|n| n.contains(ip));
    let take_neighbours = |t: &neighbours::Tables| {
        if let Ok(mut f) = found.lock() {
            for n in &t.neighbours {
                if plan.permits(n.ip, &own, &attached) {
                    let mac = n.mac.clone();
                    f.with(n.ip, |s| {
                        s.macs.insert(mac);
                    });
                }
            }
        }
    };

    let work = async {
        if methods.contains(&Method::Neighbours) {
            ran.push(Method::Neighbours.as_str().into());
            take_neighbours(&tables);
        }
        if methods.contains(&Method::Nudge) {
            ran.push(Method::Nudge.as_str().into());
            let v4 = tokio::net::UdpSocket::bind("0.0.0.0:0").await.ok();
            let v6 = tokio::net::UdpSocket::bind("[::]:0").await.ok();
            for ip in targets.iter().filter(|ip| on_attached(ip)) {
                if found.lock().is_ok_and(|f| f.seen.contains_key(ip)) {
                    continue;
                }
                let socket = if ip.is_ipv4() {
                    v4.as_ref()
                } else {
                    v6.as_ref()
                };
                if let Some(socket) = socket {
                    limiter.take().await;
                    probe::nudge(socket, *ip).await;
                }
            }
        }
        if methods.contains(&Method::Icmp) {
            let pinger = icmp::Pinger::new();
            if pinger.available() {
                ran.push(Method::Icmp.as_str().into());
                pinger.listen(&probe_stop);
                for (i, ip) in targets.iter().enumerate() {
                    limiter.take().await;
                    pinger
                        .send(*ip, u16::try_from(i % 65_536).unwrap_or(0))
                        .await;
                }
                tokio::time::sleep(icmp::Pinger::GRACE).await;
                if let Ok(mut f) = found.lock() {
                    for (ip, ms) in pinger.replies() {
                        if plan.permits(ip, &own, &attached) {
                            f.with(ip, |s| s.rtt_ms = Some(ms));
                        }
                    }
                }
            } else {
                skipped.push(Method::Icmp.as_str().into());
                notes.extend(pinger.unavailable.clone());
            }
        }
        if methods.contains(&Method::Nudge) || methods.contains(&Method::Icmp) {
            // The nudges' and echoes' resolutions, now in the tables.
            tokio::time::sleep(Duration::from_secs(1)).await;
            let again = tokio::task::spawn_blocking(neighbours::read)
                .await
                .unwrap_or_default();
            take_neighbours(&again);
        }
        if methods.contains(&Method::Tcp) {
            ran.push(Method::Tcp.as_str().into());
            tcp_sweep(
                &job,
                &targets,
                &attached,
                &found,
                &limiter,
                !methods.contains(&Method::Nudge),
            )
            .await;
        }
        if methods.contains(&Method::Snmp) {
            if job.snmp.is_empty() {
                skipped.push(Method::Snmp.as_str().into());
            } else {
                ran.push(Method::Snmp.as_str().into());
                snmp_sweep(&job, &targets, &plan, &own, &attached, &found, &limiter).await;
            }
        }
        if services::METHODS.iter().any(|m| methods.contains(m)) {
            // Last, so node status goes to every host the others found.
            let live: Vec<IpAddr> = found.lock().map_or_default(|f| {
                f.seen
                    .iter()
                    .filter(|(_, s)| s.alive())
                    .map(|(ip, _)| *ip)
                    .collect()
            });
            let lan = services::Lan {
                plan: plan.clone(),
                own: tables.own.clone(),
                limiter: limiter.clone(),
                stop: probe_stop.clone(),
            };
            let outcome = services::run(&methods, &lan, &live).await;
            ran.extend(outcome.ran);
            skipped.extend(outcome.skipped);
            notes.extend(outcome.notes);
            if let Ok(mut f) = found.lock() {
                for (ip, heard) in outcome.heard {
                    f.with(ip, |s| s.heard = heard);
                }
            }
        }
    };
    let timed_out = tokio::time::timeout_at(deadline, work).await.is_err();
    probe_stop.cancel();
    for m in &job.methods {
        if Method::parse(m).is_none_or(|m| !METHODS.contains(&m)) {
            skipped.push(m.clone());
        }
    }
    if timed_out {
        notes.push(format!(
            "stopped after {} seconds (the job's or this device's max_duration_secs): these are the results so far",
            job.max_duration_secs
        ));
    }
    let (hosts, capped) = found
        .lock()
        .map_or_default(|f| (results(&f.seen, &attached, job.http_head), f.capped));
    if capped {
        notes.push(format!(
            "stopped recording hosts at {}: narrow the ranges",
            discovery::MAX_HOSTS
        ));
    }
    let counts = ScanCounts {
        addresses: u32::try_from(targets.len()).unwrap_or(u32::MAX),
        probes: limiter.sent(),
        hosts: u32::try_from(hosts.len()).unwrap_or(u32::MAX),
        millis: u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX),
        methods: ran,
        skipped,
    };
    let status = if timed_out { "timed_out" } else { "succeeded" };
    tracing::info!(%scan_id, status, hosts = counts.hosts, probes = counts.probes, "scan ended");
    let mut delivered = true;
    for item in chunks(scan_id, &hosts, &job.refused_ranges, &notes) {
        delivered &= net.deliver(item, patience, stop).await;
    }
    let (status, reason) = if delivered {
        (status.to_owned(), String::new())
    } else {
        (
            "failed".to_owned(),
            "some of the results couldn't be handed to the gateway".to_owned(),
        )
    };
    net.deliver(
        ScanItem::Report {
            scan_id,
            status: status.clone(),
            reason,
            counts: counts.clone(),
        },
        patience,
        stop,
    )
    .await;
    if let Ok(mut r) = abilities.running.lock() {
        *r = None;
    }
    ScanRequest::Finished {
        scan_id,
        status,
        hosts: counts.hosts,
        probes: counts.probes,
        notes,
    }
}

/// TCP connects: every port of the job on addresses known to be there;
/// on others, the first few ports, and the rest once one answers. Addresses
/// on the device's own subnets that the neighbour tables didn't show are
/// skipped when the nudge ran (nothing answered ARP or NDP).
async fn tcp_sweep(
    job: &ScanJob,
    targets: &[IpAddr],
    attached: &[IpNet],
    found: &Arc<Mutex<Found>>,
    limiter: &Arc<rate::Limiter>,
    no_nudge: bool,
) {
    let slots = Arc::new(tokio::sync::Semaphore::new(
        usize::try_from(job.max_concurrency.max(1)).unwrap_or(1),
    ));
    // Redirects go only to the job's ports and the addresses this scan
    // probes anyway: its ranges as the device's config cut them down,
    // without the device's own addresses (sc-421).
    let web = Arc::new(probe::Web::new(probe::Scope {
        ports: job.tcp_ports.clone(),
        addresses: targets.iter().copied().collect(),
    }));
    let mut tasks = tokio::task::JoinSet::new();
    for ip in targets.iter().copied() {
        let known = found
            .lock()
            .is_ok_and(|f| f.seen.get(&ip).is_some_and(Seen::alive));
        let attached_here = attached.iter().any(|n| n.contains(&ip));
        if !known && attached_here && !no_nudge {
            continue;
        }
        let (first, rest): (Vec<u16>, Vec<u16>) = if known {
            (job.tcp_ports.clone(), Vec::new())
        } else {
            let n = LIVENESS_PORTS.min(job.tcp_ports.len());
            (job.tcp_ports[..n].to_vec(), job.tcp_ports[n..].to_vec())
        };
        let Ok(permit) = slots.clone().acquire_owned().await else {
            return;
        };
        let (found, limiter, web, http_head) =
            (found.clone(), limiter.clone(), web.clone(), job.http_head);
        tasks.spawn(async move {
            let _permit = permit;
            let mut alive = known;
            for (i, port) in first.iter().chain(rest.iter()).enumerate() {
                if i >= first.len() && !alive {
                    break;
                }
                limiter.take().await;
                let (result, stream) = probe::tcp(ip, *port).await;
                match result {
                    probe::Port::Open => {
                        alive = true;
                        let scheme = probe::Scheme::of_port(*port).filter(|_| http_head);
                        let page = if let (Some(scheme), Some(stream)) = (scheme, stream) {
                            limiter.take().await;
                            web.page(stream, scheme, ip, *port, &limiter).await
                        } else {
                            None
                        };
                        if let Ok(mut f) = found.lock() {
                            f.with(ip, |s| {
                                s.open.insert(*port);
                                if let Some(page) = page.filter(probe::Page::says_something) {
                                    s.pages.insert(*port, page);
                                }
                            });
                        }
                    }
                    probe::Port::Closed => {
                        alive = true;
                        if let Ok(mut f) = found.lock() {
                            f.with(ip, |s| s.answered = true);
                        }
                    }
                    probe::Port::Silent => {}
                }
            }
        });
        while tasks.try_join_next().is_some() {}
    }
    while tasks.join_next().await.is_some() {}
}

/// SNMP: the hosts something else found, and the addresses the job says
/// answered SNMP before, each with the job's credentials in order (the
/// one that answered there before first).
async fn snmp_sweep(
    job: &ScanJob,
    targets: &[IpAddr],
    plan: &Plan,
    own: &[IpAddr],
    attached: &[IpNet],
    found: &Arc<Mutex<Found>>,
    limiter: &Arc<rate::Limiter>,
) {
    let hints = snmp::hints(&job.snmp_known);
    let mut hosts: BTreeSet<IpAddr> = found.lock().map_or_default(|f| {
        f.seen
            .iter()
            .filter(|(_, s)| s.alive())
            .map(|(ip, _)| *ip)
            .collect()
    });
    hosts.extend(
        hints
            .keys()
            .filter(|ip| targets.contains(ip) && plan.permits(**ip, own, attached)),
    );
    let credentials = Arc::new(job.snmp.clone());
    let hints = Arc::new(hints);
    let slots = Arc::new(tokio::sync::Semaphore::new(
        SNMP_HOSTS_AT_ONCE.min(usize::try_from(job.max_concurrency.max(1)).unwrap_or(1)),
    ));
    let mut tasks = tokio::task::JoinSet::new();
    for ip in hosts {
        let Ok(permit) = slots.clone().acquire_owned().await else {
            return;
        };
        let (credentials, hints, limiter, found) = (
            credentials.clone(),
            hints.clone(),
            limiter.clone(),
            found.clone(),
        );
        tasks.spawn(async move {
            let _permit = permit;
            let addr = std::net::SocketAddr::new(ip, snmp::PORT);
            let first = hints.get(&ip).map(String::as_str);
            if let Some(answer) =
                snmp::ask(addr, &credentials, first, &limiter, snmp::Timing::default()).await
                && let Ok(mut f) = found.lock()
            {
                f.with(ip, |s| s.snmp = Some(answer));
            }
        });
        while tasks.try_join_next().is_some() {}
    }
    while tasks.join_next().await.is_some() {}
}

/// The hosts that showed themselves, as the results schema has them.
fn results(seen: &BTreeMap<IpAddr, Seen>, attached: &[IpNet], http_head: bool) -> Vec<Host> {
    seen.iter()
        .filter(|(_, s)| s.alive())
        .map(|(ip, s)| Host {
            ip: ip.to_string(),
            macs: s
                .macs
                .iter()
                .map(|m| MacSeen {
                    mac: m.clone(),
                    via: MacVia::Neighbour,
                })
                .chain(
                    s.heard
                        .nbstat_mac
                        .iter()
                        .filter(|m| !s.macs.contains(*m))
                        .map(|m| MacSeen {
                            mac: m.clone(),
                            via: MacVia::Nbstat,
                        }),
                )
                .take(32)
                .collect(),
            hostname: s.heard.mdns_host.clone(),
            mdns: s.heard.mdns.clone(),
            ssdp: s.heard.ssdp.clone(),
            netbios: s.heard.netbios.clone(),
            l2_adjacent: attached.iter().any(|n| n.contains(ip)),
            rtt_ms: s.rtt_ms,
            open_tcp: s.open.iter().copied().take(64).collect(),
            http: s
                .pages
                .iter()
                .filter(|_| http_head)
                .map(|(port, page)| Http {
                    port: Some(*port),
                    server: page.server.clone(),
                    title: page.title.clone(),
                    url: page.url.clone(),
                    legacy_tls: page.legacy_tls,
                })
                .take(64)
                .collect(),
            snmp: s.snmp.clone(),
        })
        .collect()
}

/// The results in pieces the gateway takes: the first carries the refused
/// ranges and notes, the last says it's the last. Never none.
fn chunks(scan_id: Uuid, hosts: &[Host], refused: &[String], notes: &[String]) -> Vec<ScanItem> {
    // At most HOSTS_PER_CHUNK hosts, and room for the refused ranges and
    // notes (64 of each) below the gateway's limit: SNMP makes some hosts
    // big.
    let budget = discovery::MAX_CHUNK_BYTES - 64 * 1024;
    let mut groups: Vec<Vec<Host>> = vec![Vec::new()];
    let mut size = 0;
    for host in hosts {
        let bytes = serde_json::to_vec(host).map_or(budget, |b| b.len() + 1);
        let group = groups.last_mut().expect("never empty");
        if !group.is_empty() && (group.len() >= HOSTS_PER_CHUNK || size + bytes > budget) {
            groups.push(Vec::new());
            size = 0;
        }
        groups.last_mut().expect("never empty").push(host.clone());
        size += bytes;
    }
    let n = groups.len();
    groups
        .into_iter()
        .enumerate()
        .map(|(i, hosts)| {
            let piece = ScanResults {
                version: discovery::VERSION,
                hosts,
                refused_ranges: if i == 0 {
                    refused.iter().take(64).cloned().collect()
                } else {
                    Vec::new()
                },
                notes: if i == 0 {
                    notes
                        .iter()
                        .take(64)
                        .map(|n| n.chars().take(500).collect())
                        .collect()
                } else {
                    Vec::new()
                },
            };
            ScanItem::Chunk {
                scan_id,
                seq: u32::try_from(i).unwrap_or(u32::MAX),
                last: i + 1 == n,
                json: serde_json::to_string(&piece).unwrap_or_default(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(ip: &str) -> Host {
        Host {
            ip: ip.into(),
            open_tcp: vec![22, 80],
            ..Host::default()
        }
    }

    /// Results go in pieces the gateway's own check passes: in order, the
    /// last marked, refused ranges and notes in the first only.
    #[test]
    fn results_are_cut_into_valid_pieces() {
        let id = Uuid::now_v7();
        let none = chunks(id, &[], &["10.0.0.0/24".into()], &["no ICMP".into()]);
        assert_eq!(none.len(), 1);
        let hosts: Vec<Host> = (0..450)
            .map(|i| host(&format!("10.1.{}.{}", i / 250, i % 250 + 1)))
            .collect();
        let pieces = chunks(id, &hosts, &["10.0.0.0/24".into()], &["no ICMP".into()]);
        assert_eq!(pieces.len(), 3);
        for (i, piece) in pieces.iter().enumerate() {
            let ScanItem::Chunk {
                seq, last, json, ..
            } = piece
            else {
                panic!("a report");
            };
            assert_eq!(*seq as usize, i);
            assert_eq!(*last, i == 2);
            assert!(json.len() <= discovery::MAX_CHUNK_BYTES);
            let parsed = ScanResults::parse(json.as_bytes()).unwrap();
            assert_eq!(parsed.refused_ranges.is_empty(), i != 0);
            assert_eq!(parsed.notes.is_empty(), i != 0);
        }
        // Big SNMP hosts: pieces by size too.
        let big = snmp_decode::tests::big_switch();
        let hosts: Vec<Host> = (0..12)
            .map(|i| Host {
                snmp: Some(big.clone()),
                ..host(&format!("10.2.0.{}", i + 1))
            })
            .collect();
        let pieces = chunks(id, &hosts, &[], &[]);
        assert!(pieces.len() > 1);
        let mut all = 0;
        for piece in &pieces {
            let ScanItem::Chunk { json, .. } = piece else {
                panic!("a report");
            };
            assert!(json.len() <= discovery::MAX_CHUNK_BYTES, "{}", json.len());
            all += ScanResults::parse(json.as_bytes()).unwrap().hosts.len();
        }
        assert_eq!(all, 12);
    }

    /// Only what showed itself becomes a host; MACs come from the
    /// neighbour table; the attached subnet says it's on the same link.
    #[test]
    fn hosts_are_what_answered() {
        let mut seen = BTreeMap::new();
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        seen.insert(
            ip("192.168.10.1"),
            Seen {
                macs: ["00:11:22:33:44:55".to_owned()].into(),
                ..Seen::default()
            },
        );
        seen.insert(
            ip("10.9.0.7"),
            Seen {
                open: [443].into(),
                pages: [
                    (
                        80,
                        probe::Page {
                            server: Some("nginx".into()),
                            title: Some("Welcome".into()),
                            url: Some("https://10.9.0.7/login".into()),
                            legacy_tls: false,
                            elsewhere: false,
                        },
                    ),
                    (
                        443,
                        probe::Page {
                            legacy_tls: true,
                            ..probe::Page::default()
                        },
                    ),
                ]
                .into(),
                ..Seen::default()
            },
        );
        seen.insert(ip("10.9.0.8"), Seen::default());
        let attached = ["192.168.10.0/24".parse().unwrap()];
        let hosts = results(&seen, &attached, false);
        assert_eq!(
            hosts.iter().map(|h| h.ip.as_str()).collect::<Vec<_>>(),
            ["10.9.0.7", "192.168.10.1"]
        );
        assert!(!hosts[0].l2_adjacent);
        assert_eq!(
            hosts[0].http,
            Vec::<Http>::new(),
            "no GET unless the job asked"
        );
        assert!(hosts[1].l2_adjacent);
        assert_eq!(hosts[1].macs[0].via, MacVia::Neighbour);
        // One record per port: the legacy TLS one isn't hidden by the
        // page with a title (sc-427).
        let http = results(&seen, &attached, true)[0].http.clone();
        assert_eq!(http.len(), 2);
        assert_eq!(http[0].port, Some(80));
        assert_eq!(http[0].server.as_deref(), Some("nginx"));
        assert_eq!(http[0].title.as_deref(), Some("Welcome"));
        assert_eq!(http[0].url.as_deref(), Some("https://10.9.0.7/login"));
        assert!(!http[0].legacy_tls);
        assert_eq!(http[1].port, Some(443));
        assert!(http[1].legacy_tls);
    }

    /// A job as the core would hand it over, with a stand-in network
    /// process: the reports and results arrive in order, and the core
    /// hears it ended. (Its only network is loopback, which is never
    /// probed: finding hosts is the lab's to test, `scripts/discovery-lab.sh`.)
    #[cfg(unix)]
    #[tokio::test]
    async fn a_scan_runs_and_hands_its_results_over() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("results.sock");
        let mut results_listener = crate::transport::bind_scan_results(&path, None).unwrap();
        let got = Arc::new(Mutex::new(Vec::new()));
        {
            let got = got.clone();
            tokio::spawn(async move {
                while let Ok((mut stream, _)) = results_listener.accept().await {
                    let Ok(message) = ipc::read_frame::<ScanToNet>(&mut stream).await else {
                        continue;
                    };
                    let answer = match message {
                        ScanToNet::Deliver { item } => {
                            got.lock().unwrap().push(item);
                            NetToScan::Delivered
                        }
                        ScanToNet::Status { .. } => NetToScan::Ok,
                    };
                    let _ = ipc::write_frame(&mut stream, &answer).await;
                }
            });
        }
        let job = ScanJob {
            scan_id: Uuid::now_v7(),
            nets: vec!["127.0.0.1/32".into()],
            refused_ranges: vec!["10.0.0.0/24".into()],
            allow_public: true,
            methods: vec!["tcp".into(), "snmp".into()],
            tcp_ports: vec![22],
            http_head: false,
            rate_pps: 1000,
            max_duration_secs: 30,
            max_concurrency: 4,
            snmp: Vec::new(),
            snmp_known: BTreeMap::new(),
        };
        let abilities = Abilities {
            icmp: false,
            icmp_note: None,
            running: Arc::default(),
        };
        let net = Net { path, uid: None };
        let stop = CancellationToken::new();
        let finished = scan(job.clone(), &net, &abilities, &stop).await;
        let ScanRequest::Finished { status, .. } = finished else {
            panic!("not finished");
        };
        assert_eq!(status, "succeeded");
        let got = got.lock().unwrap().clone();
        assert!(matches!(&got[0], ScanItem::Report { status, .. } if status == "running"));
        let ScanItem::Chunk { json, last, .. } = &got[1] else {
            panic!("no results");
        };
        assert!(*last);
        let parsed = ScanResults::parse(json.as_bytes()).unwrap();
        assert_eq!(parsed.refused_ranges, ["10.0.0.0/24"]);
        // Loopback is an address that's never probed: nothing is found.
        assert_eq!(parsed.hosts, Vec::<Host>::new());
        let ScanItem::Report { status, counts, .. } = &got[2] else {
            panic!("no final report");
        };
        assert_eq!(status, "succeeded");
        assert_eq!(counts.skipped, ["snmp"]);
        assert_eq!(counts.probes, 0, "loopback is never probed");
    }

    /// The lab (`scripts/discovery-lab.sh`): run in a network namespace
    /// with hosts on an attached subnet, every method, with the sandbox on.
    /// `HUXLEY_DISCOVERY_LAB_NETS` is the job's networks (comma-separated)
    /// and `HUXLEY_DISCOVERY_LAB_EXPECT` what must be found, as `ip` (any
    /// answer), `ip:port` (that port open), `ip/mac` (seen with a MAC) or
    /// `ip=Server` (that HTTP Server header), `ip^Title` (that page
    /// title), `ip+url=URL` (a page that ended there), `ip+tls=legacy`
    /// (a page with legacy TLS only; `legacy@443` on that port),
    /// `ip*port` (the page on that port is the host's `best_page`),
    /// `ip#type` (the host alone classifies as that asset type),
    /// `ip+mdns=_type._tcp`,
    /// `ip+ssdp=Friendly` or `ip+netbios=NAME` (that service record),
    /// `ip~name` (that SNMP sysName) or `ip@slot` (the SNMP credential that
    /// answered); `!ip` must not be found. IPv6 addresses go in brackets:
    /// `[fd57::13]~name`.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "needs the lab's network namespaces: scripts/discovery-lab.sh"]
    #[allow(clippy::too_many_lines)] // the job, then one check per kind of expectation
    fn lab() {
        let nets = std::env::var("HUXLEY_DISCOVERY_LAB_NETS").expect("HUXLEY_DISCOVERY_LAB_NETS");
        let expect = std::env::var("HUXLEY_DISCOVERY_LAB_EXPECT").unwrap_or_default();
        // SNMP credentials, as `[["slot", {credential}], ...]`.
        let snmp_credentials: Vec<(String, huxley_agent_proto::scan::SnmpCredential)> =
            std::env::var("HUXLEY_DISCOVERY_LAB_SNMP")
                .ok()
                .map_or_default(|j| serde_json::from_str(&j).expect("HUXLEY_DISCOVERY_LAB_SNMP"));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (got, finished) = runtime.block_on(async {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("results.sock");
            let mut listener = crate::transport::bind_scan_results(&path, None).unwrap();
            // Confined as the scan process is, once the stand-in network
            // process's socket is there (this thread, and the runtime runs
            // on it).
            crate::sandbox::confine_scan().unwrap();
            let got = Arc::new(Mutex::new(Vec::new()));
            let sink = got.clone();
            tokio::spawn(async move {
                while let Ok((mut stream, _)) = listener.accept().await {
                    let Ok(message) = ipc::read_frame::<ScanToNet>(&mut stream).await else {
                        continue;
                    };
                    if let ScanToNet::Deliver { item } = message {
                        sink.lock().unwrap().push(item);
                    }
                    let _ = ipc::write_frame(&mut stream, &NetToScan::Delivered).await;
                }
            });
            let pinger = icmp::Pinger::new();
            let abilities = Abilities {
                icmp: pinger.available(),
                icmp_note: pinger.unavailable.clone(),
                running: Arc::default(),
            };
            drop(pinger);
            let job = ScanJob {
                scan_id: Uuid::now_v7(),
                nets: nets.split(',').map(str::to_owned).collect(),
                refused_ranges: vec![],
                allow_public: false,
                methods: METHODS.iter().map(|m| m.as_str().to_owned()).collect(),
                tcp_ports: vec![22, 80, 443, 8080, 8443],
                http_head: true,
                rate_pps: 200,
                max_duration_secs: 120,
                max_concurrency: 32,
                snmp: snmp_credentials.clone(),
                snmp_known: BTreeMap::new(),
            };
            let net = Net { path, uid: None };
            let finished = scan(job, &net, &abilities, &CancellationToken::new()).await;
            let got = got.lock().unwrap().clone();
            (got, finished)
        });
        let ScanRequest::Finished { status, notes, .. } = finished else {
            panic!("not finished");
        };
        let mut hosts = Vec::new();
        for item in &got {
            if let ScanItem::Chunk { json, .. } = item {
                hosts.extend(ScanResults::parse(json.as_bytes()).unwrap().hosts);
            }
        }
        println!("lab: {status}, notes {notes:?}");
        for h in &hosts {
            println!(
                "lab: {} macs {:?} adjacent {} tcp {:?} http {:?} mdns {:?} ssdp {:?} netbios {:?} snmp {:?}",
                h.ip,
                h.macs.iter().map(|m| m.mac.as_str()).collect::<Vec<_>>(),
                h.l2_adjacent,
                h.open_tcp,
                h.http
                    .iter()
                    .map(|x| (
                        x.port,
                        x.server.as_deref(),
                        x.title.as_deref(),
                        x.url.as_deref(),
                        x.legacy_tls
                    ))
                    .collect::<Vec<_>>(),
                h.mdns,
                h.ssdp,
                h.netbios,
                h.snmp.as_ref().map(|s| (
                    s.credential.as_deref(),
                    s.sys_name.as_deref(),
                    s.interfaces.len()
                ))
            );
        }
        assert_eq!(status, "succeeded");
        let find = |ip: &str| hosts.iter().find(|h| h.ip == ip);
        for want in expect.split(',').map(str::trim).filter(|w| !w.is_empty()) {
            if let Some(ip) = want.strip_prefix('!') {
                let (ip, _) = lab_address(ip);
                assert!(find(ip).is_none(), "{ip} was found but must not be");
                continue;
            }
            let (ip, rest) = lab_address(want);
            let host = find(ip).unwrap_or_else(|| panic!("{ip} not found"));
            let snmp = || {
                host.snmp
                    .as_ref()
                    .unwrap_or_else(|| panic!("{want}: no SNMP: {host:?}"))
            };
            let (kind, value) = rest.split_at(rest.chars().next().map_or(0, char::len_utf8));
            match kind {
                "" => {}
                "^" => {
                    assert!(
                        host.http.iter().any(|x| x.title.as_deref() == Some(value)),
                        "{want}: {host:?}"
                    );
                }
                "+" => {
                    let (kind, value) = value.split_once('=').unwrap();
                    let ok = match kind {
                        "mdns" => host.mdns.iter().any(|m| m.service == value),
                        "ssdp" => host
                            .ssdp
                            .iter()
                            .any(|s| s.friendly_name.as_deref() == Some(value)),
                        "netbios" => host
                            .netbios
                            .as_ref()
                            .is_some_and(|n| n.name.as_deref() == Some(value)),
                        "url" => host.http.iter().any(|x| x.url.as_deref() == Some(value)),
                        "tls" => {
                            let (legacy, port) = value.split_once('@').unwrap_or((value, ""));
                            legacy == "legacy"
                                && host.http.iter().any(|x| {
                                    x.legacy_tls && (port.is_empty() || x.port == port.parse().ok())
                                })
                        }
                        other => panic!("unknown record kind {other}"),
                    };
                    assert!(ok, "{want}: {host:?}");
                }
                ":" => assert!(
                    host.open_tcp.contains(&value.parse().unwrap()),
                    "{want}: {host:?}"
                ),
                "/" => assert!(!host.macs.is_empty(), "{want}: {host:?}"),
                // The page that classifies it (sc-437): one per port comes
                // back, and the server picks.
                "*" => assert_eq!(
                    host.best_page().and_then(|p| p.port),
                    Some(value.parse().unwrap()),
                    "{want}: {host:?}"
                ),
                "#" => {
                    let devices = huxley_discovery::observe::group(std::slice::from_ref(host));
                    let got = huxley_discovery::classify::classify(&devices[0]);
                    assert_eq!(got.type_key, value, "{want}: {got:?}");
                }
                "~" => assert_eq!(
                    snmp().sys_name.as_deref(),
                    Some(value),
                    "{want}: {:?}",
                    snmp()
                ),
                "@" => assert_eq!(
                    snmp().credential.as_deref(),
                    Some(value),
                    "{want}: {:?}",
                    snmp()
                ),
                "=" => {
                    assert!(
                        host.http
                            .iter()
                            .any(|x| x.server.as_deref().is_some_and(|s| s.contains(value))),
                        "{want}: {host:?}"
                    );
                }
                other => panic!("unknown expectation {other:?} in {want}"),
            }
        }
    }

    /// A lab expectation's address, and what follows it: an IPv6 address
    /// is in brackets (`[fd57::13]~name`).
    #[cfg(target_os = "linux")]
    fn lab_address(want: &str) -> (&str, &str) {
        if let Some(v6) = want.strip_prefix('[') {
            return v6.split_once(']').expect("a closing bracket");
        }
        let end = want
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(want.len());
        want.split_at(end)
    }
}
