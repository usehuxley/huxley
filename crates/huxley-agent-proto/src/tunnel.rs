//! HTTP `CONNECT` tunnels, for reaching the gateway through a relay or an
//! HTTP proxy (ADR-138). The tunnel only carries bytes: the agent's TLS to
//! the gateway runs inside it unchanged, so whoever forwards it sees only
//! ciphertext.

use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _};

/// The largest request or response head either side reads.
pub const MAX_HEAD: usize = 4096;

/// How long a relay or proxy may take to answer a `CONNECT`.
pub const HEAD_TIMEOUT: Duration = Duration::from_secs(10);

/// The response header a Huxley relay names itself with (its device ID).
pub const RELAY_HEADER: &str = "huxley-relay";

#[derive(Debug, thiserror::Error)]
pub enum TunnelError {
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("no answer within {0:?}")]
    Timeout(Duration),
    #[error("the head is longer than {MAX_HEAD} bytes")]
    TooLong,
    #[error("the connection closed before the head ended")]
    Closed,
    #[error("not an HTTP head: {0}")]
    Malformed(String),
    #[error("refused the tunnel: {0}")]
    Refused(String),
}

/// Reads one HTTP head (up to and including the blank line), at most
/// [`MAX_HEAD`] bytes. Returns the head and whatever arrived after it.
pub async fn read_head<S: AsyncRead + Unpin>(
    stream: &mut S,
) -> Result<(String, Vec<u8>), TunnelError> {
    let mut buf = Vec::with_capacity(512);
    let mut chunk = [0u8; 512];
    loop {
        let n = stream.read(&mut chunk).await?;
        if n == 0 {
            return Err(TunnelError::Closed);
        }
        let from = buf.len().saturating_sub(3);
        buf.extend_from_slice(&chunk[..n]);
        if let Some(end) = buf[from..].windows(4).position(|w| w == b"\r\n\r\n") {
            let end = from + end + 4;
            if end > MAX_HEAD {
                return Err(TunnelError::TooLong);
            }
            let rest = buf.split_off(end);
            let head =
                String::from_utf8(buf).map_err(|_| TunnelError::Malformed("not UTF-8".into()))?;
            return Ok((head, rest));
        }
        if buf.len() > MAX_HEAD {
            return Err(TunnelError::TooLong);
        }
    }
}

/// A `CONNECT` the far end accepted.
#[derive(Debug)]
pub struct Opened {
    /// The relay's device ID, when the far end is a Huxley relay.
    pub relay: Option<String>,
}

/// Asks the relay or proxy on `stream` for a tunnel to `target`
/// (`host:port`). On success the stream carries the tunnel.
///
/// The response is read without reading past it: the gateway speaks only
/// after the agent's TLS `ClientHello`, so nothing follows it yet.
pub async fn open<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    target: &str,
) -> Result<Opened, TunnelError> {
    if target.is_empty()
        || target
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
    {
        return Err(TunnelError::Malformed(format!("bad target {target:?}")));
    }
    let request =
        format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\nUser-Agent: huxley-agent\r\n\r\n");
    tokio::time::timeout(HEAD_TIMEOUT, async {
        stream.write_all(request.as_bytes()).await?;
        stream.flush().await?;
        let head = read_response_head(stream).await?;
        parse_response(&head)
    })
    .await
    .map_err(|_| TunnelError::Timeout(HEAD_TIMEOUT))?
}

/// Reads byte by byte up to the blank line, so nothing after it is lost.
async fn read_response_head<S: AsyncRead + Unpin>(stream: &mut S) -> Result<String, TunnelError> {
    let mut buf = Vec::with_capacity(256);
    let mut byte = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        if buf.len() >= MAX_HEAD {
            return Err(TunnelError::TooLong);
        }
        if stream.read(&mut byte).await? == 0 {
            return Err(TunnelError::Closed);
        }
        buf.push(byte[0]);
    }
    String::from_utf8(buf).map_err(|_| TunnelError::Malformed("not UTF-8".into()))
}

fn parse_response(head: &str) -> Result<Opened, TunnelError> {
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap_or_default();
    let mut parts = status.splitn(3, ' ');
    let version = parts.next().unwrap_or_default();
    let code = parts.next().unwrap_or_default();
    if !version.starts_with("HTTP/1.") || code.len() != 3 {
        return Err(TunnelError::Malformed(truncate(status)));
    }
    if code != "200" {
        return Err(TunnelError::Refused(truncate(status)));
    }
    let relay = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(name, _)| name.trim().eq_ignore_ascii_case(RELAY_HEADER))
        .map(|(_, value)| value.trim().to_owned())
        .filter(|v| !v.is_empty() && v.len() <= 64 && v.bytes().all(|b| b.is_ascii_graphic()));
    Ok(Opened { relay })
}

fn truncate(line: &str) -> String {
    line.chars().take(120).collect()
}

/// Whether `target` names `host:port` (hosts compare case-insensitively,
/// as DNS names do). Used by relays to refuse other destinations.
pub fn same_target(target: &str, gateway: &str) -> bool {
    let (Some((th, tp)), Some((gh, gp))) = (target.rsplit_once(':'), gateway.rsplit_once(':'))
    else {
        return false;
    };
    !th.is_empty()
        && th.eq_ignore_ascii_case(gh)
        && tp.parse::<u16>().is_ok_and(|p| gp.parse::<u16>() == Ok(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_gateway_is_the_same_target() {
        assert!(same_target(
            "agents.example.com:8444",
            "agents.example.com:8444"
        ));
        assert!(same_target(
            "AGENTS.example.com:8444",
            "agents.example.com:8444"
        ));
        assert!(same_target(
            "agents.example.com:08444",
            "agents.example.com:8444"
        ));
        assert!(!same_target(
            "agents.example.com:443",
            "agents.example.com:8444"
        ));
        assert!(!same_target(
            "evil.example.com:8444",
            "agents.example.com:8444"
        ));
        assert!(!same_target(
            "agents.example.com.evil:8444",
            "agents.example.com:8444"
        ));
        assert!(!same_target(
            "agents.example.com",
            "agents.example.com:8444"
        ));
        assert!(!same_target(":8444", ":8444"));
        assert!(!same_target(
            "agents.example.com:x",
            "agents.example.com:8444"
        ));
    }

    #[test]
    fn responses_are_parsed() {
        let ok =
            parse_response("HTTP/1.1 200 Connection Established\r\nHuxley-Relay: 0b5e\r\n\r\n")
                .unwrap();
        assert_eq!(ok.relay.as_deref(), Some("0b5e"));
        let proxy = parse_response("HTTP/1.0 200 OK\r\n\r\n").unwrap();
        assert!(proxy.relay.is_none());
        assert!(matches!(
            parse_response("HTTP/1.1 403 Forbidden\r\n\r\n"),
            Err(TunnelError::Refused(_))
        ));
        assert!(matches!(
            parse_response("SSH-2.0-OpenSSH\r\n\r\n"),
            Err(TunnelError::Malformed(_))
        ));
        // A header that can't be a device ID is ignored.
        let odd = parse_response("HTTP/1.1 200 OK\r\nhuxley-relay: a b\r\n\r\n").unwrap();
        assert!(odd.relay.is_none());
    }

    #[tokio::test]
    async fn heads_are_capped_and_leftovers_kept() {
        let (mut a, mut b) = tokio::io::duplex(16 * 1024);
        a.write_all(b"CONNECT x:1 HTTP/1.1\r\n\r\nhello")
            .await
            .unwrap();
        let (head, rest) = read_head(&mut b).await.unwrap();
        assert_eq!(head, "CONNECT x:1 HTTP/1.1\r\n\r\n");
        assert_eq!(rest, b"hello");

        let (mut a, mut b) = tokio::io::duplex(16 * 1024);
        a.write_all(&vec![b'a'; MAX_HEAD + 10]).await.unwrap();
        assert!(matches!(read_head(&mut b).await, Err(TunnelError::TooLong)));
    }
}
