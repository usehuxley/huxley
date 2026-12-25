//! The relay (ADR-138): on a device with `[relay]` in its config, the relay
//! process (`huxley-agent relay`) accepts HTTP `CONNECT` tunnels on the LAN
//! and forwards them to this device's own gateway, and nowhere else.
//!
//! It runs as its own account (sc-251), apart from the network process: it
//! can't reach the core, so a bug in the code that faces the LAN can't get
//! the device's TLS handshakes signed. It learns what to do from the
//! network process over the relay socket ([`RelayLink`] on that side):
//! where to listen, the gateway, and whether the gateway lets it forward.
//!
//! It never terminates TLS: agents do their TLS handshake with the gateway
//! through the tunnel, so the relay sees only ciphertext. It reads one
//! bounded request head, then copies bytes both ways without parsing them.
//! It forwards only while the gateway says it may (it reports itself in the
//! device's heartbeat), and logs connections without their contents.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use huxley_agent_proto::client::Route;
use huxley_agent_proto::proxy_auth::{self, ProxyAuth};
use huxley_agent_proto::tunnel;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::config::RelaySettings;
use crate::ipc::{RelayCounters, RelayProxy, RelayRequest, RelayResponse, read_frame, write_frame};

/// How long the relay waits for the gateway to accept a connection.
const GATEWAY_TIMEOUT: Duration = Duration::from_secs(10);

/// A network in CIDR form (`10.0.0.0/8`, `fd00::/8`, or a bare address).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cidr {
    network: IpAddr,
    prefix: u8,
}

impl Cidr {
    pub fn parse(text: &str) -> Option<Self> {
        let (addr, prefix) = match text.trim().split_once('/') {
            Some((a, p)) => (a.parse::<IpAddr>().ok()?, Some(p.parse::<u8>().ok()?)),
            None => (text.trim().parse::<IpAddr>().ok()?, None),
        };
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let prefix = prefix.unwrap_or(max);
        (prefix <= max).then_some(Self {
            network: addr,
            prefix,
        })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        let ip = match ip {
            IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(ip, IpAddr::V4),
            v4 @ IpAddr::V4(_) => v4,
        };
        match (self.network, ip) {
            (IpAddr::V4(n), IpAddr::V4(a)) => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(self.prefix))
                    .unwrap_or(0);
                u32::from(n) & mask == u32::from(a) & mask
            }
            (IpAddr::V6(n), IpAddr::V6(a)) => {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(self.prefix))
                    .unwrap_or(0);
                u128::from(n) & mask == u128::from(a) & mask
            }
            _ => false,
        }
    }
}

/// The relay's switch and counters, shared with the heartbeat.
#[derive(Debug)]
pub struct RelayState {
    settings: RelaySettings,
    allow: Vec<Cidr>,
    /// Whether the gateway last said this device may relay. Starts off.
    enabled: watch::Sender<bool>,
    device_id: Mutex<Option<Uuid>>,
    active: AtomicU32,
    accepted: AtomicU64,
    refused: AtomicU64,
    per_source: Mutex<HashMap<IpAddr, u32>>,
    /// How to reach the gateway (sc-288), from the network process.
    upstream: Mutex<Upstream>,
}

/// How the relay reaches the gateway: through these proxies in order, then
/// directly if `direct`. Never through another relay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Upstream {
    pub proxies: Vec<RelayProxy>,
    pub direct: bool,
}

impl Default for Upstream {
    fn default() -> Self {
        Self {
            proxies: Vec::new(),
            direct: true,
        }
    }
}

/// Negotiate and NTLM for the configured proxy (sc-300), as the network
/// process does them: with this account, or the relay process's own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProxyNegotiate {
    pub credentials: Option<crate::config::ProxyCredentials>,
}

impl Upstream {
    /// The network process's routes, minus relays. `negotiate` applies to
    /// the configured proxy only, not to system ones.
    pub fn from_routes(routes: &[Route], negotiate: Option<&ProxyNegotiate>) -> Self {
        Self {
            proxies: routes
                .iter()
                .filter_map(|r| match r {
                    Route::Proxy(p) => Some(RelayProxy {
                        address: p.address.clone(),
                        authorization: p.authorization.clone(),
                        negotiate: !p.system && negotiate.is_some(),
                        credentials: negotiate
                            .filter(|_| !p.system)
                            .and_then(|n| n.credentials.clone()),
                    }),
                    Route::Relay(_) | Route::Direct => None,
                })
                .collect(),
            direct: routes.contains(&Route::Direct),
        }
    }
}

/// What a relay reports in its heartbeat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayReport {
    pub listen: String,
    pub max_connections: u32,
    pub max_per_source: u32,
    pub idle_timeout_secs: u32,
    /// Whether the relay process is running and listening.
    pub listening: bool,
    pub active: u32,
    pub accepted: u64,
    pub refused: u64,
}

impl RelayState {
    pub fn new(settings: RelaySettings) -> Arc<Self> {
        let allow = settings
            .allow
            .iter()
            .filter_map(|c| Cidr::parse(c))
            .collect();
        Arc::new(Self {
            settings,
            allow,
            enabled: watch::channel(false).0,
            device_id: Mutex::new(None),
            active: AtomicU32::new(0),
            accepted: AtomicU64::new(0),
            refused: AtomicU64::new(0),
            per_source: Mutex::new(HashMap::new()),
            upstream: Mutex::new(Upstream::default()),
        })
    }

    /// How to reach the gateway from now on (open tunnels stay as they are).
    pub fn set_upstream(&self, upstream: Upstream) {
        if let Ok(mut u) = self.upstream.lock()
            && *u != upstream
        {
            tracing::info!(
                proxies = %upstream.proxies.iter().map(|p| p.address.as_str()).collect::<Vec<_>>().join(", "),
                direct = upstream.direct,
                "relay reaches the gateway through"
            );
            *u = upstream;
        }
    }

    fn upstream(&self) -> Upstream {
        self.upstream.lock().map(|u| u.clone()).unwrap_or_default()
    }

    pub fn settings(&self) -> &RelaySettings {
        &self.settings
    }

    /// Switches forwarding on or off. Off closes the open tunnels too.
    pub fn set_enabled(&self, on: bool) {
        self.enabled.send_if_modified(|v| {
            let changed = *v != on;
            if changed {
                tracing::info!(
                    enabled = on,
                    "relay switched {}",
                    if on { "on" } else { "off" }
                );
            }
            *v = on;
            changed
        });
    }

    pub fn enabled(&self) -> bool {
        *self.enabled.borrow()
    }

    pub fn set_device(&self, id: Option<Uuid>) {
        if let Ok(mut d) = self.device_id.lock() {
            *d = id;
        }
    }

    fn device(&self) -> Option<Uuid> {
        self.device_id.lock().ok().and_then(|d| *d)
    }

    pub fn report(&self) -> RelayReport {
        report(&self.settings, self.counters())
    }

    /// The counters, for the network process.
    pub fn counters(&self) -> RelayCounters {
        RelayCounters {
            listening: true,
            active: self.active.load(Ordering::Relaxed),
            accepted: self.accepted.load(Ordering::Relaxed),
            refused: self.refused.load(Ordering::Relaxed),
        }
    }

    /// Takes a slot for a connection from `ip`, or says why not.
    fn admit(self: &Arc<Self>, ip: IpAddr) -> Result<Slot, &'static str> {
        if !self.allow.is_empty() && !self.allow.iter().any(|c| c.contains(ip)) {
            return Err("source not allowed");
        }
        let mut per = self.per_source.lock().map_err(|_| "internal error")?;
        if self.active.load(Ordering::Relaxed) >= self.settings.max_connections {
            return Err("too many connections");
        }
        let n = per.entry(ip).or_insert(0);
        if *n >= self.settings.max_per_source {
            return Err("too many connections from this source");
        }
        *n += 1;
        self.active.fetch_add(1, Ordering::Relaxed);
        Ok(Slot {
            state: self.clone(),
            ip,
        })
    }
}

fn report(settings: &RelaySettings, c: RelayCounters) -> RelayReport {
    RelayReport {
        listen: settings.listen.clone(),
        max_connections: settings.max_connections,
        max_per_source: settings.max_per_source,
        idle_timeout_secs: settings.idle_timeout_secs,
        listening: c.listening,
        active: c.active,
        accepted: c.accepted,
        refused: c.refused,
    }
}

/// A connection's place in the counts, given back when it ends.
struct Slot {
    state: Arc<RelayState>,
    ip: IpAddr,
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.state.active.fetch_sub(1, Ordering::Relaxed);
        if let Ok(mut per) = self.state.per_source.lock()
            && let Some(n) = per.get_mut(&self.ip)
        {
            *n -= 1;
            if *n == 0 {
                per.remove(&self.ip);
            }
        }
    }
}

/// Accepts tunnels on `listener` for `gateway` (`host:port`, this
/// device's own) until `stop`.
pub async fn serve(
    listener: TcpListener,
    gateway: String,
    state: Arc<RelayState>,
    stop: CancellationToken,
) {
    tracing::info!(listen = %state.settings.listen, %gateway, "relay listening");
    loop {
        let accepted = tokio::select! {
            () = stop.cancelled() => return,
            accepted = listener.accept() => accepted,
        };
        let (stream, peer) = match accepted {
            Ok(a) => a,
            Err(e) => {
                tracing::warn!(error = %e, "relay accept failed");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let state = state.clone();
        let gateway = gateway.clone();
        let stop = stop.clone();
        tokio::spawn(async move {
            handle(stream, peer, &gateway, &state, &stop).await;
        });
    }
}

async fn refuse(mut stream: TcpStream, status: &str) {
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        let _ = stream
            .write_all(
                format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n")
                    .as_bytes(),
            )
            .await;
        let _ = stream.shutdown().await;
    })
    .await;
}

async fn handle(
    mut stream: TcpStream,
    peer: SocketAddr,
    gateway: &str,
    state: &Arc<RelayState>,
    stop: &CancellationToken,
) {
    let started = Instant::now();
    let refused = |reason: &str| {
        state.refused.fetch_add(1, Ordering::Relaxed);
        tracing::warn!(source = %peer, reason, "relay refused a connection");
    };
    let slot = match state.admit(peer.ip()) {
        Ok(slot) => slot,
        Err(reason) => {
            refused(reason);
            return refuse(stream, "503 Service Unavailable").await;
        }
    };
    if !state.enabled() {
        refused("relay is switched off");
        return refuse(stream, "503 Service Unavailable").await;
    }
    let head = tokio::time::timeout(tunnel::HEAD_TIMEOUT, tunnel::read_head(&mut stream)).await;
    let (head, early) = match head {
        Ok(Ok(h)) => h,
        Ok(Err(e)) => {
            refused(&format!("bad request: {e}"));
            return refuse(stream, "400 Bad Request").await;
        }
        Err(_) => {
            refused("no request in time");
            return refuse(stream, "408 Request Timeout").await;
        }
    };
    let line = head.lines().next().unwrap_or_default();
    let mut parts = line.split(' ');
    let (method, target, version) = (
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
    );
    if !version.starts_with("HTTP/1.") || parts.next().is_some() {
        refused("not an HTTP request");
        return refuse(stream, "400 Bad Request").await;
    }
    if method != "CONNECT" {
        refused("not CONNECT");
        return refuse(stream, "405 Method Not Allowed").await;
    }
    if !tunnel::same_target(target, gateway) {
        let target: String = target.chars().take(100).collect();
        refused(&format!(
            "destination {target:?} isn't this relay's gateway"
        ));
        return refuse(stream, "403 Forbidden").await;
    }
    let upstream = match reach(gateway, &state.upstream()).await {
        Ok(s) => s,
        Err((status, why)) => {
            refused(&why);
            return refuse(stream, status).await;
        }
    };
    let _ = upstream.set_nodelay(true);
    let _ = stream.set_nodelay(true);
    let name = state
        .device()
        .map(|id| format!("Huxley-Relay: {id}\r\n"))
        .unwrap_or_default();
    if stream
        .write_all(format!("HTTP/1.1 200 Connection Established\r\n{name}\r\n").as_bytes())
        .await
        .is_err()
    {
        return;
    }
    state.accepted.fetch_add(1, Ordering::Relaxed);
    let idle = Duration::from_secs(u64::from(state.settings.idle_timeout_secs));
    let mut off = state.enabled.subscribe();
    let (up, down, why) = pipe(stream, upstream, early, idle, &mut off, stop).await;
    drop(slot);
    tracing::info!(
        source = %peer,
        bytes_up = up,
        bytes_down = down,
        secs = started.elapsed().as_secs(),
        ended = why,
        "relay tunnel closed"
    );
}

/// Connects to `gateway` through each proxy in turn, then directly if
/// allowed (sc-288). On failure, the status to answer and why.
async fn reach(gateway: &str, upstream: &Upstream) -> Result<TcpStream, (&'static str, String)> {
    let mut failures = Vec::new();
    // Answer 504 only when every route timed out.
    let mut timeouts = 0;
    for proxy in &upstream.proxies {
        // Negotiate and NTLM tokens from this process's platform (sc-300):
        // SSPI or GSSAPI as the relay's own account, or the configured one.
        let auth = proxy.negotiate.then(|| {
            Arc::new(crate::proxy_auth::SystemAuth::new(
                proxy.credentials.clone(),
            )) as Arc<dyn ProxyAuth>
        });
        let host = huxley_agent_proto::client::Proxy::configured(proxy.address.as_str());
        let attempt = tokio::time::timeout(GATEWAY_TIMEOUT, async {
            let connect = || TcpStream::connect(&proxy.address);
            let (tcp, _) = proxy_auth::open(
                connect,
                gateway,
                host.host(),
                proxy.authorization.as_deref(),
                auth.as_ref(),
            )
            .await
            .map_err(std::io::Error::other)?;
            Ok::<_, std::io::Error>(tcp)
        })
        .await;
        match attempt {
            Ok(Ok(tcp)) => return Ok(tcp),
            Ok(Err(e)) => failures.push(format!("proxy {}: {e}", proxy.address)),
            Err(_) => {
                timeouts += 1;
                failures.push(format!("proxy {}: no answer in time", proxy.address));
            }
        }
    }
    if upstream.direct {
        match tokio::time::timeout(GATEWAY_TIMEOUT, TcpStream::connect(gateway)).await {
            Ok(Ok(tcp)) => return Ok(tcp),
            Ok(Err(e)) => failures.push(format!("direct: {e}")),
            Err(_) => {
                timeouts += 1;
                failures.push("direct: no answer in time".into());
            }
        }
    }
    if failures.is_empty() {
        return Err((
            "502 Bad Gateway",
            "no route to the gateway (no proxy, and direct = false)".into(),
        ));
    }
    let status = if timeouts == failures.len() {
        "504 Gateway Timeout"
    } else {
        "502 Bad Gateway"
    };
    Err((
        status,
        format!("gateway unreachable: {}", failures.join("; ")),
    ))
}

/// Copies bytes both ways until either side closes, nothing moves for
/// `idle`, the relay is switched off, or `stop`. Returns the bytes sent
/// each way and why it ended.
async fn pipe(
    mut agent: TcpStream,
    mut gateway: TcpStream,
    early: Vec<u8>,
    idle: Duration,
    off: &mut watch::Receiver<bool>,
    stop: &CancellationToken,
) -> (u64, u64, &'static str) {
    let (mut up, mut down) = (0u64, 0u64);
    if !early.is_empty() {
        if gateway.write_all(&early).await.is_err() {
            return (0, 0, "gateway closed");
        }
        up += early.len() as u64;
    }
    let mut a = vec![0u8; 16 * 1024];
    let mut g = vec![0u8; 16 * 1024];
    let why = loop {
        tokio::select! {
            () = stop.cancelled() => break "stopping",
            changed = off.changed() => {
                if changed.is_err() || !*off.borrow() {
                    break "relay switched off";
                }
            }
            () = tokio::time::sleep(idle) => break "idle",
            n = agent.read(&mut a) => match n {
                Ok(0) | Err(_) => break "agent closed",
                Ok(n) => {
                    if gateway.write_all(&a[..n]).await.is_err() {
                        break "gateway closed";
                    }
                    up += n as u64;
                }
            },
            n = gateway.read(&mut g) => match n {
                Ok(0) | Err(_) => break "gateway closed",
                Ok(n) => {
                    if agent.write_all(&g[..n]).await.is_err() {
                        break "agent closed";
                    }
                    down += n as u64;
                }
            },
        }
    };
    let _ = agent.shutdown().await;
    let _ = gateway.shutdown().await;
    (up, down, why)
}

/// How often the relay process asks the network process what to do: also
/// how soon it stops forwarding once the gateway says so.
const POLL: Duration = Duration::from_secs(2);

/// Counters older than this mean the relay process isn't running.
const STALE: Duration = Duration::from_secs(30);

/// The network process's side of the relay (sc-251): what the relay
/// process should do, and what it last reported.
#[derive(Debug)]
pub struct RelayLink {
    settings: RelaySettings,
    gateway: String,
    enabled: std::sync::atomic::AtomicBool,
    device_id: Mutex<Option<Uuid>>,
    heard: Mutex<Option<(Instant, RelayCounters)>>,
    upstream: Mutex<Upstream>,
}

impl RelayLink {
    pub fn new(settings: RelaySettings, gateway: String) -> Arc<Self> {
        Arc::new(Self {
            settings,
            gateway,
            enabled: std::sync::atomic::AtomicBool::new(false),
            device_id: Mutex::new(None),
            heard: Mutex::new(None),
            upstream: Mutex::new(Upstream::default()),
        })
    }

    /// The network process's own routes to the gateway, for the relay
    /// process to use minus the relays (sc-288), with Negotiate and NTLM
    /// for the configured proxy when the network process does them
    /// (sc-300).
    pub fn set_routes(&self, routes: &[Route], negotiate: Option<&ProxyNegotiate>) {
        if let Ok(mut u) = self.upstream.lock() {
            *u = Upstream::from_routes(routes, negotiate);
        }
    }

    /// Whether the relay may forward (the gateway's say, from the
    /// heartbeat). The relay process picks it up within [`POLL`].
    pub fn set_enabled(&self, on: bool) {
        if self.enabled.swap(on, Ordering::Relaxed) != on {
            tracing::info!(
                enabled = on,
                "relay switched {}",
                if on { "on" } else { "off" }
            );
        }
    }

    pub fn set_device(&self, id: Option<Uuid>) {
        if let Ok(mut d) = self.device_id.lock() {
            *d = id;
        }
    }

    /// What to put in the heartbeat: the settings from the config, and the
    /// relay process's counters (not listening, if it hasn't been heard
    /// from lately).
    pub fn report(&self) -> RelayReport {
        let heard = self.heard.lock().ok().and_then(|h| *h);
        let counters = match heard {
            Some((at, c)) if at.elapsed() < STALE => c,
            Some((_, c)) => RelayCounters {
                listening: false,
                active: 0,
                ..c
            },
            None => RelayCounters::default(),
        };
        report(&self.settings, counters)
    }

    fn heard(&self, counters: RelayCounters) {
        if let Ok(mut h) = self.heard.lock() {
            *h = Some((Instant::now(), counters));
        }
    }

    fn state(&self) -> RelayResponse {
        let upstream = self.upstream.lock().map(|u| u.clone()).unwrap_or_default();
        RelayResponse::State {
            settings: self.settings.clone(),
            gateway: self.gateway.clone(),
            device_id: self.device_id.lock().ok().and_then(|d| *d),
            enabled: self.enabled.load(Ordering::Relaxed),
            proxies: upstream.proxies,
            direct: upstream.direct,
        }
    }
}

/// Answers the relay process on `listener` until `stop` (the network
/// process's side). Anyone else who connects is dropped.
pub async fn serve_link(
    mut listener: crate::transport::Listener,
    link: Arc<RelayLink>,
    stop: CancellationToken,
) {
    loop {
        let accepted = tokio::select! {
            () = stop.cancelled() => return,
            accepted = listener.accept() => accepted,
        };
        let (mut stream, allowed) = match accepted {
            Ok(a) => a,
            Err(e) => {
                tracing::warn!(error = %e, "relay socket accept failed");
                tokio::time::sleep(Duration::from_millis(500)).await;
                continue;
            }
        };
        if !allowed {
            tracing::warn!("refused a connection to the relay socket from another user");
            continue;
        }
        let link = link.clone();
        let stop = stop.clone();
        tokio::spawn(async move {
            loop {
                let request = tokio::select! {
                    () = stop.cancelled() => return,
                    r = tokio::time::timeout(STALE, read_frame::<RelayRequest>(&mut stream)) => r,
                };
                let Ok(Ok(RelayRequest::Poll { counters })) = request else {
                    return;
                };
                link.heard(counters);
                if write_frame(&mut stream, &link.state()).await.is_err() {
                    return;
                }
            }
        });
    }
}

/// The listener the relay process has open.
struct Listening {
    settings: RelaySettings,
    gateway: String,
    state: Arc<RelayState>,
    stop: CancellationToken,
}

/// `huxley-agent relay`: asks the network process (on `socket`) what to do,
/// and listens and forwards accordingly, until `stop`. `net_uid` is the
/// network process's uid (Unix): the socket must be its (or ours).
pub async fn run(
    socket: PathBuf,
    net_uid: Option<u32>,
    stop: CancellationToken,
) -> anyhow::Result<()> {
    let mut listening: Option<Listening> = None;
    let mut said_waiting = false;
    let mut backoff = Duration::from_secs(1);
    while !stop.is_cancelled() {
        match crate::transport::connect(&socket).await {
            Err(e) => {
                if !said_waiting {
                    tracing::info!(socket = %socket.display(), error = %e,
                        "waiting for the network process (is [relay] in the agent's config?)");
                    said_waiting = true;
                }
            }
            Ok(mut stream) => {
                if crate::transport::peer_is(&stream, net_uid) {
                    said_waiting = false;
                    backoff = Duration::from_secs(1);
                    if let Err(e) = talk(&mut stream, &mut listening, &stop).await {
                        tracing::warn!(error = %e, "lost the network process");
                    }
                } else {
                    tracing::error!(socket = %socket.display(),
                        "the relay socket isn't the network process's: not using it");
                }
                // Without the network process, nothing says it may forward.
                if let Some(l) = &listening {
                    l.state.set_enabled(false);
                }
            }
        }
        tokio::select! {
            () = stop.cancelled() => break,
            () = tokio::time::sleep(backoff) => {}
        }
        backoff = (backoff * 2).min(Duration::from_secs(30));
    }
    if let Some(l) = listening {
        l.stop.cancel();
    }
    Ok(())
}

/// Polls the network process until the connection fails or `stop`.
async fn talk(
    stream: &mut crate::transport::Stream,
    listening: &mut Option<Listening>,
    stop: &CancellationToken,
) -> anyhow::Result<()> {
    let mut bind_tried: Option<Instant> = None;
    loop {
        let counters = listening
            .as_ref()
            .map(|l| l.state.counters())
            .unwrap_or_default();
        write_frame(stream, &RelayRequest::Poll { counters }).await?;
        let RelayResponse::State {
            settings,
            gateway,
            device_id,
            enabled,
            proxies,
            direct,
        } = tokio::time::timeout(Duration::from_secs(10), read_frame(stream))
            .await
            .map_err(|_| anyhow::anyhow!("the network process didn't answer"))??;
        settings.check()?;
        let current = listening
            .as_ref()
            .is_some_and(|l| l.settings == settings && l.gateway == gateway);
        if !current {
            if let Some(old) = listening.take() {
                old.stop.cancel();
            }
            if bind_tried.is_none_or(|t| t.elapsed() >= Duration::from_secs(30)) {
                bind_tried = Some(Instant::now());
                match TcpListener::bind(&settings.listen).await {
                    Ok(listener) => {
                        let state = RelayState::new(settings.clone());
                        let own = stop.child_token();
                        tokio::spawn(serve(listener, gateway.clone(), state.clone(), own.clone()));
                        *listening = Some(Listening {
                            settings,
                            gateway,
                            state,
                            stop: own,
                        });
                    }
                    Err(e) => {
                        tracing::error!(listen = %settings.listen, error = %e, "the relay can't listen");
                    }
                }
            }
        }
        if let Some(l) = listening.as_ref() {
            l.state.set_device(device_id);
            l.state.set_upstream(Upstream { proxies, direct });
            l.state.set_enabled(enabled);
        }
        tokio::select! {
            () = stop.cancelled() => return Ok(()),
            () = tokio::time::sleep(POLL) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn networks_match_addresses() {
        let lan = Cidr::parse("10.0.0.0/8").unwrap();
        assert!(lan.contains("10.20.30.40".parse().unwrap()));
        assert!(!lan.contains("11.0.0.1".parse().unwrap()));
        // IPv4 clients on a dual-stack socket arrive as mapped addresses.
        assert!(lan.contains("::ffff:10.1.2.3".parse().unwrap()));
        let one = Cidr::parse("192.168.1.5").unwrap();
        assert!(one.contains("192.168.1.5".parse().unwrap()));
        assert!(!one.contains("192.168.1.6".parse().unwrap()));
        let any = Cidr::parse("0.0.0.0/0").unwrap();
        assert!(any.contains("8.8.8.8".parse().unwrap()));
        let v6 = Cidr::parse("fd00::/8").unwrap();
        assert!(v6.contains("fd12::1".parse().unwrap()));
        assert!(!v6.contains("fe80::1".parse().unwrap()));
        assert!(!v6.contains("10.0.0.1".parse().unwrap()));
        for bad in ["10.0.0.0/33", "fd00::/129", "nope", "10.0.0.0/x", ""] {
            assert!(Cidr::parse(bad).is_none(), "{bad}");
        }
    }

    fn settings(allow: &[&str], per_source: u32) -> RelaySettings {
        RelaySettings {
            listen: "127.0.0.1:0".into(),
            max_connections: 8,
            max_per_source: per_source,
            idle_timeout_secs: 10,
            allow: allow.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    /// An echo server standing in for the gateway, counting connections.
    async fn echo() -> (String, Arc<AtomicU32>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let count = Arc::new(AtomicU32::new(0));
        let seen = count.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                seen.fetch_add(1, Ordering::Relaxed);
                tokio::spawn(async move {
                    let (mut r, mut w) = s.split();
                    let _ = tokio::io::copy(&mut r, &mut w).await;
                });
            }
        });
        (address, count)
    }

    async fn start(
        gateway: &str,
        settings: RelaySettings,
    ) -> (String, Arc<RelayState>, CancellationToken) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let state = RelayState::new(settings);
        state.set_device(Some(Uuid::nil()));
        state.set_enabled(true);
        let stop = CancellationToken::new();
        tokio::spawn(serve(
            listener,
            gateway.to_owned(),
            state.clone(),
            stop.clone(),
        ));
        (address, state, stop)
    }

    async fn settle(state: &RelayState, active: u32) {
        for _ in 0..100 {
            if state.report().active == active {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("still {} tunnels open", state.report().active);
    }

    async fn ask(relay: &str, request: &str) -> (TcpStream, String) {
        let mut s = TcpStream::connect(relay).await.unwrap();
        s.write_all(request.as_bytes()).await.unwrap();
        let mut head = Vec::new();
        let mut b = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") && s.read(&mut b).await.unwrap() == 1 {
            head.push(b[0]);
        }
        (s, String::from_utf8(head).unwrap())
    }

    #[tokio::test]
    async fn the_relay_forwards_only_to_its_gateway() {
        let (gateway, connections) = echo().await;
        let (relay, state, stop) = start(&gateway, settings(&[], 4)).await;

        let (_, head) = ask(&relay, "CONNECT evil.example.com:443 HTTP/1.1\r\n\r\n").await;
        assert!(head.starts_with("HTTP/1.1 403"), "{head}");
        let (_, head) = ask(&relay, "GET http://evil.example.com/ HTTP/1.1\r\n\r\n").await;
        assert!(head.starts_with("HTTP/1.1 405"), "{head}");
        let (_, head) = ask(&relay, "CONNECT 127.0.0.1:1 HTTP/1.1\r\n\r\n").await;
        assert!(head.starts_with("HTTP/1.1 403"), "{head}");
        let (_, head) = ask(&relay, "nonsense\r\n\r\n").await;
        assert!(head.starts_with("HTTP/1.1 400"), "{head}");
        assert_eq!(
            connections.load(Ordering::Relaxed),
            0,
            "nothing reached anywhere"
        );

        // Its own gateway: a tunnel, named after the relay, carrying bytes.
        let (mut s, head) = ask(
            &relay,
            &format!("CONNECT {gateway} HTTP/1.1\r\nHost: {gateway}\r\n\r\n"),
        )
        .await;
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        assert!(
            head.contains(&format!("Huxley-Relay: {}", Uuid::nil())),
            "{head}"
        );
        s.write_all(b"ping").await.unwrap();
        let mut back = [0u8; 4];
        s.read_exact(&mut back).await.unwrap();
        assert_eq!(&back, b"ping");
        assert_eq!(connections.load(Ordering::Relaxed), 1);
        // The refused connections give their slots back as they finish.
        settle(&state, 1).await;
        let report = state.report();
        assert_eq!((report.active, report.accepted, report.refused), (1, 1, 4));

        // Switched off: the open tunnel closes and new ones are refused.
        state.set_enabled(false);
        let mut rest = Vec::new();
        let n = tokio::time::timeout(Duration::from_secs(5), s.read_to_end(&mut rest))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(n, 0);
        let (_, head) = ask(&relay, &format!("CONNECT {gateway} HTTP/1.1\r\n\r\n")).await;
        assert!(head.starts_with("HTTP/1.1 503"), "{head}");
        stop.cancel();
    }

    #[tokio::test]
    async fn the_relay_enforces_its_limits() {
        let (gateway, _) = echo().await;
        // Only another network may connect.
        let (relay, state, stop) = start(&gateway, settings(&["10.0.0.0/8"], 4)).await;
        let (_, head) = ask(&relay, &format!("CONNECT {gateway} HTTP/1.1\r\n\r\n")).await;
        assert!(head.starts_with("HTTP/1.1 503"), "{head}");
        assert_eq!(state.report().refused, 1);
        stop.cancel();

        // One tunnel per source.
        let (relay, state, stop) = start(&gateway, settings(&["127.0.0.0/8"], 1)).await;
        let (first, head) = ask(&relay, &format!("CONNECT {gateway} HTTP/1.1\r\n\r\n")).await;
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        let (_, head) = ask(&relay, &format!("CONNECT {gateway} HTTP/1.1\r\n\r\n")).await;
        assert!(head.starts_with("HTTP/1.1 503"), "{head}");
        drop(first);
        // The slot comes back once the first tunnel ends.
        settle(&state, 0).await;
        let (_, head) = ask(&relay, &format!("CONNECT {gateway} HTTP/1.1\r\n\r\n")).await;
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        // That tunnel was dropped above. Wait for its slot, or the next
        // connection is refused (503) before its head is read, and closing
        // with unread bytes resets the socket (an empty answer on macOS).
        settle(&state, 0).await;

        // A head that never ends is cut off.
        let mut s = TcpStream::connect(&relay).await.unwrap();
        // One byte too many, so the relay has read it all when it answers.
        s.write_all(&vec![b'a'; tunnel::MAX_HEAD + 1])
            .await
            .unwrap();
        let mut answer = String::new();
        let _ = s.read_to_string(&mut answer).await;
        assert!(answer.starts_with("HTTP/1.1 400"), "{answer}");
        stop.cancel();
    }

    /// A `CONNECT` proxy that wants `Basic dTpw` and records the targets
    /// it was asked for.
    async fn proxy() -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let seen = seen.clone();
                tokio::spawn(async move {
                    let Ok((head, _)) = tunnel::read_head(&mut s).await else {
                        return;
                    };
                    let target = head.split(' ').nth(1).unwrap_or_default().to_owned();
                    seen.lock().unwrap().push(target.clone());
                    if !head.contains("Proxy-Authorization: Basic dTpw\r\n") {
                        let _ = s
                            .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n")
                            .await;
                        return;
                    }
                    let mut up = TcpStream::connect(&target).await.unwrap();
                    s.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
                    let _ = tokio::io::copy_bidirectional(&mut s, &mut up).await;
                });
            }
        });
        (address, asked)
    }

    #[test]
    fn the_relay_uses_the_network_process_routes_minus_relays() {
        let p = |a: &str, auth: Option<&str>, system| {
            Route::Proxy(huxley_agent_proto::client::Proxy {
                address: a.into(),
                authorization: auth.map(str::to_owned),
                system,
            })
        };
        let routes = [
            Route::Relay("r:1".into()),
            p("p:1", Some("Basic x"), false),
            p("q:2", None, true),
            Route::Direct,
        ];
        let up = Upstream::from_routes(&routes, None);
        assert_eq!(
            up.proxies,
            [
                RelayProxy {
                    address: "p:1".into(),
                    authorization: Some("Basic x".into()),
                    negotiate: false,
                    credentials: None,
                },
                RelayProxy {
                    address: "q:2".into(),
                    authorization: None,
                    negotiate: false,
                    credentials: None,
                }
            ]
        );
        assert!(up.direct);
        // Negotiate and the account go to the configured proxy only, never
        // to a system one (sc-300).
        let alice = crate::config::ProxyCredentials {
            username: "CORP\\alice".into(),
            password: "pw".into(),
        };
        let up = Upstream::from_routes(
            &routes,
            Some(&ProxyNegotiate {
                credentials: Some(alice.clone()),
            }),
        );
        assert!(up.proxies[0].negotiate);
        assert_eq!(up.proxies[0].credentials.as_ref(), Some(&alice));
        assert!(!up.proxies[1].negotiate);
        assert!(up.proxies[1].credentials.is_none());
        assert!(!format!("{:?}", up.proxies[0]).contains("pw\""));
        let up = Upstream::from_routes(&[Route::Relay("r:1".into())], None);
        assert!(up.proxies.is_empty() && !up.direct);
        assert!(!format!("{:?}", p("p:1", Some("Basic secret"), false)).contains("secret"));
    }

    /// A `CONNECT` proxy that wants NTLM as `CORP\alice` (sc-300): it
    /// sends a challenge for the agent's `NEGOTIATE`, and opens the tunnel
    /// for an `AUTHENTICATE` that names alice, on the same connection.
    #[cfg(not(windows))]
    async fn ntlm_proxy() -> (String, Arc<AtomicU32>) {
        use base64::Engine as _;
        use base64::engine::general_purpose::STANDARD;
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let opened = Arc::new(AtomicU32::new(0));
        let count = opened.clone();
        let challenge = {
            let mut m = b"NTLMSSP\0".to_vec();
            m.extend_from_slice(&2u32.to_le_bytes());
            m.extend_from_slice(&[0, 0, 0, 0, 48, 0, 0, 0]);
            m.extend_from_slice(&0x0000_0201u32.to_le_bytes());
            m.extend_from_slice(&[7; 8]);
            m.extend_from_slice(&[0; 8]);
            STANDARD.encode(m)
        };
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let (count, challenge) = (count.clone(), challenge.clone());
                tokio::spawn(async move {
                    loop {
                        let Ok((head, _)) = tunnel::read_head(&mut s).await else {
                            return;
                        };
                        let token = head.lines().find_map(|l| {
                            l.strip_prefix("Proxy-Authorization: NTLM ")
                                .and_then(|t| STANDARD.decode(t.trim()).ok())
                        });
                        let reply = match token {
                            Some(t) if t.get(8) == Some(&1) => format!(
                                "HTTP/1.1 407 Proxy Authentication Required\r\n\
                                 Proxy-Authenticate: NTLM {challenge}\r\nContent-Length: 0\r\n\r\n"
                            ),
                            Some(t)
                                if t.get(8) == Some(&3)
                                    && t.windows(10).any(|w| w == b"a\0l\0i\0c\0e\0") =>
                            {
                                let target = head.split(' ').nth(1).unwrap_or_default().to_owned();
                                let mut up = TcpStream::connect(&target).await.unwrap();
                                s.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
                                count.fetch_add(1, Ordering::Relaxed);
                                let _ = tokio::io::copy_bidirectional(&mut s, &mut up).await;
                                return;
                            }
                            _ => "HTTP/1.1 407 Proxy Authentication Required\r\n\
                                  Proxy-Authenticate: NTLM\r\nContent-Length: 0\r\n\r\n"
                                .to_owned(),
                        };
                        if s.write_all(reply.as_bytes()).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });
        (address, opened)
    }

    /// The relay's own route through a proxy that wants NTLM (sc-300):
    /// with the configured account it gets through; without Negotiate
    /// allowed (a system proxy's case), it doesn't.
    #[cfg(not(windows))]
    #[tokio::test]
    async fn the_relay_answers_its_proxys_ntlm_challenge() {
        let (gateway, _) = echo().await;
        let (proxy, opened) = ntlm_proxy().await;
        let (relay, state, stop) = start(&gateway, settings(&[], 4)).await;
        let via = |negotiate| Upstream {
            proxies: vec![RelayProxy {
                address: proxy.clone(),
                authorization: None,
                negotiate,
                credentials: Some(crate::config::ProxyCredentials {
                    username: "CORP\\alice".into(),
                    password: "pw".into(),
                }),
            }],
            direct: false,
        };
        let connect = format!("CONNECT {gateway} HTTP/1.1\r\n\r\n");
        state.set_upstream(via(false));
        let (_, head) = ask(&relay, &connect).await;
        assert!(head.starts_with("HTTP/1.1 502"), "{head}");
        state.set_upstream(via(true));
        let (mut s, head) = ask(&relay, &connect).await;
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        s.write_all(b"ping").await.unwrap();
        let mut back = [0u8; 4];
        s.read_exact(&mut back).await.unwrap();
        assert_eq!(&back, b"ping");
        assert_eq!(opened.load(Ordering::Relaxed), 1);
        stop.cancel();
    }

    #[tokio::test]
    async fn the_relay_reaches_the_gateway_through_a_proxy() {
        let (gateway, connections) = echo().await;
        let (proxy, asked) = proxy().await;
        let (relay, state, stop) = start(&gateway, settings(&[], 4)).await;
        let via = |authorization: Option<&str>, direct| Upstream {
            proxies: vec![RelayProxy {
                address: proxy.clone(),
                authorization: authorization.map(str::to_owned),
                negotiate: false,
                credentials: None,
            }],
            direct,
        };
        let connect = format!("CONNECT {gateway} HTTP/1.1\r\n\r\n");

        // The proxy refuses, and there's no direct route: 502.
        state.set_upstream(via(None, false));
        let (_, head) = ask(&relay, &connect).await;
        assert!(head.starts_with("HTTP/1.1 502"), "{head}");
        assert_eq!(connections.load(Ordering::Relaxed), 0);

        // With credentials, through the proxy.
        state.set_upstream(via(Some("Basic dTpw"), false));
        let (mut s, head) = ask(&relay, &connect).await;
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        s.write_all(b"ping").await.unwrap();
        let mut back = [0u8; 4];
        s.read_exact(&mut back).await.unwrap();
        assert_eq!(&back, b"ping");
        assert_eq!(*asked.lock().unwrap(), [gateway.clone(), gateway.clone()]);
        drop(s);
        settle(&state, 0).await;

        // A proxy that refuses falls back to direct when allowed.
        state.set_upstream(via(None, true));
        let (_, head) = ask(&relay, &connect).await;
        assert!(head.starts_with("HTTP/1.1 200"), "{head}");
        assert_eq!(asked.lock().unwrap().len(), 3);

        // No proxies and direct off: nowhere to go.
        state.set_upstream(Upstream {
            proxies: Vec::new(),
            direct: false,
        });
        let (_, head) = ask(&relay, &connect).await;
        assert!(head.starts_with("HTTP/1.1 502"), "{head}");
        stop.cancel();
    }

    /// The relay process and the network process's side of it (sc-251):
    /// the listener opens when the network process says where, forwards
    /// only while it says so, and its counters come back for the heartbeat.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_relay_process_does_what_the_network_process_says() {
        let (gateway, _) = echo().await;
        let listen = {
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            l.local_addr().unwrap().to_string()
        };
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("relay/relay.sock");
        let mut s = settings(&[], 4);
        s.listen.clone_from(&listen);
        let link = RelayLink::new(s, gateway.clone());
        link.set_device(Some(Uuid::nil()));
        let stop = CancellationToken::new();
        let listener = crate::transport::bind_relay(&socket, None).unwrap();
        tokio::spawn(serve_link(listener, link.clone(), stop.clone()));
        assert!(!link.report().listening, "not heard from yet");
        tokio::spawn(run(socket, None, stop.clone()));

        let connect = format!("CONNECT {gateway} HTTP/1.1\r\n\r\n");
        let wait = |want: &'static str| {
            let (listen, connect) = (listen.clone(), connect.clone());
            async move {
                for _ in 0..100 {
                    if let Ok(mut s) = TcpStream::connect(&listen).await {
                        s.write_all(connect.as_bytes()).await.unwrap();
                        let mut head = Vec::new();
                        let mut b = [0u8; 1];
                        while !head.ends_with(b"\r\n\r\n") && s.read(&mut b).await.unwrap_or(0) == 1
                        {
                            head.push(b[0]);
                        }
                        if String::from_utf8_lossy(&head).starts_with(want) {
                            return s;
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                panic!("the relay never answered {want}");
            }
        };
        // Listening, but not allowed to forward yet.
        drop(wait("HTTP/1.1 503").await);
        link.set_enabled(true);
        let mut tunnel = wait("HTTP/1.1 200").await;
        tunnel.write_all(b"ping").await.unwrap();
        let mut back = [0u8; 4];
        tunnel.read_exact(&mut back).await.unwrap();
        assert_eq!(&back, b"ping");
        for _ in 0..100 {
            let r = link.report();
            if r.listening && r.accepted >= 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let r = link.report();
        assert!(r.listening && r.accepted >= 1, "{r:?}");
        assert_eq!(r.listen, listen);

        // Switched off: the tunnel closes within a poll or two.
        link.set_enabled(false);
        let mut rest = Vec::new();
        let n = tokio::time::timeout(Duration::from_secs(10), tunnel.read_to_end(&mut rest))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(n, 0);
        stop.cancel();
    }
}
