//! Tunnels to this device's network, for database steps (ADR-151), in the
//! network process. It holds no keys: the core checks every open request's
//! signature first. Then this module checks the target against the
//! allowlists (the local config's, and the one Huxley pushes signed by the
//! org root, both when both exist), resolves it on the LAN, connects, and
//! copies bytes between the LAN socket and a gRPC stream on the gateway
//! connection. Nothing is parsed: with TLS on, it's ciphertext.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use huxley_agent_proto::proto::agent_gateway_client::AgentGatewayClient;
use huxley_agent_proto::proto::{
    TunnelClose, TunnelControlUp, TunnelOpened, TunnelRefused, TunnelStatus, TunnelUp, tunnel_down,
    tunnel_up,
};
use huxley_agent_proto::tunnels::{self, Allowlist, Code, HostPort};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use tonic::transport::Channel;
use uuid::Uuid;

use crate::config::TunnelSettings;
use crate::ipc::{CoreClient, PushedTunnels, Request, Response};

/// How often the control stream says it's still there.
pub const KEEPALIVE: Duration = Duration::from_secs(30);
/// How long resolving and connecting to the target may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const DNS_TIMEOUT: Duration = Duration::from_secs(5);
/// How long the LAN side may leave sent bytes unacknowledged before the
/// kernel gives up on it (`TCP_USER_TIMEOUT`).
const USER_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a tunnel that ended waits for the gateway to end its call, so
/// frames already queued reach it.
const LINGER: Duration = Duration::from_secs(5);
/// How long a tunnel with one side closed may go without a byte either
/// way before it ends.
const HALF_CLOSED_IDLE: Duration = Duration::from_secs(30);
/// How long a tunnel must stay half-closed before it's counted: every
/// tunnel is briefly, while it closes, and that isn't worth showing
/// (sc-434).
const HALF_CLOSED_SHOWN: Duration = Duration::from_secs(2);
/// Open requests the core checks at once: more are dropped (the gateway
/// times them out).
const VERIFYING: usize = 4;

/// The tunnels' settings, switch and counters, shared with the heartbeat.
#[derive(Debug)]
pub struct TunnelLink {
    settings: TunnelSettings,
    local: Allowlist,
    pushed: Mutex<Option<(u64, Option<Allowlist>)>>,
    /// Whether Huxley last said this device may open tunnels: `None` until
    /// its first heartbeat answer on this connection. The control stream
    /// waits for that answer, so a step never finds the device there before
    /// it knows whether its tunnels are on (sc-395).
    enabled: tokio::sync::watch::Sender<Option<bool>>,
    permits: Arc<Semaphore>,
    opened: AtomicU64,
    refused: AtomicU64,
    /// Tunnels open now with one side closed, waiting for the other
    /// (sc-430), with when each half-closed.
    half_closed: HalfClosedSet,
    /// Cancelled (and replaced) when Huxley switches tunnels off: closes
    /// the open ones.
    closer: Mutex<CancellationToken>,
    verifying: Arc<Semaphore>,
}

impl TunnelLink {
    pub fn new(settings: TunnelSettings, pushed: Option<&PushedTunnels>) -> Arc<Self> {
        let link = Arc::new(Self {
            local: settings.local(),
            permits: Arc::new(Semaphore::new(settings.max_tunnels as usize)),
            settings,
            pushed: Mutex::new(None),
            enabled: tokio::sync::watch::Sender::new(None),
            opened: AtomicU64::new(0),
            refused: AtomicU64::new(0),
            half_closed: Arc::default(),
            closer: Mutex::new(CancellationToken::new()),
            verifying: Arc::new(Semaphore::new(VERIFYING)),
        });
        link.set_pushed(pushed);
        link
    }

    /// Takes the pushed allowlist the core holds (ignored unless the config
    /// accepts pushed lists; the core only hands it out then).
    pub fn set_pushed(&self, pushed: Option<&PushedTunnels>) {
        let value = pushed.filter(|_| self.settings.accept_pushed).map(|p| {
            (
                p.version,
                p.allow
                    .as_ref()
                    .map(|a| Allowlist::parse_pushed(a).unwrap_or_default()),
            )
        });
        if let Ok(mut held) = self.pushed.lock() {
            *held = value;
        }
    }

    pub fn pushed_version(&self) -> u64 {
        self.pushed
            .lock()
            .ok()
            .and_then(|p| p.as_ref().map(|(v, _)| *v))
            .unwrap_or(0)
    }

    pub fn set_enabled(&self, enabled: bool) {
        let was = self.enabled.send_replace(Some(enabled));
        if was.is_some_and(|was| was != enabled) {
            tracing::info!(enabled, "Huxley switched this device's tunnels");
        }
        if !enabled && let Ok(mut closer) = self.closer.lock() {
            // Closes the tunnels already open, not only new ones.
            closer.cancel();
            *closer = CancellationToken::new();
        }
    }

    /// Whether Huxley's last answer switched tunnels on.
    fn is_enabled(&self) -> bool {
        *self.enabled.borrow() == Some(true)
    }

    /// Waits for Huxley's first answer on this connection, on or off.
    async fn answered(&self) {
        let mut rx = self.enabled.subscribe();
        let _ = rx.wait_for(Option::is_some).await;
    }

    fn closer(&self) -> CancellationToken {
        self.closer
            .lock()
            .map_or_else(|_| CancellationToken::new(), |c| c.clone())
    }

    pub fn accepts_pushed(&self) -> bool {
        self.settings.accept_pushed
    }

    /// The lists a target must be allowed by: the local one if it has
    /// entries, and the pushed one if there is one (lifted: none). No
    /// lists: nothing is allowed.
    fn lists(&self) -> Vec<Allowlist> {
        let mut lists = Vec::new();
        if !self.local.is_empty() {
            lists.push(self.local.clone());
        }
        if let Ok(held) = self.pushed.lock()
            && let Some((_, Some(pushed))) = held.as_ref()
        {
            lists.push(pushed.clone());
        }
        lists
    }

    /// Whether some target could be allowed now.
    pub fn may_open(&self) -> bool {
        !self.lists().is_empty()
    }

    pub fn status(&self) -> TunnelStatus {
        let (pushed_version, pushed_entries) = self
            .pushed
            .lock()
            .ok()
            .and_then(|p| p.clone())
            .map_or((0, 0), |(v, l)| (v, l.map_or(0, |l| l.len())));
        let max = self.settings.max_tunnels;
        let available = u32::try_from(self.permits.available_permits()).unwrap_or(max);
        TunnelStatus {
            enabled: self.may_open(),
            local_entries: u32::try_from(self.local.len()).unwrap_or(u32::MAX),
            pushed_entries: u32::try_from(pushed_entries).unwrap_or(u32::MAX),
            pushed_version,
            max_tunnels: max,
            open: max.saturating_sub(available),
            opened: self.opened.load(Ordering::Relaxed),
            refused: self.refused.load(Ordering::Relaxed),
            half_closed: held_half_closed(&self.half_closed, Instant::now()),
        }
    }
}

/// Whether `ip` is one of this device's own addresses: only a local
/// address can be bound.
fn own(ip: IpAddr) -> bool {
    std::net::UdpSocket::bind(SocketAddr::new(ip, 0)).is_ok()
}

/// What only an IP-literal entry in the local config may allow: loopback,
/// link-local, cloud metadata, this device's own addresses.
pub fn special(ip: IpAddr) -> bool {
    tunnels::special(ip) || own(ip) || own(tunnels::canonical(ip))
}

/// Bounds how long the kernel keeps unacknowledged bytes for a LAN peer
/// that stopped reading or went away, and probes idle connections.
fn harden(stream: &TcpStream) {
    let sock = socket2::SockRef::from(stream);
    let _ = sock.set_tcp_keepalive(
        &socket2::TcpKeepalive::new()
            .with_time(Duration::from_secs(30))
            .with_interval(Duration::from_secs(10)),
    );
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let _ = sock.set_tcp_user_timeout(Some(USER_TIMEOUT));
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let _ = USER_TIMEOUT;
}

/// Why a tunnel didn't open, for the gateway and the local log.
struct Refusal {
    code: Code,
    message: String,
}

fn refusal(code: Code, message: impl Into<String>) -> Refusal {
    Refusal {
        code,
        message: message.into(),
    }
}

/// Resolves the target on this device's network.
async fn resolve(target: &HostPort) -> Result<Vec<IpAddr>, Refusal> {
    match &target.host {
        tunnels::Host::Ip(ip) => Ok(vec![*ip]),
        tunnels::Host::Name(name) => {
            let found = tokio::time::timeout(
                DNS_TIMEOUT,
                tokio::net::lookup_host((name.as_str(), target.port)),
            )
            .await
            .map_err(|_| refusal(Code::Dns, format!("resolving {name} timed out")))?
            .map_err(|e| refusal(Code::Dns, format!("can't resolve {name}: {e}")))?;
            let addrs: Vec<IpAddr> = found.map(|a| a.ip()).collect();
            if addrs.is_empty() {
                return Err(refusal(Code::Dns, format!("{name} has no addresses")));
            }
            Ok(addrs)
        }
    }
}

/// Checks the target against the allowlists and connects to the first
/// allowed address that answers.
async fn connect(link: &TunnelLink, target: &str) -> Result<TcpStream, Refusal> {
    let target = HostPort::parse(target).map_err(|e| refusal(Code::BadRequest, e))?;
    let lists = link.lists();
    if lists.is_empty() {
        return Err(refusal(Code::NotAllowed, "no allowlist allows any target"));
    }
    let resolved = resolve(&target).await?;
    let refs: Vec<&Allowlist> = lists.iter().collect();
    let allowed = tunnels::permitted(&refs, &target, &resolved, special).ok_or_else(|| {
        refusal(
            Code::NotAllowed,
            format!("{target} isn't in this device's tunnel allowlist"),
        )
    })?;
    let mut last = refusal(Code::Unreachable, "no address to connect to");
    for ip in allowed {
        let addr = SocketAddr::new(ip, target.port);
        match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addr)).await {
            Ok(Ok(stream)) => {
                let _ = stream.set_nodelay(true);
                harden(&stream);
                return Ok(stream);
            }
            Ok(Err(e)) => {
                last = refusal(Code::Unreachable, format!("can't connect to {addr}: {e}"));
            }
            Err(_) => last = refusal(Code::Timeout, format!("connecting to {addr} timed out")),
        }
    }
    Err(last)
}

/// Keeps the control stream open while `stop` isn't cancelled, handling
/// each open request it brings. Reconnects with backoff.
pub async fn control(
    client: AgentGatewayClient<Channel>,
    socket: PathBuf,
    link: Arc<TunnelLink>,
    stop: CancellationToken,
) {
    let mut backoff = Duration::from_secs(1);
    while !stop.is_cancelled() {
        if !link.may_open() {
            // Nothing could be allowed (no local list, no pushed one yet):
            // don't offer the gateway a way in at all.
            if crate::net::sleep_or_stop(KEEPALIVE, &stop).await {
                return;
            }
            continue;
        }
        // Not before the first heartbeat answer: until then the device
        // doesn't know whether Huxley has its tunnels on, and would refuse
        // every open as switched off.
        tokio::select! {
            () = stop.cancelled() => return,
            () = link.answered() => {}
        }
        let started = Instant::now();
        match control_once(client.clone(), &socket, &link, &stop).await {
            Ok(()) => {}
            Err(e) => tracing::warn!(error = %e, "the tunnel control stream ended"),
        }
        if started.elapsed() > Duration::from_secs(60) {
            backoff = Duration::from_secs(1);
        }
        if crate::net::sleep_or_stop(backoff, &stop).await {
            return;
        }
        backoff = (backoff * 2).min(Duration::from_secs(60));
    }
}

async fn control_once(
    mut client: AgentGatewayClient<Channel>,
    socket: &std::path::Path,
    link: &Arc<TunnelLink>,
    stop: &CancellationToken,
) -> anyhow::Result<()> {
    let (tx, rx) = tokio::sync::mpsc::channel::<TunnelControlUp>(1);
    let keepalive = {
        let stop = stop.clone();
        tokio::spawn(async move {
            loop {
                if tx.send(TunnelControlUp {}).await.is_err() {
                    return;
                }
                if crate::net::sleep_or_stop(KEEPALIVE, &stop).await {
                    return;
                }
            }
        })
    };
    let result = async {
        let mut opens = client
            .tunnel_control(tokio_stream::wrappers::ReceiverStream::new(rx))
            .await?
            .into_inner();
        tracing::info!("tunnels: waiting for open requests");
        loop {
            let next = tokio::select! {
                () = stop.cancelled() => return Ok(()),
                next = opens.message() => next?,
            };
            let Some(open) = next else { return Ok(()) };
            let Ok(request_json) = String::from_utf8(open.request_json) else {
                continue;
            };
            // Each check verifies a post-quantum signature in the core:
            // more at once than VERIFYING are dropped, not queued.
            let Ok(verifying) = link.verifying.clone().try_acquire_owned() else {
                link.refused.fetch_add(1, Ordering::Relaxed);
                tracing::debug!("tunnels: too many open requests at once; dropped one");
                continue;
            };
            tokio::spawn(handle(
                client.clone(),
                socket.to_owned(),
                link.clone(),
                request_json,
                stop.clone(),
                verifying,
            ));
        }
    }
    .await;
    keepalive.abort();
    result
}

/// Tells the gateway a tunnel didn't open (on a `Tunnel` call of its own,
/// so the engine waiting for it hears why).
async fn refuse(client: &mut AgentGatewayClient<Channel>, tunnel_id: Uuid, r: &Refusal) {
    let message = TunnelUp {
        msg: Some(tunnel_up::Msg::Refused(TunnelRefused {
            tunnel_id: tunnel_id.to_string(),
            code: r.code.as_str().into(),
            message: r.message.chars().take(300).collect(),
        })),
    };
    let _ = client
        .tunnel(tokio_stream::iter([message]))
        .await
        .map(|r| drop(r.into_inner()));
}

async fn ended(socket: &std::path::Path, request: Request) {
    match CoreClient::connect(socket).await {
        Ok(mut core) => {
            let _ = core.call(&request).await;
        }
        Err(e) => tracing::warn!(error = %e, "couldn't log a tunnel in the core"),
    }
}

/// One open request: the core's check, the allowlists, the connection,
/// then bytes until either side closes, the tunnel idles or lives too
/// long, or the agent stops.
async fn handle(
    mut client: AgentGatewayClient<Channel>,
    socket: PathBuf,
    link: Arc<TunnelLink>,
    request_json: String,
    stop: CancellationToken,
    verifying: tokio::sync::OwnedSemaphorePermit,
) {
    let started = Instant::now();
    let closer = link.closer();
    let verdict = match CoreClient::connect(&socket).await {
        Ok(mut core) => core.call(&Request::TunnelOpen { request_json }).await.ok(),
        Err(_) => None,
    };
    drop(verifying);
    let (tunnel_id, target) = match verdict {
        Some(Response::TunnelVerified { tunnel_id, target }) => (tunnel_id, target),
        Some(Response::TunnelRefused {
            tunnel_id,
            code,
            reason,
        }) => {
            link.refused.fetch_add(1, Ordering::Relaxed);
            tracing::warn!(?tunnel_id, code, reason, "the core refused a tunnel");
            if let Some(id) = tunnel_id {
                refuse(&mut client, id, &refusal(Code::parse(&code), reason)).await;
            }
            return;
        }
        other => {
            tracing::warn!(answer = ?other, "the core couldn't check a tunnel request");
            return;
        }
    };
    let outcome = async {
        if !link.is_enabled() {
            return Err(refusal(
                Code::Disabled,
                "Huxley has switched this device's tunnels off",
            ));
        }
        let permit = link
            .permits
            .clone()
            .try_acquire_owned()
            .map_err(|_| refusal(Code::Busy, "too many tunnels are open on this device"))?;
        let stream = connect(&link, &target).await?;
        Ok((permit, stream))
    }
    .await;
    let (permit, stream) = match outcome {
        Ok(v) => v,
        Err(r) => {
            link.refused.fetch_add(1, Ordering::Relaxed);
            tracing::warn!(%tunnel_id, %target, code = %r.code, reason = r.message, "tunnel refused");
            refuse(&mut client, tunnel_id, &r).await;
            ended(
                &socket,
                Request::TunnelEnded {
                    tunnel_id,
                    outcome: r.code.as_str().into(),
                    peer: None,
                    bytes_up: 0,
                    bytes_down: 0,
                    millis: millis(started),
                    reason: r.message,
                },
            )
            .await;
            return;
        }
    };
    link.opened.fetch_add(1, Ordering::Relaxed);
    let peer = stream
        .peer_addr()
        .map_or_else(|_| String::new(), |a| a.to_string());
    tracing::info!(%tunnel_id, %target, %peer, "tunnel open");
    let idle = Duration::from_secs(u64::from(link.settings.idle_timeout_secs));
    let lifetime = Duration::from_secs(u64::from(link.settings.max_lifetime_secs));
    let stop = Stops {
        agent: stop,
        switched_off: closer,
        half_closed: link.half_closed.clone(),
    };
    let (up, down, reason) =
        pipe(&mut client, tunnel_id, &peer, stream, idle, lifetime, &stop).await;
    drop(permit);
    tracing::info!(%tunnel_id, up, down, reason, "tunnel closed");
    ended(
        &socket,
        Request::TunnelEnded {
            tunnel_id,
            outcome: "closed".into(),
            peer: Some(peer),
            bytes_up: up,
            bytes_down: down,
            millis: millis(started),
            reason: reason.into(),
        },
    )
    .await;
}

fn millis(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// What ends a tunnel from outside: the agent stopping, or Huxley
/// switching the device's tunnels off. And the count of half-closed
/// tunnels it's in while one side has closed.
struct Stops {
    agent: CancellationToken,
    switched_off: CancellationToken,
    half_closed: HalfClosedSet,
}

/// The tunnels half-closed now, by id, with when each half-closed.
type HalfClosedSet = Arc<Mutex<HashMap<Uuid, Instant>>>;

/// How many tunnels have been half-closed for longer than
/// [`HALF_CLOSED_SHOWN`] at `now`.
fn held_half_closed(set: &HalfClosedSet, now: Instant) -> u32 {
    set.lock().map_or(0, |set| {
        let held = set
            .values()
            .filter(|since| now.saturating_duration_since(**since) >= HALF_CLOSED_SHOWN)
            .count();
        u32::try_from(held).unwrap_or(u32::MAX)
    })
}

/// Keeps a tunnel in the half-closed set from its first `Close` until it
/// ends.
struct HalfClosed<'a> {
    set: &'a HalfClosedSet,
    tunnel_id: Uuid,
    counted: bool,
}

impl HalfClosed<'_> {
    fn mark(&mut self) {
        if !self.counted
            && let Ok(mut set) = self.set.lock()
        {
            self.counted = true;
            set.insert(self.tunnel_id, Instant::now());
        }
    }
}

impl Drop for HalfClosed<'_> {
    fn drop(&mut self) {
        if self.counted
            && let Ok(mut set) = self.set.lock()
        {
            set.remove(&self.tunnel_id);
        }
    }
}

/// Copies bytes between the LAN socket and the gateway stream. Returns
/// the bytes sent up (to Huxley) and down, and why it ended. Reads from
/// either side only as fast as the other takes them, so a slow reader
/// slows the database instead of filling memory.
///
/// Each direction closes on its own, as TCP does (sc-423): the target's
/// EOF is a `Close` up, after every byte before it, and Huxley's `Close`
/// shuts down the socket's write half while the target's answer still
/// comes back. The tunnel ends when the gateway ends the call, once both
/// have closed. Anything else (a stop, a limit, a broken socket) ends the
/// request stream without a `Close`, which the gateway takes as an abort.
#[allow(clippy::too_many_lines)] // one loop, both directions and every stop
async fn pipe(
    client: &mut AgentGatewayClient<Channel>,
    tunnel_id: Uuid,
    peer: &str,
    stream: TcpStream,
    idle: Duration,
    lifetime: Duration,
    stop: &Stops,
) -> (u64, u64, &'static str) {
    let (tx, rx) = tokio::sync::mpsc::channel::<TunnelUp>(2);
    let _ = tx
        .send(TunnelUp {
            msg: Some(tunnel_up::Msg::Opened(TunnelOpened {
                tunnel_id: tunnel_id.to_string(),
                peer: peer.to_owned(),
            })),
        })
        .await;
    let mut down = match client
        .tunnel(tokio_stream::wrappers::ReceiverStream::new(rx))
        .await
    {
        Ok(r) => r.into_inner(),
        Err(_) => return (0, 0, "the gateway refused the tunnel stream"),
    };
    // `None` once the target's EOF has gone up: the request stream ends
    // after its last frames.
    let mut tx = Some(tx);
    let (mut read, mut write) = stream.into_split();
    let (mut sent_up, mut sent_down) = (0u64, 0u64);
    // Huxley's Close came: nothing more goes to the target.
    let mut huxley_closed = false;
    // Which side closed first, for the log.
    let mut first: Option<&'static str> = None;
    let mut half_closed = HalfClosed {
        set: &stop.half_closed,
        tunnel_id,
        counted: false,
    };
    let deadline = tokio::time::sleep(lifetime);
    tokio::pin!(deadline);
    let mut buf = vec![0u8; tunnels::MAX_FRAME];
    // Every wait is bounded by the same stops, the lifetime and the idle
    // timeout: a side that stops reading can't hold the tunnel open.
    macro_rules! bounded {
        ($fut:expr, $stalled:expr) => {
            tokio::select! {
                () = stop.agent.cancelled() => Err("the agent stopped"),
                () = stop.switched_off.cancelled() => Err("Huxley switched this device's tunnels off"),
                () = &mut deadline => Err("the tunnel reached its longest lifetime"),
                () = tokio::time::sleep(idle) => Err($stalled),
                r = $fut => Ok(r),
            }
        };
    }
    // Whether the gateway ended the call (then nothing is left to flush).
    let mut ended = false;
    let reason = loop {
        // Once a side has closed, a quiet tunnel ends sooner: a target that
        // closed for good looks like one that only half-closed.
        let idle_timer = tokio::time::sleep(if first.is_some() {
            idle.min(HALF_CLOSED_IDLE)
        } else {
            idle
        });
        tokio::select! {
            () = stop.agent.cancelled() => break "the agent stopped",
            () = stop.switched_off.cancelled() => break "Huxley switched this device's tunnels off",
            () = &mut deadline => break "the tunnel reached its longest lifetime",
            () = idle_timer => break "idle",
            n = read.read(&mut buf), if tx.is_some() => {
                let Some(up) = tx.as_ref() else { continue };
                match n {
                    Ok(0) | Err(_) => {
                        let close = TunnelUp { msg: Some(tunnel_up::Msg::Close(TunnelClose {
                            reason: "the target closed the connection".into(),
                        })) };
                        match bounded!(up.send(close), "the gateway stopped reading") {
                            Ok(Ok(())) => {}
                            Ok(Err(_)) => break "the gateway stream closed",
                            Err(why) => break why,
                        }
                        // Ends the request stream after the Close.
                        tx = None;
                        first.get_or_insert("the target closed the connection");
                        half_closed.mark();
                    }
                    Ok(n) => {
                        sent_up += n as u64;
                        let data = TunnelUp { msg: Some(tunnel_up::Msg::Data(buf[..n].to_vec())) };
                        match bounded!(up.send(data), "the gateway stopped reading") {
                            Ok(Ok(())) => {}
                            Ok(Err(_)) => break "the gateway stream closed",
                            Err(why) => break why,
                        }
                    }
                }
            },
            m = down.message() => if let Ok(Some(msg)) = m {
                match msg.msg {
                    Some(tunnel_down::Msg::Data(bytes)) => {
                        if huxley_closed {
                            break "Huxley sent bytes after closing";
                        }
                        if bytes.len() > tunnels::MAX_FRAME {
                            break "a frame was too large";
                        }
                        sent_down += bytes.len() as u64;
                        match bounded!(write.write_all(&bytes), "the target stopped reading") {
                            Ok(Ok(())) => {}
                            Ok(Err(_)) => break "the target closed the connection",
                            Err(why) => break why,
                        }
                    }
                    Some(tunnel_down::Msg::Close(_)) => {
                        // The target sees EOF; its answer still comes back.
                        huxley_closed = true;
                        let _ = bounded!(write.shutdown(), "the target stopped reading");
                        first.get_or_insert("Huxley closed the tunnel");
                        half_closed.mark();
                    }
                    None => {}
                }
            } else {
                ended = true;
                break match first {
                    Some(first) if huxley_closed && tx.is_none() => first,
                    _ => "the gateway stream closed",
                };
            },
        }
    };
    // Ends the request stream (without a Close if the target hadn't
    // closed: the gateway aborts the tunnel), then lets the gateway end the
    // call. Dropping the call before then would reset it, and h2 drops
    // whatever frames it hasn't written yet with it.
    drop(tx);
    if !ended && !stop.agent.is_cancelled() && !stop.switched_off.is_cancelled() {
        let _ = tokio::time::timeout(LINGER, async {
            while let Ok(Some(_)) = down.message().await {}
        })
        .await;
    }
    let _ = tokio::time::timeout(Duration::from_secs(5), write.shutdown()).await;
    (sent_up, sent_down, reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link() -> Arc<TunnelLink> {
        let settings: TunnelSettings =
            toml::from_str("allow = [\"127.0.0.1:5432\"]").expect("settings");
        TunnelLink::new(settings, None)
    }

    /// sc-434: a tunnel only briefly half-closed (every tunnel, as it
    /// closes) isn't counted; one held that way is.
    #[test]
    fn only_tunnels_held_half_closed_are_counted() {
        let set = HalfClosedSet::default();
        {
            let mut guard = HalfClosed {
                set: &set,
                tunnel_id: Uuid::now_v7(),
                counted: false,
            };
            guard.mark();
            guard.mark();
            let now = Instant::now();
            assert_eq!(held_half_closed(&set, now), 0, "just half-closed");
            assert_eq!(held_half_closed(&set, now + HALF_CLOSED_SHOWN), 1);
            let mut other = HalfClosed {
                set: &set,
                tunnel_id: Uuid::now_v7(),
                counted: false,
            };
            other.mark();
            let later = Instant::now() + HALF_CLOSED_SHOWN;
            assert_eq!(held_half_closed(&set, later), 2);
        }
        assert_eq!(
            held_half_closed(&set, Instant::now() + HALF_CLOSED_SHOWN),
            0,
            "ended"
        );
    }

    /// sc-395: a fresh connection's link doesn't know yet whether Huxley
    /// has its tunnels on, so the control stream (which makes the device
    /// findable) waits for the first heartbeat answer instead of offering
    /// opens it would refuse as switched off.
    #[tokio::test]
    async fn the_control_stream_waits_for_huxleys_first_answer() {
        let link = link();
        assert!(link.may_open());
        assert!(!link.is_enabled());
        let waiting = tokio::spawn({
            let link = link.clone();
            async move { link.answered().await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!waiting.is_finished(), "answered before any heartbeat");
        link.set_enabled(true);
        tokio::time::timeout(Duration::from_secs(5), waiting)
            .await
            .expect("answered once Huxley said so")
            .unwrap();
        assert!(link.is_enabled());
        // Switched off: still an answer (the stream stays; opens refuse).
        link.set_enabled(false);
        assert!(!link.is_enabled());
        tokio::time::timeout(Duration::from_secs(5), link.answered())
            .await
            .expect("an off answer is an answer");
    }
}
