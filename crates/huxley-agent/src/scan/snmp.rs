//! SNMP (ADR-158 §5): asks a host the read-only questions of a fixed OID
//! allowlist ([`snmp_decode::oids`], [`snmp_decode::GROUPS`]) with the
//! job's credentials, in order.
//!
//! - GET and GETBULK only: never SET.
//! - One request at a time per host, each taking a turn from the scan's
//!   rate limiter; at most [`MAX_REPETITIONS`] rows a request, at most
//!   [`MAX_VARBINDS`] values a host, and at most [`ATTEMPTS`] tries a
//!   request (a new session each time, so a late answer can't be taken
//!   for the next one's).
//! - The credentials come from the core, for this scan only. They're
//!   never logged: [`SnmpCredential`]'s `Debug` leaves them out, and
//!   errors here say which slot, never what's in it.
//!
//! The device's engine ID comes from `snmpEngineID.0`, which v2c and v3
//! agents both answer.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::Duration;

use huxley_agent_proto::discovery;
use huxley_agent_proto::scan::SnmpCredential;
use snmp2::v3;
use snmp2::{AsyncSession, Oid};

use super::rate;
use super::snmp_decode::{self, Rows, Val};

/// The SNMP port.
pub const PORT: u16 = 161;
/// Rows asked for in one GETBULK.
pub const MAX_REPETITIONS: u32 = 25;
/// Values kept from one host, all tables together.
pub const MAX_VARBINDS: usize = 10_000;
/// Tries per request.
pub const ATTEMPTS: u32 = 3;
/// Tries of the first request with each credential (a host that doesn't
/// answer, or doesn't take the credential, says nothing).
const FIRST_ATTEMPTS: u32 = 2;

/// One of the job's credentials: its slot, and what's in it.
pub type Slot = (String, SnmpCredential);

/// How long to wait for each answer.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    pub timeout: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            timeout: Duration::from_millis(1500),
        }
    }
}

/// Asks `addr` with each credential in turn (`first`, the slot that
/// answered there before, goes first) until one answers. What it said,
/// with the slot that answered.
pub async fn ask(
    addr: SocketAddr,
    credentials: &[Slot],
    first: Option<&str>,
    limiter: &rate::Limiter,
    timing: Timing,
) -> Option<discovery::Snmp> {
    let mut order: Vec<&Slot> = credentials.iter().collect();
    if let Some(first) = first {
        order.sort_by_key(|(slot, _)| slot != first);
    }
    for (slot, credential) in order {
        let mut host = Host {
            addr,
            credential,
            limiter,
            timing,
            session: None,
            kept: 0,
        };
        let Some(scalars) = host.scalars().await else {
            tracing::debug!(%addr, slot, "no SNMP answer with this credential");
            continue;
        };
        let mut rows: Rows = scalars.into_iter().collect();
        for group in snmp_decode::GROUPS {
            for (n, base) in group.walks().iter().enumerate() {
                let got = host.walk(base).await;
                let empty = got.is_empty();
                rows.extend(got);
                // A table the device doesn't have: skip its other columns.
                if n == 0 && empty {
                    break;
                }
                if host.kept >= MAX_VARBINDS {
                    break;
                }
            }
        }
        let mut snmp = snmp_decode::decode(&rows);
        snmp.credential = Some(slot.clone());
        snmp_decode::fit(&mut snmp, snmp_decode::MAX_HOST_BYTES);
        return Some(snmp);
    }
    None
}

/// One host, with one credential.
struct Host<'a> {
    addr: SocketAddr,
    credential: &'a SnmpCredential,
    limiter: &'a rate::Limiter,
    timing: Timing,
    session: Option<AsyncSession>,
    kept: usize,
}

/// Why a request got nothing.
#[derive(Debug, PartialEq, Eq)]
enum Fail {
    /// No answer, or one that didn't fit (a stale or garbled reply, a
    /// failed authentication): try again with a new session.
    Retry,
    /// An answer that says no (an error status): don't.
    Refused,
}

impl Host<'_> {
    /// A session, made afresh after a failure.
    async fn session(&mut self) -> Option<&mut AsyncSession> {
        if self.session.is_none() {
            self.session = open(self.addr, self.credential, self.limiter, self.timing).await;
        }
        self.session.as_mut()
    }

    /// The system group, the engine ID and LLDP's own capabilities, in
    /// one GET: none if the credential gets no answer.
    async fn scalars(&mut self) -> Option<Vec<(Vec<u32>, Val)>> {
        let oids: Vec<Oid<'static>> = snmp_decode::oids::SCALARS
            .iter()
            .filter_map(|o| oid(o))
            .collect();
        let refs: Vec<&Oid<'_>> = oids.iter().collect();
        match self.request(Ask::Get(&refs), FIRST_ATTEMPTS).await {
            Ok(rows) if rows.iter().all(|(_, v)| *v == Val::Absent) => None,
            Ok(rows) => {
                self.kept += rows.len();
                Some(rows)
            }
            // Some agents refuse a GET of several OIDs when one is
            // unknown: the system group alone, then.
            Err(Fail::Refused) => self.system().await,
            Err(Fail::Retry) => None,
        }
    }

    /// The system group, walked, and the engine ID: for agents that
    /// refuse a GET of an OID they don't have.
    async fn system(&mut self) -> Option<Vec<(Vec<u32>, Val)>> {
        let mut rows = self.walk(&[1, 3, 6, 1, 2, 1, 1]).await;
        if let Some(o) = oid(snmp_decode::oids::ENGINE_ID)
            && let Ok(engine) = self.request(Ask::Get(&[&o]), ATTEMPTS).await
        {
            self.kept += engine.len();
            rows.extend(engine);
        }
        (!rows.is_empty()).then_some(rows)
    }

    /// One request, tried up to `attempts` times, each with a turn from
    /// the rate limiter and a new session after a failure.
    async fn request(
        &mut self,
        ask: Ask<'_, '_>,
        attempts: u32,
    ) -> Result<Vec<(Vec<u32>, Val)>, Fail> {
        for _ in 0..attempts {
            let timeout = self.timing.timeout;
            self.limiter.take().await;
            let Some(session) = self.session().await else {
                continue;
            };
            let answer = match ask {
                Ask::Get(oids) => tokio::time::timeout(timeout, session.get_many(oids)).await,
                Ask::Bulk(o, n) => tokio::time::timeout(timeout, session.getbulk(&[o], 0, n)).await,
            };
            let outcome = match answer {
                Ok(Ok(pdu)) if pdu.error_status == 0 => {
                    Some(Ok(snmp_decode::rows(pdu.varbinds.clone())))
                }
                Ok(Ok(_)) => Some(Err(Fail::Refused)),
                Ok(Err(_)) | Err(_) => None,
            };
            match outcome {
                Some(result) => return result,
                None => self.session = None,
            }
        }
        Err(Fail::Retry)
    }

    /// The subtree `base`, with GETBULK: rows in order until the first
    /// outside it, the end of the MIB, an answer that doesn't move on,
    /// or the host's budget.
    async fn walk(&mut self, base: &[u32]) -> Vec<(Vec<u32>, Val)> {
        let mut out = Vec::new();
        let mut at = base.to_vec();
        'requests: while self.kept < MAX_VARBINDS {
            let Ok(rows) = self.bulk(&at).await else {
                break;
            };
            if rows.is_empty() {
                break;
            }
            for (oid, value) in rows {
                if !oid.starts_with(base) || value == Val::Absent || oid <= at {
                    break 'requests;
                }
                at.clone_from(&oid);
                if snmp_decode::allowed(&oid) {
                    out.push((oid, value));
                    self.kept += 1;
                }
                if self.kept >= MAX_VARBINDS {
                    break 'requests;
                }
            }
        }
        out
    }

    async fn bulk(&mut self, at: &[u32]) -> Result<Vec<(Vec<u32>, Val)>, Fail> {
        let Some(o) = oid(at) else {
            return Err(Fail::Refused);
        };
        let left = u32::try_from(MAX_VARBINDS.saturating_sub(self.kept)).unwrap_or(MAX_REPETITIONS);
        self.request(Ask::Bulk(&o, MAX_REPETITIONS.min(left).max(1)), ATTEMPTS)
            .await
    }
}

/// A request.
#[derive(Clone, Copy)]
enum Ask<'a, 'o> {
    Get(&'a [&'a Oid<'o>]),
    Bulk(&'a Oid<'o>, u32),
}

/// A session with `credential` (for v3, after learning the agent's
/// engine ID and clock, which takes a request).
async fn open(
    addr: SocketAddr,
    credential: &SnmpCredential,
    limiter: &rate::Limiter,
    timing: Timing,
) -> Option<AsyncSession> {
    let req_id = i32::from(rand_u16());
    if credential.version == "v2c" {
        let community = credential.community.as_deref()?;
        return AsyncSession::new_v2c(addr, community.as_bytes(), req_id)
            .await
            .ok();
    }
    let security = security(credential)?;
    let mut session = AsyncSession::new_v3(addr, req_id, security).await.ok()?;
    limiter.take().await;
    match tokio::time::timeout(timing.timeout, session.init()).await {
        Ok(Ok(())) => Some(session),
        _ => None,
    }
}

/// A v3 credential as snmp2 takes it.
fn security(credential: &SnmpCredential) -> Option<v3::Security> {
    let user = credential.user.as_deref()?;
    let auth_protocol = match credential.auth_protocol.as_deref() {
        Some("sha1") => v3::AuthProtocol::Sha1,
        Some("sha224") => v3::AuthProtocol::Sha224,
        Some("sha384") => v3::AuthProtocol::Sha384,
        Some("sha512") => v3::AuthProtocol::Sha512,
        _ => v3::AuthProtocol::Sha256,
    };
    let auth_key = credential.auth_key.as_deref().unwrap_or_default();
    let mut security = v3::Security::new(user.as_bytes(), auth_key.as_bytes());
    security = match credential.level() {
        "authPriv" => {
            let cipher = match credential.priv_protocol.as_deref() {
                Some("aes192") => v3::Cipher::Aes192,
                Some("aes256") => v3::Cipher::Aes256,
                _ => v3::Cipher::Aes128,
            };
            // AES-192 and -256 keys longer than the hash: Blumenthal's
            // extension, as net-snmp and most agents do.
            if cipher.priv_key_needs_extension(&auth_protocol) {
                security = security.with_key_extension_method(v3::KeyExtension::Blumenthal);
            }
            security.with_auth(v3::Auth::AuthPriv {
                cipher,
                privacy_password: credential.priv_key.as_deref()?.as_bytes().to_vec(),
            })
        }
        "authNoPriv" => security.with_auth(v3::Auth::AuthNoPriv),
        _ => security.with_auth(v3::Auth::NoAuthNoPriv),
    };
    security = security.with_auth_protocol(auth_protocol);
    if let Some(context) = credential.context.as_deref() {
        security = security.with_context_name(context);
    }
    Some(security)
}

fn oid(arcs: &[u32]) -> Option<Oid<'static>> {
    let arcs: Vec<u64> = arcs.iter().map(|a| u64::from(*a)).collect();
    Oid::from(&arcs).ok()
}

/// A request ID to start from: unguessable enough that a host can't
/// answer before it's asked.
fn rand_u16() -> u16 {
    let mut b = [0u8; 2];
    if aws_lc_rs::rand::fill(&mut b).is_err() {
        return 1;
    }
    u16::from_be_bytes(b)
}

/// Which slot to try first at each address: the job's hints.
pub fn hints(known: &BTreeMap<String, String>) -> BTreeMap<std::net::IpAddr, String> {
    known
        .iter()
        .filter_map(|(ip, slot)| Some((ip.parse().ok()?, slot.clone())))
        .collect()
}
