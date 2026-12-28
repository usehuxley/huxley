//! The sending-domain DNS check (sc-337): looks up the SPF, DKIM and DMARC
//! TXT records of the marketing sender's domain and says what's missing.
//!
//! Only TXT lookups, only for names under a domain the caller already
//! checked is the instance's own (see `sender_domains_allowed`), and as
//! fully qualified names, so the resolver's search domains are never
//! tried. Nothing else is fetched.

use std::future::Future;

use serde::Serialize;
use utoipa::ToSchema;

use crate::settings::valid_domain;

/// How a record looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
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
    Fixed(std::sync::Arc<std::collections::HashMap<String, Vec<String>>>),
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
    Check {
        domain: domain.to_owned(),
        spf: spf_record(spf_name, spf),
        dkim,
        dmarc: dmarc_record(dmarc_name, dmarc),
    }
}

fn failed(name: String, why: &str) -> Record {
    Record {
        name,
        status: Status::Error,
        found: Vec::new(),
        advice: Some(format!(
            "The lookup didn't work ({why}). Try again in a minute."
        )),
    }
}

/// The records starting with `prefix` (case-insensitive), or the record
/// for a failed lookup.
fn matching(
    name: &str,
    found: Result<Vec<String>, LookupError>,
    prefix: &str,
) -> Result<Vec<String>, Record> {
    match found {
        Ok(records) => Ok(records
            .into_iter()
            .filter(|r| {
                r.trim_start()
                    .to_ascii_lowercase()
                    .starts_with(&prefix.to_ascii_lowercase())
            })
            .map(|r| r.trim().chars().take(2000).collect())
            .collect()),
        Err(LookupError::NotFound) => Ok(Vec::new()),
        Err(LookupError::Failed(why)) => Err(failed(name.to_owned(), &why)),
    }
}

fn record(name: String, found: Vec<String>, status: Status, advice: Option<String>) -> Record {
    Record {
        name,
        status,
        found,
        advice,
    }
}

fn spf_record(name: String, found: Result<Vec<String>, LookupError>) -> Record {
    let found = match matching(&name, found, "v=spf1") {
        Ok(f) => f,
        Err(r) => return r,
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
    let revoked = keys
        .iter()
        .all(|k| tags(k).any(|(t, v)| t.eq_ignore_ascii_case("p") && v.is_empty()));
    if revoked {
        return record(
            name,
            keys,
            Status::Error,
            Some("The key is revoked (p= is empty). Publish the current key from your mail provider.".to_owned()),
        );
    }
    record(name, keys, Status::Ok, None)
}

fn dmarc_record(name: String, found: Result<Vec<String>, LookupError>) -> Record {
    let found = match matching(&name, found, "v=dmarc1") {
        Ok(f) => f,
        Err(r) => return r,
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

    use super::*;

    struct Fake(HashMap<&'static str, Result<Vec<String>, LookupError>>);

    impl TxtLookup for Fake {
        fn txt(&self, name: &str) -> impl Future<Output = Result<Vec<String>, LookupError>> + Send {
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

    #[tokio::test]
    async fn all_set_up() {
        let dns = Fake(HashMap::from([
            (
                "example.com",
                txt(&[
                    "google-site-verification=x",
                    "v=spf1 include:_spf.example.net ~all",
                ]),
            ),
            (
                "s1._domainkey.example.com",
                txt(&["v=DKIM1; k=rsa; p=MIGfMA0"]),
            ),
            (
                "_dmarc.example.com",
                txt(&["v=DMARC1; p=reject; rua=mailto:d@example.com"]),
            ),
        ]));
        let c = check(&dns, "example.com", Some("s1")).await;
        assert_eq!(c.spf.status, Status::Ok);
        assert_eq!(c.spf.found, ["v=spf1 include:_spf.example.net ~all"]);
        assert_eq!(c.dkim.as_ref().unwrap().status, Status::Ok);
        assert_eq!(c.dkim.unwrap().name, "s1._domainkey.example.com");
        assert_eq!(c.dmarc.status, Status::Ok);
        assert_eq!(c.dmarc.advice, None);
    }

    #[tokio::test]
    async fn says_what_is_missing_or_wrong() {
        let dns = Fake(HashMap::new());
        let c = check(&dns, "example.com", Some("s1")).await;
        assert_eq!(c.spf.status, Status::Missing);
        assert!(c.spf.advice.as_deref().unwrap().contains("v=spf1"));
        assert_eq!(c.dkim.unwrap().status, Status::Missing);
        assert_eq!(c.dmarc.status, Status::Missing);
        assert!(c.dmarc.advice.unwrap().contains("dmarc@example.com"));
        // No selector: no DKIM check.
        assert!(check(&dns, "example.com", None).await.dkim.is_none());

        let dns = Fake(HashMap::from([
            ("example.com", txt(&["v=spf1 a ~all", "v=spf1 mx -all"])),
            ("s1._domainkey.example.com", txt(&["v=DKIM1; p="])),
            ("_dmarc.example.com", txt(&["v=DMARC1; p=none"])),
        ]));
        let c = check(&dns, "example.com", Some("s1")).await;
        assert_eq!(c.spf.status, Status::Error);
        assert_eq!(c.dkim.unwrap().status, Status::Error);
        assert_eq!(c.dmarc.status, Status::Warning);

        let dns = Fake(HashMap::from([
            ("example.com", txt(&["v=spf1 +all"])),
            (
                "_dmarc.example.com",
                Err(LookupError::Failed("timed out".into())),
            ),
        ]));
        let c = check(&dns, "example.com", None).await;
        assert_eq!(c.spf.status, Status::Warning);
        assert_eq!(c.dmarc.status, Status::Error);
        assert!(c.dmarc.advice.unwrap().contains("timed out"));
        let c = check(
            &Fake(HashMap::from([(
                "example.com",
                txt(&["v=spf1 include:x.example"]),
            )])),
            "example.com",
            None,
        )
        .await;
        assert_eq!(c.spf.status, Status::Warning);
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
