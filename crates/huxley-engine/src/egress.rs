//! Outbound HTTP for workflow steps, with an egress policy against SSRF.
//!
//! Workflows are written by users and run inside the network Huxley is
//! deployed in, so by default a step may only reach public addresses:
//!
//! - Host names are resolved by Huxley itself and every address is checked
//!   before connecting, and the connection goes to a checked address, so a
//!   name that later resolves elsewhere (DNS rebinding) gets nowhere.
//! - IP literals in the URL and in every redirect are checked the same way.
//! - Link-local addresses (cloud metadata endpoints such as 169.254.169.254)
//!   are never reachable, even when private addresses are allowed.
//! - Proxies from the environment are ignored (they would bypass the check).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use serde::Deserialize;
use serde_json::Value as Json;

/// Egress settings (`[engine.egress]`, or `HUXLEY_ENGINE__EGRESS__*`).
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct EgressConfig {
    /// Let steps reach private and loopback addresses (an internal network).
    /// Link-local addresses stay blocked.
    pub allow_private: bool,
    /// Host names that may resolve to private addresses even when
    /// `allow_private` is off: `api.internal` or `*.corp.example`.
    pub private_hosts: Vec<String>,
    /// Host names steps may never reach (same patterns).
    pub denied_hosts: Vec<String>,
    /// Largest response body a step reads.
    pub max_response_bytes: usize,
    pub max_redirects: usize,
    /// Largest object `storage.put` copies from a URL (`from_url`), in
    /// parts (sc-306). Default 5 GiB.
    pub max_transfer_bytes: u64,
}

impl Default for EgressConfig {
    fn default() -> Self {
        Self {
            allow_private: false,
            private_hosts: Vec::new(),
            denied_hosts: Vec::new(),
            max_response_bytes: 1024 * 1024,
            max_redirects: 5,
            max_transfer_bytes: 5 * 1024 * 1024 * 1024,
        }
    }
}

/// Why a request was refused.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct Blocked(pub String);

fn matches(pattern: &str, host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let pattern = pattern.trim().to_ascii_lowercase();
    match pattern.strip_prefix("*.") {
        Some(suffix) => host.ends_with(&format!(".{suffix}")),
        None => host == pattern,
    }
}

/// What an address is, for the policy.
#[derive(Debug, PartialEq, Eq)]
enum Class {
    Public,
    /// Loopback, RFC 1918, unique-local, carrier-grade NAT.
    Private,
    /// Link-local (metadata endpoints), unspecified, multicast, broadcast,
    /// reserved: never reachable.
    Forbidden,
}

fn classify(ip: IpAddr) -> Class {
    match ip {
        IpAddr::V4(v4) => classify_v4(v4),
        IpAddr::V6(v6) => {
            // IPv4-mapped/compatible and NAT64 addresses carry an IPv4 one.
            if let Some(v4) = v6.to_ipv4_mapped() {
                return classify_v4(v4);
            }
            let segments = v6.segments();
            if segments[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                let [a, b] = segments[6].to_be_bytes();
                let [c, d] = segments[7].to_be_bytes();
                return classify_v4(Ipv4Addr::new(a, b, c, d));
            }
            classify_v6(v6)
        }
    }
}

fn classify_v4(ip: Ipv4Addr) -> Class {
    let [a, b, ..] = ip.octets();
    if ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || a == 0
        || a >= 240
    {
        Class::Forbidden
    } else if ip.is_loopback() || ip.is_private() || (a == 100 && (64..128).contains(&b)) {
        Class::Private
    } else {
        Class::Public
    }
}

fn classify_v6(ip: Ipv6Addr) -> Class {
    let first = ip.segments()[0];
    if ip.is_unspecified() || ip.is_multicast() || (first & 0xffc0) == 0xfe80 {
        Class::Forbidden
    } else if ip.is_loopback() || (first & 0xfe00) == 0xfc00 {
        Class::Private
    } else if first == 0x2001 && ip.segments()[1] == 0x0db8 {
        Class::Forbidden // documentation
    } else {
        Class::Public
    }
}

#[derive(Debug)]
pub(crate) struct Policy {
    config: EgressConfig,
}

impl Policy {
    fn denied(&self, host: &str) -> bool {
        self.config.denied_hosts.iter().any(|p| matches(p, host))
    }

    fn allows(&self, host: &str, ip: IpAddr) -> bool {
        match classify(ip) {
            Class::Public => true,
            Class::Private => {
                self.config.allow_private
                    || self.config.private_hosts.iter().any(|p| matches(p, host))
            }
            Class::Forbidden => false,
        }
    }

    /// Checks a URL's scheme, host name and (for IP literals) address.
    pub(crate) fn check_url(&self, url: &reqwest::Url) -> Result<(), Blocked> {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(Blocked(format!(
                "{}: only http and https URLs",
                url.scheme()
            )));
        }
        let Some(host) = url.host_str() else {
            return Err(Blocked("the URL has no host".into()));
        };
        let bare = host.trim_start_matches('[').trim_end_matches(']');
        if self.denied(bare) {
            return Err(Blocked(format!("{bare} is on the denied list")));
        }
        if let Ok(ip) = bare.parse::<IpAddr>()
            && !self.allows(bare, ip)
        {
            return Err(Blocked(format!("{ip} isn't a public address")));
        }
        Ok(())
    }
}

/// Resolves names and drops addresses the policy doesn't allow.
struct GuardedResolver {
    policy: Arc<Policy>,
}

impl Resolve for GuardedResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let policy = self.policy.clone();
        let host = name.as_str().to_owned();
        Box::pin(async move {
            if policy.denied(&host) {
                return Err(Box::new(Blocked(format!("{host} is on the denied list"))) as _);
            }
            let addrs: Vec<SocketAddr> =
                tokio::net::lookup_host((host.as_str(), 0)).await?.collect();
            let allowed: Vec<SocketAddr> = addrs
                .iter()
                .copied()
                .filter(|a| policy.allows(&host, a.ip()))
                .collect();
            if allowed.is_empty() {
                let shown: Vec<String> = addrs.iter().map(|a| a.ip().to_string()).collect();
                return Err(Box::new(Blocked(format!(
                    "{host} resolves to {}, which isn't a public address",
                    shown.join(", ")
                ))) as _);
            }
            Ok(Box::new(allowed.into_iter()) as Addrs)
        })
    }
}

/// The addresses a connection to `host:port` may use under `config`: for
/// traffic Huxley relays rather than makes itself (the script egress
/// proxy). Names are resolved here, so the caller connects to a checked
/// address.
pub async fn allowed_addrs(
    config: &EgressConfig,
    host: &str,
    port: u16,
) -> Result<Vec<SocketAddr>, Blocked> {
    let policy = Policy {
        config: config.clone(),
    };
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    if bare.is_empty() {
        return Err(Blocked("no host".into()));
    }
    if policy.denied(bare) {
        return Err(Blocked(format!("{bare} is on the denied list")));
    }
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return if policy.allows(bare, ip) {
            Ok(vec![SocketAddr::new(ip, port)])
        } else {
            Err(Blocked(format!("{ip} isn't a public address")))
        };
    }
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((bare, port))
        .await
        .map_err(|e| Blocked(format!("{bare} doesn't resolve: {e}")))?
        .collect();
    let allowed: Vec<SocketAddr> = addrs
        .iter()
        .copied()
        .filter(|a| policy.allows(bare, a.ip()))
        .collect();
    if allowed.is_empty() {
        let shown: Vec<String> = addrs.iter().map(|a| a.ip().to_string()).collect();
        return Err(Blocked(format!(
            "{bare} resolves to {}, which isn't a public address",
            shown.join(", ")
        )));
    }
    Ok(allowed)
}

/// A connection's own CA bundle (sc-418): roots its TLS trusts beside the
/// platform's, or instead of them with `only`.
#[derive(Clone)]
pub(crate) struct Trust {
    certs: Vec<reqwest::Certificate>,
    only: bool,
}

impl std::fmt::Debug for Trust {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Trust")
            .field("certificates", &self.certs.len())
            .field("only", &self.only)
            .finish()
    }
}

impl Trust {
    /// The certificates in a PEM bundle.
    pub(crate) fn from_pem(pem: &str, only: bool) -> Result<Self, String> {
        let certs = reqwest::Certificate::from_pem_bundle(pem.as_bytes())
            .map_err(|e| format!("the connection's CA certificates don't parse: {e}"))?;
        if certs.is_empty() {
            return Err("the connection's CA bundle has no certificates".into());
        }
        Ok(Self { certs, only })
    }

    fn apply(&self, builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
        if self.only {
            builder.tls_certs_only(self.certs.iter().cloned())
        } else {
            builder.tls_certs_merge(self.certs.iter().cloned())
        }
    }
}

/// The HTTP client steps use, and the policy it enforces.
#[derive(Debug, Clone)]
pub(crate) struct Egress {
    pub(crate) client: reqwest::Client,
    pub(crate) policy: Arc<Policy>,
    /// Through a Huxley Agent (ADR-162): every connection goes through
    /// this local SOCKS5 proxy into tunnels along a connection's route.
    /// The device's allowlist decides where, not the policy; the proxy
    /// stops when the last clone of this goes.
    routed: Option<Arc<crate::database::seam::Socks>>,
    /// A connection's own CA (sc-418), for this client and its WebSocket
    /// ones.
    trust: Option<Arc<Trust>>,
}

/// The server's own client under `policy`: names resolved and checked
/// by the policy, and each redirect checked too.
fn direct_builder(policy: &Arc<Policy>) -> reqwest::ClientBuilder {
    let redirect_policy = policy.clone();
    let max_redirects = policy.config.max_redirects;
    reqwest::Client::builder()
        .dns_resolver(Arc::new(GuardedResolver {
            policy: policy.clone(),
        }))
        .no_proxy()
        .redirect(reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() >= max_redirects {
                return attempt.error(Blocked(format!("more than {max_redirects} redirects")));
            }
            match redirect_policy.check_url(attempt.url()) {
                Ok(()) => attempt.follow(),
                Err(blocked) => attempt.error(blocked),
            }
        }))
        .connect_timeout(Duration::from_secs(10))
        .user_agent(concat!("Huxley/", env!("CARGO_PKG_VERSION")))
}

impl Egress {
    pub(crate) fn new(config: &EgressConfig) -> Self {
        let policy = Arc::new(Policy {
            config: config.clone(),
        });
        let client = direct_builder(&policy)
            .build()
            .expect("the HTTP client builds");
        Self {
            client,
            policy,
            routed: None,
            trust: None,
        }
    }

    /// The same way out (direct or routed), but trusting a connection's
    /// own CA for its TLS too (sc-418): queries, subscriptions and schema
    /// reads through that connection alike.
    pub(crate) fn with_trust(&self, trust: Trust) -> Result<Self, String> {
        let builder = match &self.routed {
            Some(socks) => routed_builder(socks)?,
            None => direct_builder(&self.policy),
        };
        let client = trust.apply(builder).build().map_err(|e| e.to_string())?;
        Ok(Self {
            client,
            policy: self.policy.clone(),
            routed: self.routed.clone(),
            trust: Some(Arc::new(trust)),
        })
    }

    /// The same limits, but every request through `socks` into tunnels
    /// along a connection's route (ADR-162): names resolved by the agent
    /// on the client's network, no redirects (a connection's credentials
    /// go only to its own URL), and certificates checked as ever.
    pub(crate) fn routed(&self, socks: Arc<crate::database::seam::Socks>) -> Result<Self, String> {
        let mut builder = routed_builder(&socks)?;
        if let Some(trust) = &self.trust {
            builder = trust.apply(builder);
        }
        let client = builder.build().map_err(|e| e.to_string())?;
        Ok(Self {
            client,
            policy: self.policy.clone(),
            routed: Some(socks),
            trust: self.trust.clone(),
        })
    }

    /// For a routed request that failed: why its tunnel didn't open, if
    /// that was it (the client only says the proxy refused), else
    /// `failure`.
    pub(crate) fn explain(&self, failure: Json) -> Json {
        crate::database::seam::or_route_failure(self.routed.as_deref(), failure)
    }

    /// Checks a URL before a request: the policy's checks, or for a routed
    /// request only that it's HTTP(S) with a host (the device's allowlist
    /// decides the rest).
    pub(crate) fn check_url(&self, url: &reqwest::Url) -> Result<(), Blocked> {
        if self.routed.is_none() {
            return self.policy.check_url(url);
        }
        if !matches!(url.scheme(), "http" | "https") {
            return Err(Blocked(format!(
                "{}: only http and https URLs",
                url.scheme()
            )));
        }
        if url.host_str().is_none_or(str::is_empty) {
            return Err(Blocked("the URL has no host".into()));
        }
        Ok(())
    }

    pub(crate) fn max_response_bytes(&self) -> usize {
        self.policy.config.max_response_bytes
    }

    /// An HTTP/1.1 client under the same policy, for WebSocket upgrades
    /// (GraphQL subscriptions, sc-375): HTTP/2 can't upgrade, and a
    /// handshake doesn't follow redirects.
    pub(crate) fn websocket_client(&self) -> Result<reqwest::Client, String> {
        let builder = if let Some(socks) = &self.routed {
            routed_builder(socks)?
        } else {
            reqwest::Client::builder()
                .dns_resolver(Arc::new(GuardedResolver {
                    policy: self.policy.clone(),
                }))
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(10))
                .user_agent(concat!("Huxley/", env!("CARGO_PKG_VERSION")))
        };
        let builder = match &self.trust {
            Some(trust) => trust.apply(builder),
            None => builder,
        };
        builder.http1_only().build().map_err(|e| e.to_string())
    }

    /// The policy's settings, for connections other than HTTP (databases).
    pub(crate) fn config(&self) -> &EgressConfig {
        &self.policy.config
    }

    /// An HTTP client for a cloud database's API under the same policy:
    /// no redirects, and the database's TLS settings (`ca`: PEM roots to
    /// trust instead of the public ones; `verify` false: any certificate).
    pub(crate) fn database_client(
        &self,
        verify: bool,
        ca: Option<&str>,
        timeout: Duration,
        proxy: Option<&str>,
    ) -> Result<reqwest::Client, String> {
        let mut builder = reqwest::Client::builder()
            .dns_resolver(Arc::new(GuardedResolver {
                policy: self.policy.clone(),
            }))
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .timeout(timeout)
            .user_agent(concat!("Huxley/", env!("CARGO_PKG_VERSION")));
        if let Some(pem) = ca {
            let certs = reqwest::Certificate::from_pem_bundle(pem.as_bytes())
                .map_err(|e| format!("the CA certificates don't parse: {e}"))?;
            builder = builder.tls_certs_only(certs);
        }
        if !verify {
            builder = builder.tls_danger_accept_invalid_certs(true);
        }
        // A routed store (ADR-151): every connection through the engine's
        // own SOCKS5 proxy into tunnels, names resolved by the agent.
        if let Some(url) = proxy {
            builder = builder.proxy(reqwest::Proxy::all(url).map_err(|e| e.to_string())?);
        }
        builder.build().map_err(|e| e.to_string())
    }
}

/// A client through a routed connection's SOCKS5 proxy. Connecting
/// includes opening the tunnel (up to 15 seconds), so it may take longer
/// than a direct connection.
fn routed_builder(socks: &crate::database::seam::Socks) -> Result<reqwest::ClientBuilder, String> {
    Ok(reqwest::Client::builder()
        .no_proxy()
        .proxy(reqwest::Proxy::all(socks.url().as_str()).map_err(|e| e.to_string())?)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(25))
        .user_agent(concat!("Huxley/", env!("CARGO_PKG_VERSION"))))
}

/// Whether an error (or anything it wraps) was the egress policy.
pub(crate) fn blocked_reason(error: &(dyn std::error::Error + 'static)) -> Option<String> {
    let mut current = Some(error);
    while let Some(e) = current {
        if let Some(blocked) = e.downcast_ref::<Blocked>() {
            return Some(blocked.0.clone());
        }
        current = e.source();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy(config: EgressConfig) -> Policy {
        Policy { config }
    }

    #[test]
    fn classifies_addresses() {
        for (ip, class) in [
            ("8.8.8.8", Class::Public),
            ("2606:4700::1111", Class::Public),
            ("10.1.2.3", Class::Private),
            ("172.16.0.1", Class::Private),
            ("192.168.1.1", Class::Private),
            ("127.0.0.1", Class::Private),
            ("100.64.0.1", Class::Private),
            ("::1", Class::Private),
            ("fd00::1", Class::Private),
            ("169.254.169.254", Class::Forbidden),
            ("fe80::1", Class::Forbidden),
            ("0.0.0.0", Class::Forbidden),
            ("255.255.255.255", Class::Forbidden),
            ("224.0.0.1", Class::Forbidden),
            ("::ffff:169.254.169.254", Class::Forbidden),
            ("::ffff:10.0.0.1", Class::Private),
            ("64:ff9b::a9fe:a9fe", Class::Forbidden),
        ] {
            assert_eq!(classify(ip.parse().unwrap()), class, "{ip}");
        }
    }

    #[test]
    fn private_addresses_need_permission_and_metadata_never_passes() {
        let strict = policy(EgressConfig::default());
        let private: IpAddr = "10.0.0.5".parse().unwrap();
        let metadata: IpAddr = "169.254.169.254".parse().unwrap();
        assert!(!strict.allows("x", private));
        let open = policy(EgressConfig {
            allow_private: true,
            ..EgressConfig::default()
        });
        assert!(open.allows("x", private));
        assert!(!open.allows("x", metadata));
        let listed = policy(EgressConfig {
            private_hosts: vec!["*.corp.example".into(), "api.internal".into()],
            ..EgressConfig::default()
        });
        assert!(listed.allows("hr.corp.example", private));
        assert!(listed.allows("API.internal.", private));
        assert!(!listed.allows("corp.example", private));
        assert!(!listed.allows("evil.example", private));
    }

    #[tokio::test]
    async fn relayed_connections_are_checked() {
        let strict = EgressConfig::default();
        assert!(allowed_addrs(&strict, "127.0.0.1", 80).await.is_err());
        assert!(allowed_addrs(&strict, "localhost", 80).await.is_err());
        assert!(allowed_addrs(&strict, "169.254.169.254", 80).await.is_err());
        assert!(allowed_addrs(&strict, "[::1]", 80).await.is_err());
        assert_eq!(
            allowed_addrs(&strict, "1.1.1.1", 443).await.unwrap(),
            vec!["1.1.1.1:443".parse().unwrap()]
        );
        let local = EgressConfig {
            private_hosts: vec!["localhost".into()],
            denied_hosts: vec!["*.blocked.example".into()],
            ..EgressConfig::default()
        };
        assert!(allowed_addrs(&local, "localhost", 80).await.is_ok());
        assert!(
            allowed_addrs(&local, "x.blocked.example", 80)
                .await
                .is_err()
        );
        let open = EgressConfig {
            allow_private: true,
            ..EgressConfig::default()
        };
        assert!(allowed_addrs(&open, "127.0.0.1", 80).await.is_ok());
        assert!(allowed_addrs(&open, "169.254.169.254", 80).await.is_err());
    }

    /// An HTTPS server on 127.0.0.1 whose certificate a private CA signed
    /// (sc-418). Answers any request with a GraphQL `__typename`. Returns
    /// its port and the CA's PEM.
    async fn private_ca_server() -> (u16, String) {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let ca_key = rcgen::KeyPair::generate().unwrap();
        let mut ca_params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        ca_params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        let ca = rcgen::CertifiedIssuer::self_signed(ca_params, ca_key).unwrap();
        let leaf_key = rcgen::KeyPair::generate().unwrap();
        let leaf = rcgen::CertificateParams::new(vec!["127.0.0.1".to_owned()])
            .unwrap()
            .signed_by(&leaf_key, &ca)
            .unwrap();
        let key = rustls::pki_types::PrivateKeyDer::Pkcs8(
            rustls::pki_types::PrivatePkcs8KeyDer::from(leaf_key.serialize_der()),
        );
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(
            rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![leaf.der().clone()], key)
        .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let acceptor = acceptor.clone();
                tokio::spawn(async move {
                    let Ok(mut tls) = acceptor.accept(stream).await else {
                        return;
                    };
                    let mut read = Vec::new();
                    let mut buf = [0u8; 4096];
                    while !read.windows(4).any(|w| w == b"\r\n\r\n") {
                        match tls.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => read.extend_from_slice(&buf[..n]),
                        }
                    }
                    let body = br#"{"data":{"__typename":"Query"}}"#;
                    let head = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\
                         content-length: {}\r\nconnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = tls.write_all(head.as_bytes()).await;
                    let _ = tls.write_all(body).await;
                    let _ = tls.shutdown().await;
                });
            }
        });
        (port, ca.pem())
    }

    #[tokio::test]
    async fn a_connections_own_ca_is_trusted_for_its_tls() {
        let (port, ca) = private_ca_server().await;
        let (_, other_ca) = private_ca_server().await;
        let url = format!("https://127.0.0.1:{port}/graphql");
        let egress = Egress::new(&EgressConfig {
            allow_private: true,
            ..EgressConfig::default()
        });
        let get = |e: Egress| {
            let url = url.clone();
            async move { e.client.get(&url).send().await.map(|r| r.status()) }
        };
        // The platform's roots don't have the private CA.
        assert!(get(egress.clone()).await.is_err());
        // Beside the platform's roots, or alone.
        for only in [false, true] {
            let trusted = egress
                .with_trust(Trust::from_pem(&ca, only).unwrap())
                .unwrap();
            assert_eq!(get(trusted.clone()).await.unwrap(), 200, "only: {only}");
            // Subscriptions' WebSocket client trusts it too.
            let ws = trusted.websocket_client().unwrap();
            assert_eq!(ws.get(&url).send().await.unwrap().status(), 200);
        }
        // Another CA, alone, isn't this server's.
        let wrong = egress
            .with_trust(Trust::from_pem(&other_ca, true).unwrap())
            .unwrap();
        assert!(get(wrong.clone()).await.is_err());
        assert!(
            wrong
                .websocket_client()
                .unwrap()
                .get(&url)
                .send()
                .await
                .is_err()
        );
        assert!(Trust::from_pem("not a certificate", false).is_err());
    }

    #[test]
    fn urls_are_checked() {
        let strict = policy(EgressConfig {
            denied_hosts: vec!["*.blocked.example".into()],
            ..EgressConfig::default()
        });
        let check = |u: &str| strict.check_url(&u.parse().unwrap());
        assert!(check("https://example.com/x").is_ok());
        assert!(check("ftp://example.com/").is_err());
        assert!(check("file:///etc/passwd").is_err());
        assert!(check("http://127.0.0.1:8080/").is_err());
        assert!(check("http://[::1]/").is_err());
        assert!(check("http://169.254.169.254/latest/meta-data").is_err());
        assert!(check("https://a.blocked.example/").is_err());
    }
}
