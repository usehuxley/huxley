//! Local seams for drivers that open their own sockets (ADR-151, T3).
//!
//! SQL Server and Redis take a tunnel as their stream. The others can't:
//!
//! - **PostgreSQL and MySQL** (`sqlx`) connect to an address or a Unix
//!   socket. The engine opens the tunnel first (so a refusal is the step's
//!   `route` failure, not a driver's I/O error), then binds a Unix socket
//!   in a new private directory (mode 0700, the server's own account),
//!   points the driver at it, accepts exactly one connection and removes
//!   the directory. `sqlx` keeps TLS over Unix sockets, and the real host
//!   name stays the TLS name, so the database's TLS runs end to end.
//! - **MongoDB** (replica sets: the driver dials each member itself) and
//!   the **HTTP stores** (`reqwest`) take a SOCKS5 proxy. The engine runs
//!   one on `127.0.0.1` per routed client, with a random user name and
//!   password only that client knows, and turns each `CONNECT` (the name
//!   unresolved) into a tunnel to that host and port, checked like any
//!   other. It stops when its client is dropped.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value as Json;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::{CancellationToken, DropGuard};
use zeroize::Zeroizing;

use super::route::{Route, Tunnel};
use super::{PoolKey, Target};
use crate::Engine;
use crate::walk::error;

/// How long the driver has to connect to a seam, and a SOCKS client to
/// finish its handshake.
const ACCEPT_TIMEOUT: Duration = Duration::from_secs(10);

/// A Unix socket the driver connects to once, piped into a tunnel. The
/// directory goes when the driver has connected (or didn't in time).
#[derive(Debug)]
pub(crate) struct UnixSeam {
    /// The private directory (PostgreSQL wants this and the port).
    pub(crate) dir: PathBuf,
    /// The socket's path (MySQL wants this).
    pub(crate) path: PathBuf,
}

/// Binds a seam named `file_name` for `tunnel`.
#[cfg(unix)]
pub(crate) fn unix_seam(tunnel: Tunnel, file_name: &str) -> Result<UnixSeam, Json> {
    use std::os::unix::fs::PermissionsExt as _;
    let fail = |e: std::io::Error| error("connection", format!("the local tunnel socket: {e}"));
    let dir = tempfile::Builder::new()
        .prefix("huxley-tunnel-")
        .tempdir()
        .map_err(fail)?;
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).map_err(fail)?;
    let path = dir.path().join(file_name);
    let listener = tokio::net::UnixListener::bind(&path).map_err(fail)?;
    let seam = UnixSeam {
        dir: dir.path().to_owned(),
        path,
    };
    tokio::spawn(async move {
        let accepted = tokio::time::timeout(ACCEPT_TIMEOUT, listener.accept()).await;
        // Nobody else gets in: the listener and its directory go now.
        drop(listener);
        drop(dir);
        if let Ok(Ok((mut local, _))) = accepted {
            let mut tunnel = tunnel;
            splice(&mut local, &mut tunnel).await;
        }
    });
    Ok(seam)
}

/// Copies between the driver's local socket and its tunnel. The driver's
/// EOF is a half-close: the target's answer still comes back. The
/// target's close ends both at once (sc-430): the local socket closes, so
/// a driver sees a closed connection when it next uses it, and the tunnel
/// is let go instead of waiting on an idle pooled connection.
pub(crate) async fn splice<L>(local: &mut L, tunnel: &mut Tunnel)
where
    L: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let (mut local_read, mut local_write) = tokio::io::split(local);
    let (mut tunnel_read, mut tunnel_write) = tokio::io::split(tunnel);
    let up = async {
        let _ = tokio::io::copy(&mut local_read, &mut tunnel_write).await;
        let _ = tunnel_write.shutdown().await;
        // The answer may still come: only the target's side ends this.
        std::future::pending::<()>().await;
    };
    let down = async {
        let _ = tokio::io::copy(&mut tunnel_read, &mut local_write).await;
        let _ = local_write.shutdown().await;
    };
    tokio::select! {
        () = up => {}
        () = down => {}
    }
}

#[cfg(not(unix))]
pub(crate) fn unix_seam(_tunnel: Tunnel, _file_name: &str) -> Result<UnixSeam, Json> {
    Err(super::route::route_error(
        huxley_agent_proto::tunnels::Code::BadRequest,
        "PostgreSQL and MySQL through an agent need a Unix server",
    ))
}

/// How long a routed store's HTTP client and its proxy are kept unused.
const HTTP_IDLE: Duration = Duration::from_secs(300);

/// Routed stores' HTTP clients, each with the proxy it goes through.
pub(crate) type RoutedClients =
    Arc<Mutex<HashMap<PoolKey, (reqwest::Client, Arc<Socks>, Instant)>>>;

/// A local SOCKS5 proxy into tunnels along one route.
pub(crate) struct Socks {
    pub(crate) addr: SocketAddr,
    pub(crate) user: String,
    pub(crate) password: Zeroizing<String>,
    /// Why the last tunnel didn't open: the step's failure, rather than
    /// the driver's "proxy refused".
    last_failure: Arc<Mutex<Option<Json>>>,
    /// The route its tunnels go along, tagged with the step using it.
    route: Route,
    _stop: DropGuard,
}

impl std::fmt::Debug for Socks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Socks")
            .field("addr", &self.addr)
            .finish_non_exhaustive()
    }
}

impl Socks {
    /// `socks5h://user:password@127.0.0.1:port`: names resolved by the
    /// agent, on the client's network.
    pub(crate) fn url(&self) -> Zeroizing<String> {
        Zeroizing::new(format!(
            "socks5h://{}:{}@{}",
            self.user,
            self.password.as_str(),
            self.addr
        ))
    }

    /// The last tunnel failure, if any, taken.
    pub(crate) fn take_failure(&self) -> Option<Json> {
        self.last_failure.lock().ok()?.take()
    }

    /// Tunnels from now on are for `target`'s run and step: the step that
    /// took the pooled client using this proxy.
    pub(crate) fn retag(&self, target: &Target) {
        self.route.retag(target);
    }
}

/// 144 random bits as hex: a proxy user name or password.
fn secret() -> Result<String, Json> {
    let mut bytes = [0u8; 18];
    getrandom::fill(&mut bytes).map_err(|e| error("connection", format!("randomness: {e}")))?;
    Ok(bytes.iter().fold(String::with_capacity(36), |mut s, b| {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
        s
    }))
}

impl Engine {
    /// A routed store's HTTP client: through a SOCKS5 proxy of its own
    /// into tunnels along `route`. One step uses it at a time, so the
    /// tunnels it opens carry that step; [`Engine::put_routed_http`] keeps
    /// it for the next.
    pub(crate) async fn routed_http(
        &self,
        target: &Target,
        route: Route,
        timeout: Duration,
    ) -> Result<(reqwest::Client, Arc<Socks>), Json> {
        let key = target.pool_key();
        let cache = self.databases.routes.http.clone();
        let pooled = cache.lock().ok().and_then(|mut held| {
            held.retain(|_, (_, _, used)| used.elapsed() < HTTP_IDLE);
            held.remove(&key)
        });
        if let Some((client, socks, _)) = pooled {
            socks.retag(target);
            return Ok((client, socks));
        }
        let socks = Arc::new(self.socks(route).await?);
        let client = self
            .egress
            .database_client(
                target.profile.tls != huxley_integrations::database::TlsMode::Require,
                target.profile.tls_ca.as_deref(),
                Duration::from_secs(u64::from(
                    huxley_integrations::database::MAX_STATEMENT_TIMEOUT,
                ))
                .max(timeout),
                Some(socks.url().as_str()),
            )
            .map_err(|e| error("connection", e))?;
        Ok((client, socks))
    }

    /// Keeps a routed store's client and its proxy for the next step.
    pub(crate) fn put_routed_http(
        &self,
        target: &Target,
        client: reqwest::Client,
        socks: Arc<Socks>,
    ) {
        if let Ok(mut held) = self.databases.routes.http.lock() {
            held.insert(target.pool_key(), (client, socks, Instant::now()));
        }
    }

    /// Starts a SOCKS5 proxy for `route`.
    pub(crate) async fn socks(&self, route: Route) -> Result<Socks, Json> {
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|e| error("connection", format!("the local tunnel proxy: {e}")))?;
        let addr = listener
            .local_addr()
            .map_err(|e| error("connection", e.to_string()))?;
        let user = secret()?;
        let password = Zeroizing::new(secret()?);
        let stop = CancellationToken::new();
        let last_failure: Arc<Mutex<Option<Json>>> = Arc::default();
        let (engine, token, failures) = (self.clone(), stop.clone(), last_failure.clone());
        let credentials = Arc::new((user.clone(), password.clone()));
        let tagged = route.clone();
        tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    () = token.cancelled() => return,
                    a = listener.accept() => a,
                };
                let Ok((client, _)) = accepted else {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                };
                let (engine, token, failures, credentials, route) = (
                    engine.clone(),
                    token.clone(),
                    failures.clone(),
                    credentials.clone(),
                    route.clone(),
                );
                tokio::spawn(async move {
                    tokio::select! {
                        () = token.cancelled() => {}
                        () = serve(&engine, route, client, &credentials, &failures) => {}
                    }
                });
            }
        });
        Ok(Socks {
            addr,
            user,
            password,
            last_failure,
            route: tagged,
            _stop: stop.drop_guard(),
        })
    }
}

/// SOCKS5 reply codes (RFC 1928 §6).
const REP_OK: u8 = 0x00;
const REP_FAILURE: u8 = 0x01;
const REP_NOT_ALLOWED: u8 = 0x02;
const REP_NETWORK: u8 = 0x03;
const REP_HOST: u8 = 0x04;
const REP_COMMAND: u8 = 0x07;
const REP_ADDRESS: u8 = 0x08;

/// One SOCKS5 client: user name and password (RFC 1929), then one
/// `CONNECT`, then bytes.
async fn serve(
    engine: &Engine,
    route: Route,
    mut client: TcpStream,
    credentials: &(String, Zeroizing<String>),
    failures: &Mutex<Option<Json>>,
) {
    let _ = client.set_nodelay(true);
    let Ok(Ok(Some((host, port)))) =
        tokio::time::timeout(ACCEPT_TIMEOUT, handshake(&mut client, credentials)).await
    else {
        return;
    };
    match engine.open_tunnel(&route, &host, port).await {
        Ok(mut tunnel) => {
            if reply(&mut client, REP_OK).await.is_ok() {
                splice(&mut client, &mut tunnel).await;
            }
        }
        Err(failure) => {
            let rep = match (failure["kind"].as_str(), failure["code"].as_str()) {
                (Some("route"), Some("not_allowed" | "forbidden" | "disabled")) => REP_NOT_ALLOWED,
                (Some("route"), _) => REP_NETWORK,
                (Some("connection"), _) => REP_HOST,
                _ => REP_FAILURE,
            };
            if let Ok(mut last) = failures.lock() {
                *last = Some(failure);
            }
            let _ = reply(&mut client, rep).await;
        }
    }
}

async fn reply(client: &mut TcpStream, rep: u8) -> std::io::Result<()> {
    client
        .write_all(&[0x05, rep, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
        .await
}

/// The handshake; `Ok(None)` when the client was refused (and told).
async fn handshake(
    client: &mut TcpStream,
    (user, password): &(String, Zeroizing<String>),
) -> std::io::Result<Option<(String, u16)>> {
    // Greeting: version 5 and the methods offered; only user/password.
    let mut head = [0u8; 2];
    client.read_exact(&mut head).await?;
    if head[0] != 0x05 {
        return Ok(None);
    }
    let mut methods = vec![0u8; usize::from(head[1])];
    client.read_exact(&mut methods).await?;
    if !methods.contains(&0x02) {
        client.write_all(&[0x05, 0xff]).await?;
        return Ok(None);
    }
    client.write_all(&[0x05, 0x02]).await?;
    // RFC 1929: version 1, user name, password.
    let mut v = [0u8; 2];
    client.read_exact(&mut v).await?;
    let mut name = vec![0u8; usize::from(v[1])];
    client.read_exact(&mut name).await?;
    let mut len = [0u8; 1];
    client.read_exact(&mut len).await?;
    let mut given = Zeroizing::new(vec![0u8; usize::from(len[0])]);
    client.read_exact(&mut given).await?;
    let ok = v[0] == 0x01
        && constant_eq(&name, user.as_bytes())
        && constant_eq(&given, password.as_bytes());
    client.write_all(&[0x01, u8::from(!ok)]).await?;
    if !ok {
        return Ok(None);
    }
    // The request: CONNECT to an IPv4 or IPv6 address or a name.
    let mut req = [0u8; 4];
    client.read_exact(&mut req).await?;
    if req[0] != 0x05 || req[1] != 0x01 {
        reply(client, REP_COMMAND).await?;
        return Ok(None);
    }
    let host = match req[3] {
        0x01 => {
            let mut a = [0u8; 4];
            client.read_exact(&mut a).await?;
            std::net::Ipv4Addr::from(a).to_string()
        }
        0x04 => {
            let mut a = [0u8; 16];
            client.read_exact(&mut a).await?;
            std::net::Ipv6Addr::from(a).to_string()
        }
        0x03 => {
            client.read_exact(&mut len).await?;
            let mut name = vec![0u8; usize::from(len[0])];
            client.read_exact(&mut name).await?;
            match String::from_utf8(name) {
                Ok(n) if !n.is_empty() => n,
                _ => {
                    reply(client, REP_ADDRESS).await?;
                    return Ok(None);
                }
            }
        }
        _ => {
            reply(client, REP_ADDRESS).await?;
            return Ok(None);
        }
    };
    let mut port = [0u8; 2];
    client.read_exact(&mut port).await?;
    Ok(Some((host, u16::from_be_bytes(port))))
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    use subtle::ConstantTimeEq as _;
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

/// For a route failure a driver hid behind its own error: the proxy's.
pub(crate) fn or_route_failure(socks: Option<&Socks>, failure: Json) -> Json {
    socks.and_then(Socks::take_failure).unwrap_or(failure)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_proxy_refuses_wrong_credentials_and_other_commands() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let creds = ("u".to_owned(), Zeroizing::new("p".to_owned()));
        let server = tokio::spawn(async move {
            let mut results = Vec::new();
            for _ in 0..3 {
                let (mut c, _) = listener.accept().await.unwrap();
                results.push(handshake(&mut c, &creds).await.ok().flatten());
            }
            results
        });
        let talk = |bytes: Vec<u8>| async move {
            let mut c = TcpStream::connect(addr).await.unwrap();
            c.write_all(&bytes).await.unwrap();
            let mut out = Vec::new();
            let _ = tokio::time::timeout(Duration::from_millis(300), c.read_to_end(&mut out)).await;
            out
        };
        // Wrong password.
        let out = talk(vec![5, 1, 2, 1, 1, b'u', 1, b'x']).await;
        assert_eq!(out, [5, 2, 1, 1]);
        // Right password, BIND (not CONNECT).
        let out = talk(vec![
            5, 1, 2, 1, 1, b'u', 1, b'p', 5, 2, 0, 1, 1, 2, 3, 4, 0, 80,
        ])
        .await;
        assert_eq!(&out[..4], [5, 2, 1, 0]);
        assert_eq!(out[5], REP_COMMAND);
        // Right password, CONNECT to a name.
        let mut req = vec![5, 1, 2, 1, 1, b'u', 1, b'p', 5, 1, 0, 3, 7];
        req.extend_from_slice(b"db.lan.");
        req.extend_from_slice(&5432u16.to_be_bytes());
        let _ = talk(req).await;
        let results = server.await.unwrap();
        assert_eq!(results, [None, None, Some(("db.lan.".to_owned(), 5432))]);
    }
}
