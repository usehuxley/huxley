//! Probes that need no privilege (ADR-158): a TCP connect (no banner is
//! read), an optional `GET /` on web ports for the `Server` header and the
//! page title ([`Web`]: bounded, over TLS on HTTPS ports with no
//! certificate checks, redirects followed only to addresses the scan
//! probes anyway), and
//! the "nudge": one UDP datagram to the discard port, which makes the
//! system resolve the address (ARP or NDP) so it lands in the neighbour
//! table.

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};

use super::rate::Limiter;

/// How long a TCP connect may take.
pub const CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);
/// Ports a plain-HTTP `GET /` is sent to, when the job asks.
pub const HTTP_PORTS: &[u16] = &[80, 8000, 8008, 8080];
/// Ports the `GET /` goes over TLS on (sc-409): HTTPS, and the HTTPS
/// ports admin pages commonly use (4443, 9443 and 8443 as alternates,
/// Synology's 5001, Proxmox's 8006).
pub const HTTPS_PORTS: &[u16] = &[443, 4443, 5001, 8006, 8443, 9443];
/// Redirects followed from one page, at most.
pub const MAX_REDIRECTS: usize = 3;
/// The longest redirect location followed.
const MAX_LOCATION: usize = 1024;
/// How much of a web page is read: enough for the head and a `<title>`
/// near the top.
pub const MAX_PAGE: usize = 32 * 1024;
/// How long a web page may take to come back.
pub const PAGE_TIMEOUT: Duration = Duration::from_secs(3);
/// Titles are cut to this many characters.
pub const MAX_TITLE: usize = 256;

/// What a connect found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Port {
    Open,
    /// Refused: something's there, the port is closed.
    Closed,
    /// No answer.
    Silent,
}

/// Connects to `addr`. On Windows a refused connect is otherwise retried
/// for about two seconds, longer than [`CONNECT_TIMEOUT`], so closed ports
/// would look silent: there the socket is told not to retry (sc-379).
#[cfg(windows)]
async fn connect(addr: SocketAddr) -> std::io::Result<tokio::net::TcpStream> {
    use std::os::windows::io::AsSocket as _;
    let socket = if addr.is_ipv4() {
        tokio::net::TcpSocket::new_v4()?
    } else {
        tokio::net::TcpSocket::new_v6()?
    };
    if let Err(e) = huxley_agent_netwin::fail_fast_on_refusal(socket.as_socket()) {
        tracing::debug!(error = %e, "refused connects will be retried");
    }
    socket.connect(addr).await
}

#[cfg(not(windows))]
async fn connect(addr: SocketAddr) -> std::io::Result<tokio::net::TcpStream> {
    tokio::net::TcpStream::connect(addr).await
}

/// Connects to `ip:port` and closes at once.
pub async fn tcp(ip: IpAddr, port: u16) -> (Port, Option<tokio::net::TcpStream>) {
    match tokio::time::timeout(CONNECT_TIMEOUT, connect(SocketAddr::new(ip, port))).await {
        Ok(Ok(stream)) => (Port::Open, Some(stream)),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => (Port::Closed, None),
        _ => (Port::Silent, None),
    }
}

/// What a web page said about itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Page {
    pub server: Option<String>,
    pub title: Option<String>,
    /// The last URL asked, when redirects were followed (none when it's
    /// `GET /` on the port probed).
    pub url: Option<String>,
    /// The last page asked offers only TLS older than 1.2, which the scan
    /// doesn't speak (sc-421).
    pub legacy_tls: bool,
    /// The last page asked is on another address than the one probed.
    pub elsewhere: bool,
}

impl Page {
    /// How much it says about the address probed: nothing (0); a `Server`
    /// header or legacy TLS (1); another address's title (2); a title of
    /// its own (3).
    pub fn rank(&self) -> u8 {
        match (&self.title, self.elsewhere) {
            (Some(_), false) => 3,
            (Some(_), true) => 2,
            (None, _) if self.server.is_some() || self.legacy_tls => 1,
            (None, _) => 0,
        }
    }
}

/// Plain HTTP or HTTPS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    Http,
    Https,
}

impl Scheme {
    /// The scheme a web port is asked over, if it's one.
    pub fn of_port(port: u16) -> Option<Self> {
        if HTTP_PORTS.contains(&port) {
            Some(Self::Http)
        } else if HTTPS_PORTS.contains(&port) {
            Some(Self::Https)
        } else {
            None
        }
    }

    fn default_port(self) -> u16 {
        match self {
            Self::Http => 80,
            Self::Https => 443,
        }
    }
}

/// Where a request goes: always an address, never a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub scheme: Scheme,
    pub ip: IpAddr,
    pub port: u16,
    pub path: String,
}

impl Target {
    /// As a URL, e.g. `https://192.168.1.20:8443/login`.
    pub fn url(&self) -> String {
        let scheme = match self.scheme {
            Scheme::Http => "http",
            Scheme::Https => "https",
        };
        format!("{scheme}://{}{}", authority(self), self.path)
    }
}

/// `ip`, or `[ip]` for IPv6, with the port unless it's the scheme's own.
fn authority(target: &Target) -> String {
    let host = match target.ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("[{v6}]"),
    };
    if target.port == target.scheme.default_port() {
        host
    } else {
        format!("{host}:{}", target.port)
    }
}

/// What a redirect may lead to: the job's ports, and the addresses the
/// scan probes anyway (its ranges, as the device's config cut them down).
#[derive(Debug, Clone, Default)]
pub struct Scope {
    pub ports: Vec<u16>,
    pub addresses: BTreeSet<IpAddr>,
}

impl Scope {
    /// Whether a redirect from `from` may go to `to`: the same address or
    /// one the scan probes, on the same port or one the job asked for.
    fn allows(&self, from: &Target, to: &Target) -> bool {
        (to.ip == from.ip || self.addresses.contains(&to.ip))
            && (to.port == from.port || self.ports.contains(&to.port))
    }
}

/// Why a request got no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Failed {
    /// The device offers only TLS older than 1.2.
    LegacyTls,
    /// Anything else (refused, silent, not HTTP, no TLS).
    Other,
}

/// One HTTP response: its status, what the page said about itself, and
/// where it redirects.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub page: Page,
    pub location: Option<String>,
}

/// The `GET /` probe for one scan: its TLS configuration (made once) and
/// the [`Scope`] redirects may lead to.
#[derive(Clone)]
pub struct Web {
    tls: Option<tokio_rustls::TlsConnector>,
    scope: Arc<Scope>,
}

impl std::fmt::Debug for Web {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Web")
            .field("tls", &self.tls.is_some())
            .field("ports", &self.scope.ports)
            .field("addresses", &self.scope.addresses.len())
            .finish()
    }
}

impl Web {
    pub fn new(scope: Scope) -> Self {
        let tls = tls_config();
        if tls.is_none() {
            tracing::warn!("no TLS configuration: HTTPS pages are skipped");
        }
        Self {
            tls: tls.map(tokio_rustls::TlsConnector::from),
            scope: Arc::new(scope),
        }
    }

    /// `GET /` on `ip:port` over `stream` (already connected, and asked
    /// over `scheme`, normally [`Scheme::of_port`]'s), then the
    /// redirects the [`Scope`] allows, up to [`MAX_REDIRECTS`], each over
    /// a new connection that takes a turn from `limiter`. The last page
    /// that answered; its `Server` header, or the one before's if it has
    /// none. When redirects were followed, the last URL asked; and whether
    /// that one offers only legacy TLS.
    pub async fn page(
        &self,
        stream: tokio::net::TcpStream,
        scheme: Scheme,
        ip: IpAddr,
        port: u16,
        limiter: &Limiter,
    ) -> Option<Page> {
        let mut target = Target {
            scheme,
            ip,
            port,
            path: "/".into(),
        };
        let mut response = match self.fetch(stream, &target).await {
            Ok(r) => r,
            Err(Failed::LegacyTls) => {
                return Some(Page {
                    legacy_tls: true,
                    ..Page::default()
                });
            }
            Err(Failed::Other) => return None,
        };
        let mut followed_any = false;
        for _ in 0..MAX_REDIRECTS {
            if !matches!(response.status, 301 | 302 | 303 | 307 | 308) {
                break;
            }
            let Some(next) = response
                .location
                .as_deref()
                .and_then(|l| redirect(&target, l, &self.scope))
            else {
                break;
            };
            limiter.take().await;
            let (Port::Open, Some(stream)) = tcp(next.ip, next.port).await else {
                break;
            };
            let mut followed = match self.fetch(stream, &next).await {
                Ok(r) => r,
                Err(Failed::LegacyTls) => {
                    // Its own title, and where it led: a page that
                    // can't be read.
                    response.page.url = Some(next.url());
                    response.page.legacy_tls = true;
                    response.page.elsewhere = next.ip != ip;
                    return Some(response.page);
                }
                Err(Failed::Other) => break,
            };
            if followed.page.server.is_none() {
                followed.page.server = response.page.server.take();
            }
            response = followed;
            target = next;
            followed_any = true;
        }
        if followed_any {
            response.page.url = Some(target.url());
            response.page.elsewhere = target.ip != ip;
        }
        Some(response.page)
    }

    /// One request, over TLS for HTTPS: at most [`MAX_PAGE`] bytes, within
    /// [`PAGE_TIMEOUT`] (the handshake included).
    async fn fetch(
        &self,
        stream: tokio::net::TcpStream,
        target: &Target,
    ) -> Result<Response, Failed> {
        let deadline = tokio::time::Instant::now() + PAGE_TIMEOUT;
        let request = request(target);
        let bytes = match target.scheme {
            Scheme::Http => read_page(stream, &request, deadline).await,
            Scheme::Https => {
                let name = rustls::pki_types::ServerName::IpAddress(target.ip.into());
                let connector = self.tls.as_ref().ok_or(Failed::Other)?;
                let tls = tokio::time::timeout_at(deadline, connector.connect(name, stream))
                    .await
                    .map_err(|_| Failed::Other)?
                    .map_err(|e| {
                        if is_legacy_tls(&e) {
                            Failed::LegacyTls
                        } else {
                            Failed::Other
                        }
                    })?;
                read_page(tls, &request, deadline).await
            }
        };
        bytes
            .as_deref()
            .and_then(parse_response)
            .ok_or(Failed::Other)
    }
}

/// Whether a TLS handshake failed because the device offers no version
/// the scan speaks (1.2 and 1.3): it answered with an older version, or
/// with a `protocol_version` alert. Devices that only offer TLS 1.0 or 1.1
/// do one or the other; rustls has no older versions, and the scan uses
/// no other TLS stack (sc-421).
fn is_legacy_tls(e: &std::io::Error) -> bool {
    e.get_ref()
        .and_then(|e| e.downcast_ref::<rustls::Error>())
        .is_some_and(|e| {
            matches!(
                e,
                rustls::Error::PeerIncompatible(
                    rustls::PeerIncompatible::ServerDoesNotSupportTls12Or13
                ) | rustls::Error::AlertReceived(rustls::AlertDescription::ProtocolVersion)
            )
        })
}

/// The request line and headers for `target`.
fn request(target: &Target) -> String {
    let host = authority(target);
    format!(
        "GET {} HTTP/1.0\r\nHost: {host}\r\nUser-Agent: Huxley-Discovery\r\nAccept: text/html\r\nConnection: close\r\n\r\n",
        target.path
    )
}

/// Sends `request` and reads what comes back by `deadline`: at most
/// [`MAX_PAGE`] bytes, stopping once the title has ended.
async fn read_page<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    request: &str,
    deadline: tokio::time::Instant,
) -> Option<Vec<u8>> {
    tokio::time::timeout_at(deadline, stream.write_all(request.as_bytes()))
        .await
        .ok()?
        .ok()?;
    let mut buf = vec![0u8; MAX_PAGE];
    let mut len = 0;
    // Whatever came back by the deadline is used (a TLS peer that closes
    // without saying so ends the read with an error: that's the end too).
    while len < buf.len() {
        match tokio::time::timeout_at(deadline, stream.read(&mut buf[len..])).await {
            Ok(Ok(n)) if n > 0 => len += n,
            _ => break,
        }
        if has_title_end(&buf[..len]) {
            break;
        }
    }
    buf.truncate(len);
    Some(buf)
}

/// A TLS client that takes any certificate: it only reads a page title,
/// sends nothing secret, and the devices it asks mostly have self-signed
/// certificates. TLS 1.2 and 1.3 with aws-lc-rs's defaults; no session is
/// kept. It reads no files (no root store), so it works in the scan
/// process's sandbox.
fn tls_config() -> Option<Arc<rustls::ClientConfig>> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let mut config = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13, &rustls::version::TLS12])
        .ok()?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AnyCertificate(provider)))
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    config.resumption = rustls::client::Resumption::disabled();
    Some(Arc::new(config))
}

/// Takes every certificate and handshake signature (see [`tls_config`]).
#[derive(Debug)]
struct AnyCertificate(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for AnyCertificate {
    fn verify_server_cert(
        &self,
        _end_entity: &rustls::pki_types::CertificateDer<'_>,
        _intermediates: &[rustls::pki_types::CertificateDer<'_>],
        _server_name: &rustls::pki_types::ServerName<'_>,
        _ocsp_response: &[u8],
        _now: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &rustls::pki_types::CertificateDer<'_>,
        _dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Ok(rustls::client::danger::HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Where a redirect from `from` to `location` goes, if it's followed:
/// `http` or `https` only (each asked as [`Web::fetch`] asks), to the same
/// address or another the scan probes anyway, on the same port or another
/// the job asked for ([`Scope::allows`]). Never off the job's ranges as
/// the device's config cut them down (sc-421). A location with a host name
/// is never followed: the scan resolves no names, so a name can't lead it
/// off the ranges. Neither is one with user info, an IPv6 zone, or
/// anything but visible ASCII.
pub fn redirect(from: &Target, location: &str, scope: &Scope) -> Option<Target> {
    let location = location.trim();
    if location.is_empty()
        || location.len() > MAX_LOCATION
        || !location.bytes().all(|b| b.is_ascii_graphic())
    {
        return None;
    }
    let location = location.split('#').next().unwrap_or_default();
    let lower = location.to_ascii_lowercase();
    let (scheme, rest) = if let Some(rest) = lower.strip_prefix("http://") {
        (Scheme::Http, Some(&location[location.len() - rest.len()..]))
    } else if let Some(rest) = lower.strip_prefix("https://") {
        (
            Scheme::Https,
            Some(&location[location.len() - rest.len()..]),
        )
    } else if let Some(rest) = location.strip_prefix("//") {
        (from.scheme, Some(rest))
    } else {
        (from.scheme, None)
    };
    let target = if let Some(rest) = rest {
        let end = rest.find(['/', '?']).unwrap_or(rest.len());
        let (authority, path) = rest.split_at(end);
        let (ip, port) = authority_address(authority, scheme)?;
        Target {
            scheme,
            ip,
            port,
            path: absolute_path(path),
        }
    } else if location.starts_with('/') {
        Target {
            path: location.to_owned(),
            ..from.clone()
        }
    } else if location
        .split(['/', '?'])
        .next()
        .is_some_and(|first| first.contains(':'))
    {
        // Another scheme (`ftp:`, `javascript:`).
        return None;
    } else {
        // Relative to the current path's directory.
        let path = from.path.split('?').next().unwrap_or("/");
        let dir = &path[..path.rfind('/').map_or(0, |n| n + 1)];
        Target {
            path: absolute_path(&format!("{dir}{location}")),
            ..from.clone()
        }
    };
    scope.allows(from, &target).then_some(target)
}

fn absolute_path(path: &str) -> String {
    if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    }
}

/// An authority's address and port: an IP address only (no user info).
fn authority_address(authority: &str, scheme: Scheme) -> Option<(IpAddr, u16)> {
    if authority.contains('@') {
        return None;
    }
    let (ip, port) = if let Some(v6) = authority.strip_prefix('[') {
        let (ip, after) = v6.split_once(']')?;
        (IpAddr::V6(ip.parse::<Ipv6Addr>().ok()?), after)
    } else {
        let end = authority.find(':').unwrap_or(authority.len());
        (
            IpAddr::V4(authority[..end].parse::<Ipv4Addr>().ok()?),
            &authority[end..],
        )
    };
    let port = match port {
        "" => scheme.default_port(),
        p => p.strip_prefix(':')?.parse().ok().filter(|p| *p != 0)?,
    };
    Some((ip, port))
}

/// Whether a `</title` has come in yet (no need to read further).
fn has_title_end(bytes: &[u8]) -> bool {
    bytes.windows(7).any(|w| w.eq_ignore_ascii_case(b"</title"))
}

/// An HTTP response's `Server` header and its body's title.
pub fn parse_page(response: &[u8]) -> Option<Page> {
    parse_response(response).map(|r| r.page)
}

/// An HTTP response's status, `Server` header, body title and `Location`.
pub fn parse_response(response: &[u8]) -> Option<Response> {
    if !response.starts_with(b"HTTP/") {
        return None;
    }
    let (head, body) = match response.windows(4).position(|w| w == b"\r\n\r\n") {
        Some(at) => (&response[..at + 4], Some(&response[at + 4..])),
        None => (response, None),
    };
    let status = String::from_utf8_lossy(head)
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    Some(Response {
        status,
        page: Page {
            server: server_header(head),
            title: body.and_then(title),
            ..Page::default()
        },
        location: header(head, "location"),
    })
}

/// The text of the first `<title>` element, entities decoded, white space
/// collapsed, control characters dropped, at most [`MAX_TITLE`]
/// characters. A title cut short by the size limit ends where it was cut.
pub fn title(body: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(body);
    // ASCII lower-casing keeps every byte offset.
    let lower = text.to_ascii_lowercase();
    let mut from = 0;
    let open = loop {
        let at = from + lower[from..].find("<title")?;
        let next = lower[at + 6..].chars().next()?;
        if next == '>' || next.is_ascii_whitespace() {
            break at;
        }
        from = at + 6;
    };
    let start = open + lower[open..].find('>')? + 1;
    let end = lower[start..].find('<').map_or(text.len(), |n| start + n);
    let decoded = decode_entities(&text[start..end]);
    let words: Vec<&str> = decoded.split_whitespace().collect();
    let title: String = words
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_TITLE)
        .collect();
    (!title.is_empty()).then_some(title)
}

/// The character references a title is likely to hold: the five XML ones,
/// `&nbsp;`, and numeric ones. Anything else is left as written.
fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let decoded = rest.find(';').filter(|n| *n <= 10).and_then(|n| {
            let name = &rest[1..n];
            let c = match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ => name
                    .strip_prefix("#x")
                    .or_else(|| name.strip_prefix("#X"))
                    .and_then(|h| u32::from_str_radix(h, 16).ok())
                    .or_else(|| name.strip_prefix('#').and_then(|d| d.parse().ok()))
                    .and_then(char::from_u32),
            };
            c.map(|c| (c, n + 1))
        });
        if let Some((c, used)) = decoded {
            out.push(c);
            rest = &rest[used..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

/// The `Server` header of an HTTP response head, trimmed to 512
/// printable characters.
pub fn server_header(head: &[u8]) -> Option<String> {
    header(head, "server")
        .map(|v| {
            v.chars()
                .filter(|c| !c.is_control())
                .take(512)
                .collect::<String>()
        })
        .filter(|v| !v.is_empty())
}

/// The first `name` header of an HTTP response head, trimmed; none if
/// it's empty.
fn header(head: &[u8], name: &str) -> Option<String> {
    let text = String::from_utf8_lossy(head);
    let mut lines = text.split("\r\n");
    if !lines.next()?.starts_with("HTTP/") {
        return None;
    }
    lines
        .take_while(|l| !l.is_empty())
        .find_map(|l| {
            let (n, value) = l.split_once(':')?;
            n.trim()
                .eq_ignore_ascii_case(name)
                .then(|| value.trim().to_owned())
        })
        .filter(|v| !v.is_empty())
}

/// One datagram to the discard port (9) of `ip`, through `socket`.
pub async fn nudge(socket: &tokio::net::UdpSocket, ip: IpAddr) -> bool {
    socket.send_to(&[0], SocketAddr::new(ip, 9)).await.is_ok()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn limiter() -> Limiter {
        Limiter::new(1000, Box::new(super::super::rate::SystemClock::default()))
    }

    /// What redirects may lead to: `ports`, and `addresses` besides the
    /// one asked.
    fn scope(ports: &[u16], addresses: &[&str]) -> Scope {
        Scope {
            ports: ports.to_vec(),
            addresses: addresses.iter().map(|a| a.parse().unwrap()).collect(),
        }
    }

    /// A plain `GET /`, no redirects.
    async fn http_page(stream: tokio::net::TcpStream, ip: IpAddr) -> Option<Page> {
        let port = stream.peer_addr().unwrap().port();
        Web::new(Scope::default())
            .page(stream, Scheme::Http, ip, port, &limiter())
            .await
    }

    /// A server on 127.0.0.1, on a thread and runtime of its own (so a
    /// sandboxed thread can ask it): answers each connection's request
    /// with `answer(request)`, over TLS (a self-signed certificate) when
    /// `tls` names the versions. Its port.
    pub(crate) fn server(
        tls: Option<&'static [&'static rustls::SupportedProtocolVersion]>,
        answer: fn(&str) -> String,
    ) -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        let acceptor = tls.map(|versions| {
            let cert = rcgen::generate_simple_self_signed(vec!["device.invalid".into()]).unwrap();
            let config = rustls::ServerConfig::builder_with_provider(Arc::new(
                rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .with_protocol_versions(versions)
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.cert.der().clone()],
                rustls::pki_types::PrivateKeyDer::Pkcs8(cert.signing_key.serialize_der().into()),
            )
            .unwrap();
            tokio_rustls::TlsAcceptor::from(Arc::new(config))
        });
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                loop {
                    let (stream, _) = listener.accept().await.unwrap();
                    let acceptor = acceptor.clone();
                    tokio::spawn(async move {
                        match acceptor {
                            Some(a) => {
                                if let Ok(s) = a.accept(stream).await {
                                    serve(s, answer).await;
                                }
                            }
                            None => serve(stream, answer).await,
                        }
                    });
                }
            });
        });
        port
    }

    async fn serve<S: AsyncRead + AsyncWrite + Unpin>(mut s: S, answer: fn(&str) -> String) {
        let mut buf = vec![0u8; 4096];
        let mut len = 0;
        while !buf[..len].windows(4).any(|w| w == b"\r\n\r\n") {
            match s.read(&mut buf[len..]).await {
                Ok(n) if n > 0 => len += n,
                _ => return,
            }
        }
        let _ = s
            .write_all(answer(&String::from_utf8_lossy(&buf[..len])).as_bytes())
            .await;
        let _ = s.shutdown().await;
    }

    #[test]
    fn server_headers() {
        assert_eq!(
            server_header(b"HTTP/1.1 200 OK\r\nDate: x\r\nserver:  lighttpd/1.4.59 \r\n\r\n")
                .as_deref(),
            Some("lighttpd/1.4.59")
        );
        assert_eq!(
            server_header(b"HTTP/1.0 404 Not Found\r\n\r\nServer: body"),
            None
        );
        assert_eq!(server_header(b"SSH-2.0-OpenSSH_9.6\r\n"), None);
        assert_eq!(
            server_header(b"HTTP/1.1 200 OK\r\nServer: \x1b[31mx\r\n\r\n").as_deref(),
            Some("[31mx")
        );
        let long = format!("HTTP/1.1 200 OK\r\nServer: {}\r\n\r\n", "a".repeat(2000));
        assert_eq!(server_header(long.as_bytes()).unwrap().len(), 512);
    }

    #[test]
    fn titles() {
        let page = |body: &str| {
            parse_page(format!("HTTP/1.1 200 OK\r\nServer: x\r\n\r\n{body}").as_bytes())
                .unwrap()
                .title
        };
        assert_eq!(
            page("<html><head><TITLE>\n  Router &amp; Co &#8211; Login\t</title>").as_deref(),
            Some("Router & Co \u{2013} Login")
        );
        assert_eq!(
            page("<title lang=\"en\">&lt;b&gt; &#x41;&nbsp;B &bogus; &</title>").as_deref(),
            Some("<b> A B &bogus; &")
        );
        // Not a title element; an empty one; none.
        assert_eq!(
            page("<titlebar>x</titlebar><title>Real</title>").as_deref(),
            Some("Real")
        );
        assert_eq!(page("<title>  </title>"), None);
        assert_eq!(page("<p>hello</p>"), None);
        // Cut short by the size limit: up to where it was cut.
        assert_eq!(page("<title>Half a ti").as_deref(), Some("Half a ti"));
        // Long titles are capped; control characters dropped.
        let long = page(&format!("<title>{}\u{7}</title>", "a".repeat(1000))).unwrap();
        assert_eq!(long.len(), MAX_TITLE);
        // A head with no body, or not HTTP at all.
        assert_eq!(
            parse_page(b"HTTP/1.1 301 Moved\r\nLocation: http://example.com/\r\n"),
            Some(Page::default())
        );
        assert_eq!(parse_page(b"SSH-2.0-OpenSSH_9.6\r\n"), None);
    }

    #[tokio::test]
    async fn connects_and_gets() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 512];
            let n = s.read(&mut buf).await.unwrap();
            assert!(buf[..n].starts_with(b"GET / HTTP/1.0\r\n"));
            s.write_all(
                b"HTTP/1.1 200 OK\r\nServer: test-httpd\r\n\r\n<html><title>Test Page</title>",
            )
            .await
            .unwrap();
            // Kept open: the reader stops at the title's end, not the
            // deadline.
            tokio::time::sleep(Duration::from_secs(30)).await;
        });
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let (found, stream) = tcp(ip, port).await;
        assert_eq!(found, Port::Open);
        let started = std::time::Instant::now();
        assert_eq!(
            http_page(stream.unwrap(), ip).await,
            Some(Page {
                server: Some("test-httpd".into()),
                title: Some("Test Page".into()),
                ..Page::default()
            })
        );
        assert!(started.elapsed() < PAGE_TIMEOUT);
        // A port nobody listens on is refused, at once (on Windows too,
        // where the connect is told not to retry).
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_port = closed.local_addr().unwrap().port();
        drop(closed);
        let started = std::time::Instant::now();
        assert_eq!(tcp(ip, closed_port).await.0, Port::Closed);
        assert!(started.elapsed() < CONNECT_TIMEOUT);
    }

    /// A server that never finishes: what came by the deadline is used.
    #[tokio::test]
    async fn slow_pages_end_at_the_deadline() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 512];
            let _ = s.read(&mut buf).await;
            s.write_all(b"HTTP/1.1 200 OK\r\nServer: slow\r\n\r\n<title>Slo")
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_secs(600)).await;
        });
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let stream = tokio::net::TcpStream::connect((ip, port)).await.unwrap();
        let page = http_page(stream, ip).await.unwrap();
        assert_eq!(page.server.as_deref(), Some("slow"));
        assert_eq!(page.title.as_deref(), Some("Slo"));
    }

    fn at(scheme: Scheme, port: u16, path: &str) -> Target {
        Target {
            scheme,
            ip: "192.168.1.10".parse().unwrap(),
            port,
            path: path.into(),
        }
    }

    /// Redirects are followed on the same address or another the scan
    /// probes, and the job's ports, only; never to a name.
    #[test]
    fn redirects_that_are_followed() {
        let from = at(Scheme::Http, 80, "/admin/index.html");
        let ports = scope(&[80, 443, 8443], &["192.168.1.20", "fd00::20"]);
        let go = |l: &str| redirect(&from, l, &ports);
        assert_eq!(
            go("/login?next=%2F"),
            Some(at(Scheme::Http, 80, "/login?next=%2F"))
        );
        assert_eq!(
            go("login.html#top"),
            Some(at(Scheme::Http, 80, "/admin/login.html"))
        );
        assert_eq!(
            go("https://192.168.1.10/"),
            Some(at(Scheme::Https, 443, "/"))
        );
        assert_eq!(
            go("HTTPS://192.168.1.10:8443"),
            Some(at(Scheme::Https, 8443, "/"))
        );
        assert_eq!(go("//192.168.1.10/x"), Some(at(Scheme::Http, 80, "/x")));
        assert_eq!(go("  /padded  "), Some(at(Scheme::Http, 80, "/padded")));
        // Another address the scan probes (sc-421).
        assert_eq!(
            go("https://192.168.1.20:8443/login"),
            Some(Target {
                ip: "192.168.1.20".parse().unwrap(),
                ..at(Scheme::Https, 8443, "/login")
            })
        );
        assert_eq!(
            go("http://[fd00::20]/").map(|t| t.url()).as_deref(),
            Some("http://[fd00::20]/")
        );
        let v6 = Target {
            ip: "fd00::10".parse().unwrap(),
            ..from.clone()
        };
        assert_eq!(
            redirect(&v6, "https://[fd00::10]:443/a", &ports).map(|t| (t.ip, t.port)),
            Some(("fd00::10".parse().unwrap(), 443))
        );
        // Not followed: an address the scan doesn't probe (even one in
        // the same subnet), the same address written as IPv4-mapped IPv6,
        // a probed address on a port the job didn't ask for, a name, user
        // info, a port the job didn't ask for, other schemes, an IPv6
        // zone, odd characters, odd address forms.
        for refused in [
            "http://192.168.1.11/",
            "http://10.0.0.1/",
            "http://8.8.8.8/",
            "http://[::ffff:192.168.1.20]/",
            "http://[::ffff:192.168.1.10]/",
            "http://192.168.1.20:8080/",
            "http://admin@192.168.1.20/",
            "https://router.local/",
            "http://localhost/",
            "http://admin@192.168.1.10/",
            "http://192.168.1.10:8080/",
            "http://192.168.1.10:0/",
            "ftp://192.168.1.10/",
            "javascript:alert(1)",
            "http://[fe80::1%25eth0]/",
            "/a\r\nX-Injected: 1",
            "/a b",
            "/caf\u{e9}",
            "http://0xc0.168.1.10/",
            "http://192.168.1.010/",
            "",
        ] {
            assert_eq!(go(refused), None, "{refused}");
        }
        assert_eq!(go(&format!("/{}", "a".repeat(MAX_LOCATION))), None);
    }

    #[test]
    fn responses() {
        let r = parse_response(
            b"HTTP/1.1 302 Found\r\nServer: x\r\nLocation:  /login \r\n\r\n<title>Moved</title>",
        )
        .unwrap();
        assert_eq!(r.status, 302);
        assert_eq!(r.location.as_deref(), Some("/login"));
        assert_eq!(r.page.title.as_deref(), Some("Moved"));
        assert_eq!(parse_response(b"HTTP/1.0\r\n\r\n").unwrap().status, 0);
        assert_eq!(
            request(&at(Scheme::Https, 8443, "/a?b")),
            "GET /a?b HTTP/1.0\r\nHost: 192.168.1.10:8443\r\nUser-Agent: Huxley-Discovery\r\nAccept: text/html\r\nConnection: close\r\n\r\n"
        );
        assert!(request(&at(Scheme::Https, 443, "/")).contains("Host: 192.168.1.10\r\n"));
    }

    /// HTTPS pages: any certificate, TLS 1.3 or 1.2.
    #[tokio::test]
    async fn https_pages() {
        static TLS12: &[&rustls::SupportedProtocolVersion] = &[&rustls::version::TLS12];
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let answer = |_: &str| {
            "HTTP/1.1 200 OK\r\nServer: tls-httpd\r\n\r\n<title>Secure Page</title>".to_owned()
        };
        for versions in [rustls::ALL_VERSIONS, TLS12] {
            let port = server(Some(versions), answer);
            let (_, stream) = tcp(ip, port).await;
            let page = Web::new(Scope::default())
                .page(stream.unwrap(), Scheme::Https, ip, port, &limiter())
                .await;
            assert_eq!(
                page,
                Some(Page {
                    server: Some("tls-httpd".into()),
                    title: Some("Secure Page".into()),
                    ..Page::default()
                })
            );
        }
        // Plain HTTP to a TLS port, TLS to a plain one: nothing.
        let tls = server(Some(rustls::ALL_VERSIONS), answer);
        let (_, stream) = tcp(ip, tls).await;
        assert_eq!(http_page(stream.unwrap(), ip).await, None);
        let plain = server(None, answer);
        let (_, stream) = tcp(ip, plain).await;
        let page = Web::new(Scope::default())
            .page(stream.unwrap(), Scheme::Https, ip, plain, &limiter())
            .await;
        assert_eq!(page, None);
    }

    /// A plain page redirects to an HTTPS one on another of the job's
    /// ports, which redirects to a page of its own: both followed. One
    /// that redirects off the address keeps its own title.
    #[tokio::test]
    async fn redirects_are_followed_on_the_same_address() {
        static TLS_PORT: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let tls = server(Some(rustls::ALL_VERSIONS), |request| {
            if request.starts_with("GET /login HTTP/1.0\r\n") {
                "HTTP/1.1 200 OK\r\n\r\n<title>Log In</title>".to_owned()
            } else {
                "HTTP/1.1 301 Moved\r\nServer: tls-httpd\r\nLocation: login\r\n\r\n".to_owned()
            }
        });
        TLS_PORT.set(tls).unwrap();
        let plain = server(None, |_| {
            format!(
                "HTTP/1.1 302 Found\r\nLocation: https://127.0.0.1:{}/\r\n\r\n<title>Moved</title>",
                TLS_PORT.get().unwrap()
            )
        });
        let ask = |ports: Vec<u16>| async move {
            let (_, stream) = tcp(ip, plain).await;
            Web::new(scope(&ports, &[]))
                .page(stream.unwrap(), Scheme::Http, ip, plain, &limiter())
                .await
        };
        // The title is the last page's, the server the last one that said.
        assert_eq!(
            ask(vec![plain, tls]).await,
            Some(Page {
                server: Some("tls-httpd".into()),
                title: Some("Log In".into()),
                url: Some(format!("https://127.0.0.1:{tls}/login")),
                ..Page::default()
            })
        );
        // The TLS port isn't the job's: not followed.
        let page = ask(vec![plain]).await.unwrap();
        assert_eq!(page.title.as_deref(), Some("Moved"));
        assert_eq!(page.url, None);
        // Off the address: not followed (127.0.0.2 isn't asked at all).
        let away = server(None, |_| {
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.2/\r\n\r\n<title>Away</title>"
                .to_owned()
        });
        let (_, stream) = tcp(ip, away).await;
        let page = Web::new(scope(&[away, 80], &["127.0.0.3"]))
            .page(stream.unwrap(), Scheme::Http, ip, away, &limiter())
            .await;
        assert_eq!(page.and_then(|p| p.title).as_deref(), Some("Away"));
    }

    /// A server like [`server`] on `ip` (another loopback address).
    #[cfg(any(target_os = "linux", windows))]
    fn server_on(ip: &str, answer: fn(&str) -> String) -> u16 {
        let listener = std::net::TcpListener::bind((ip, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        listener.set_nonblocking(true).unwrap();
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                loop {
                    let (stream, _) = listener.accept().await.unwrap();
                    tokio::spawn(serve(stream, answer));
                }
            });
        });
        port
    }

    /// A redirect to another address the scan probes is followed, and the
    /// result says where the page came from; one to an address it doesn't
    /// probe is never asked (sc-421). Other loopback addresses than
    /// 127.0.0.1 need Linux or Windows.
    #[cfg(any(target_os = "linux", windows))]
    #[tokio::test]
    async fn redirects_are_followed_to_other_probed_addresses() {
        static OTHER: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
        static OUTSIDE: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
        static OUTSIDE_ASKED: std::sync::atomic::AtomicUsize =
            std::sync::atomic::AtomicUsize::new(0);
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let other = server_on("127.0.0.2", |_| {
            "HTTP/1.1 200 OK\r\nServer: other-httpd\r\n\r\n<title>Controller</title>".to_owned()
        });
        OTHER.set(other).unwrap();
        let outside = server_on("127.0.0.4", |_| {
            OUTSIDE_ASKED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            "HTTP/1.1 200 OK\r\n\r\n<title>Outside</title>".to_owned()
        });
        OUTSIDE.set(outside).unwrap();
        let to_other = server(None, |_| {
            format!(
                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.2:{}/ui\r\n\r\n<title>Moved</title>",
                OTHER.get().unwrap()
            )
        });
        let to_outside = server(None, |_| {
            format!(
                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.4:{}/\r\n\r\n<title>Moved</title>",
                OUTSIDE.get().unwrap()
            )
        });
        let web = Web::new(scope(
            &[to_other, to_outside, other, outside],
            &["127.0.0.2"],
        ));
        let (_, stream) = tcp(ip, to_other).await;
        let page = web
            .page(stream.unwrap(), Scheme::Http, ip, to_other, &limiter())
            .await;
        assert_eq!(
            page,
            Some(Page {
                server: Some("other-httpd".into()),
                title: Some("Controller".into()),
                url: Some(format!("http://127.0.0.2:{other}/ui")),
                elsewhere: true,
                ..Page::default()
            })
        );
        let (_, stream) = tcp(ip, to_outside).await;
        let page = web
            .page(stream.unwrap(), Scheme::Http, ip, to_outside, &limiter())
            .await
            .unwrap();
        assert_eq!(page.title.as_deref(), Some("Moved"));
        assert_eq!(page.url, None);
        assert_eq!(OUTSIDE_ASKED.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    /// A TLS server stand-in that answers every hello with `reply`.
    fn legacy_server(reply: &'static [u8]) -> u16 {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                std::thread::spawn(move || {
                    use std::io::{Read as _, Write as _};
                    let mut buf = [0u8; 4096];
                    let _ = stream.read(&mut buf);
                    let _ = stream.write_all(reply);
                    let _ = stream.read(&mut buf);
                });
            }
        });
        port
    }

    /// A TLS 1.0 `ServerHello` (`TLS_RSA_WITH_AES_128_CBC_SHA`, no
    /// extensions), as a device that offers nothing newer answers.
    const TLS10_HELLO: &[u8] = &[
        0x16, 0x03, 0x01, 0x00, 0x2a, // handshake record, TLS 1.0
        0x02, 0x00, 0x00, 0x26, // ServerHello
        0x03, 0x01, // TLS 1.0
        1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25,
        26, 27, 28, 29, 30, 31, 32,   // random
        0x00, // no session ID
        0x00, 0x2f, // cipher suite
        0x00, // no compression
    ];
    /// A fatal `protocol_version` alert.
    const PROTOCOL_VERSION_ALERT: &[u8] = &[0x15, 0x03, 0x01, 0x00, 0x02, 0x02, 0x46];
    /// A fatal `handshake_failure` alert: not about versions.
    const HANDSHAKE_FAILURE_ALERT: &[u8] = &[0x15, 0x03, 0x03, 0x00, 0x02, 0x02, 0x28];

    /// A device that offers only TLS older than 1.2 gives no title, but the
    /// page says so (sc-421); other TLS failures say nothing.
    #[tokio::test]
    async fn legacy_tls_is_recorded() {
        static LEGACY: std::sync::OnceLock<u16> = std::sync::OnceLock::new();
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let ask = |port: u16| async move {
            let (_, stream) = tcp(ip, port).await;
            Web::new(Scope::default())
                .page(stream.unwrap(), Scheme::Https, ip, port, &limiter())
                .await
        };
        for reply in [TLS10_HELLO, PROTOCOL_VERSION_ALERT] {
            assert_eq!(
                ask(legacy_server(reply)).await,
                Some(Page {
                    legacy_tls: true,
                    ..Page::default()
                })
            );
        }
        assert_eq!(ask(legacy_server(HANDSHAKE_FAILURE_ALERT)).await, None);
        assert_eq!(ask(legacy_server(b"HTTP/1.1 400 Bad\r\n\r\n")).await, None);

        // A plain page redirects to one: its own title, and where it led.
        let legacy = legacy_server(TLS10_HELLO);
        LEGACY.set(legacy).unwrap();
        let plain = server(None, |_| {
            format!(
                "HTTP/1.1 301 Moved\r\nServer: old-httpd\r\nLocation: https://127.0.0.1:{}/\r\n\r\n<title>Moved</title>",
                LEGACY.get().unwrap()
            )
        });
        let (_, stream) = tcp(ip, plain).await;
        let page = Web::new(scope(&[plain, legacy], &[]))
            .page(stream.unwrap(), Scheme::Http, ip, plain, &limiter())
            .await;
        assert_eq!(
            page,
            Some(Page {
                server: Some("old-httpd".into()),
                title: Some("Moved".into()),
                url: Some(format!("https://127.0.0.1:{legacy}/")),
                legacy_tls: true,
                elsewhere: false,
            })
        );
    }

    /// A page that redirects to itself: followed [`MAX_REDIRECTS`] times.
    #[tokio::test]
    async fn redirect_loops_stop() {
        static ASKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let port = server(None, |_| {
            let n = ASKED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            format!("HTTP/1.1 307 Again\r\nLocation: /\r\n\r\n<title>Hop {n}</title>")
        });
        let (_, stream) = tcp(ip, port).await;
        let page = Web::new(Scope::default())
            .page(stream.unwrap(), Scheme::Http, ip, port, &limiter())
            .await;
        assert_eq!(
            ASKED.load(std::sync::atomic::Ordering::SeqCst),
            1 + MAX_REDIRECTS
        );
        assert_eq!(
            page.and_then(|p| p.title),
            Some(format!("Hop {MAX_REDIRECTS}"))
        );
    }
}
