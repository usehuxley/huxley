//! `CONNECT` through a proxy that wants Negotiate (Kerberos, SPNEGO) or
//! NTLM (sc-288). These are connection-based: the proxy answers `407` with
//! a challenge, the agent answers with a token on the same connection, and
//! so on until `200`. The tokens come from the platform ([`ProxyAuth`]:
//! SSPI on Windows, GSSAPI elsewhere, in `huxley-agent`); this module only
//! carries them.
//!
//! Basic still goes first when the config has a username and password,
//! as before (sc-248); a proxy that refuses it and offers Negotiate or NTLM
//! gets those instead. Of the schemes both sides can do, the platform's
//! best goes first; if its first token can't be made (no Kerberos ticket),
//! the next one is tried (sc-335).
//!
//! Once a token has been sent, the scheme is kept: a proxy that answers a
//! Kerberos token with another `407` doesn't get NTLM (sc-360). Anyone who
//! can make the proxy (or something in front of it) answer `407` could
//! otherwise push the agent from Kerberos down to NTLM, whose responses can
//! be cracked offline or relayed. The error says why Kerberos may have
//! failed instead (the proxy's service principal, the clock), never the
//! tokens.

use std::future::Future;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};

use crate::tunnel::{HEAD_TIMEOUT, Opened, TunnelError};

/// A connection-based authentication scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scheme {
    Negotiate,
    Ntlm,
}

impl Scheme {
    pub fn name(self) -> &'static str {
        match self {
            Self::Negotiate => "Negotiate",
            Self::Ntlm => "NTLM",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        if name.eq_ignore_ascii_case("negotiate") {
            Some(Self::Negotiate)
        } else if name.eq_ignore_ascii_case("ntlm") {
            Some(Self::Ntlm)
        } else {
            None
        }
    }
}

/// One exchange with one proxy, on one connection.
pub trait AuthExchange: Send {
    /// The next token to send, given the proxy's last one (none at first).
    /// May block (Kerberos may ask a KDC): it's called off the runtime.
    fn step(&mut self, challenge: Option<&[u8]>) -> Result<Vec<u8>, String>;
}

/// Starts exchanges with a proxy, with the platform's credentials.
pub trait ProxyAuth: Send + Sync + std::fmt::Debug {
    /// The schemes it can do, best first.
    fn schemes(&self) -> Vec<Scheme>;
    /// Starts an exchange for `scheme` with the proxy at `proxy_host`.
    fn start(&self, scheme: Scheme, proxy_host: &str) -> Result<Box<dyn AuthExchange>, String>;
}

/// The most round trips an exchange may take (Negotiate takes one or two,
/// NTLM two).
const MAX_LEGS: usize = 4;

/// The largest `407` body the agent reads past to keep the connection.
const MAX_BODY: usize = 64 * 1024;

/// What to check when the proxy refuses a Kerberos token it took
/// (sc-360), and why NTLM isn't tried next. Names the service principal
/// the token was for; nothing secret.
fn kerberos_hint(proxy_host: &str) -> String {
    format!(
        "the ticket was for HTTP/{proxy_host}: check that the proxy's service account has that \
         service principal (name the proxy in `proxy` by it, usually its full DNS name), that \
         this device's clock is within 5 minutes of the domain controllers', and that the \
         account may use the proxy. NTLM isn't tried after a refused Kerberos token, so a \
         forced 407 can't downgrade the agent"
    )
}

/// A response head.
#[derive(Debug)]
struct Head {
    status: String,
    code: u16,
    http10: bool,
    headers: Vec<(String, String)>,
}

impl Head {
    fn parse(text: &str) -> Result<Self, TunnelError> {
        let mut lines = text.split("\r\n");
        let status = lines.next().unwrap_or_default();
        let mut parts = status.splitn(3, ' ');
        let version = parts.next().unwrap_or_default();
        let code = parts.next().unwrap_or_default();
        if !version.starts_with("HTTP/1.") || code.len() != 3 {
            return Err(TunnelError::Malformed(truncate(status)));
        }
        let code = code
            .parse()
            .map_err(|_| TunnelError::Malformed(truncate(status)))?;
        let headers = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(n, v)| (n.trim().to_ascii_lowercase(), v.trim().to_owned()))
            .collect();
        Ok(Self {
            status: truncate(status),
            code,
            http10: version == "HTTP/1.0",
            headers,
        })
    }

    fn values<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.headers
            .iter()
            .filter(move |(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }

    /// The schemes the proxy offers, from `Proxy-Authenticate`.
    fn offered(&self) -> Vec<String> {
        self.values("proxy-authenticate")
            .filter_map(|v| v.split_whitespace().next())
            .map(|s| s.trim_end_matches(',').to_owned())
            .collect()
    }

    /// The proxy's token for `scheme`, if it sent one.
    fn challenge(&self, scheme: Scheme) -> Option<Vec<u8>> {
        self.values("proxy-authenticate").find_map(|v| {
            let (name, token) = v.split_once(' ')?;
            if Scheme::parse(name)? != scheme {
                return None;
            }
            STANDARD.decode(token.trim()).ok()
        })
    }

    /// Whether the proxy keeps the connection open after this response.
    fn keeps_alive(&self) -> bool {
        let says = |word: &str| {
            self.values("connection")
                .chain(self.values("proxy-connection"))
                .any(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case(word)))
        };
        if says("close") {
            return false;
        }
        !self.http10 || says("keep-alive")
    }

    fn opened(&self) -> Opened {
        Opened {
            relay: self
                .values(crate::tunnel::RELAY_HEADER)
                .next()
                .map(str::to_owned)
                .filter(|v| {
                    !v.is_empty() && v.len() <= 64 && v.bytes().all(|b| b.is_ascii_graphic())
                }),
        }
    }
}

fn truncate(line: &str) -> String {
    line.chars().take(120).collect()
}

/// Reads past a response body, so the connection can carry the next
/// request. False when it can't be kept (no length, too long, closed).
async fn skip_body<S: AsyncRead + Unpin>(stream: &mut S, head: &Head) -> bool {
    if !head.keeps_alive() {
        return false;
    }
    if head
        .values("transfer-encoding")
        .any(|v| v.to_ascii_lowercase().contains("chunked"))
    {
        return skip_chunked(stream).await.is_ok();
    }
    let Some(length) = head
        .values("content-length")
        .next()
        .and_then(|v| v.parse::<usize>().ok())
    else {
        // Without a length the body runs to the end of the connection.
        return false;
    };
    if length > MAX_BODY {
        return false;
    }
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).await.is_ok()
}

async fn skip_chunked<S: AsyncRead + Unpin>(stream: &mut S) -> std::io::Result<()> {
    let bad = || std::io::Error::other("bad chunked body");
    let mut total = 0usize;
    loop {
        let line = read_line(stream).await?;
        let size = usize::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16)
            .map_err(|_| bad())?;
        total += size;
        if total > MAX_BODY {
            return Err(bad());
        }
        if size == 0 {
            // Trailers, up to the blank line.
            while !read_line(stream).await?.is_empty() {}
            return Ok(());
        }
        let mut chunk = vec![0u8; size + 2];
        stream.read_exact(&mut chunk).await?;
    }
}

async fn read_line<S: AsyncRead + Unpin>(stream: &mut S) -> std::io::Result<String> {
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    while !line.ends_with(b"\r\n") {
        if line.len() > 1024 {
            return Err(std::io::Error::other("line too long"));
        }
        stream.read_exact(&mut byte).await?;
        line.push(byte[0]);
    }
    line.truncate(line.len() - 2);
    String::from_utf8(line).map_err(|_| std::io::Error::other("not UTF-8"))
}

async fn ask<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    target: &str,
    authorization: Option<&str>,
) -> Result<Head, TunnelError> {
    let auth = authorization.map_or_default(|a| format!("Proxy-Authorization: {a}\r\n"));
    let request = format!(
        "CONNECT {target} HTTP/1.1\r\nHost: {target}\r\nUser-Agent: huxley-agent\r\nProxy-Connection: keep-alive\r\n{auth}\r\n"
    );
    tokio::time::timeout(HEAD_TIMEOUT, async {
        stream.write_all(request.as_bytes()).await?;
        stream.flush().await?;
        Head::parse(&crate::tunnel::read_response_head(stream).await?)
    })
    .await
    .map_err(|_| TunnelError::Timeout(HEAD_TIMEOUT))?
}

/// One leg of the exchange, off the runtime.
async fn step(
    exchange: Box<dyn AuthExchange>,
    challenge: Option<Vec<u8>>,
) -> Result<(Box<dyn AuthExchange>, Vec<u8>), TunnelError> {
    let mut exchange = exchange;
    let (exchange, token) = tokio::task::spawn_blocking(move || {
        let token = exchange.step(challenge.as_deref());
        (exchange, token)
    })
    .await
    .map_err(|e| TunnelError::Refused(format!("proxy authentication failed: {e}")))?;
    let token = token.map_err(|e| TunnelError::Refused(format!("proxy authentication: {e}")))?;
    Ok((exchange, token))
}

/// Starts the first of `schemes` whose first token can be made: one that
/// can't (no Kerberos ticket: no realm, no KDC, a wrong password) gives way
/// to the next (sc-335). Nothing has been sent for it yet, so the proxy
/// never sees the failed attempt.
async fn first_leg(
    auth: &dyn ProxyAuth,
    schemes: &[Scheme],
    proxy_host: &str,
) -> Result<(Scheme, Box<dyn AuthExchange>, Vec<u8>), TunnelError> {
    let mut failures = Vec::new();
    for &scheme in schemes {
        let started = match auth.start(scheme, proxy_host) {
            Ok(exchange) => step(exchange, None).await,
            Err(e) => Err(TunnelError::Refused(format!("proxy authentication: {e}"))),
        };
        match started {
            Ok((exchange, token)) => return Ok((scheme, exchange, token)),
            Err(TunnelError::Refused(why)) => failures.push((scheme, why)),
            Err(e) => return Err(e),
        }
    }
    let why = match failures.as_slice() {
        [(_, why)] => why.clone(),
        all => all
            .iter()
            .map(|(scheme, why)| format!("{}: {why}", scheme.name()))
            .collect::<Vec<_>>()
            .join("; "),
    };
    Err(TunnelError::Refused(why))
}

/// Asks a proxy for a tunnel to `target`, connecting with `connect` (again
/// if the proxy closes the connection after its first `407`). `basic` is
/// a `Proxy-Authorization` value to send first; `auth` answers Negotiate
/// or NTLM challenges, for the proxy at `proxy_host`.
pub async fn open<S, F, Fut>(
    connect: F,
    target: &str,
    proxy_host: &str,
    basic: Option<&str>,
    auth: Option<&Arc<dyn ProxyAuth>>,
) -> Result<(S, Opened), TunnelError>
where
    S: AsyncRead + AsyncWrite + Unpin,
    F: Fn() -> Fut,
    Fut: Future<Output = std::io::Result<S>>,
{
    if target.is_empty()
        || target
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
    {
        return Err(TunnelError::Malformed(format!("bad target {target:?}")));
    }
    if basic.is_some_and(|a| a.bytes().any(|b| b.is_ascii_control())) {
        return Err(TunnelError::Malformed("bad proxy credentials".into()));
    }
    let mut stream = connect().await?;
    let head = ask(&mut stream, target, basic).await?;
    if head.code == 200 {
        return Ok((stream, head.opened()));
    }
    if head.code != 407 {
        return Err(TunnelError::Refused(head.status));
    }
    let offered = head.offered();
    let schemes: Vec<Scheme> = auth.map_or_default(|a| {
        a.schemes()
            .into_iter()
            .filter(|s| {
                offered
                    .iter()
                    .any(|o| Scheme::parse(o).is_some_and(|o| o == *s))
            })
            .collect()
    });
    let (Some(auth), false) = (auth, schemes.is_empty()) else {
        let wants = if offered.is_empty() {
            String::new()
        } else {
            format!("; it asks for {}", offered.join(", "))
        };
        let why = if basic.is_some() {
            "the proxy refused the credentials in agent.toml"
        } else {
            "the proxy needs credentials"
        };
        return Err(TunnelError::Refused(format!(
            "{} ({why}{wants})",
            head.status
        )));
    };
    if !skip_body(&mut stream, &head).await {
        stream = connect().await?;
    }
    let (scheme, mut exchange, mut token) = first_leg(auth.as_ref(), &schemes, proxy_host).await?;
    for _ in 0..MAX_LEGS {
        let value = format!("{} {}", scheme.name(), STANDARD.encode(&token));
        let head = ask(&mut stream, target, Some(&value)).await?;
        if head.code == 200 {
            return Ok((stream, head.opened()));
        }
        if head.code != 407 {
            return Err(TunnelError::Refused(head.status));
        }
        let Some(challenge) = head.challenge(scheme) else {
            return Err(TunnelError::Refused(match scheme {
                Scheme::Negotiate => format!(
                    "{} (the proxy refused this device's Negotiate (Kerberos) token; {})",
                    head.status,
                    kerberos_hint(proxy_host)
                ),
                Scheme::Ntlm => format!(
                    "{} (the proxy refused this device's NTLM credentials)",
                    head.status
                ),
            }));
        };
        if !skip_body(&mut stream, &head).await {
            return Err(TunnelError::Refused(format!(
                "{} (the proxy closed the connection during {})",
                head.status,
                scheme.name()
            )));
        }
        (exchange, token) = match step(exchange, Some(challenge)).await {
            // The proxy's reply token says why (KRB_AP_ERR_SKEW, an unknown
            // principal…): GSSAPI or SSPI turns it into the error.
            Err(TunnelError::Refused(why)) if scheme == Scheme::Negotiate => {
                return Err(TunnelError::Refused(format!(
                    "{} ({why}; {})",
                    head.status,
                    kerberos_hint(proxy_host)
                )));
            }
            other => other?,
        };
    }
    Err(TunnelError::Refused(format!(
        "{} took more than {MAX_LEGS} round trips",
        scheme.name()
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tunnel::read_head;

    /// A fake NTLM-style exchange: "one", then "three" for the challenge
    /// "two".
    #[derive(Debug)]
    struct Fake(Vec<Scheme>);

    struct FakeExchange;

    impl AuthExchange for FakeExchange {
        fn step(&mut self, challenge: Option<&[u8]>) -> Result<Vec<u8>, String> {
            match challenge {
                None => Ok(b"one".to_vec()),
                Some(b"two") => Ok(b"three".to_vec()),
                Some(other) => Err(format!("unexpected {other:?}")),
            }
        }
    }

    impl ProxyAuth for Fake {
        fn schemes(&self) -> Vec<Scheme> {
            self.0.clone()
        }
        fn start(&self, _: Scheme, host: &str) -> Result<Box<dyn AuthExchange>, String> {
            assert_eq!(host, "proxy.corp");
            Ok(Box::new(FakeExchange))
        }
    }

    fn b64(s: &str) -> String {
        STANDARD.encode(s)
    }

    /// A proxy on one duplex stream that answers each request in turn,
    /// recording the requests.
    fn proxy(
        answers: Vec<String>,
    ) -> (
        tokio::io::DuplexStream,
        tokio::task::JoinHandle<Vec<String>>,
    ) {
        let (agent, mut proxy) = tokio::io::duplex(64 * 1024);
        let task = tokio::spawn(async move {
            let mut seen = Vec::new();
            for answer in answers {
                let Ok((head, _)) = read_head(&mut proxy).await else {
                    break;
                };
                seen.push(head);
                proxy.write_all(answer.as_bytes()).await.unwrap();
            }
            seen
        });
        (agent, task)
    }

    #[test]
    fn heads_say_what_the_proxy_offers() {
        let head = Head::parse(
            "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Negotiate\r\nProxy-Authenticate: NTLM\r\nProxy-Authenticate: Basic realm=\"corp\"\r\nContent-Length: 5\r\n\r\n",
        )
        .unwrap();
        assert_eq!(head.offered(), ["Negotiate", "NTLM", "Basic"]);
        assert!(head.keeps_alive());
        assert!(head.challenge(Scheme::Ntlm).is_none());
        let head = Head::parse(&format!(
            "HTTP/1.1 407 x\r\nproxy-authenticate: NTLM {}\r\n\r\n",
            b64("two")
        ))
        .unwrap();
        assert_eq!(head.challenge(Scheme::Ntlm).as_deref(), Some(&b"two"[..]));
        assert!(head.challenge(Scheme::Negotiate).is_none());
        assert!(!Head::parse("HTTP/1.0 407 x\r\n\r\n").unwrap().keeps_alive());
        assert!(
            !Head::parse("HTTP/1.1 407 x\r\nConnection: close\r\n\r\n")
                .unwrap()
                .keeps_alive()
        );
    }

    #[tokio::test]
    async fn an_ntlm_proxy_gets_tokens_on_one_connection() {
        let auth: Arc<dyn ProxyAuth> = Arc::new(Fake(vec![Scheme::Negotiate, Scheme::Ntlm]));
        let (stream, proxy) = proxy(vec![
            "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: NTLM\r\nProxy-Authenticate: Basic realm=\"x\"\r\nContent-Length: 4\r\n\r\nnope".into(),
            format!("HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: NTLM {}\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n", b64("two")),
            "HTTP/1.1 200 Connection established\r\n\r\n".into(),
        ]);
        let once = std::sync::Mutex::new(Some(stream));
        let connect = || {
            let s = once.lock().unwrap().take();
            async move { s.ok_or_else(|| std::io::Error::other("connected twice")) }
        };
        let (_, opened) = open(connect, "gw:8444", "proxy.corp", None, Some(&auth))
            .await
            .unwrap();
        assert!(opened.relay.is_none());
        let seen = proxy.await.unwrap();
        assert_eq!(seen.len(), 3);
        assert!(!seen[0].contains("Proxy-Authorization"));
        assert!(
            seen[1].contains(&format!("Proxy-Authorization: NTLM {}\r\n", b64("one"))),
            "{}",
            seen[1]
        );
        assert!(seen[2].contains(&format!("Proxy-Authorization: NTLM {}\r\n", b64("three"))));
    }

    #[tokio::test]
    async fn a_proxy_that_closes_after_its_first_407_is_asked_again() {
        let auth: Arc<dyn ProxyAuth> = Arc::new(Fake(vec![Scheme::Negotiate]));
        let (first, first_proxy) = proxy(vec![
            "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Negotiate\r\nConnection: close\r\n\r\n".into(),
        ]);
        let (second, second_proxy) =
            proxy(vec!["HTTP/1.1 200 Connection established\r\n\r\n".into()]);
        let streams = std::sync::Mutex::new(vec![second, first]);
        let connect = || {
            let s = streams.lock().unwrap().pop();
            async move { s.ok_or_else(|| std::io::Error::other("no more")) }
        };
        // Basic first (the config has credentials), then Negotiate.
        open(
            connect,
            "gw:8444",
            "proxy.corp",
            Some("Basic dTpw"),
            Some(&auth),
        )
        .await
        .unwrap();
        assert!(first_proxy.await.unwrap()[0].contains("Proxy-Authorization: Basic dTpw"));
        assert!(
            second_proxy.await.unwrap()[0]
                .contains(&format!("Proxy-Authorization: Negotiate {}", b64("one")))
        );
    }

    /// Kerberos first, as an account whose ticket can't be got: its first
    /// leg fails before anything is sent.
    #[derive(Debug)]
    struct NoTicket;

    struct NoTicketExchange;

    impl AuthExchange for NoTicketExchange {
        fn step(&mut self, _: Option<&[u8]>) -> Result<Vec<u8>, String> {
            Err("Kerberos as alice@CORP.TEST: cannot find KDC".into())
        }
    }

    impl ProxyAuth for NoTicket {
        fn schemes(&self) -> Vec<Scheme> {
            vec![Scheme::Negotiate, Scheme::Ntlm]
        }
        fn start(&self, scheme: Scheme, _: &str) -> Result<Box<dyn AuthExchange>, String> {
            Ok(match scheme {
                Scheme::Negotiate => Box::new(NoTicketExchange),
                Scheme::Ntlm => Box::new(FakeExchange),
            })
        }
    }

    #[tokio::test]
    async fn no_kerberos_ticket_falls_back_to_ntlm() {
        let auth: Arc<dyn ProxyAuth> = Arc::new(NoTicket);
        let (stream, proxy) = proxy(vec![
            "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Negotiate\r\nProxy-Authenticate: NTLM\r\nContent-Length: 0\r\n\r\n".into(),
            format!("HTTP/1.1 407 x\r\nProxy-Authenticate: NTLM {}\r\nContent-Length: 0\r\n\r\n", b64("two")),
            "HTTP/1.1 200 Connection established\r\n\r\n".into(),
        ]);
        let once = std::sync::Mutex::new(Some(stream));
        let connect = || {
            let s = once.lock().unwrap().take();
            async move { s.ok_or_else(|| std::io::Error::other("connected twice")) }
        };
        open(connect, "gw:8444", "proxy.corp", None, Some(&auth))
            .await
            .unwrap();
        let seen = proxy.await.unwrap();
        // The proxy never saw a Negotiate attempt.
        assert!(seen.iter().all(|h| !h.contains("Negotiate")), "{seen:?}");
        assert!(seen[1].contains(&format!("Proxy-Authorization: NTLM {}\r\n", b64("one"))));
    }

    #[tokio::test]
    async fn a_proxy_that_offers_only_negotiate_gets_the_kerberos_error() {
        let auth: Arc<dyn ProxyAuth> = Arc::new(NoTicket);
        let (stream, _p) = proxy(vec![
            "HTTP/1.1 407 x\r\nProxy-Authenticate: Negotiate\r\nContent-Length: 0\r\n\r\n".into(),
        ]);
        let once = std::sync::Mutex::new(Some(stream));
        let connect = || {
            let s = once.lock().unwrap().take();
            async move { s.ok_or_else(|| std::io::Error::other("again")) }
        };
        let err = open(connect, "gw:8444", "proxy.corp", None, Some(&auth))
            .await
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("proxy authentication: Kerberos as alice@CORP.TEST: cannot find KDC"),
            "{err}"
        );
    }

    #[tokio::test]
    async fn refusals_say_what_the_proxy_wanted() {
        // Nothing to answer Negotiate with.
        let (stream, _p) = proxy(vec![
            "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Negotiate\r\nContent-Length: 0\r\n\r\n".into(),
        ]);
        let once = std::sync::Mutex::new(Some(stream));
        let connect = || {
            let s = once.lock().unwrap().take();
            async move { s.ok_or_else(|| std::io::Error::other("again")) }
        };
        let err = open(connect, "gw:8444", "proxy.corp", None, None)
            .await
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("needs credentials; it asks for Negotiate"),
            "{err}"
        );

        // The token was refused: a 407 with no challenge.
        let auth: Arc<dyn ProxyAuth> = Arc::new(Fake(vec![Scheme::Negotiate]));
        let (stream, _p) = proxy(vec![
            "HTTP/1.1 407 x\r\nProxy-Authenticate: Negotiate\r\nContent-Length: 0\r\n\r\n".into(),
            "HTTP/1.1 407 x\r\nProxy-Authenticate: Negotiate\r\nContent-Length: 0\r\n\r\n".into(),
        ]);
        let once = std::sync::Mutex::new(Some(stream));
        let connect = || {
            let s = once.lock().unwrap().take();
            async move { s.ok_or_else(|| std::io::Error::other("again")) }
        };
        let err = open(connect, "gw:8444", "proxy.corp", None, Some(&auth))
            .await
            .unwrap_err();
        assert!(
            err.to_string()
                .contains("refused this device's Negotiate (Kerberos) token"),
            "{err}"
        );
    }

    /// Records the schemes it was asked to start.
    #[derive(Debug, Default)]
    struct Recording(std::sync::Mutex<Vec<Scheme>>);

    impl ProxyAuth for Recording {
        fn schemes(&self) -> Vec<Scheme> {
            vec![Scheme::Negotiate, Scheme::Ntlm]
        }
        fn start(&self, scheme: Scheme, _: &str) -> Result<Box<dyn AuthExchange>, String> {
            self.0.lock().unwrap().push(scheme);
            Ok(Box::new(FakeExchange))
        }
    }

    /// A proxy that offers both and refuses the Kerberos token it took
    /// (a wrong SPN, clock skew, or someone forcing a 407) doesn't get
    /// NTLM, on this connection or a new one (sc-360); the error says what
    /// to check, and holds no token.
    #[tokio::test]
    async fn a_refused_kerberos_token_is_not_followed_by_ntlm() {
        let recording = Arc::new(Recording::default());
        let auth: Arc<dyn ProxyAuth> = recording.clone();
        let both = "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Negotiate\r\nProxy-Authenticate: NTLM\r\nContent-Length: 0\r\n\r\n";
        let (stream, proxy) = proxy(vec![both.into(), both.into(), both.into()]);
        let once = std::sync::Mutex::new(Some(stream));
        let connects = std::sync::atomic::AtomicUsize::new(0);
        let connect = || {
            connects.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let s = once.lock().unwrap().take();
            async move { s.ok_or_else(|| std::io::Error::other("connected twice")) }
        };
        let err = open(connect, "gw:8444", "proxy.corp.example", None, Some(&auth))
            .await
            .unwrap_err()
            .to_string();
        assert_eq!(*recording.0.lock().unwrap(), [Scheme::Negotiate]);
        assert_eq!(connects.load(std::sync::atomic::Ordering::SeqCst), 1);
        let seen = proxy.await.unwrap();
        assert_eq!(seen.len(), 2, "{seen:?}");
        assert!(seen.iter().all(|h| !h.contains("NTLM")), "{seen:?}");
        assert!(
            err.contains("refused this device's Negotiate (Kerberos) token"),
            "{err}"
        );
        assert!(err.contains("HTTP/proxy.corp.example"), "{err}");
        assert!(err.contains("clock"), "{err}");
        assert!(err.contains("NTLM isn't tried"), "{err}");
        assert!(!err.contains(&b64("one")), "{err}");
    }

    /// The proxy's reply token turned into an error (here, clock skew)
    /// fails the same way, with the reason and the hint, and no NTLM.
    #[tokio::test]
    async fn a_kerberos_error_token_is_explained_without_ntlm() {
        struct Skewed;
        impl AuthExchange for Skewed {
            fn step(&mut self, challenge: Option<&[u8]>) -> Result<Vec<u8>, String> {
                match challenge {
                    None => Ok(b"one".to_vec()),
                    Some(_) => Err("Clock skew too great".into()),
                }
            }
        }
        #[derive(Debug)]
        struct SkewedAuth;
        impl ProxyAuth for SkewedAuth {
            fn schemes(&self) -> Vec<Scheme> {
                vec![Scheme::Negotiate, Scheme::Ntlm]
            }
            fn start(&self, scheme: Scheme, _: &str) -> Result<Box<dyn AuthExchange>, String> {
                assert_eq!(scheme, Scheme::Negotiate, "NTLM was started");
                Ok(Box::new(Skewed))
            }
        }
        let auth: Arc<dyn ProxyAuth> = Arc::new(SkewedAuth);
        let (stream, proxy) = proxy(vec![
            "HTTP/1.1 407 x\r\nProxy-Authenticate: Negotiate\r\nProxy-Authenticate: NTLM\r\nContent-Length: 0\r\n\r\n".into(),
            format!("HTTP/1.1 407 x\r\nProxy-Authenticate: Negotiate {}\r\nContent-Length: 0\r\n\r\n", b64("krb-error")),
        ]);
        let once = std::sync::Mutex::new(Some(stream));
        let connect = || {
            let s = once.lock().unwrap().take();
            async move { s.ok_or_else(|| std::io::Error::other("connected twice")) }
        };
        let err = open(connect, "gw:8444", "proxy.corp", None, Some(&auth))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("Clock skew too great"), "{err}");
        assert!(err.contains("NTLM isn't tried"), "{err}");
        assert!(proxy.await.unwrap().iter().all(|h| !h.contains("NTLM")));
    }
}
