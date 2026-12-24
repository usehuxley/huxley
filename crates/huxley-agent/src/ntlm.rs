//! NTLMv2 with a username and password, for proxies on Linux and macOS
//! (sc-300, ADR-138). Windows uses SSPI instead.
//!
//! Only what proxy authentication needs, from MS-NLMP: the `NEGOTIATE`
//! message, the proxy's `CHALLENGE`, and an `AUTHENTICATE` with an NTLMv2
//! response and, when the proxy sends a timestamp, a MIC. No signing or
//! sealing, no LM or NTLMv1, no anonymous logon. Everything the proxy sends
//! is bounds-checked: a hostile proxy gets an error, never a panic.
#![allow(clippy::doc_markdown)] // protocol names: NTLMv2, MS-NLMP, NTOWFv2

use hmac::{Hmac, KeyInit as _, Mac as _};
use md4::{Digest as _, Md4};
use md5::Md5;
use zeroize::Zeroizing;

use huxley_agent_proto::proxy_auth::AuthExchange;

const SIGNATURE: &[u8; 8] = b"NTLMSSP\0";

const NEGOTIATE_UNICODE: u32 = 0x0000_0001;
const REQUEST_TARGET: u32 = 0x0000_0004;
const NEGOTIATE_NTLM: u32 = 0x0000_0200;
const NEGOTIATE_ALWAYS_SIGN: u32 = 0x0000_8000;
const NEGOTIATE_EXTENDED_SESSIONSECURITY: u32 = 0x0008_0000;
const NEGOTIATE_TARGET_INFO: u32 = 0x0080_0000;
const NEGOTIATE_VERSION: u32 = 0x0200_0000;
const NEGOTIATE_128: u32 = 0x2000_0000;
const NEGOTIATE_56: u32 = 0x8000_0000;

/// What the agent asks for.
const FLAGS: u32 = NEGOTIATE_UNICODE
    | REQUEST_TARGET
    | NEGOTIATE_NTLM
    | NEGOTIATE_ALWAYS_SIGN
    | NEGOTIATE_EXTENDED_SESSIONSECURITY
    | NEGOTIATE_VERSION
    | NEGOTIATE_128
    | NEGOTIATE_56;

/// Windows 10, NTLMSSP revision 15: the `Version` field. It's only for
/// debugging, but the MIC's place in the message depends on it being there.
const VERSION: [u8; 8] = [10, 0, 0, 0, 0, 0, 0, 0x0f];

const AV_EOL: u16 = 0;
const AV_FLAGS: u16 = 6;
const AV_TIMESTAMP: u16 = 7;
/// `MsvAvFlags`: the message carries a MIC.
const AV_FLAG_MIC: u32 = 0x2;

/// Where the MIC sits in an `AUTHENTICATE` message, and where its payload
/// starts.
const MIC_AT: usize = 72;
const PAYLOAD_AT: usize = 88;

fn utf16le(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn hmac_md5(key: &[u8], parts: &[&[u8]]) -> [u8; 16] {
    let mut mac = Hmac::<Md5>::new_from_slice(key).expect("HMAC takes any key length");
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

/// NTOWFv2 (MS-NLMP 3.3.2): HMAC-MD5 keyed with MD4 of the password, over
/// the upper-cased user and the domain.
fn ntowf_v2(password: &str, user: &str, domain: &str) -> Zeroizing<[u8; 16]> {
    let password = Zeroizing::new(utf16le(password));
    let hash = Zeroizing::new(<[u8; 16]>::from(Md4::digest(&*password)));
    let who = utf16le(&format!("{}{domain}", user.to_uppercase()));
    Zeroizing::new(hmac_md5(&*hash, &[&who]))
}

/// The NTLMv2 responses (MS-NLMP 3.3.2) for a server challenge.
struct Responses {
    lm: Vec<u8>,
    nt: Vec<u8>,
    session_base_key: Zeroizing<[u8; 16]>,
}

/// `av_pairs` ends with `MsvAvEOL`. With a timestamp from the server, the
/// LM response is all zeros (MS-NLMP 3.1.5.1.2).
fn responses(
    ntowf: &[u8; 16],
    server_challenge: [u8; 8],
    client_challenge: [u8; 8],
    timestamp: [u8; 8],
    av_pairs: &[u8],
    zero_lm: bool,
) -> Responses {
    let mut temp = vec![1, 1, 0, 0, 0, 0, 0, 0];
    temp.extend_from_slice(&timestamp);
    temp.extend_from_slice(&client_challenge);
    temp.extend_from_slice(&[0; 4]);
    temp.extend_from_slice(av_pairs);
    temp.extend_from_slice(&[0; 4]);
    let proof = hmac_md5(ntowf, &[&server_challenge, &temp]);
    let mut nt = proof.to_vec();
    nt.extend_from_slice(&temp);
    let lm = if zero_lm {
        vec![0; 24]
    } else {
        let mut lm = hmac_md5(ntowf, &[&server_challenge, &client_challenge]).to_vec();
        lm.extend_from_slice(&client_challenge);
        lm
    };
    Responses {
        lm,
        nt,
        session_base_key: Zeroizing::new(hmac_md5(ntowf, &[&proof])),
    }
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The proxy's `CHALLENGE`, as far as the agent needs it.
#[derive(Debug)]
#[allow(clippy::struct_field_names)] // MS-NLMP's name
struct Challenge {
    flags: u32,
    server_challenge: [u8; 8],
    /// `(AvId, value)`, without `MsvAvEOL`.
    av_pairs: Vec<(u16, Vec<u8>)>,
}

fn parse_challenge(b: &[u8]) -> Result<Challenge, String> {
    let bad = |why: &str| format!("the proxy's NTLM challenge is malformed ({why})");
    if b.len() < 32 || &b[..8] != SIGNATURE || u32_at(b, 8) != Some(2) {
        return Err(bad("not a CHALLENGE message"));
    }
    let flags = u32_at(b, 20).ok_or_else(|| bad("flags"))?;
    if flags & NEGOTIATE_UNICODE == 0 {
        return Err("the proxy doesn't offer Unicode NTLM".into());
    }
    let server_challenge: [u8; 8] = b[24..32].try_into().map_err(|_| bad("challenge"))?;
    let mut av_pairs = Vec::new();
    if flags & NEGOTIATE_TARGET_INFO != 0 {
        if b.len() < 48 {
            return Err(bad("target info"));
        }
        let len = usize::from(u16_at(b, 40).ok_or_else(|| bad("target info"))?);
        let offset = usize::try_from(u32_at(b, 44).ok_or_else(|| bad("target info"))?)
            .map_err(|_| bad("target info"))?;
        let info = offset
            .checked_add(len)
            .and_then(|end| b.get(offset..end))
            .ok_or_else(|| bad("target info out of bounds"))?;
        let mut at = 0;
        loop {
            let id = u16_at(info, at).ok_or_else(|| bad("AV pair"))?;
            let n = usize::from(u16_at(info, at + 2).ok_or_else(|| bad("AV pair"))?);
            if id == AV_EOL {
                break;
            }
            let value = info
                .get(at + 4..at + 4 + n)
                .ok_or_else(|| bad("AV pair out of bounds"))?;
            av_pairs.push((id, value.to_vec()));
            at += 4 + n;
            if av_pairs.len() > 64 {
                return Err(bad("too many AV pairs"));
            }
        }
    }
    Ok(Challenge {
        flags,
        server_challenge,
        av_pairs,
    })
}

/// `DOMAIN\user`, or the whole name (`user@domain`, or a plain user) with no
/// domain.
fn split_user(username: &str) -> (&str, &str) {
    match username.split_once('\\') {
        Some((domain, user)) => (user, domain),
        None => (username, ""),
    }
}

/// Now as a Windows `FILETIME`: 100 ns ticks since 1601.
fn filetime_now() -> [u8; 8] {
    const EPOCH_DIFF: u64 = 116_444_736_000_000_000;
    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let ticks = u64::try_from(unix.as_nanos() / 100).unwrap_or(0);
    (ticks + EPOCH_DIFF).to_le_bytes()
}

/// One NTLM exchange as one account.
pub struct Ntlm {
    user: String,
    domain: String,
    password: Zeroizing<String>,
    negotiate: Option<Vec<u8>>,
    done: bool,
    /// Fixed in tests; random otherwise.
    client_challenge: Option<[u8; 8]>,
}

impl std::fmt::Debug for Ntlm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ntlm")
            .field("user", &self.user)
            .field("domain", &self.domain)
            .finish_non_exhaustive()
    }
}

impl Ntlm {
    pub fn new(username: &str, password: &str) -> Self {
        let (user, domain) = split_user(username);
        Self {
            user: user.to_owned(),
            domain: domain.to_owned(),
            password: Zeroizing::new(password.to_owned()),
            negotiate: None,
            done: false,
            client_challenge: None,
        }
    }

    fn negotiate_message() -> Vec<u8> {
        let mut m = SIGNATURE.to_vec();
        m.extend_from_slice(&1u32.to_le_bytes());
        m.extend_from_slice(&FLAGS.to_le_bytes());
        // No domain or workstation supplied.
        m.extend_from_slice(&[0; 16]);
        m.extend_from_slice(&VERSION);
        m
    }

    fn authenticate(&self, negotiate: &[u8], raw: &[u8]) -> Result<Vec<u8>, String> {
        let challenge = parse_challenge(raw)?;
        let timestamp = challenge
            .av_pairs
            .iter()
            .find(|(id, _)| *id == AV_TIMESTAMP)
            .and_then(|(_, v)| <[u8; 8]>::try_from(v.as_slice()).ok());
        let mic = timestamp.is_some();
        // The proxy's pairs, with MsvAvFlags saying there's a MIC.
        let mut av = Vec::new();
        let mut flags_seen = false;
        for (id, value) in &challenge.av_pairs {
            let mut value = value.clone();
            if *id == AV_FLAGS {
                flags_seen = true;
                if mic {
                    let old = <[u8; 4]>::try_from(value.as_slice()).map_or(0, u32::from_le_bytes);
                    value = (old | AV_FLAG_MIC).to_le_bytes().to_vec();
                }
            }
            av.extend_from_slice(&id.to_le_bytes());
            av.extend_from_slice(
                &u16::try_from(value.len())
                    .map_err(|_| "AV pair too long")?
                    .to_le_bytes(),
            );
            av.extend_from_slice(&value);
        }
        if mic && !flags_seen {
            av.extend_from_slice(&AV_FLAGS.to_le_bytes());
            av.extend_from_slice(&4u16.to_le_bytes());
            av.extend_from_slice(&AV_FLAG_MIC.to_le_bytes());
        }
        av.extend_from_slice(&[0; 4]);

        let client_challenge = if let Some(c) = self.client_challenge {
            c
        } else {
            let mut c = [0u8; 8];
            aws_lc_rs::rand::fill(&mut c).map_err(|_| "no randomness")?;
            c
        };
        let ntowf = ntowf_v2(&self.password, &self.user, &self.domain);
        let r = responses(
            &ntowf,
            challenge.server_challenge,
            client_challenge,
            timestamp.unwrap_or_else(filetime_now),
            &av,
            mic,
        );

        let domain = utf16le(&self.domain);
        let user = utf16le(&self.user);
        let fields: [&[u8]; 5] = [&r.lm, &r.nt, &domain, &user, &[]];
        let mut m = SIGNATURE.to_vec();
        m.extend_from_slice(&3u32.to_le_bytes());
        let mut payload = Vec::new();
        // LM, NT, domain, user, workstation; then an empty session key.
        let mut offsets = [0usize; 5];
        for (i, f) in [2usize, 3, 4, 0, 1].into_iter().map(|i| (i, fields[i])) {
            offsets[i] = PAYLOAD_AT + payload.len();
            payload.extend_from_slice(f);
        }
        let field = |m: &mut Vec<u8>, len: usize, at: usize| -> Result<(), String> {
            let len = u16::try_from(len).map_err(|_| "NTLM field too long")?;
            let at = u32::try_from(at).map_err(|_| "NTLM message too long")?;
            m.extend_from_slice(&len.to_le_bytes());
            m.extend_from_slice(&len.to_le_bytes());
            m.extend_from_slice(&at.to_le_bytes());
            Ok(())
        };
        for (f, at) in fields.iter().zip(offsets) {
            field(&mut m, f.len(), at)?;
        }
        field(&mut m, 0, PAYLOAD_AT + payload.len())?;
        let flags = challenge.flags & (FLAGS | NEGOTIATE_TARGET_INFO);
        m.extend_from_slice(&flags.to_le_bytes());
        m.extend_from_slice(&VERSION);
        m.extend_from_slice(&[0; 16]);
        debug_assert_eq!(m.len(), PAYLOAD_AT);
        m.extend_from_slice(&payload);
        if mic {
            // No key exchange: the exported session key is the base key.
            let code = hmac_md5(&*r.session_base_key, &[negotiate, raw, &m]);
            m[MIC_AT..PAYLOAD_AT].copy_from_slice(&code);
        }
        Ok(m)
    }
}

impl AuthExchange for Ntlm {
    fn step(&mut self, challenge: Option<&[u8]>) -> Result<Vec<u8>, String> {
        if self.done {
            return Err("NTLM takes one challenge".into());
        }
        match (challenge, &self.negotiate) {
            (None, None) => {
                let m = Self::negotiate_message();
                self.negotiate = Some(m.clone());
                Ok(m)
            }
            (Some(raw), Some(negotiate)) => {
                self.done = true;
                self.authenticate(negotiate, raw)
            }
            (None, Some(_)) => Err("NTLM needs the proxy's challenge".into()),
            (Some(_), None) => Err("NTLM starts with a NEGOTIATE message".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        let s: String = s.split_whitespace().collect();
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }

    fn av(id: u16, value: &[u8]) -> Vec<u8> {
        let mut v = id.to_le_bytes().to_vec();
        v.extend_from_slice(&u16::try_from(value.len()).unwrap().to_le_bytes());
        v.extend_from_slice(value);
        v
    }

    /// MS-NLMP 4.2.4 (NTLMv2 Authentication): user "User", domain
    /// "Domain", password "Password", server challenge 0123456789abcdef,
    /// client challenge aa…, time zero, AV pairs NetBIOS domain "Domain"
    /// and server "Server".
    #[test]
    fn the_ms_nlmp_ntlmv2_vectors() {
        let ntowf = ntowf_v2("Password", "User", "Domain");
        assert_eq!(ntowf.to_vec(), hex("0c868a403bfd7a93a3001ef22ef02e3f"));
        let mut pairs = av(2, &utf16le("Domain"));
        pairs.extend(av(1, &utf16le("Server")));
        pairs.extend([0; 4]);
        let r = responses(
            &ntowf,
            hex("0123456789abcdef").try_into().unwrap(),
            [0xaa; 8],
            [0; 8],
            &pairs,
            false,
        );
        // 4.2.4.2.1 LMv2 Response.
        assert_eq!(
            r.lm,
            hex("86c35097ac9cec102554764a57cccc19 aaaaaaaaaaaaaaaa")
        );
        // 4.2.4.2.2 NTLMv2 Response (NTProofStr), then temp (4.2.4.1.3).
        assert_eq!(r.nt[..16], hex("68cd0ab851e51c96aabc927bebef6a1c"));
        assert_eq!(
            r.nt[16..],
            hex("01010000000000000000000000000000 aaaaaaaaaaaaaaaa00000000
                 02000c0044006f006d00610069006e00 01000c00530065007200760065007200
                 0000000000000000")
        );
        // 4.2.4.1.2 Session Base Key.
        assert_eq!(
            r.session_base_key.to_vec(),
            hex("8de40ccadbc14a82f15cb0ad0de95ca3")
        );
    }

    /// A `CHALLENGE` with `target_info` as its AV pairs.
    fn challenge(target_info: &[u8]) -> Vec<u8> {
        let mut m = SIGNATURE.to_vec();
        m.extend_from_slice(&2u32.to_le_bytes());
        // Target name: empty, at 56.
        m.extend_from_slice(&[0, 0, 0, 0, 56, 0, 0, 0]);
        let flags = NEGOTIATE_UNICODE | NEGOTIATE_NTLM | NEGOTIATE_TARGET_INFO | 0x0002_0000;
        m.extend_from_slice(&flags.to_le_bytes());
        m.extend_from_slice(&hex("0123456789abcdef"));
        m.extend_from_slice(&[0; 8]);
        let len = u16::try_from(target_info.len()).unwrap().to_le_bytes();
        m.extend_from_slice(&[len[0], len[1], len[0], len[1], 56, 0, 0, 0]);
        m.extend_from_slice(&VERSION);
        m.extend_from_slice(target_info);
        m
    }

    fn field(m: &[u8], at: usize) -> &[u8] {
        let len = usize::from(u16_at(m, at).unwrap());
        let offset = usize::try_from(u32_at(m, at + 4).unwrap()).unwrap();
        &m[offset..offset + len]
    }

    /// The whole exchange, checked as a server would check it: the
    /// NTLMv2 proof, the names, and the MIC that a timestamp calls for.
    #[test]
    fn an_exchange_with_a_timestamp_carries_a_mic() {
        let mut info = av(2, &utf16le("CORP"));
        info.extend(av(7, &[1, 2, 3, 4, 5, 6, 7, 8]));
        info.extend([0; 4]);
        let raw = challenge(&info);
        let mut ntlm = Ntlm::new("CORP\\alice", "s3cret");
        ntlm.client_challenge = Some([0x11; 8]);
        let negotiate = ntlm.step(None).unwrap();
        assert_eq!(&negotiate[..8], SIGNATURE);
        assert_eq!(u32_at(&negotiate, 12), Some(FLAGS));
        let m = ntlm.step(Some(&raw)).unwrap();
        assert!(ntlm.step(Some(&raw)).is_err(), "one challenge only");

        assert_eq!(u32_at(&m, 8), Some(3));
        assert_eq!(field(&m, 12), &[0; 24], "no LMv2 with a timestamp");
        assert_eq!(field(&m, 28), utf16le("CORP"));
        assert_eq!(field(&m, 36), utf16le("alice"));
        let nt = field(&m, 20);
        let temp = &nt[16..];
        assert_eq!(&temp[8..16], &[1, 2, 3, 4, 5, 6, 7, 8], "the proxy's time");
        assert_eq!(&temp[16..24], &[0x11; 8]);
        let ntowf = ntowf_v2("s3cret", "alice", "CORP");
        let proof = hmac_md5(&*ntowf, &[&hex("0123456789abcdef"), temp]);
        assert_eq!(nt[..16], proof);
        // MsvAvFlags with the MIC bit was added before MsvAvEOL.
        let mut flags_pair = av(6, &AV_FLAG_MIC.to_le_bytes());
        flags_pair.extend([0; 4]);
        assert!(
            temp[28..]
                .windows(flags_pair.len())
                .any(|w| w == flags_pair)
        );

        let key = hmac_md5(&*ntowf, &[&proof]);
        let mut zeroed = m.clone();
        zeroed[MIC_AT..PAYLOAD_AT].fill(0);
        assert_eq!(
            m[MIC_AT..PAYLOAD_AT],
            hmac_md5(&key, &[&negotiate, &raw, &zeroed])
        );
    }

    #[test]
    fn without_a_timestamp_theres_an_lmv2_response_and_no_mic() {
        let mut info = av(1, &utf16le("PROXY"));
        info.extend([0; 4]);
        let mut ntlm = Ntlm::new("bob@corp.example", "pw");
        ntlm.step(None).unwrap();
        let m = ntlm.step(Some(&challenge(&info))).unwrap();
        assert_eq!(field(&m, 12).len(), 24);
        assert_ne!(field(&m, 12), &[0; 24]);
        assert_eq!(&m[MIC_AT..PAYLOAD_AT], &[0; 16]);
        assert_eq!(field(&m, 28), b"");
        assert_eq!(field(&m, 36), utf16le("bob@corp.example"));
    }

    #[test]
    fn hostile_challenges_are_refused_not_panicked_on() {
        let good = {
            let mut info = av(2, &utf16le("CORP"));
            info.extend([0; 4]);
            challenge(&info)
        };
        let mut cases: Vec<Vec<u8>> = vec![
            Vec::new(),
            b"NTLMSSP\0".to_vec(),
            good[..40].to_vec(),
            good[..good.len() - 2].to_vec(),
        ];
        // Target info pointing past the end.
        let mut far = good.clone();
        far[44..48].copy_from_slice(&u32::MAX.to_le_bytes());
        cases.push(far);
        // An AV pair longer than the target info.
        let mut long = challenge(&[2, 0, 0xff, 0xff, 0, 0]);
        cases.push(long.clone());
        // No MsvAvEOL.
        long = challenge(&av(2, b"ab"));
        cases.push(long);
        // Wrong message type.
        let mut wrong = good.clone();
        wrong[8] = 3;
        cases.push(wrong);
        for case in cases {
            let mut ntlm = Ntlm::new("u", "p");
            ntlm.step(None).unwrap();
            assert!(ntlm.step(Some(&case)).is_err(), "{case:?}");
        }
        // A Unicode-less proxy.
        let mut oem = good;
        oem[20] &= !1;
        let mut ntlm = Ntlm::new("u", "p");
        ntlm.step(None).unwrap();
        assert!(ntlm.step(Some(&oem)).unwrap_err().contains("Unicode"));
    }
}
