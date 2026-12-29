//! Probes that need no privilege (ADR-158): a TCP connect (no banner is
//! read), an optional `GET /` on plain web ports for the `Server` header
//! and the page title (bounded, redirects not followed), and the "nudge":
//! one UDP datagram to the discard port, which makes the system resolve
//! the address (ARP or NDP) so it lands in the neighbour table.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// How long a TCP connect may take.
pub const CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);
/// Ports a `GET /` is sent to, when the job asks: plain HTTP only.
pub const HTTP_PORTS: &[u16] = &[80, 8000, 8008, 8080];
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
}

/// `GET /` over `stream`: the `Server` header and the page's title, from
/// at most [`MAX_PAGE`] bytes read within [`PAGE_TIMEOUT`]. A redirect is
/// never followed (its own head and body are what's read), so nothing off
/// the scan's ranges is fetched.
pub async fn http_page(mut stream: tokio::net::TcpStream, ip: IpAddr) -> Option<Page> {
    let host = match ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("[{v6}]"),
    };
    let request = format!(
        "GET / HTTP/1.0\r\nHost: {host}\r\nUser-Agent: Huxley-Discovery\r\nAccept: text/html\r\nConnection: close\r\n\r\n"
    );
    let deadline = tokio::time::Instant::now() + PAGE_TIMEOUT;
    tokio::time::timeout_at(deadline, stream.write_all(request.as_bytes()))
        .await
        .ok()?
        .ok()?;
    let mut buf = vec![0u8; MAX_PAGE];
    let mut len = 0;
    // Whatever came back by the deadline is used.
    while len < buf.len() {
        match tokio::time::timeout_at(deadline, stream.read(&mut buf[len..])).await {
            Ok(Ok(n)) if n > 0 => len += n,
            _ => break,
        }
        if has_title_end(&buf[..len]) {
            break;
        }
    }
    parse_page(&buf[..len])
}

/// Whether a `</title` has come in yet (no need to read further).
fn has_title_end(bytes: &[u8]) -> bool {
    bytes.windows(7).any(|w| w.eq_ignore_ascii_case(b"</title"))
}

/// An HTTP response's `Server` header and its body's title.
pub fn parse_page(response: &[u8]) -> Option<Page> {
    if !response.starts_with(b"HTTP/") {
        return None;
    }
    let (head, body) = match response.windows(4).position(|w| w == b"\r\n\r\n") {
        Some(at) => (&response[..at + 4], Some(&response[at + 4..])),
        None => (response, None),
    };
    Some(Page {
        server: server_header(head),
        title: body.and_then(title),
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
    let text = String::from_utf8_lossy(head);
    let mut lines = text.split("\r\n");
    if !lines.next()?.starts_with("HTTP/") {
        return None;
    }
    lines
        .take_while(|l| !l.is_empty())
        .find_map(|l| {
            let (name, value) = l.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case("server")
                .then(|| value.trim().to_owned())
        })
        .map(|v| {
            v.chars()
                .filter(|c| !c.is_control())
                .take(512)
                .collect::<String>()
        })
        .filter(|v| !v.is_empty())
}

/// One datagram to the discard port (9) of `ip`, through `socket`.
pub async fn nudge(socket: &tokio::net::UdpSocket, ip: IpAddr) -> bool {
    socket.send_to(&[0], SocketAddr::new(ip, 9)).await.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
