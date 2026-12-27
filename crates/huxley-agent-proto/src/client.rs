//! The agent's connection to the gateway: our own rustls configuration
//! ([`crate::tls::client_config`], post-quantum key exchange only, pinned
//! CAs), under tonic. tonic's own TLS options can't restrict the key
//! exchange, so the connector does the handshake itself.
//!
//! The TCP connection can go straight to the gateway, or through a relay or
//! an HTTP proxy (a `CONNECT` tunnel, ADR-138). Either way the TLS handshake
//! runs end to end with the gateway.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use hyper_util::rt::TokioIo;
use rustls::pki_types::ServerName;
use tonic::transport::{Channel, Endpoint, Uri};

use crate::proto::agent_gateway_client::AgentGatewayClient;
use crate::proxy_auth::{self, ProxyAuth};
use crate::tunnel;

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("bad gateway address: {0}")]
    Address(String),
    #[error(transparent)]
    Transport(#[from] tonic::transport::Error),
}

/// An HTTP proxy that accepts `CONNECT` (sc-248).
#[derive(Clone, PartialEq, Eq)]
pub struct Proxy {
    /// `host:port`.
    pub address: String,
    /// The `Proxy-Authorization` value to send (`Basic …`), if any.
    pub authorization: Option<String>,
    /// Found in the environment or the OS settings, not set in agent.toml.
    pub system: bool,
}

impl Proxy {
    /// The proxy's host, without the port (or brackets): its Kerberos
    /// service is `HTTP/<host>`.
    pub fn host(&self) -> &str {
        let host = self
            .address
            .rsplit_once(':')
            .map_or(self.address.as_str(), |(h, _)| h);
        host.trim_start_matches('[').trim_end_matches(']')
    }

    /// A proxy from agent.toml, with no credentials.
    pub fn configured(address: impl Into<String>) -> Self {
        Self {
            address: address.into(),
            authorization: None,
            system: false,
        }
    }
}

impl std::fmt::Debug for Proxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never the credentials.
        f.debug_struct("Proxy")
            .field("address", &self.address)
            .field("authorization", &self.authorization.as_ref().map(|_| "…"))
            .field("system", &self.system)
            .finish()
    }
}

/// One way to reach the gateway.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// A Huxley relay (`host:port`).
    Relay(String),
    /// An HTTP proxy that accepts `CONNECT`.
    Proxy(Proxy),
    /// Straight to the gateway.
    Direct,
}

impl std::fmt::Display for Route {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Relay(a) => write!(f, "relay {a}"),
            Self::Proxy(p) if p.system => write!(f, "system proxy {}", p.address),
            Self::Proxy(p) => write!(f, "proxy {}", p.address),
            Self::Direct => f.write_str("direct"),
        }
    }
}

/// How long each route gets to reach the gateway, TLS included.
pub const ROUTE_TIMEOUT: Duration = Duration::from_secs(10);

/// Which route the current connection took, and the relay's ID when it
/// went through one (as the relay named itself). Updated on reconnects.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Via {
    pub route: Option<Route>,
    pub relay: Option<String>,
}

/// A gateway client and the route its connection took.
#[derive(Debug)]
pub struct Connection {
    pub client: AgentGatewayClient<Channel>,
    pub via: Arc<Mutex<Via>>,
}

impl Connection {
    /// The relay the connection came through, if any.
    pub fn relay(&self) -> Option<String> {
        self.via.lock().ok().and_then(|v| v.relay.clone())
    }
}

/// Connects to `address` (`host:port`) directly, checking the gateway's
/// certificate for `server_name` against `config`'s pinned CAs.
pub async fn connect(
    address: &str,
    server_name: &str,
    config: Arc<rustls::ClientConfig>,
) -> Result<AgentGatewayClient<Channel>, ConnectError> {
    Ok(connect_via(address, server_name, config, &[Route::Direct])
        .await?
        .client)
}

/// Like [`connect`], trying each route in order until one completes the
/// TLS handshake with the gateway. A relay that tampers with the traffic
/// fails the handshake, so the next route is tried.
pub async fn connect_via(
    address: &str,
    server_name: &str,
    config: Arc<rustls::ClientConfig>,
    routes: &[Route],
) -> Result<Connection, ConnectError> {
    connect_via_with(address, server_name, config, routes, None).await
}

/// Like [`connect_via`], answering Negotiate or NTLM challenges from the
/// configured proxy (not a system one) with `auth` (sc-288).
pub async fn connect_via_with(
    address: &str,
    server_name: &str,
    config: Arc<rustls::ClientConfig>,
    routes: &[Route],
    auth: Option<Arc<dyn ProxyAuth>>,
) -> Result<Connection, ConnectError> {
    if routes.is_empty() {
        return Err(ConnectError::Address("no route to the gateway".into()));
    }
    let name = ServerName::try_from(server_name.to_owned())
        .map_err(|_| ConnectError::Address(server_name.to_owned()))?;
    let address = address.to_owned();
    let routes: Arc<[Route]> = routes.into();
    let connector = tokio_rustls::TlsConnector::from(config);
    let via = Arc::new(Mutex::new(Via::default()));
    let attempts = u32::try_from(routes.len()).unwrap_or(u32::MAX);
    // The URI is only a label: the connector below decides where to go and
    // does the TLS (tonic refuses `https://` unless it does TLS itself).
    let endpoint = Endpoint::from_shared(format!("http://{server_name}"))
        .map_err(|_| ConnectError::Address(server_name.to_owned()))?
        .connect_timeout(ROUTE_TIMEOUT * attempts + Duration::from_secs(5));
    let seen = via.clone();
    let channel = endpoint
        .connect_with_connector(tower::service_fn(move |_: Uri| {
            let address = address.clone();
            let connector = connector.clone();
            let name = name.clone();
            let routes = routes.clone();
            let seen = seen.clone();
            let auth = auth.clone();
            async move {
                let mut failures = Vec::new();
                for route in routes.iter() {
                    let attempt = tokio::time::timeout(
                        ROUTE_TIMEOUT,
                        open(route, &address, &connector, name.clone(), auth.as_ref()),
                    )
                    .await
                    .unwrap_or_else(|_| {
                        Err(std::io::Error::new(
                            std::io::ErrorKind::TimedOut,
                            "timed out",
                        ))
                    });
                    match attempt {
                        Ok((tls, relay)) => {
                            if let Ok(mut v) = seen.lock() {
                                *v = Via {
                                    route: Some(route.clone()),
                                    relay,
                                };
                            }
                            return Ok(TokioIo::new(tls));
                        }
                        Err(e) => failures.push(format!("{route}: {e}")),
                    }
                }
                Err(std::io::Error::other(failures.join("; ")))
            }
        }))
        .await?;
    Ok(Connection {
        client: AgentGatewayClient::new(channel)
            .max_decoding_message_size(crate::MAX_MESSAGE_BYTES)
            .max_encoding_message_size(crate::MAX_MESSAGE_BYTES),
        via,
    })
}

/// A channel straight to `address` with `config`'s TLS (checked for
/// `server_name`), for services other than the agent's own: the Huxley
/// server's connection to the gateway's tunnel broker (ADR-151).
pub async fn channel(
    address: &str,
    server_name: &str,
    config: Arc<rustls::ClientConfig>,
) -> Result<Channel, ConnectError> {
    let name = ServerName::try_from(server_name.to_owned())
        .map_err(|_| ConnectError::Address(server_name.to_owned()))?;
    let address = address.to_owned();
    let connector = tokio_rustls::TlsConnector::from(config);
    let endpoint = Endpoint::from_shared(format!("http://{server_name}"))
        .map_err(|_| ConnectError::Address(server_name.to_owned()))?
        .connect_timeout(ROUTE_TIMEOUT)
        .http2_keep_alive_interval(Duration::from_secs(30))
        .keep_alive_while_idle(true);
    Ok(endpoint
        .connect_with_connector(tower::service_fn(move |_: Uri| {
            let (address, connector, name) = (address.clone(), connector.clone(), name.clone());
            async move {
                let tcp = tokio::net::TcpStream::connect(&address).await?;
                tcp.set_nodelay(true)?;
                Ok::<_, std::io::Error>(TokioIo::new(connector.connect(name, tcp).await?))
            }
        }))
        .await?)
}

type Tls = tokio_rustls::client::TlsStream<tokio::net::TcpStream>;

/// One route: TCP, the tunnel if any, then TLS with the gateway.
async fn open(
    route: &Route,
    gateway: &str,
    connector: &tokio_rustls::TlsConnector,
    name: ServerName<'static>,
    auth: Option<&Arc<dyn ProxyAuth>>,
) -> std::io::Result<(Tls, Option<String>)> {
    let (tcp, relay) = match route {
        Route::Direct => (tokio::net::TcpStream::connect(gateway).await?, None),
        Route::Relay(hop) => {
            let mut tcp = tokio::net::TcpStream::connect(hop).await?;
            let opened = tunnel::open(&mut tcp, gateway, None)
                .await
                .map_err(std::io::Error::other)?;
            (tcp, opened.relay)
        }
        Route::Proxy(proxy) => {
            // Negotiate and NTLM only for the configured proxy: one found
            // by WPAD could be anyone's, and NTLM can be relayed.
            let auth = auth.filter(|_| !proxy.system);
            let connect = || tokio::net::TcpStream::connect(&proxy.address);
            // A proxy's Huxley-Relay header, if any, is ignored: only a
            // relay's own name counts.
            let (tcp, _) = proxy_auth::open(
                connect,
                gateway,
                proxy.host(),
                proxy.authorization.as_deref(),
                auth,
            )
            .await
            .map_err(std::io::Error::other)?;
            (tcp, None)
        }
    };
    tcp.set_nodelay(true)?;
    let tls = connector.connect(name, tcp).await?;
    Ok((tls, relay))
}
