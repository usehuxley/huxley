//! The sending-domain DNS check (sc-337, sc-376): looks up the SPF, DKIM
//! and DMARC TXT records of the marketing sender's domain and says what's
//! missing or weak.
//!
//! Only TXT lookups, as fully qualified names, so the resolver's search
//! domains are never tried: the domain itself (the caller already checked
//! it's one of the instance's own, see `sender_domains_allowed`), its DKIM
//! and DMARC names, and the SPF records its own SPF record points to
//! (`include:` and `redirect=`), at most [`MAX_SPF_QUERIES`] of them.
//! Nothing else is fetched.
//!
//! - **SPF**: one record, ending in `~all` or `-all` (or a `redirect=`).
//!   Its `include:` and `redirect=` chains are followed and the DNS
//!   lookups they take are counted (RFC 7208 §4.6.4: `include`, `a`, `mx`,
//!   `ptr`, `exists` and `redirect`, in the record and the ones it
//!   includes). Receivers allow 10: at or over that, it's a warning. An
//!   include with no SPF record (a permanent error for receivers) is an
//!   error.
//! - **DKIM**: the key at `<selector>._domainkey.<domain>`. RSA keys are
//!   read for their size: 1024 bits or fewer is an error, under 2048 a
//!   warning. Ed25519 keys (RFC 8463) are fine.
//! - **DMARC**: one record with a policy; `p=none` is a warning.

use std::collections::HashMap;
use std::future::Future;

use base64::Engine as _;
use serde::Serialize;
use utoipa::ToSchema;

use crate::settings::valid_domain;

/// The most DNS lookups receivers allow an SPF check (RFC 7208 §4.6.4).
pub const SPF_LOOKUP_LIMIT: u32 = 10;

/// The most TXT queries made while following an SPF record's includes.
pub const MAX_SPF_QUERIES: usize = 20;

/// How long following the includes may take, in all.
const SPF_WALK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// How a record looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = MarketingDnsStatus)]
pub enum Status {
    /// Set up.
    Ok,
    /// There, but worth a look.
    Warning,
    /// Not there.
    Missing,
    /// Wrong, or the lookup failed.
    Error,
}

/// One record checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = MarketingDnsRecord)]
pub struct Record {
    /// The name looked up, e.g. `_dmarc.example.com`.
    pub name: String,
    pub status: Status,
    /// The matching TXT records found.
    pub found: Vec<String>,
    /// What to do, when it isn't `ok`.
    pub advice: Option<String>,
    /// SPF: the DNS lookups a receiver makes to check it, counting the
    /// records it includes (at most 10 are allowed). Over 10, it says 11
    /// and stops counting.
    pub lookups: Option<u32>,
    /// SPF: the records it points to (`include:` and `redirect=`), as
    /// `name: record` (or what went wrong), in the order looked up.
    pub followed: Vec<String>,
    /// DKIM: the key's type, `rsa` or `ed25519`.
    pub key_type: Option<String>,
    /// DKIM: an RSA key's size in bits (the weakest, if there are several).
    pub key_bits: Option<u32>,
}

/// What the check found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = MarketingDnsCheck)]
pub struct Check {
    pub domain: String,
    pub spf: Record,
    /// None without a DKIM selector.
    pub dkim: Option<Record>,
    pub dmarc: Record,
}

/// A TXT lookup failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LookupError {
    /// No such name, or no TXT records at it.
    NotFound,
    /// The lookup didn't work (timeout, server failure…).
    Failed(String),
}

/// Looks up TXT records (each record's strings joined).
pub trait TxtLookup {
    fn txt(&self, name: &str) -> impl Future<Output = Result<Vec<String>, LookupError>> + Send;
}

/// The system resolver (`/etc/resolv.conf`).
#[derive(Clone)]
pub struct Resolver(hickory_resolver::TokioResolver);

impl std::fmt::Debug for Resolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Resolver")
    }
}

impl Resolver {
    /// The system's resolver configuration.
    pub fn system() -> Result<Self, String> {
        let resolver = hickory_resolver::TokioResolver::builder_tokio()
            .map_err(|e| e.to_string())?
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self(resolver))
    }
}

impl TxtLookup for Resolver {
    async fn txt(&self, name: &str) -> Result<Vec<String>, LookupError> {
        // Fully qualified: never one of the resolver's search domains.
        let fqdn = format!("{}.", name.trim_end_matches('.'));
        match self.0.txt_lookup(fqdn).await {
            Ok(lookup) => Ok(lookup
                .answers()
                .iter()
                .filter_map(|r| match &r.data {
                    hickory_resolver::proto::rr::RData::TXT(txt) => Some(
                        txt.txt_data
                            .iter()
                            .map(|part| String::from_utf8_lossy(part).into_owned())
                            .collect::<String>(),
                    ),
                    _ => None,
                })
                .collect()),
            Err(e) if e.is_no_records_found() || e.is_nx_domain() => Err(LookupError::NotFound),
            Err(e) => Err(LookupError::Failed(e.to_string())),
        }
    }
}

/// Where lookups go: the system resolver, or fixed answers (tests).
#[derive(Debug, Clone, Default)]
pub enum Dns {
    /// The system resolver, made for each check.
    #[default]
    System,
    /// Fixed TXT records by name; other names don't exist.
    Fixed(std::sync::Arc<HashMap<String, Vec<String>>>),
}

impl Dns {
    /// [`check`] with these lookups: one system resolver for the whole
    /// check (it caches what the includes share).
    pub async fn check(&self, domain: &str, selector: Option<&str>) -> Check {
        match self {
            Self::System => match Resolver::system() {
                Ok(resolver) => check(&resolver, domain, selector).await,
                Err(why) => check(&Unavailable(why), domain, selector).await,
            },
            Self::Fixed(_) => check(self, domain, selector).await,
        }
    }
}

/// Every lookup fails: the resolver couldn't be set up.
struct Unavailable(String);

impl TxtLookup for Unavailable {
    fn txt(&self, _: &str) -> impl Future<Output = Result<Vec<String>, LookupError>> + Send {
        std::future::ready(Err(LookupError::Failed(self.0.clone())))
    }
}

impl TxtLookup for Dns {
    async fn txt(&self, name: &str) -> Result<Vec<String>, LookupError> {
        match self {
            Self::System => {
                let resolver = Resolver::system().map_err(LookupError::Failed)?;
                resolver.txt(name).await
            }
            Self::Fixed(records) => records
                .get(name.trim_end_matches('.'))
                .cloned()
                .ok_or(LookupError::NotFound),
        }
    }
}

/// A DKIM selector: DNS labels (letters, digits, hyphens, underscores).
pub fn valid_selector(selector: &str) -> bool {
    !selector.is_empty()
        && selector.len() <= 100
        && selector.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && l.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

/// A name an SPF record may point to: DNS labels with at least one dot
/// (underscores allowed, as in `_spf.example.com`).
fn valid_spf_target(name: &str) -> bool {
    name.len() <= 253
        && name.contains('.')
        && name.split('.').all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && l.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
}

/// Checks `domain` (already one of the instance's own, and a valid domain
/// name) and, with a selector, its DKIM key.
pub async fn check(lookup: &impl TxtLookup, domain: &str, selector: Option<&str>) -> Check {
    debug_assert!(valid_domain(domain));
    let spf_name = domain.to_owned();
    let dmarc_name = format!("_dmarc.{domain}");
    let (spf, dmarc) = tokio::join!(lookup.txt(&spf_name), lookup.txt(&dmarc_name));
    let dkim = match selector {
        Some(selector) => {
            let name = format!("{selector}._domainkey.{domain}");
            let found = lookup.txt(&name).await;
            Some(dkim_record(name, found))
        }
        None => None,
    };
    let mut spf = spf_record(spf_name, spf);
    if let [record] = spf.found.as_slice() {
        let record = record.clone();
        let walk = match tokio::time::timeout(SPF_WALK_TIMEOUT, walk_spf(lookup, &record)).await {
            Ok(walk) => walk,
            Err(_) => Walk {
                lookups: 0,
                followed: Vec::new(),
                errors: Vec::new(),
                warnings: vec![
                    "Following its includes took too long, so its DNS lookups weren't counted. Try again in a minute.".to_owned(),
                ],
                over: false,
                capped: false,
            },
        };
        walk.apply(&mut spf);
    }
    Check {
        domain: domain.to_owned(),
        spf,
        dkim,
        dmarc: dmarc_record(dmarc_name, dmarc),
    }
}

fn record(name: String, found: Vec<String>, status: Status, advice: Option<String>) -> Record {
    Record {
        name,
        status,
        found,
        advice,
        lookups: None,
        followed: Vec::new(),
        key_type: None,
        key_bits: None,
    }
}

fn failed(name: String, why: &str) -> Record {
    record(
        name,
        Vec::new(),
        Status::Error,
        Some(format!(
            "The lookup didn't work ({why}). Try again in a minute."
        )),
    )
}

/// Adds `why` to a record's advice, and makes its status at least `status`.
fn flag(r: &mut Record, status: Status, why: &str) {
    r.status = r.status.max(status);
    r.advice = Some(match r.advice.take() {
        Some(a) => format!("{a} {why}"),
        None => why.to_owned(),
    });
}

/// The records starting with `prefix` (case-insensitive), or the record
/// for a failed lookup.
fn matching(
    name: &str,
    found: Result<Vec<String>, LookupError>,
    prefix: &str,
) -> Result<Vec<String>, Box<Record>> {
    match found {
        Ok(records) => Ok(spf_like(records, prefix)),
        Err(LookupError::NotFound) => Ok(Vec::new()),
        Err(LookupError::Failed(why)) => Err(Box::new(failed(name.to_owned(), &why))),
    }
}

/// The records that start with `prefix` (case-insensitive), trimmed and
/// cut to 2,000 characters.
fn spf_like(records: Vec<String>, prefix: &str) -> Vec<String> {
    records
        .into_iter()
        .filter(|r| {
            let r = r.trim_start().to_ascii_lowercase();
            // `v=spf1` must be followed by a space or the end.
            r.strip_prefix(&prefix.to_ascii_lowercase())
                .is_some_and(|rest| prefix != "v=spf1" || rest.is_empty() || rest.starts_with(' '))
        })
        .map(|r| r.trim().chars().take(2000).collect())
        .collect()
}

fn spf_record(name: String, found: Result<Vec<String>, LookupError>) -> Record {
    let found = match matching(&name, found, "v=spf1") {
        Ok(f) => f,
        Err(r) => return *r,
    };
    match found.len() {
        0 => {
            let advice = format!(
                "No SPF record. Add a TXT record at {name} listing the servers that send for it, e.g. \"v=spf1 include:<your mail provider> ~all\" (your provider's documentation gives the include)."
            );
            record(name, found, Status::Missing, Some(advice))
        }
        1 => {
            let spf = found[0].to_ascii_lowercase();
            let (status, advice) = if spf.split_whitespace().any(|t| t == "+all" || t == "all") {
                (
                    Status::Warning,
                    Some("It ends with +all, which lets any server send as this domain. Use ~all or -all.".to_owned()),
                )
            } else if !spf.split_whitespace().any(|t| t.ends_with("all") || t.starts_with("redirect=")) {
                (
                    Status::Warning,
                    Some("It has no all mechanism at the end. Add ~all or -all.".to_owned()),
                )
            } else {
                (Status::Ok, None)
            };
            record(name, found, status, advice)
        }
        _ => record(
            name,
            found,
            Status::Error,
            Some("More than one SPF record: receiving servers then ignore both. Merge them into one.".to_owned()),
        ),
    }
}

/// One term of an SPF record, as far as lookups go.
#[derive(Debug, PartialEq, Eq)]
enum Term<'a> {
    /// `include:<target>`: a lookup, and the target's record is checked too.
    Include(&'a str),
    /// `redirect=<target>`: the same, used when the record has no `all`.
    Redirect(&'a str),
    /// `a`, `mx`, `ptr` or `exists`: a lookup, nothing to follow.
    Lookup,
    /// `all`.
    All,
    /// Anything else (`ip4`, `ip6`, `exp=`, unknown modifiers).
    Other,
}

/// The terms of an SPF record (after `v=spf1`).
fn terms(record: &str) -> impl Iterator<Item = Term<'_>> {
    record.split_whitespace().skip(1).map(|term| {
        let t = term.trim_start_matches(['+', '-', '~', '?']);
        let (name, rest) = match t.find([':', '=', '/']) {
            Some(i) => (&t[..i], &t[i..]),
            None => (t, ""),
        };
        let name = name.to_ascii_lowercase();
        match (name.as_str(), rest.chars().next()) {
            ("include", Some(':')) => Term::Include(&rest[1..]),
            ("redirect", Some('=')) => Term::Redirect(&rest[1..]),
            ("a" | "mx", None | Some(':' | '/'))
            | ("ptr", None | Some(':'))
            | ("exists", Some(':')) => Term::Lookup,
            ("all", None) => Term::All,
            _ => Term::Other,
        }
    })
}

/// What following an SPF record's includes found.
#[derive(Debug, Default)]
struct Walk {
    lookups: u32,
    followed: Vec<String>,
    /// Receivers would fail the check (an include with no SPF record…).
    errors: Vec<String>,
    /// Worth a look (an include that couldn't be looked up, a macro…).
    warnings: Vec<String>,
    /// Counting stopped over the limit.
    over: bool,
    /// Counting stopped at [`MAX_SPF_QUERIES`] lookups.
    capped: bool,
}

impl Walk {
    fn apply(self, spf: &mut Record) {
        let n = self.lookups;
        spf.lookups = Some(n);
        spf.followed = self.followed;
        for e in &self.errors {
            flag(spf, Status::Error, e);
        }
        for w in &self.warnings {
            flag(spf, Status::Warning, w);
        }
        if self.over {
            flag(
                spf,
                Status::Warning,
                &format!(
                    "It takes more than {SPF_LOOKUP_LIMIT} DNS lookups (include, a, mx, ptr, exists and redirect, counting the records it includes), so receiving servers treat SPF as failing. Remove includes you don't use, replace a and mx with ip4 and ip6, or ask your provider for a flattened include."
                ),
            );
        } else if n >= SPF_LOOKUP_LIMIT {
            flag(
                spf,
                Status::Warning,
                &format!(
                    "It takes {n} DNS lookups (include, a, mx, ptr, exists and redirect, counting the records it includes): the most receiving servers allow. One more include and SPF fails."
                ),
            );
        }
        if self.capped && !self.over {
            flag(
                spf,
                Status::Warning,
                &format!(
                    "It points to more than {MAX_SPF_QUERIES} records, so not all were checked."
                ),
            );
        }
    }
}

/// Follows `record`'s includes and redirect (breadth first), counting the
/// DNS lookups a receiver makes. Stops once the count is over the limit.
async fn walk_spf(lookup: &impl TxtLookup, record: &str) -> Walk {
    let mut walk = Walk::default();
    // Records already fetched, by name: a record included twice still
    // counts twice, as it does for receivers.
    let mut fetched: HashMap<String, Option<String>> = HashMap::new();
    let mut queue: std::collections::VecDeque<String> = std::collections::VecDeque::new();
    queue.push_back(record.to_owned());
    let mut queries = 0usize;
    while let Some(record) = queue.pop_front() {
        let has_all = terms(&record).any(|t| t == Term::All);
        let mut targets = Vec::new();
        for term in terms(&record) {
            match term {
                Term::Include(target) => {
                    walk.lookups += 1;
                    targets.push(("include", target.to_owned()));
                }
                Term::Redirect(target) if !has_all => {
                    walk.lookups += 1;
                    targets.push(("redirect", target.to_owned()));
                }
                Term::Lookup => walk.lookups += 1,
                Term::Redirect(_) | Term::All | Term::Other => {}
            }
        }
        if walk.lookups > SPF_LOOKUP_LIMIT {
            walk.lookups = SPF_LOOKUP_LIMIT + 1;
            walk.over = true;
            return walk;
        }
        for (kind, target) in targets {
            let target = target.trim_end_matches('.').to_ascii_lowercase();
            if target.contains('%') {
                walk.warnings.push(format!(
                    "{kind}:{target} uses a macro, so it wasn't followed: its lookups aren't counted."
                ));
                continue;
            }
            if !valid_spf_target(&target) {
                walk.errors.push(format!(
                    "{kind}:{target} isn't a domain name, so receiving servers treat SPF as broken."
                ));
                continue;
            }
            let found = if let Some(found) = fetched.get(&target) {
                found.clone()
            } else {
                if queries >= MAX_SPF_QUERIES {
                    walk.capped = true;
                    continue;
                }
                queries += 1;
                let found = match lookup.txt(&target).await {
                    Ok(records) => {
                        let spf = spf_like(records, "v=spf1");
                        match spf.as_slice() {
                            [one] => {
                                walk.followed.push(format!("{target}: {one}"));
                                Some(one.clone())
                            }
                            [] => {
                                walk.followed.push(format!("{target}: no SPF record"));
                                walk.errors.push(format!(
                                    "{kind}:{target} has no SPF record, so receiving servers treat SPF as broken. Check the name with your mail provider."
                                ));
                                None
                            }
                            _ => {
                                walk.followed
                                    .push(format!("{target}: more than one SPF record"));
                                walk.errors.push(format!(
                                    "{kind}:{target} has more than one SPF record, so receiving servers treat SPF as broken."
                                ));
                                None
                            }
                        }
                    }
                    Err(LookupError::NotFound) => {
                        walk.followed.push(format!("{target}: not found"));
                        walk.errors.push(format!(
                            "{kind}:{target} doesn't exist, so receiving servers treat SPF as broken. Check the name with your mail provider."
                        ));
                        None
                    }
                    Err(LookupError::Failed(why)) => {
                        walk.followed.push(format!("{target}: lookup failed"));
                        walk.warnings.push(format!(
                            "{kind}:{target} couldn't be looked up ({why}), so its lookups weren't counted."
                        ));
                        None
                    }
                };
                fetched.insert(target.clone(), found.clone());
                found
            };
            if let Some(found) = found {
                queue.push_back(found);
            }
        }
    }
    walk
}

/// What a DKIM key record holds.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Key {
    Rsa(u32),
    Ed25519,
    /// `p=` is empty.
    Revoked,
    /// An RSA or Ed25519 key that couldn't be read.
    Unreadable(&'static str),
    /// Another `k=`.
    Unknown(String),
}

fn dkim_key(record: &str) -> Key {
    let kind = tags(record)
        .find(|(k, _)| k.eq_ignore_ascii_case("k"))
        .map_or_else(|| "rsa".to_owned(), |(_, v)| v.to_ascii_lowercase());
    let Some(p) = tags(record)
        .find(|(k, _)| k.eq_ignore_ascii_case("p"))
        .map(|(_, v)| v.split_whitespace().collect::<String>())
    else {
        return Key::Unreadable(kind_name(&kind));
    };
    if p.is_empty() {
        return Key::Revoked;
    }
    let Ok(bytes) = base64::engine::general_purpose::STANDARD_PAD_INDIFFERENT.decode(&p) else {
        return Key::Unreadable(kind_name(&kind));
    };
    match kind.as_str() {
        "rsa" => rsa_bits(&bytes).map_or(Key::Unreadable("rsa"), Key::Rsa),
        // The raw 32-byte public key (RFC 8463 §4.2).
        "ed25519" if bytes.len() == 32 => Key::Ed25519,
        "ed25519" => Key::Unreadable("ed25519"),
        other => Key::Unknown(other.chars().take(20).collect()),
    }
}

fn kind_name(kind: &str) -> &'static str {
    if kind == "ed25519" { "ed25519" } else { "rsa" }
}

/// One DER element: its tag, its contents, and what follows it.
fn der(input: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&tag, rest) = input.split_first()?;
    let (&len, rest) = rest.split_first()?;
    let (len, rest) = if len < 0x80 {
        (usize::from(len), rest)
    } else {
        let n = usize::from(len & 0x7f);
        if n == 0 || n > 4 || rest.len() < n {
            return None;
        }
        let len = rest[..n]
            .iter()
            .fold(0usize, |acc, &b| (acc << 8) | usize::from(b));
        (len, &rest[n..])
    };
    (rest.len() >= len).then(|| (tag, &rest[..len], &rest[len..]))
}

/// The size in bits of an unsigned DER integer.
fn int_bits(int: &[u8]) -> Option<u32> {
    let start = int.iter().position(|&b| b != 0)?;
    let significant = &int[start..];
    let bytes = u32::try_from(significant.len()).ok()?;
    Some(bytes * 8 - significant[0].leading_zeros())
}

/// rsaEncryption, 1.2.840.113549.1.1.1.
const RSA_OID: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];

/// An RSA public key's modulus size: a `SubjectPublicKeyInfo` (what DKIM
/// records hold) or a bare PKCS #1 `RSAPublicKey` (which some publish).
fn rsa_bits(key: &[u8]) -> Option<u32> {
    const SEQUENCE: u8 = 0x30;
    const INTEGER: u8 = 0x02;
    const BIT_STRING: u8 = 0x03;
    const OID: u8 = 0x06;
    let (tag, outer, _) = der(key)?;
    if tag != SEQUENCE {
        return None;
    }
    let (tag, first, rest) = der(outer)?;
    match tag {
        // RSAPublicKey: SEQUENCE { modulus INTEGER, exponent INTEGER }.
        INTEGER => int_bits(first),
        // SubjectPublicKeyInfo: SEQUENCE { algorithm, subjectPublicKey }.
        SEQUENCE => {
            let (tag, oid, _) = der(first)?;
            if tag != OID || oid != RSA_OID {
                return None;
            }
            let (tag, bits, _) = der(rest)?;
            let (&unused, inner) = bits.split_first()?;
            if tag != BIT_STRING || unused != 0 {
                return None;
            }
            let (tag, rsa, _) = der(inner)?;
            if tag != SEQUENCE {
                return None;
            }
            let (tag, modulus, _) = der(rsa)?;
            (tag == INTEGER).then(|| int_bits(modulus)).flatten()
        }
        _ => None,
    }
}

fn dkim_record(name: String, found: Result<Vec<String>, LookupError>) -> Record {
    let records = match found {
        Ok(r) => r,
        Err(LookupError::NotFound) => Vec::new(),
        Err(LookupError::Failed(why)) => return failed(name, &why),
    };
    // A DKIM key record: v=DKIM1, or at least a p= tag.
    let keys: Vec<String> = records
        .into_iter()
        .filter(|r| {
            let r = r.to_ascii_lowercase();
            r.contains("v=dkim1") || tags(&r).any(|(k, _)| k == "p")
        })
        .map(|r| r.trim().chars().take(2000).collect())
        .collect();
    if keys.is_empty() {
        let advice = format!(
            "No DKIM key at {name}. Check the selector, and add the TXT (or CNAME) record your mail provider gives you."
        );
        return record(name, keys, Status::Missing, Some(advice));
    }
    let read: Vec<Key> = keys.iter().map(|k| dkim_key(k)).collect();
    if read.iter().all(|k| *k == Key::Revoked) {
        return record(
            name,
            keys,
            Status::Error,
            Some("The key is revoked (p= is empty). Publish the current key from your mail provider.".to_owned()),
        );
    }
    let mut r = record(name, keys, Status::Ok, None);
    let weakest = read
        .iter()
        .filter_map(|k| match k {
            Key::Rsa(bits) => Some(*bits),
            _ => None,
        })
        .min();
    if let Some(bits) = weakest {
        r.key_type = Some("rsa".to_owned());
        r.key_bits = Some(bits);
        if bits <= 1024 {
            flag(
                &mut r,
                Status::Error,
                &format!(
                    "The key is {bits}-bit RSA, which is too weak: such keys can be broken, and some receiving servers ignore them. Publish a 2048-bit key (most mail providers let you rotate to one)."
                ),
            );
        } else if bits < 2048 {
            flag(
                &mut r,
                Status::Warning,
                &format!("The key is {bits}-bit RSA. Use a 2048-bit key."),
            );
        }
    } else if read.contains(&Key::Ed25519) {
        r.key_type = Some("ed25519".to_owned());
    }
    for k in &read {
        match k {
            Key::Unreadable(kind) => {
                r.key_type.get_or_insert_with(|| (*kind).to_owned());
                flag(
                    &mut r,
                    Status::Warning,
                    &format!(
                        "The {} key couldn't be read, so its strength wasn't checked. Copy the record from your mail provider again.",
                        if *kind == "ed25519" { "Ed25519" } else { "RSA" }
                    ),
                );
            }
            Key::Unknown(kind) => flag(
                &mut r,
                Status::Warning,
                &format!(
                    "The key type k={kind} isn't one receiving servers know. Use k=rsa (2048 bits) or k=ed25519."
                ),
            ),
            Key::Rsa(_) | Key::Ed25519 | Key::Revoked => {}
        }
    }
    r
}

fn dmarc_record(name: String, found: Result<Vec<String>, LookupError>) -> Record {
    let found = match matching(&name, found, "v=dmarc1") {
        Ok(f) => f,
        Err(r) => return *r,
    };
    match found.len() {
        0 => {
            let advice = format!(
                "No DMARC record. Add a TXT record at {name}, e.g. \"v=DMARC1; p=none; rua=mailto:dmarc@{}\", then move to p=quarantine or p=reject once the reports look right.",
                name.trim_start_matches("_dmarc.")
            );
            record(name, found, Status::Missing, Some(advice))
        }
        1 => {
            let policy = tags(&found[0])
                .find(|(k, _)| k.eq_ignore_ascii_case("p"))
                .map(|(_, v)| v.to_ascii_lowercase());
            let (status, advice) = match policy.as_deref() {
                Some("quarantine" | "reject") => (Status::Ok, None),
                Some("none") => (
                    Status::Warning,
                    Some("The policy is p=none: it only reports. Move to p=quarantine or p=reject once the reports look right.".to_owned()),
                ),
                _ => (
                    Status::Error,
                    Some("It has no valid policy (p=none, quarantine or reject).".to_owned()),
                ),
            };
            record(name, found, status, advice)
        }
        _ => record(
            name,
            found,
            Status::Error,
            Some(
                "More than one DMARC record: receiving servers then ignore them. Keep one."
                    .to_owned(),
            ),
        ),
    }
}

/// `k=v; k=v` tags, trimmed.
fn tags(record: &str) -> impl Iterator<Item = (&str, &str)> {
    record.split(';').filter_map(|t| {
        let (k, v) = t.split_once('=')?;
        Some((k.trim(), v.trim()))
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// Fixed answers, counting the lookups made.
    struct Fake(
        HashMap<&'static str, Result<Vec<String>, LookupError>>,
        AtomicUsize,
    );

    fn fake(
        answers: impl IntoIterator<Item = (&'static str, Result<Vec<String>, LookupError>)>,
    ) -> Fake {
        Fake(answers.into_iter().collect(), AtomicUsize::new(0))
    }

    impl TxtLookup for Fake {
        fn txt(&self, name: &str) -> impl Future<Output = Result<Vec<String>, LookupError>> + Send {
            self.1.fetch_add(1, Ordering::Relaxed);
            std::future::ready(
                self.0
                    .get(name)
                    .cloned()
                    .unwrap_or(Err(LookupError::NotFound)),
            )
        }
    }

    #[allow(clippy::unnecessary_wraps)] // a lookup's answer
    fn txt(records: &[&str]) -> Result<Vec<String>, LookupError> {
        Ok(records.iter().map(|r| (*r).to_owned()).collect())
    }

    const RSA_1024: &str = include_str!("../testdata/dkim/rsa1024.b64");
    const RSA_1536: &str = include_str!("../testdata/dkim/rsa1536.b64");
    const RSA_2048: &str = include_str!("../testdata/dkim/rsa2048.b64");
    const PKCS1_2048: &str = include_str!("../testdata/dkim/pkcs1_2048.b64");
    const ED25519: &str = include_str!("../testdata/dkim/ed25519.b64");

    fn dkim(record: &str) -> Record {
        dkim_record("s1._domainkey.example.com".into(), txt(&[record]))
    }

    #[tokio::test]
    async fn all_set_up() {
        let key = format!("v=DKIM1; k=rsa; p={}", RSA_2048.trim());
        let dns = fake([
            (
                "example.com",
                txt(&[
                    "google-site-verification=x",
                    "v=spf1 include:_spf.example.net ~all",
                ]),
            ),
            ("_spf.example.net", txt(&["v=spf1 ip4:192.0.2.0/24 -all"])),
            ("s1._domainkey.example.com", Ok(vec![key])),
            (
                "_dmarc.example.com",
                txt(&["v=DMARC1; p=reject; rua=mailto:d@example.com"]),
            ),
        ]);
        let c = check(&dns, "example.com", Some("s1")).await;
        assert_eq!(c.spf.status, Status::Ok, "{:?}", c.spf.advice);
        assert_eq!(c.spf.found, ["v=spf1 include:_spf.example.net ~all"]);
        assert_eq!(c.spf.lookups, Some(1));
        assert_eq!(
            c.spf.followed,
            ["_spf.example.net: v=spf1 ip4:192.0.2.0/24 -all"]
        );
        let dkim = c.dkim.unwrap();
        assert_eq!(dkim.status, Status::Ok, "{:?}", dkim.advice);
        assert_eq!(dkim.name, "s1._domainkey.example.com");
        assert_eq!(dkim.key_type.as_deref(), Some("rsa"));
        assert_eq!(dkim.key_bits, Some(2048));
        assert_eq!(c.dmarc.status, Status::Ok);
        assert_eq!(c.dmarc.advice, None);
    }

    #[tokio::test]
    async fn says_what_is_missing_or_wrong() {
        let dns = fake([]);
        let c = check(&dns, "example.com", Some("s1")).await;
        assert_eq!(c.spf.status, Status::Missing);
        assert!(c.spf.advice.as_deref().unwrap().contains("v=spf1"));
        assert_eq!(c.spf.lookups, None);
        assert_eq!(c.dkim.unwrap().status, Status::Missing);
        assert_eq!(c.dmarc.status, Status::Missing);
        assert!(c.dmarc.advice.unwrap().contains("dmarc@example.com"));
        // No selector: no DKIM check.
        assert!(check(&dns, "example.com", None).await.dkim.is_none());

        let dns = fake([
            ("example.com", txt(&["v=spf1 a ~all", "v=spf1 mx -all"])),
            ("s1._domainkey.example.com", txt(&["v=DKIM1; p="])),
            ("_dmarc.example.com", txt(&["v=DMARC1; p=none"])),
        ]);
        let c = check(&dns, "example.com", Some("s1")).await;
        assert_eq!(c.spf.status, Status::Error);
        assert_eq!(c.dkim.unwrap().status, Status::Error);
        assert_eq!(c.dmarc.status, Status::Warning);

        let dns = fake([
            ("example.com", txt(&["v=spf1 +all"])),
            (
                "_dmarc.example.com",
                Err(LookupError::Failed("timed out".into())),
            ),
        ]);
        let c = check(&dns, "example.com", None).await;
        assert_eq!(c.spf.status, Status::Warning);
        assert_eq!(c.spf.lookups, Some(0));
        assert_eq!(c.dmarc.status, Status::Error);
        assert!(c.dmarc.advice.unwrap().contains("timed out"));
        // No all, and an include that doesn't exist.
        let c = check(
            &fake([("example.com", txt(&["v=spf1 include:x.example"]))]),
            "example.com",
            None,
        )
        .await;
        assert_eq!(c.spf.status, Status::Error);
        let advice = c.spf.advice.unwrap();
        assert!(advice.contains("no all mechanism"), "{advice}");
        assert!(
            advice.contains("include:x.example doesn't exist"),
            "{advice}"
        );
        // `v=spf10` isn't SPF.
        let c = check(
            &fake([("example.com", txt(&["v=spf10 -all"]))]),
            "example.com",
            None,
        )
        .await;
        assert_eq!(c.spf.status, Status::Missing);
    }

    #[test]
    fn terms_are_classified() {
        let t: Vec<Term<'_>> = terms(
            "v=spf1 ip4:192.0.2.1 a mx:mail.example.com/24 a/24 -ptr exists:%{i}.x.example \
             include:_spf.example.com ?include:b.example redirect=c.example exp=e.example ~all \
             mxfoo",
        )
        .collect();
        assert_eq!(
            t,
            [
                Term::Other,
                Term::Lookup,
                Term::Lookup,
                Term::Lookup,
                Term::Lookup,
                Term::Lookup,
                Term::Include("_spf.example.com"),
                Term::Include("b.example"),
                Term::Redirect("c.example"),
                Term::Other,
                Term::All,
                Term::Other,
            ]
        );
    }

    #[tokio::test]
    async fn spf_includes_are_followed_and_lookups_counted() {
        // 3 at the top (include, include, mx), 2 in each include, and the
        // shared include's a, counted each time it's included: 3 + 2 + 2 +
        // 1 + 1 = 9.
        let dns = fake([
            (
                "example.com",
                txt(&["v=spf1 include:one.example include:two.example mx -all"]),
            ),
            (
                "one.example",
                txt(&["v=spf1 a include:shared.example ~all"]),
            ),
            (
                "two.example",
                txt(&["v=spf1 mx include:shared.example ~all"]),
            ),
            ("shared.example", txt(&["v=spf1 a ip6:2001:db8::/32 ~all"])),
        ]);
        let c = check(&dns, "example.com", None).await;
        assert_eq!(c.spf.status, Status::Ok, "{:?}", c.spf.advice);
        assert_eq!(c.spf.lookups, Some(9));
        // shared.example was looked up once.
        assert_eq!(c.spf.followed.len(), 3);
        assert_eq!(dns.1.load(Ordering::Relaxed), 2 + 3);

        let dns = fake([
            ("example.com", txt(&["v=spf1 a mx include:p.example ~all"])),
            (
                "p.example",
                txt(&["v=spf1 a mx ptr exists:x.example a:b.example mx:c.example ~all"]),
            ),
        ]);
        let c = check(&dns, "example.com", None).await;
        assert_eq!(c.spf.lookups, Some(9));
        assert_eq!(c.spf.status, Status::Ok);
        // A redirect counts when the record has no all.
        let c = check(
            &fake([
                ("example.com", txt(&["v=spf1 a redirect=p.example"])),
                ("p.example", txt(&["v=spf1 a mx ptr exists:x.example a:b.example mx:c.example include:q.example -all"])),
                ("q.example", txt(&["v=spf1 ip4:192.0.2.1 -all"])),
            ]),
            "example.com",
            None,
        )
        .await;
        assert_eq!(c.spf.lookups, Some(9));
        // Exactly 10: a warning.
        let c = check(
            &fake([
                ("example.com", txt(&["v=spf1 a mx redirect=p.example"])),
                ("p.example", txt(&["v=spf1 a mx ptr exists:x.example a:b.example mx:c.example include:q.example -all"])),
                ("q.example", txt(&["v=spf1 ip4:192.0.2.1 -all"])),
            ]),
            "example.com",
            None,
        )
        .await;
        assert_eq!(c.spf.lookups, Some(10));
        assert_eq!(c.spf.status, Status::Warning);
        assert!(
            c.spf.advice.as_deref().unwrap().contains("10 DNS lookups"),
            "{:?}",
            c.spf.advice
        );
        // A redirect is ignored when the record has an all.
        let c = check(
            &fake([("example.com", txt(&["v=spf1 redirect=p.example -all"]))]),
            "example.com",
            None,
        )
        .await;
        assert_eq!(c.spf.lookups, Some(0));
        assert_eq!(c.spf.status, Status::Ok);
    }

    #[tokio::test]
    async fn spf_over_the_limit_or_looping_stops() {
        // Each include adds two more.
        let mut answers: Vec<(&'static str, Result<Vec<String>, LookupError>)> =
            vec![("example.com", txt(&["v=spf1 include:l1.example ~all"]))];
        answers.push((
            "l1.example",
            txt(&["v=spf1 include:l2.example include:l3.example ~all"]),
        ));
        answers.push((
            "l2.example",
            txt(&["v=spf1 a mx ptr include:l3.example ~all"]),
        ));
        answers.push(("l3.example", txt(&["v=spf1 a mx ptr ~all"])));
        let c = check(&fake(answers), "example.com", None).await;
        assert_eq!(c.spf.lookups, Some(SPF_LOOKUP_LIMIT + 1));
        assert_eq!(c.spf.status, Status::Warning);
        assert!(c.spf.advice.unwrap().contains("more than 10 DNS lookups"));

        // A loop counts up past the limit and stops.
        let dns = fake([
            ("example.com", txt(&["v=spf1 include:a.example ~all"])),
            ("a.example", txt(&["v=spf1 include:example.com ~all"])),
        ]);
        let c = check(&dns, "example.com", None).await;
        assert_eq!(c.spf.lookups, Some(SPF_LOOKUP_LIMIT + 1));
        assert!(dns.1.load(Ordering::Relaxed) <= 4);
    }

    #[tokio::test]
    async fn spf_include_problems() {
        let dns = fake([
            (
                "example.com",
                txt(&[
                    "v=spf1 include:two.example include:fail.example include:%{d}.example include:bad/name ~all",
                ]),
            ),
            ("two.example", txt(&["v=spf1 -all", "v=spf1 a -all"])),
            ("fail.example", Err(LookupError::Failed("SERVFAIL".into()))),
        ]);
        let c = check(&dns, "example.com", None).await;
        assert_eq!(c.spf.status, Status::Error);
        let advice = c.spf.advice.unwrap();
        assert!(
            advice.contains("two.example has more than one SPF record"),
            "{advice}"
        );
        assert!(
            advice.contains("fail.example couldn't be looked up (SERVFAIL)"),
            "{advice}"
        );
        assert!(advice.contains("uses a macro"), "{advice}");
        assert!(advice.contains("isn't a domain name"), "{advice}");
        assert_eq!(c.spf.lookups, Some(4));
        // Only a warning when a lookup just failed.
        let c = check(
            &fake([
                ("example.com", txt(&["v=spf1 include:fail.example ~all"])),
                ("fail.example", Err(LookupError::Failed("SERVFAIL".into()))),
            ]),
            "example.com",
            None,
        )
        .await;
        assert_eq!(c.spf.status, Status::Warning);
    }

    #[test]
    fn dkim_key_strength() {
        let rsa = |b64: &str| format!("v=DKIM1; k=rsa; p={}", b64.trim());
        let r = dkim(&rsa(RSA_2048));
        assert_eq!((r.status, r.key_bits), (Status::Ok, Some(2048)));
        // A bare PKCS #1 key, and no k= (RSA is the default); split strings.
        let pkcs1 = PKCS1_2048.trim();
        let r = dkim(&format!("v=DKIM1; p={} {}", &pkcs1[..100], &pkcs1[100..]));
        assert_eq!((r.status, r.key_bits), (Status::Ok, Some(2048)));
        let r = dkim(&rsa(RSA_1536));
        assert_eq!((r.status, r.key_bits), (Status::Warning, Some(1536)));
        assert!(r.advice.unwrap().contains("2048"));
        let r = dkim(&rsa(RSA_1024));
        assert_eq!((r.status, r.key_bits), (Status::Error, Some(1024)));
        assert!(r.advice.unwrap().contains("too weak"));
        let r = dkim(&format!("v=DKIM1; k=ed25519; p={}", ED25519.trim()));
        assert_eq!(r.status, Status::Ok, "{:?}", r.advice);
        assert_eq!(r.key_type.as_deref(), Some("ed25519"));
        assert_eq!(r.key_bits, None);
        // Garbage, a cut-off key, a short Ed25519 key, an unknown type.
        for record in [
            "v=DKIM1; k=rsa; p=MIGfMA0",
            "v=DKIM1; k=rsa; p=!!!",
            "v=DKIM1; k=ed25519; p=AAAA",
        ] {
            let r = dkim(record);
            assert_eq!(r.status, Status::Warning, "{record}");
            assert!(r.advice.unwrap().contains("couldn't be read"), "{record}");
        }
        let r = dkim("v=DKIM1; k=dsa; p=AAAA");
        assert_eq!(r.status, Status::Warning);
        assert!(r.advice.unwrap().contains("k=dsa"));
        // Two keys: the weakest counts.
        let r = dkim_record(
            "s1._domainkey.example.com".into(),
            Ok(vec![rsa(RSA_2048), rsa(RSA_1024)]),
        );
        assert_eq!((r.status, r.key_bits), (Status::Error, Some(1024)));
    }

    #[test]
    fn der_lengths_are_checked() {
        assert_eq!(rsa_bits(&[]), None);
        assert_eq!(rsa_bits(&[0x30, 0x82, 0xff]), None);
        assert_eq!(
            rsa_bits(&[0x30, 0x05, 0x02, 0x03, 0x00, 0x80, 0x01]),
            Some(16)
        );
        assert_eq!(rsa_bits(&[0x30, 0x03, 0x02, 0x05, 0x00]), None);
        assert_eq!(int_bits(&[0x00, 0x01]), Some(1));
        assert_eq!(int_bits(&[0x00]), None);
    }

    #[test]
    fn selectors_are_dns_labels() {
        assert!(valid_selector("s1"));
        assert!(valid_selector("selector1-acme_com"));
        assert!(valid_selector("k1.mail"));
        assert!(!valid_selector(""));
        assert!(!valid_selector("a..b"));
        assert!(!valid_selector("evil.com/x"));
        assert!(!valid_selector("a b"));
        assert!(!valid_selector(&"a".repeat(64)));
    }
}
