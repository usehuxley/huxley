//! Probes that need no privilege (ADR-158): a TCP connect (no banner is
//! read), an optional `HEAD /` on plain web ports for the `Server` header,
//! and the "nudge": one UDP datagram to the discard port, which makes the
//! system resolve the address (ARP or NDP) so it lands in the neighbour
//! table.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// How long a TCP connect may take.
pub const CONNECT_TIMEOUT: Duration = Duration::from_millis(1500);
/// Ports a `HEAD /` is sent to, when the job asks: plain HTTP only.
pub const HTTP_PORTS: &[u16] = &[80, 8000, 8008, 8080];

/// What a connect found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Port {
    Open,
    /// Refused: something's there, the port is closed.
    Closed,
    /// No answer.
    Silent,
}

/// Connects to `ip:port` and closes at once.
pub async fn tcp(ip: IpAddr, port: u16) -> (Port, Option<tokio::net::TcpStream>) {
    match tokio::time::timeout(
        CONNECT_TIMEOUT,
        tokio::net::TcpStream::connect(SocketAddr::new(ip, port)),
    )
    .await
    {
        Ok(Ok(stream)) => (Port::Open, Some(stream)),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => (Port::Closed, None),
        _ => (Port::Silent, None),
    }
}

/// `HEAD /` over `stream`: the `Server` header, if one came back within
/// two seconds and 4 KiB.
pub async fn http_server(mut stream: tokio::net::TcpStream, ip: IpAddr) -> Option<String> {
    let host = match ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("[{v6}]"),
    };
    let request = format!(
        "HEAD / HTTP/1.0\r\nHost: {host}\r\nUser-Agent: Huxley-Discovery\r\nConnection: close\r\n\r\n"
    );
    let read = async {
        stream.write_all(request.as_bytes()).await.ok()?;
        let mut buf = vec![0u8; 4096];
        let mut len = 0;
        while len < buf.len() {
            let n = stream.read(&mut buf[len..]).await.ok()?;
            if n == 0 {
                break;
            }
            len += n;
            if buf[..len].windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }
        server_header(&buf[..len])
    };
    tokio::time::timeout(Duration::from_secs(2), read)
        .await
        .ok()
        .flatten()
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

    #[tokio::test]
    async fn connects_and_heads() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 512];
            let _ = s.read(&mut buf).await;
            s.write_all(b"HTTP/1.1 200 OK\r\nServer: test-httpd\r\n\r\n")
                .await
                .unwrap();
        });
        let ip: IpAddr = "127.0.0.1".parse().unwrap();
        let (found, stream) = tcp(ip, port).await;
        assert_eq!(found, Port::Open);
        assert_eq!(
            http_server(stream.unwrap(), ip).await.as_deref(),
            Some("test-httpd")
        );
        // A port nobody listens on is refused. Windows retries a refused
        // connect for about two seconds before it gives up, longer than
        // the probe waits, so there it looks silent.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_port = closed.local_addr().unwrap().port();
        drop(closed);
        let found = tcp(ip, closed_port).await.0;
        if cfg!(windows) {
            assert_ne!(found, Port::Open);
        } else {
            assert_eq!(found, Port::Closed);
        }
    }
}
