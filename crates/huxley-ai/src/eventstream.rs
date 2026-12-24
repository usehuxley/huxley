//! AWS's binary event stream framing (`application/vnd.amazon.eventstream`),
//! as Bedrock's `ConverseStream` sends it: a small reader, enough for
//! Huxley's needs, instead of the AWS SDK.
//!
//! Each message is a prelude (total length, headers length, both 32-bit
//! big-endian, and a CRC-32 of those 8 bytes), the headers, the payload,
//! and a CRC-32 of everything before it. A header is a 1-byte name length,
//! the name, a 1-byte value type and the value.

/// The largest message accepted (AWS's limit is 16 MiB of payload).
const MAX_MESSAGE: usize = 16 * 1024 * 1024 + 128 * 1024;
/// Prelude (12 bytes) and the message CRC (4).
const OVERHEAD: usize = 16;

/// A header value. Only strings matter to Huxley; other types are read
/// (so the framing stays right) and kept as their kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HeaderValue {
    String(String),
    Other,
}

/// One message: its headers and payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Message {
    pub headers: Vec<(String, HeaderValue)>,
    pub payload: Vec<u8>,
}

impl Message {
    /// A string header's value.
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find_map(|(n, v)| match v {
            HeaderValue::String(s) if n == name => Some(s.as_str()),
            _ => None,
        })
    }
}

/// Why a stream can't be read: it's corrupt (or not an event stream).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the event stream is corrupt: {0}")]
pub(crate) struct Corrupt(&'static str);

/// Splits messages out of a byte stream, however it's chunked.
#[derive(Debug, Default)]
pub(crate) struct Decoder {
    buffer: Vec<u8>,
}

fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn usize32(bytes: &[u8]) -> usize {
    usize::try_from(be32(bytes)).unwrap_or(usize::MAX)
}

impl Decoder {
    /// Feeds bytes; returns the messages they completed.
    pub(crate) fn push(&mut self, bytes: &[u8]) -> Result<Vec<Message>, Corrupt> {
        self.buffer.extend_from_slice(bytes);
        let mut out = Vec::new();
        loop {
            if self.buffer.len() < 12 {
                break;
            }
            let total = usize32(&self.buffer[0..4]);
            let headers_len = usize32(&self.buffer[4..8]);
            if crc32fast::hash(&self.buffer[0..8]) != be32(&self.buffer[8..12]) {
                return Err(Corrupt("a prelude's checksum is wrong"));
            }
            if !(OVERHEAD..=MAX_MESSAGE).contains(&total) || headers_len > total - OVERHEAD {
                return Err(Corrupt("a message's length is impossible"));
            }
            if self.buffer.len() < total {
                break;
            }
            let frame: Vec<u8> = self.buffer.drain(..total).collect();
            if crc32fast::hash(&frame[..total - 4]) != be32(&frame[total - 4..]) {
                return Err(Corrupt("a message's checksum is wrong"));
            }
            let headers = headers(&frame[12..12 + headers_len])?;
            let payload = frame[12 + headers_len..total - 4].to_vec();
            out.push(Message { headers, payload });
        }
        Ok(out)
    }

    /// Whether bytes of an unfinished message are left over.
    pub(crate) fn has_partial(&self) -> bool {
        !self.buffer.is_empty()
    }
}

fn headers(mut bytes: &[u8]) -> Result<Vec<(String, HeaderValue)>, Corrupt> {
    let short = Corrupt("a header is cut short");
    let take = |bytes: &mut &[u8], n: usize| -> Result<Vec<u8>, Corrupt> {
        if bytes.len() < n {
            return Err(short.clone());
        }
        let (head, rest) = bytes.split_at(n);
        *bytes = rest;
        Ok(head.to_vec())
    };
    let mut out = Vec::new();
    while !bytes.is_empty() {
        let name_len = usize::from(take(&mut bytes, 1)?[0]);
        let name = String::from_utf8(take(&mut bytes, name_len)?)
            .map_err(|_| Corrupt("a header's name isn't UTF-8"))?;
        let kind = take(&mut bytes, 1)?[0];
        let value = match kind {
            0 | 1 => HeaderValue::Other,
            2 => take(&mut bytes, 1).map(|_| HeaderValue::Other)?,
            3 => take(&mut bytes, 2).map(|_| HeaderValue::Other)?,
            4 => take(&mut bytes, 4).map(|_| HeaderValue::Other)?,
            5 | 8 => take(&mut bytes, 8).map(|_| HeaderValue::Other)?,
            9 => take(&mut bytes, 16).map(|_| HeaderValue::Other)?,
            6 | 7 => {
                let len = take(&mut bytes, 2)?;
                let len = usize::from(u16::from_be_bytes([len[0], len[1]]));
                let value = take(&mut bytes, len)?;
                if kind == 7 {
                    HeaderValue::String(
                        String::from_utf8(value)
                            .map_err(|_| Corrupt("a header's value isn't UTF-8"))?,
                    )
                } else {
                    HeaderValue::Other
                }
            }
            _ => return Err(Corrupt("a header's type is unknown")),
        };
        out.push((name, value));
    }
    Ok(out)
}

/// Writes a message with string headers (tests and test servers).
#[cfg(test)]
pub(crate) fn encode(headers: &[(&str, &str)], payload: &[u8]) -> Vec<u8> {
    let mut head = Vec::new();
    for (name, value) in headers {
        head.push(u8::try_from(name.len()).unwrap());
        head.extend_from_slice(name.as_bytes());
        head.push(7);
        head.extend_from_slice(&u16::try_from(value.len()).unwrap().to_be_bytes());
        head.extend_from_slice(value.as_bytes());
    }
    let total = u32::try_from(OVERHEAD + head.len() + payload.len()).unwrap();
    let mut out = Vec::new();
    out.extend_from_slice(&total.to_be_bytes());
    out.extend_from_slice(&u32::try_from(head.len()).unwrap().to_be_bytes());
    out.extend_from_slice(&crc32fast::hash(&out).to_be_bytes());
    out.extend_from_slice(&head);
    out.extend_from_slice(payload);
    out.extend_from_slice(&crc32fast::hash(&out).to_be_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        let digits: Vec<u8> = text.bytes().filter(u8::is_ascii_hexdigit).collect();
        digits
            .chunks(2)
            .map(|p| u8::from_str_radix(std::str::from_utf8(p).unwrap(), 16).unwrap())
            .collect()
    }

    /// The event stream test suite's `empty_message` (awslabs
    /// aws-c-event-stream, smithy-rs `aws-smithy-eventstream`).
    #[test]
    fn the_empty_message_test_vector_reads() {
        let bytes = hex("00000010 00000000 05c248eb 7d98c8ff");
        let messages = Decoder::default().push(&bytes).unwrap();
        assert_eq!(
            messages,
            vec![Message {
                headers: vec![],
                payload: vec![]
            }]
        );
    }

    /// The suite's `payload_no_headers`: `{'foo':'bar'}`.
    #[test]
    fn the_payload_test_vector_reads() {
        let bytes = hex("0000001d 00000000 fd528c5a 7b27666f 6f273a27 62617227 7dc36539 36");
        let messages = Decoder::default().push(&bytes).unwrap();
        assert_eq!(messages[0].payload, b"{'foo':'bar'}");
    }

    /// Like the suite's `corrupted_*` vectors: a bad
    /// prelude CRC, and a payload byte changed (the message CRC catches it).
    #[test]
    fn corrupt_messages_are_refused() {
        let mut bad_prelude =
            hex("0000001d 00000000 fd528c5a 7b27666f 6f273a27 62617227 7dc36539 36");
        bad_prelude[7] = 1;
        assert!(Decoder::default().push(&bad_prelude).is_err());
        let mut bad_payload =
            hex("0000001d 00000000 fd528c5a 7b27666f 6f273a27 62617227 7dc36539 36");
        bad_payload[14] = b'g';
        assert!(Decoder::default().push(&bad_payload).is_err());
        // A length smaller than a message can be.
        let tiny = [0, 0, 0, 4, 0, 0, 0, 0];
        let mut tiny = tiny.to_vec();
        tiny.extend_from_slice(&crc32fast::hash(&tiny).to_be_bytes());
        assert!(Decoder::default().push(&tiny).is_err());
    }

    #[test]
    fn messages_survive_any_chunking_and_headers_of_every_type_are_read() {
        let mut wire = encode(
            &[
                (":message-type", "event"),
                (":event-type", "contentBlockDelta"),
            ],
            br#"{"delta":{"text":"Hi"}}"#,
        );
        // A message with every non-string header type before a string one.
        let mut head = Vec::new();
        for (kind, size) in [
            (0u8, 0usize),
            (1, 0),
            (2, 1),
            (3, 2),
            (4, 4),
            (5, 8),
            (8, 8),
            (9, 16),
        ] {
            head.extend_from_slice(&[1, b'x', kind]);
            head.extend(std::iter::repeat_n(0xAB, size));
        }
        head.extend_from_slice(&[1, b'b', 6, 0, 2, 1, 2]);
        head.extend_from_slice(&[1, b's', 7, 0, 2, b'o', b'k']);
        let total = u32::try_from(OVERHEAD + head.len()).unwrap();
        let mut other = Vec::new();
        other.extend_from_slice(&total.to_be_bytes());
        other.extend_from_slice(&u32::try_from(head.len()).unwrap().to_be_bytes());
        other.extend_from_slice(&crc32fast::hash(&other).to_be_bytes());
        other.extend_from_slice(&head);
        other.extend_from_slice(&crc32fast::hash(&other).to_be_bytes());
        wire.extend_from_slice(&other);

        let mut decoder = Decoder::default();
        let mut messages = Vec::new();
        for chunk in wire.chunks(3) {
            messages.extend(decoder.push(chunk).unwrap());
        }
        assert!(!decoder.has_partial());
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].header(":event-type"), Some("contentBlockDelta"));
        assert_eq!(messages[0].payload, br#"{"delta":{"text":"Hi"}}"#);
        assert_eq!(messages[1].header("s"), Some("ok"));
        assert_eq!(messages[1].headers.len(), 10);
    }
}
