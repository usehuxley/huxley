//! SSDP (`UPnP` device discovery): one `M-SEARCH ssdp:all` to the multicast
//! group, the answers' headers, and the device description each answer
//! points to.
//!
//! - [`msearch`] builds the search; [`parse_response`] reads an answer.
//! - [`location`] reads an answer's `LOCATION` into an address and path.
//!   Only an IP literal is taken (a name would need DNS, and could point
//!   anywhere); the caller fetches it only from the host that answered,
//!   and only if the job covers it.
//! - [`http_body`] reads the fetched response; [`parse_description`] reads
//!   the device description. Documents with a DTD (`<!DOCTYPE` or
//!   `<!ENTITY`) are refused outright, so no entity is ever expanded (no
//!   XXE): this isn't an XML parser, it finds four elements of the root
//!   device by name.

use std::net::{IpAddr, Ipv4Addr};

use super::clean;

/// The SSDP multicast group and port (IPv4).
pub const GROUP: Ipv4Addr = Ipv4Addr::new(239, 255, 255, 250);
pub const PORT: u16 = 1900;
/// How long answers may take: the `MX` the search asks for.
pub const MX_SECS: u8 = 2;
/// The largest answer datagram read.
pub const MAX_DATAGRAM: usize = 8 * 1024;
/// The largest description document read.
pub const MAX_DESCRIPTION: usize = 64 * 1024;

/// The search for every device and service.
pub fn msearch() -> String {
    format!(
        "M-SEARCH * HTTP/1.1\r\nHOST: {GROUP}:{PORT}\r\nMAN: \"ssdp:discover\"\r\nMX: {MX_SECS}\r\nST: ssdp:all\r\nUSER-AGENT: Huxley-Discovery UPnP/1.1\r\n\r\n"
    )
}

/// One answer to a search.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Answer {
    /// The search target answered for (`upnp:rootdevice`, a device or
    /// service type, or `uuid:...`).
    pub st: Option<String>,
    pub usn: Option<String>,
    pub server: Option<String>,
    pub location: Option<String>,
}

/// Reads an answer datagram: an HTTP `200` head with SSDP headers. `None`:
/// not an answer (a search or a `NOTIFY` from someone else, or garbage).
pub fn parse_response(datagram: &[u8]) -> Option<Answer> {
    let datagram = datagram.get(..datagram.len().min(MAX_DATAGRAM))?;
    let text = String::from_utf8_lossy(datagram);
    let mut lines = text.split("\r\n").flat_map(|l| l.split('\n'));
    let status = lines.next()?;
    let mut words = status.split_whitespace();
    if !words.next()?.starts_with("HTTP/1.") || words.next()? != "200" {
        return None;
    }
    let mut answer = Answer::default();
    for line in lines.take(64).take_while(|l| !l.trim().is_empty()) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let slot = match name.trim().to_ascii_lowercase().as_str() {
            "st" => &mut answer.st,
            "usn" => &mut answer.usn,
            "server" => &mut answer.server,
            "location" => &mut answer.location,
            _ => continue,
        };
        if slot.is_none() {
            *slot = clean(value);
        }
    }
    (answer.st.is_some() || answer.usn.is_some()).then_some(answer)
}

/// Where a `LOCATION` points: `http://<IP literal>[:port]/path` only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub ip: IpAddr,
    pub port: u16,
    /// Starts with `/`; printable ASCII without spaces.
    pub path: String,
}

/// Reads a `LOCATION` URL. `None` for anything but plain HTTP to an IP
/// literal (no names, no credentials, no other schemes).
pub fn location(url: &str) -> Option<Location> {
    let rest = url.trim();
    let scheme_end = rest.find("://")?;
    if !rest[..scheme_end].eq_ignore_ascii_case("http") {
        return None;
    }
    let rest = &rest[scheme_end + 3..];
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if authority.contains('@') || path.len() > 512 {
        return None;
    }
    if !path.bytes().all(|b| (0x21..0x7f).contains(&b)) {
        return None;
    }
    let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
        let (host, after) = v6.split_once(']')?;
        let port = match after {
            "" => 80,
            p => p.strip_prefix(':')?.parse().ok()?,
        };
        (host, port)
    } else {
        match authority.split_once(':') {
            Some((h, p)) => (h, p.parse().ok()?),
            None => (authority, 80),
        }
    };
    if port == 0 {
        return None;
    }
    let ip: IpAddr = host.parse().ok()?;
    Some(Location {
        ip,
        port,
        path: path.to_owned(),
    })
}

/// The `GET` for a description document.
pub fn get_request(at: &Location) -> String {
    let host = match at.ip {
        IpAddr::V4(v4) => format!("{v4}:{}", at.port),
        IpAddr::V6(v6) => format!("[{v6}]:{}", at.port),
    };
    format!(
        "GET {} HTTP/1.0\r\nHost: {host}\r\nUser-Agent: Huxley-Discovery UPnP/1.1\r\nAccept: text/xml\r\nConnection: close\r\n\r\n",
        at.path
    )
}

/// The body of an HTTP `200` response (chunked or not), at most
/// [`MAX_DESCRIPTION`] bytes. `None`: another status, or malformed.
pub fn http_body(response: &[u8]) -> Option<Vec<u8>> {
    let end = response.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&response[..end]);
    let body = &response[end + 4..];
    let mut lines = head.split("\r\n");
    let mut status = lines.next()?.split_whitespace();
    if !status.next()?.starts_with("HTTP/1.") || status.next()? != "200" {
        return None;
    }
    let chunked = lines.any(|l| {
        l.split_once(':').is_some_and(|(n, v)| {
            n.trim().eq_ignore_ascii_case("transfer-encoding")
                && v.to_ascii_lowercase().contains("chunked")
        })
    });
    if !chunked {
        return Some(body[..body.len().min(MAX_DESCRIPTION)].to_vec());
    }
    let mut out = Vec::new();
    let mut at = 0usize;
    loop {
        let line_end = at + body.get(at..)?.windows(2).position(|w| w == b"\r\n")?;
        let size_text = std::str::from_utf8(&body[at..line_end]).ok()?;
        let size = usize::from_str_radix(size_text.split(';').next()?.trim(), 16).ok()?;
        if size == 0 {
            return Some(out);
        }
        let start = line_end + 2;
        let stop = start.checked_add(size)?;
        let chunk = body.get(start..stop.min(body.len()))?;
        out.extend_from_slice(&chunk[..chunk.len().min(MAX_DESCRIPTION - out.len())]);
        if out.len() >= MAX_DESCRIPTION || stop > body.len() {
            return Some(out);
        }
        at = stop + 2;
    }
}

/// The root device's fields in a `UPnP` description.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Description {
    pub friendly_name: Option<String>,
    pub manufacturer: Option<String>,
    pub model_name: Option<String>,
    pub device_type: Option<String>,
}

/// Why a description was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// It has a DTD: entities are never expanded.
    Dtd,
    /// No `<device>` element.
    NoDevice,
}

/// Reads a `UPnP` device description: the first `<device>`'s own
/// `friendlyName`, `manufacturer`, `modelName` and `deviceType` (not its
/// embedded devices').
pub fn parse_description(document: &[u8]) -> Result<Description, Refused> {
    let document = &document[..document.len().min(MAX_DESCRIPTION)];
    let text = String::from_utf8_lossy(document);
    let lower = text.to_ascii_lowercase();
    if lower.contains("<!doctype") || lower.contains("<!entity") {
        return Err(Refused::Dtd);
    }
    let start = open_tag(&lower, "device", 0).ok_or(Refused::NoDevice)?;
    // The root device's own part: up to its embedded devices, or its end.
    let end = ["<devicelist", "</device>"]
        .iter()
        .filter_map(|t| lower[start..].find(t).map(|i| start + i))
        .min()
        .unwrap_or(text.len());
    let own = &text[start..end];
    let own_lower = &lower[start..end];
    let field = |name: &str| element(own, own_lower, name);
    Ok(Description {
        friendly_name: field("friendlyname"),
        manufacturer: field("manufacturer"),
        model_name: field("modelname"),
        device_type: field("devicetype"),
    })
}

/// Where the content of the first `<name>` or `<name attr...>` from `from`
/// starts (in `lower`, the lowercased document).
fn open_tag(lower: &str, name: &str, from: usize) -> Option<usize> {
    let pattern = format!("<{name}");
    let mut at = from;
    while let Some(i) = lower.get(at..)?.find(&pattern) {
        let after = at + i + pattern.len();
        match lower.as_bytes().get(after) {
            Some(b'>') => return Some(after + 1),
            Some(b' ' | b'\t' | b'\r' | b'\n') => {
                return lower[after..].find('>').map(|j| after + j + 1);
            }
            _ => at = after,
        }
    }
    None
}

/// The text of the first `<name>` element in `text`.
fn element(text: &str, lower: &str, name: &str) -> Option<String> {
    let start = open_tag(lower, name, 0)?;
    let end = start
        + lower[start..].find('<').map_or(lower.len() - start, |i| {
            // Inside CDATA, up to its end.
            if lower[start + i..].starts_with("<![cdata[") {
                lower[start + i..]
                    .find("]]>")
                    .map_or(lower.len() - start, |j| i + j + 3)
            } else {
                i
            }
        });
    let raw = text.get(start..end)?;
    let raw = raw
        .trim()
        .strip_prefix("<![CDATA[")
        .and_then(|r| r.strip_suffix("]]>"))
        .map_or_else(|| unescape(raw), str::to_owned);
    clean(&raw)
}

/// The five predefined XML entities and character references, nothing
/// else.
fn unescape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        // Entities are short: look no further than 12 bytes on.
        let Some(semi) = rest.bytes().take(13).position(|b| b == b';') else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..semi];
        let c = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            e => e
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| e.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        if let Some(c) = c {
            out.push(c);
            rest = &rest[semi + 1..];
        } else {
            out.push('&');
            rest = &rest[1..];
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const HUE: &str = "HTTP/1.1 200 OK\r\nHOST: 239.255.255.250:1900\r\nEXT:\r\nCACHE-CONTROL: max-age=100\r\nLOCATION: http://192.168.10.40:80/description.xml\r\nSERVER: Hue/1.0 UPnP/1.0 IpBridge/1.65.0\r\nhue-bridgeid: 001788FFFE2A3B4C\r\nST: upnp:rootdevice\r\nUSN: uuid:2f402f80-da50-11e1-9b23-001788aabbcc::upnp:rootdevice\r\n\r\n";

    const DESCRIPTION: &str = r#"<?xml version="1.0" encoding="UTF-8" ?>
<root xmlns="urn:schemas-upnp-org:device-1-0">
  <specVersion><major>1</major><minor>0</minor></specVersion>
  <device>
    <deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>
    <friendlyName>Living Room TV &amp; Sound</friendlyName>
    <manufacturer><![CDATA[Samsung Electronics]]></manufacturer>
    <modelName>UE55&#x41;U7100</modelName>
    <deviceList>
      <device><friendlyName>Embedded</friendlyName><modelName>Other</modelName></device>
    </deviceList>
  </device>
</root>"#;

    #[test]
    fn the_search_is_ssdp_all() {
        let m = msearch();
        assert!(m.starts_with("M-SEARCH * HTTP/1.1\r\n"));
        assert!(m.contains("ST: ssdp:all\r\n"));
        assert!(m.ends_with("\r\n\r\n"));
    }

    #[test]
    fn reads_an_answer() {
        let a = parse_response(HUE.as_bytes()).unwrap();
        assert_eq!(a.st.as_deref(), Some("upnp:rootdevice"));
        assert_eq!(
            a.server.as_deref(),
            Some("Hue/1.0 UPnP/1.0 IpBridge/1.65.0")
        );
        assert_eq!(
            a.location.as_deref(),
            Some("http://192.168.10.40:80/description.xml")
        );
        // Searches and notifications aren't answers.
        assert_eq!(parse_response(msearch().as_bytes()), None);
        assert_eq!(
            parse_response(b"NOTIFY * HTTP/1.1\r\nNT: upnp:rootdevice\r\n\r\n"),
            None
        );
        assert_eq!(
            parse_response(b"HTTP/1.1 404 Not Found\r\nST: x\r\n\r\n"),
            None
        );
        assert_eq!(
            parse_response(b"HTTP/1.1 200 OK\r\nServer: x\r\n\r\n"),
            None
        );
    }

    #[test]
    fn locations_are_http_to_an_ip_literal_only() {
        let l = location("http://192.168.10.40:80/description.xml").unwrap();
        assert_eq!(l.ip, "192.168.10.40".parse::<IpAddr>().unwrap());
        assert_eq!((l.port, l.path.as_str()), (80, "/description.xml"));
        assert_eq!(location("HTTP://10.0.0.5").unwrap().path, "/");
        assert_eq!(
            location("http://[fd00::5]:49152/d.xml").unwrap().port,
            49152
        );
        for bad in [
            "https://192.168.10.40/d.xml",
            "http://printer.local/d.xml",
            "http://user:pw@192.168.10.40/d.xml",
            "http://192.168.10.40:0/",
            "http://192.168.10.40:99999/",
            "http://192.168.10.40/a b",
            "http://192.168.10.40/a\r\nX: y",
            "file:///etc/passwd",
            "",
        ] {
            assert_eq!(location(bad), None, "{bad}");
        }
        let get = get_request(&l);
        assert!(get.starts_with("GET /description.xml HTTP/1.0\r\nHost: 192.168.10.40:80\r\n"));
    }

    #[test]
    fn reads_the_root_devices_own_fields() {
        let d = parse_description(DESCRIPTION.as_bytes()).unwrap();
        assert_eq!(d.friendly_name.as_deref(), Some("Living Room TV & Sound"));
        assert_eq!(d.manufacturer.as_deref(), Some("Samsung Electronics"));
        assert_eq!(d.model_name.as_deref(), Some("UE55AU7100"));
        assert_eq!(
            d.device_type.as_deref(),
            Some("urn:schemas-upnp-org:device:MediaRenderer:1")
        );
        assert_eq!(
            parse_description(b"<root><nothing/></root>"),
            Err(Refused::NoDevice)
        );
    }

    #[test]
    fn documents_with_a_dtd_are_refused() {
        let xxe = r#"<?xml version="1.0"?><!DOCTYPE r [<!ENTITY x SYSTEM "file:///etc/passwd">]><root><device><friendlyName>&x;</friendlyName></device></root>"#;
        assert_eq!(parse_description(xxe.as_bytes()), Err(Refused::Dtd));
        let bomb = "<!entity a \"aaaa\"><root><device/></root>";
        assert_eq!(parse_description(bomb.as_bytes()), Err(Refused::Dtd));
        // Unknown entities stay as they are; nothing is looked up.
        let d = parse_description(
            b"<root><device><friendlyName>&x;&amp</friendlyName></device></root>",
        )
        .unwrap();
        assert_eq!(d.friendly_name.as_deref(), Some("&x;&amp"));
    }

    #[test]
    fn reads_bodies_plain_and_chunked() {
        assert_eq!(
            http_body(b"HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\n\r\n<root/>").unwrap(),
            b"<root/>"
        );
        assert_eq!(
            http_body(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n<roo\r\n3;x=1\r\nt/>\r\n0\r\n\r\n")
                .unwrap(),
            b"<root/>"
        );
        assert_eq!(http_body(b"HTTP/1.1 404 Not Found\r\n\r\n"), None);
        assert_eq!(
            http_body(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\n"),
            None
        );
        let big = format!("HTTP/1.0 200 OK\r\n\r\n{}", "a".repeat(MAX_DESCRIPTION * 2));
        assert_eq!(http_body(big.as_bytes()).unwrap().len(), MAX_DESCRIPTION);
        let huge_chunk = format!(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nffffffffffffffff\r\n{}",
            "a".repeat(100)
        );
        assert_eq!(http_body(huge_chunk.as_bytes()), None);
    }

    proptest::proptest! {
        #[test]
        fn never_panic(bytes in proptest::collection::vec(proptest::num::u8::ANY, 0..2000)) {
            let _ = parse_response(&bytes);
            let _ = http_body(&bytes);
            let _ = parse_description(&bytes);
            let _ = location(&String::from_utf8_lossy(&bytes));
        }

        #[test]
        fn text_never_panics(text in "\\PC{0,400}") {
            let wrapped = format!("<root><device><friendlyName>{text}</friendlyName><modelName>{text}");
            if let Ok(d) = parse_description(wrapped.as_bytes()) {
                proptest::prop_assert!(d.friendly_name.is_none_or(|f| f.chars().count() <= crate::lan::MAX_TEXT));
            }
            let _ = location(&format!("http://{text}"));
            let _ = parse_response(format!("HTTP/1.1 200 OK\r\nST: {text}\r\nLOCATION: {text}\r\n\r\n").as_bytes());
        }
    }
}
