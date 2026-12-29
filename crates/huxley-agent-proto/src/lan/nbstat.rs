//! `NetBIOS` node status (NBSTAT, RFC 1002 §4.2.18): one UDP query to port
//! 137 of a host, which answers with its registered names (computer name,
//! workgroup or domain) and, usually, its MAC address.
//!
//! [`query`] builds the request; [`parse`] reads an answer, from anyone, as
//! hostile input.

use std::fmt::Write as _;

/// The port node-status queries go to.
pub const PORT: u16 = 137;
/// Names kept from one answer.
pub const MAX_NAMES: usize = 64;

/// The query type for node status.
const NBSTAT: u16 = 0x0021;
const CLASS_IN: u16 = 0x0001;
/// The wildcard name `*`, first-level encoded (RFC 1001 §14.1): `*` then 15
/// NULs, each byte as two letters.
const WILDCARD: &[u8; 32] = b"CKAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

/// The node-status request for transaction `id`: unicast, no recursion.
pub fn query(id: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(50);
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&[0, 0]); // flags: a query, unicast
    out.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0, 0]); // one question
    out.push(32);
    out.extend_from_slice(WILDCARD);
    out.push(0);
    out.extend_from_slice(&NBSTAT.to_be_bytes());
    out.extend_from_slice(&CLASS_IN.to_be_bytes());
    out
}

/// One name a host has registered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    /// Up to 15 characters, trailing spaces removed (bytes outside
    /// printable ASCII shown as `?`).
    pub name: String,
    /// The 16th byte: what the name is for (`0x00` workstation or
    /// workgroup, `0x20` file server, `0x1c` domain controllers, ...).
    pub suffix: u8,
    /// A group name (a workgroup or domain), not a host's own.
    pub group: bool,
}

/// A node-status answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeStatus {
    pub names: Vec<Name>,
    /// The unit ID: the MAC address, when the host gives one (Samba sends
    /// zeros).
    pub mac: Option<[u8; 6]>,
}

impl NodeStatus {
    /// The computer's own name: its unique workstation (`0x00`) name, or
    /// its file-server (`0x20`) name.
    pub fn computer_name(&self) -> Option<&str> {
        [0x00, 0x20].iter().find_map(|suffix| {
            self.names
                .iter()
                .find(|n| !n.group && n.suffix == *suffix && !n.name.is_empty())
                .map(|n| n.name.as_str())
        })
    }

    /// The workgroup or domain: its group workstation (`0x00`) name.
    pub fn workgroup(&self) -> Option<&str> {
        self.names
            .iter()
            .find(|n| n.group && n.suffix == 0x00 && !n.name.is_empty())
            .map(|n| n.name.as_str())
    }

    /// The MAC as `aa:bb:cc:dd:ee:ff`.
    pub fn mac_text(&self) -> Option<String> {
        self.mac.map(|m| {
            m.iter().enumerate().fold(String::new(), |mut out, (i, b)| {
                if i > 0 {
                    out.push(':');
                }
                let _ = write!(out, "{b:02x}");
                out
            })
        })
    }
}

/// A bounds-checked reader.
struct Reader<'a> {
    buf: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let out = self.buf.get(self.at..end)?;
        self.at = end;
        Some(out)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    fn u16(&mut self) -> Option<u16> {
        self.take(2).map(|b| u16::from_be_bytes([b[0], b[1]]))
    }

    /// Skips a (possibly compressed) DNS-style name.
    fn skip_name(&mut self) -> Option<()> {
        let mut total = 0usize;
        loop {
            let len = self.u8()?;
            match len {
                0 => return Some(()),
                // A pointer ends the name.
                l if l & 0xc0 == 0xc0 => {
                    self.u8()?;
                    return Some(());
                }
                l if l > 63 => return None,
                l => {
                    total += usize::from(l) + 1;
                    if total > 255 {
                        return None;
                    }
                    self.take(usize::from(l))?;
                }
            }
        }
    }
}

/// Reads a node-status answer to transaction `id`. `None`: not one (a
/// different transaction, a query, an error answer, or malformed).
pub fn parse(buf: &[u8], id: u16) -> Option<NodeStatus> {
    let mut r = Reader { buf, at: 0 };
    if r.u16()? != id {
        return None;
    }
    let flags = r.u16()?;
    // A response, and RCODE 0.
    if flags & 0x8000 == 0 || flags & 0x000f != 0 {
        return None;
    }
    let questions = r.u16()?;
    let answers = r.u16()?;
    r.u16()?;
    r.u16()?;
    if answers == 0 || questions > 4 {
        return None;
    }
    for _ in 0..questions {
        r.skip_name()?;
        r.take(4)?;
    }
    r.skip_name()?;
    if r.u16()? != NBSTAT || r.u16()? != CLASS_IN {
        return None;
    }
    r.take(4)?; // TTL
    let rdlength = usize::from(r.u16()?);
    let rdata = r.take(rdlength)?;
    let mut d = Reader { buf: rdata, at: 0 };
    let count = usize::from(d.u8()?);
    let mut names = Vec::new();
    for _ in 0..count {
        let entry = d.take(18)?;
        if names.len() < MAX_NAMES {
            let name: String = entry[..15]
                .iter()
                .map(|b| {
                    if (0x20..0x7f).contains(b) {
                        char::from(*b)
                    } else {
                        '?'
                    }
                })
                .collect();
            names.push(Name {
                name: name.trim_end_matches([' ', '?']).trim().to_owned(),
                suffix: entry[15],
                group: entry[16] & 0x80 != 0,
            });
        }
    }
    let mac = d
        .take(6)
        .map(|m| [m[0], m[1], m[2], m[3], m[4], m[5]])
        .filter(|m| *m != [0; 6] && *m != [0xff; 6]);
    Some(NodeStatus { names, mac })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Windows host's answer: WS01 in WORKGROUP, recorded from a lab.
    fn windows_answer(id: u16) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&id.to_be_bytes());
        out.extend_from_slice(&[0x84, 0x00, 0, 0, 0, 1, 0, 0, 0, 0]);
        out.push(32);
        out.extend_from_slice(WILDCARD);
        out.push(0);
        out.extend_from_slice(&[0, 0x21, 0, 1, 0, 0, 0, 0]);
        let mut rdata = vec![3u8];
        for (name, suffix, flags) in [
            ("WS01", 0x00u8, 0x04u8),
            ("WORKGROUP", 0x00, 0x84),
            ("WS01", 0x20, 0x04),
        ] {
            let mut n = format!("{name:<15}").into_bytes();
            n.push(suffix);
            n.extend_from_slice(&[flags, 0]);
            rdata.extend_from_slice(&n);
        }
        rdata.extend_from_slice(&[0x00, 0x15, 0x5d, 0x01, 0x02, 0x03]);
        rdata.extend_from_slice(&[0; 40]);
        out.extend_from_slice(&u16::try_from(rdata.len()).unwrap().to_be_bytes());
        out.extend_from_slice(&rdata);
        out
    }

    #[test]
    fn the_query_is_the_wildcard_node_status() {
        let q = query(0x1234);
        assert_eq!(q.len(), 50);
        assert_eq!(&q[..2], &[0x12, 0x34]);
        assert_eq!(&q[q.len() - 4..], &[0, 0x21, 0, 1]);
    }

    #[test]
    fn reads_a_windows_answer() {
        let got = parse(&windows_answer(7), 7).unwrap();
        assert_eq!(got.computer_name(), Some("WS01"));
        assert_eq!(got.workgroup(), Some("WORKGROUP"));
        assert_eq!(got.mac_text().as_deref(), Some("00:15:5d:01:02:03"));
        // Another transaction's answer isn't ours.
        assert_eq!(parse(&windows_answer(8), 7), None);
    }

    #[test]
    fn samba_zeros_are_no_mac_and_compressed_names_are_skipped() {
        let mut a = windows_answer(1);
        // The answer's name as a pointer to the (absent) question instead.
        let name_at = 12;
        a.splice(name_at..name_at + 34, [0xc0, 0x0c]);
        let len = a.len();
        a[len - 46..len - 40].copy_from_slice(&[0; 6]);
        let got = parse(&a, 1).unwrap();
        assert_eq!(got.mac, None);
        assert_eq!(got.names.len(), 3);
    }

    #[test]
    fn refuses_truncated_and_odd_answers() {
        let a = windows_answer(3);
        for cut in 0..a.len() - 46 {
            // Cut before the MAC: nothing, or names without it.
            let got = parse(&a[..cut], 3);
            assert!(got.is_none_or(|g| g.mac.is_none()), "{cut}");
        }
        let mut query_flag = a.clone();
        query_flag[2] = 0x04;
        assert_eq!(parse(&query_flag, 3), None);
        let mut error = a.clone();
        error[3] = 0x03;
        assert_eq!(parse(&error, 3), None);
        // A name label longer than 63 bytes.
        let mut long = a;
        long[12] = 64;
        assert_eq!(parse(&long, 3), None);
    }

    #[test]
    fn odd_bytes_in_names_are_shown_safely() {
        let mut a = windows_answer(2);
        let first = a.len() - 46 - 54;
        a[first] = 0x1b;
        a[first + 1] = 0xe9;
        let got = parse(&a, 2).unwrap();
        assert_eq!(got.names[0].name, "??01");
    }

    proptest::proptest! {
        #[test]
        fn never_panics(bytes in proptest::collection::vec(proptest::num::u8::ANY, 0..600), id: u16) {
            let _ = parse(&bytes, id);
        }

        #[test]
        fn mutated_answers_never_panic(at in 0usize..200, value: u8) {
            let mut a = windows_answer(9);
            if at < a.len() {
                a[at] = value;
            }
            if let Some(got) = parse(&a, 9) {
                proptest::prop_assert!(got.names.len() <= MAX_NAMES);
            }
        }
    }
}
