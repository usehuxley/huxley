//! Tunnels to a client's network (ADR-151): a database step's TCP
//! connection, carried by an agent at the client's site. The engine keeps
//! its drivers and the database's credentials; the agent only copies bytes.
//!
//! Three things decide whether a tunnel opens, and the agent checks all of
//! them itself:
//!
//! - **The request**, a `tunnel v1` object signed by a dispatch key the
//!   policy lists: this device, this organization, this target, once,
//!   within 60 seconds ([`verify_request`]).
//! - **The allowlists**: the one in the device's local config, and the one
//!   Huxley pushes for the device's client, signed by the org root
//!   ([`PushedAllowlist`]). When both exist, a target must be allowed by
//!   both ([`Allowlist::permits`]).
//! - **The addresses**: a name resolves on the client's network, and
//!   loopback, link-local and the device's own addresses are refused unless
//!   an entry names them as an IP literal.
//!
//! Everything here is pure: the caller resolves names and supplies the
//! clock.

use std::net::{IpAddr, Ipv4Addr};

use huxley_agent_crypto::{Label, PublicKey, Signed};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::policy::{Policy, ROOT_SUITES};

/// The longest a tunnel request may be valid for.
pub const MAX_VALIDITY_SECS: i64 = 60;
/// Clock skew tolerated on `notBefore` (a device's clock may lag).
pub const SKEW_SECS: i64 = 30;
/// The largest `Data` frame either side sends or accepts.
pub const MAX_FRAME: usize = 32 * 1024;
/// The most entries one allowlist may have.
pub const MAX_ENTRIES: usize = 256;
/// The largest tunnel request or pushed allowlist accepted.
pub const MAX_REQUEST_BYTES: usize = 64 * 1024;

pub const ALLOWLIST_KIND: &str = "tunnel-allowlist";
/// The most organizations a device's tunnels may be shared with.
pub const MAX_SHARES: usize = 64;

/// Dispatch suites this build verifies (as for task envelopes).
const DISPATCH_SUITES: &[huxley_agent_crypto::SignatureSuite] =
    &[huxley_agent_crypto::SignatureSuite::Ed25519MlDsa87];

/// What the dispatch key signs to open one tunnel (`tunnel v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TunnelRequest {
    pub v: u32,
    pub tunnel_id: Uuid,
    /// Single use: the device keeps it until `expires_at`.
    pub nonce: String,
    /// The device's organization (as in task envelopes).
    pub org_id: Uuid,
    pub device_id: Uuid,
    /// The organization the step runs for. The gateway checks the device's
    /// organization is this one or above it.
    pub for_org_id: Uuid,
    /// For the device's log: the run and step (none for Test Connection)
    /// and the connection.
    pub run_id: Option<Uuid>,
    pub step_id: Option<String>,
    pub connection_id: Uuid,
    /// `host:port` on the client's network.
    pub target: String,
    pub not_before: i64,
    pub expires_at: i64,
}

impl TunnelRequest {
    /// Signs the request with a dispatch key (the server does this).
    pub fn sign(&self, key: &huxley_agent_crypto::SigningKey) -> Result<Signed, Refused> {
        let bytes = serde_json::to_vec(self).map_err(|e| Refused::Malformed(e.to_string()))?;
        Signed::sign(Label::Tunnel, &bytes, &[key]).map_err(|e| Refused::Malformed(e.to_string()))
    }
}

/// Why a tunnel wasn't opened, as the protocol names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    /// The allowlists don't allow the target.
    NotAllowed,
    /// The request isn't valid (signature, device, time, replay, shape).
    BadRequest,
    /// Too many tunnels open.
    Busy,
    /// The agent couldn't connect to the target.
    Unreachable,
    /// The target's name didn't resolve.
    Dns,
    /// Connecting took too long.
    Timeout,
    /// No gateway holds a control stream for the device.
    Offline,
    /// Tunnels are switched off for the device in Huxley, or the device
    /// isn't active.
    Disabled,
    /// The device's organization isn't the step's or above it.
    Forbidden,
}

impl Code {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotAllowed => "not_allowed",
            Self::BadRequest => "bad_request",
            Self::Busy => "busy",
            Self::Unreachable => "unreachable",
            Self::Dns => "dns",
            Self::Timeout => "timeout",
            Self::Offline => "offline",
            Self::Disabled => "disabled",
            Self::Forbidden => "forbidden",
        }
    }

    /// The code a peer sent; anything unknown is `bad_request`.
    pub fn parse(text: &str) -> Self {
        match text {
            "not_allowed" => Self::NotAllowed,
            "busy" => Self::Busy,
            "unreachable" => Self::Unreachable,
            "dns" => Self::Dns,
            "timeout" => Self::Timeout,
            "offline" => Self::Offline,
            "disabled" => Self::Disabled,
            "forbidden" => Self::Forbidden,
            _ => Self::BadRequest,
        }
    }
}

impl std::fmt::Display for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Why a tunnel request was refused before any connection was tried.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("the tunnel request is malformed: {0}")]
    Malformed(String),
    #[error("no dispatch key in the policy signed the tunnel request")]
    Unsigned,
    #[error("the tunnel request is for another device or organization")]
    WrongDevice,
    #[error("the tunnel request isn't valid now")]
    NotNow,
    #[error("the tunnel request was already used (replay)")]
    Replay,
}

impl Refused {
    pub const fn code(&self) -> Code {
        Code::BadRequest
    }
}

/// Checks a signed request's signature (by one of `keys`), shape and
/// validity at `now`. The device's own checks ([`verify_request`]) and
/// the gateway's build on this.
///
/// # Errors
/// The first check that fails.
pub fn check_signed(
    signed: &Signed,
    keys: &[&PublicKey],
    now: i64,
) -> Result<TunnelRequest, Refused> {
    let bytes = keys
        .iter()
        .find_map(|k| signed.verify(Label::Tunnel, &[k], DISPATCH_SUITES).ok())
        .ok_or(Refused::Unsigned)?;
    if bytes.len() > MAX_REQUEST_BYTES {
        return Err(Refused::Malformed("too large".into()));
    }
    let request: TunnelRequest =
        serde_json::from_slice(&bytes).map_err(|e| Refused::Malformed(e.to_string()))?;
    if request.v != 1 {
        return Err(Refused::Malformed(format!("version {}", request.v)));
    }
    if request.nonce.len() < 16 || request.nonce.len() > 128 {
        return Err(Refused::Malformed("nonce".into()));
    }
    if request
        .step_id
        .as_deref()
        .is_some_and(|s| s.len() > 200 || s.contains(char::is_control))
    {
        return Err(Refused::Malformed("step".into()));
    }
    HostPort::parse(&request.target).map_err(Refused::Malformed)?;
    if request.expires_at <= request.not_before
        || request.expires_at - request.not_before > MAX_VALIDITY_SECS
        || now + SKEW_SECS < request.not_before
        || now >= request.expires_at
    {
        return Err(Refused::NotNow);
    }
    Ok(request)
}

/// The device's check of a tunnel request: signed by a live dispatch key
/// in `policy`, for this device and its organization, valid now, and not
/// seen before (`seen(nonce)`; the caller records the nonce until the
/// request expires).
///
/// # Errors
/// The first check that fails.
pub fn verify_request(
    signed: &Signed,
    policy: &Policy,
    device_id: Uuid,
    org_id: Uuid,
    now: i64,
    seen: impl Fn(&str) -> bool,
) -> Result<TunnelRequest, Refused> {
    let keys = policy.dispatch_keys_at(now);
    let request = check_signed(signed, &keys, now)?;
    if request.device_id != device_id || request.org_id != org_id {
        return Err(Refused::WrongDevice);
    }
    if seen(&request.nonce) {
        return Err(Refused::Replay);
    }
    Ok(request)
}

// ---------------------------------------------------------------------------
// Targets and allowlists

/// A host: a DNS name (lowercase, no trailing dot) or an IP literal.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Host {
    Name(String),
    Ip(IpAddr),
}

impl std::fmt::Display for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Name(n) => f.write_str(n),
            Self::Ip(IpAddr::V6(v6)) => write!(f, "[{v6}]"),
            Self::Ip(ip) => write!(f, "{ip}"),
        }
    }
}

/// A tunnel's target, `host:port` (an IPv6 literal in brackets).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HostPort {
    pub host: Host,
    pub port: u16,
}

impl std::fmt::Display for HostPort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.host, self.port)
    }
}

fn split_port(text: &str) -> Result<(&str, u16), String> {
    let (host, port) = text
        .rsplit_once(':')
        .ok_or_else(|| format!("{text:?} has no port"))?;
    let port: u16 = port
        .parse()
        .ok()
        .filter(|p| *p != 0)
        .ok_or_else(|| format!("{text:?} has no valid port"))?;
    Ok((host, port))
}

/// Whether `name` is a DNS name: labels of letters, digits, `-` and `_`.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
                && !label.starts_with('-')
                && !label.ends_with('-')
        })
}

fn name_of(text: &str) -> Option<String> {
    let name = text.strip_suffix('.').unwrap_or(text).to_ascii_lowercase();
    // A name that parses as a number (`10.1`) is an address in some
    // resolvers: not a name here.
    (valid_name(&name) && !name.chars().all(|c| c.is_ascii_digit() || c == '.')).then_some(name)
}

impl HostPort {
    /// # Errors
    /// Text that isn't `name:port`, `ip:port` or `[ipv6]:port`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        let (host, port) = split_port(text)?;
        let host = if let Some(inner) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
            Host::Ip(IpAddr::V6(
                inner
                    .parse()
                    .map_err(|_| format!("{text:?} isn't an IPv6 address"))?,
            ))
        } else if let Ok(ip) = host.parse::<Ipv4Addr>() {
            Host::Ip(IpAddr::V4(ip))
        } else {
            Host::Name(name_of(host).ok_or_else(|| format!("{text:?} isn't a host name"))?)
        };
        Ok(Self { host, port })
    }
}

/// An IP network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cidr {
    pub network: IpAddr,
    pub prefix: u8,
}

/// The IPv4 address an IPv6 address stands for, if it embeds one: IPv4-
/// mapped (`::ffff:10.0.0.1`), NAT64 (`64:ff9b::a00:1`, RFC 6052) and 6to4
/// (`2002:a00:1::`, RFC 3056). Checks use this, so an embedding can't get
/// round an IPv4 rule; the address dialled stays the one resolved.
pub fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return IpAddr::V4(v4);
            }
            let s = v6.segments();
            if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                return IpAddr::V4(Ipv4Addr::from((u32::from(s[6]) << 16) | u32::from(s[7])));
            }
            if s[0] == 0x2002 {
                return IpAddr::V4(Ipv4Addr::from((u32::from(s[1]) << 16) | u32::from(s[2])));
            }
            ip
        }
        v4 @ IpAddr::V4(_) => v4,
    }
}

impl Cidr {
    pub fn parse(text: &str) -> Option<Self> {
        let (addr, prefix) = match text.split_once('/') {
            Some((a, p)) => (a.parse::<IpAddr>().ok()?, Some(p.parse::<u8>().ok()?)),
            None => (text.parse::<IpAddr>().ok()?, None),
        };
        let addr = canonical(addr);
        let max = if addr.is_ipv4() { 32 } else { 128 };
        let prefix = prefix.unwrap_or(max);
        (prefix <= max).then_some(Self {
            network: addr,
            prefix,
        })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.network, canonical(ip)) {
            (IpAddr::V4(n), IpAddr::V4(a)) => {
                let mask = u32::MAX
                    .checked_shl(32 - u32::from(self.prefix))
                    .unwrap_or(0);
                u32::from(n) & mask == u32::from(a) & mask
            }
            (IpAddr::V6(n), IpAddr::V6(a)) => {
                let mask = u128::MAX
                    .checked_shl(128 - u32::from(self.prefix))
                    .unwrap_or(0);
                u128::from(n) & mask == u128::from(a) & mask
            }
            _ => false,
        }
    }
}

/// One allowlist entry: `name:port`, `ip:port` or `cidr:port` (IPv6 in
/// brackets: `[fd00::5]:5432`, `[fd00::/64]:5432`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    /// Matches only the same name requested (case-insensitive).
    Name { name: String, port: u16 },
    /// Matches a requested address in the network, or a requested name
    /// whose every address is in it. `literal` when the entry is one
    /// address without a prefix: only such an entry allows a special
    /// address (loopback, link-local, the device's own).
    Net {
        cidr: Cidr,
        literal: bool,
        port: u16,
    },
}

impl Entry {
    /// # Errors
    /// Text that isn't an entry.
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        let (host, port) = split_port(text)?;
        let host = host
            .strip_prefix('[')
            .and_then(|h| h.strip_suffix(']'))
            .unwrap_or(host);
        if host.contains('/') || host.parse::<IpAddr>().is_ok() {
            let cidr =
                Cidr::parse(host).ok_or_else(|| format!("{text:?} isn't a valid network"))?;
            if never(cidr.network) && !host.contains('/') {
                return Err(format!("{text:?} can never be a tunnel's target"));
            }
            return Ok(Self::Net {
                cidr,
                literal: !host.contains('/'),
                port,
            });
        }
        Ok(Self::Name {
            name: name_of(host).ok_or_else(|| format!("{text:?} isn't a host name or address"))?,
            port,
        })
    }

    const fn port(&self) -> u16 {
        match self {
            Self::Name { port, .. } | Self::Net { port, .. } => *port,
        }
    }
}

/// Addresses no tunnel ever connects to, whatever an allowlist says.
pub fn never(ip: IpAddr) -> bool {
    match canonical(ip) {
        IpAddr::V4(v4) => v4.is_unspecified() || v4.is_multicast() || v4.is_broadcast(),
        IpAddr::V6(v6) => v6.is_unspecified() || v6.is_multicast(),
    }
}

/// Cloud metadata and host services outside link-local: Azure's wire
/// server, Alibaba Cloud's and Oracle Cloud's metadata, and AWS's and
/// Google Cloud's IPv6 metadata.
const METADATA_V4: [Ipv4Addr; 3] = [
    Ipv4Addr::new(168, 63, 129, 16),
    Ipv4Addr::new(100, 100, 100, 200),
    Ipv4Addr::new(192, 0, 0, 192),
];
const METADATA_V6: [std::net::Ipv6Addr; 2] = [
    std::net::Ipv6Addr::new(0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254),
    std::net::Ipv6Addr::new(0xfd20, 0xce, 0, 0, 0, 0, 0, 0x254),
];

/// Loopback, link-local (which includes 169.254.169.254) and cloud
/// metadata addresses (the caller adds the device's own): only an
/// IP-literal entry in the device's own config allows them.
pub fn special(ip: IpAddr) -> bool {
    let raw = ip;
    match canonical(ip) {
        IpAddr::V4(v4) => v4.is_loopback() || v4.is_link_local() || METADATA_V4.contains(&v4),
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unicast_link_local()
                || METADATA_V6.contains(&v6)
                || matches!(raw, IpAddr::V6(r) if METADATA_V6.contains(&r))
        }
    }
}

/// A list of entries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Allowlist {
    entries: Vec<Entry>,
    /// Whether the list may allow special addresses (loopback, link-local,
    /// metadata, the device's own) with an IP-literal entry: only the
    /// device's own config. A pushed list never allows them.
    local: bool,
}

impl Allowlist {
    /// # Errors
    /// The first entry that isn't valid, or too many.
    pub fn parse<S: AsRef<str>>(entries: &[S]) -> Result<Self, String> {
        if entries.len() > MAX_ENTRIES {
            return Err(format!("at most {MAX_ENTRIES} entries"));
        }
        Ok(Self {
            entries: entries
                .iter()
                .map(|e| Entry::parse(e.as_ref()))
                .collect::<Result<_, _>>()?,
            local: true,
        })
    }

    /// A list Huxley pushed: like [`Self::parse`], but it never allows a
    /// special address, and naming one with an IP-literal entry is an
    /// error.
    ///
    /// # Errors
    /// The first entry that isn't valid or names a special address.
    pub fn parse_pushed<S: AsRef<str>>(entries: &[S]) -> Result<Self, String> {
        let mut list = Self::parse(entries)?;
        list.local = false;
        for (text, entry) in entries.iter().zip(&list.entries) {
            if let Entry::Net {
                cidr,
                literal: true,
                ..
            } = entry
                && special(cidr.network)
            {
                return Err(format!(
                    "{:?}: only the device's own config can allow loopback, link-local or \
                     metadata addresses",
                    text.as_ref()
                ));
            }
        }
        Ok(list)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn literal(&self, ip: IpAddr, port: u16) -> bool {
        self.entries.iter().any(|e| {
            matches!(e, Entry::Net { cidr, literal: true, .. } if cidr.network == canonical(ip))
                && e.port() == port
        })
    }

    fn net(&self, ip: IpAddr, port: u16) -> bool {
        self.entries
            .iter()
            .any(|e| matches!(e, Entry::Net { cidr, .. } if cidr.contains(ip)) && e.port() == port)
    }

    /// The addresses this list lets a tunnel to `target` connect to.
    /// `resolved` is what the target's name resolved to on the client's
    /// network (for an IP literal, the literal), and `special` says which
    /// addresses only a literal entry may allow (loopback, link-local and
    /// the device's own). `None` when the list doesn't allow the target.
    pub fn permits(
        &self,
        target: &HostPort,
        resolved: &[IpAddr],
        special: impl Fn(IpAddr) -> bool,
    ) -> Option<Vec<IpAddr>> {
        let port = target.port;
        let named = match &target.host {
            Host::Name(name) => self
                .entries
                .iter()
                .any(|e| matches!(e, Entry::Name { name: n, .. } if n == name) && e.port() == port),
            Host::Ip(_) => false,
        };
        let mut allowed = Vec::new();
        for raw in resolved.iter().copied() {
            let ip = canonical(raw);
            let ok = if never(ip) || never(raw) {
                false
            } else if special(raw) || special(ip) {
                self.local && self.literal(ip, port)
            } else {
                named || self.net(ip, port)
            };
            if ok {
                // The address as resolved: an embedded IPv4 is only for
                // checking.
                if !allowed.contains(&raw) {
                    allowed.push(raw);
                }
            } else if !named {
                // An address entry must cover every address a name has:
                // otherwise which one is reached is up to DNS.
                return None;
            }
        }
        (!allowed.is_empty()).then_some(allowed)
    }
}

/// The addresses every list in `lists` lets a tunnel to `target` connect
/// to (what each allows, intersected). `None` when there are no lists, or
/// any of them refuses.
pub fn permitted(
    lists: &[&Allowlist],
    target: &HostPort,
    resolved: &[IpAddr],
    special: impl Fn(IpAddr) -> bool,
) -> Option<Vec<IpAddr>> {
    let mut out: Option<Vec<IpAddr>> = None;
    for list in lists {
        let allowed = list.permits(target, resolved, &special)?;
        out = Some(match out {
            None => allowed,
            Some(prev) => prev.into_iter().filter(|ip| allowed.contains(ip)).collect(),
        });
    }
    out.filter(|v| !v.is_empty())
}

// ---------------------------------------------------------------------------
// The pushed allowlist

/// A client's tunnel allowlist, signed by the org root (`tunnel-allowlist
/// v1`), for the devices of one organization. A newer version replaces an
/// older one on the device; it never goes back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PushedAllowlist {
    /// `tunnel-allowlist`.
    pub kind: String,
    pub v: u32,
    /// The provider whose root signs it.
    pub provider_org_id: Uuid,
    /// The organization whose devices it's for.
    pub org_id: Uuid,
    /// Monotonic per organization.
    pub version: u64,
    pub issued_at: i64,
    /// The entries. `None` lifts the pushed list: the device then follows
    /// its local allowlist alone.
    pub allow: Option<Vec<String>>,
    /// Per device, the organizations below the device's whose steps may
    /// use its tunnels too (by default only the device's own organization's
    /// may).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub shares: std::collections::BTreeMap<Uuid, Vec<Uuid>>,
}

impl PushedAllowlist {
    /// Signs it with the root key (in practice `huxley-root`, offline).
    pub fn sign(&self, keys: &[&huxley_agent_crypto::SigningKey]) -> Result<Signed, String> {
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        Signed::sign(Label::TunnelAllowlist, &bytes, keys).map_err(|e| e.to_string())
    }

    /// Checks the entries, as a device would.
    ///
    /// # Errors
    /// A bad kind, version or entry.
    pub fn check(&self) -> Result<(), String> {
        if self.kind != ALLOWLIST_KIND || self.v != 1 {
            return Err("not a tunnel-allowlist v1".into());
        }
        if self.version == 0 {
            return Err("version must be at least 1".into());
        }
        if let Some(allow) = &self.allow {
            Allowlist::parse_pushed(allow)?;
        }
        if self.shares.len() > MAX_ENTRIES || self.shares.values().any(|o| o.len() > MAX_SHARES) {
            return Err(format!(
                "at most {MAX_ENTRIES} devices with at most {MAX_SHARES} organizations each"
            ));
        }
        Ok(())
    }

    /// Verifies a signed allowlist for a device in `org_id`: signed by the
    /// pinned root, for this organization, newer than `held`.
    ///
    /// # Errors
    /// The first check that fails.
    pub fn verify(
        signed: &Signed,
        pinned_root: &PublicKey,
        org_id: Uuid,
        held: Option<u64>,
    ) -> Result<Self, String> {
        let bytes = signed
            .verify(Label::TunnelAllowlist, &[pinned_root], ROOT_SUITES)
            .map_err(|e| format!("not signed by the pinned root: {e}"))?;
        if bytes.len() > MAX_REQUEST_BYTES {
            return Err("too large".into());
        }
        let list: Self = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        list.check()?;
        if list.org_id != org_id {
            return Err("the allowlist is for another organization".into());
        }
        if let Some(held) = held
            && list.version <= held
        {
            return Err(format!(
                "allowlist version {} isn't newer than {held}",
                list.version
            ));
        }
        Ok(list)
    }
}

#[cfg(test)]
mod tests {
    use huxley_agent_crypto::{SignatureSuite, SigningKey};

    use super::*;
    use crate::policy::{AdHoc, ApprovalRules, Ceilings, DispatchKey, Quorum, Suites};

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn list(entries: &[&str]) -> Allowlist {
        Allowlist::parse(entries).unwrap()
    }

    fn target(s: &str) -> HostPort {
        HostPort::parse(s).unwrap()
    }

    #[test]
    fn targets_and_entries_parse_strictly() {
        assert_eq!(
            target("SQL.Acme.Local.:1433"),
            HostPort {
                host: Host::Name("sql.acme.local".into()),
                port: 1433
            }
        );
        assert_eq!(target("[fd00::5]:5432").to_string(), "[fd00::5]:5432");
        assert_eq!(target("10.1.2.3:6379").host, Host::Ip(ip("10.1.2.3")));
        for bad in [
            "sql",
            "sql:0",
            "sql:70000",
            ":1433",
            "a..b:1",
            "-a:1",
            "fd00::5:5432",
            "a b:1",
            "10.1:5432",
            "sql.acme.local:1433/x",
        ] {
            assert!(HostPort::parse(bad).is_err(), "{bad}");
        }
        for good in [
            "sql.acme.local:1433",
            "10.1.2.3:5432",
            "10.1.2.0/24:6379",
            "[fd00::/64]:5432",
            "[fd00::5]:5432",
            "127.0.0.1:5432",
        ] {
            assert!(Entry::parse(good).is_ok(), "{good}");
        }
        for bad in [
            "10.1.2.0/33:1",
            "0.0.0.0:5432",
            "*:5432",
            "sql.acme.local",
            "sql.acme.local:*",
            "[fd00::/129]:1",
        ] {
            assert!(Entry::parse(bad).is_err(), "{bad}");
        }
        assert!(Allowlist::parse(&vec!["a:1"; MAX_ENTRIES + 1]).is_err());
    }

    #[test]
    fn a_name_entry_matches_only_that_name_and_port() {
        let l = list(&["sql.acme.local:1433"]);
        let lan = [ip("10.1.2.3")];
        assert_eq!(
            l.permits(&target("SQL.ACME.LOCAL:1433"), &lan, special),
            Some(lan.to_vec())
        );
        assert_eq!(
            l.permits(&target("sql.acme.local:1434"), &lan, special),
            None
        );
        assert_eq!(
            l.permits(&target("db.acme.local:1433"), &lan, special),
            None
        );
        // The same address asked for directly isn't the name.
        assert_eq!(l.permits(&target("10.1.2.3:1433"), &lan, special), None);
    }

    #[test]
    fn address_entries_must_cover_every_address_of_a_name() {
        let l = list(&["10.1.2.0/24:6379", "10.9.9.9:6379"]);
        assert!(
            l.permits(&target("10.1.2.77:6379"), &[ip("10.1.2.77")], special)
                .is_some()
        );
        assert!(
            l.permits(&target("10.1.3.1:6379"), &[ip("10.1.3.1")], special)
                .is_none()
        );
        assert!(
            l.permits(&target("10.1.2.77:6380"), &[ip("10.1.2.77")], special)
                .is_none()
        );
        let both = [ip("10.1.2.5"), ip("10.9.9.9")];
        assert_eq!(
            l.permits(&target("cache.acme.local:6379"), &both, special),
            Some(both.to_vec())
        );
        // One address outside: refused, rather than leaving it to DNS.
        assert!(
            l.permits(
                &target("cache.acme.local:6379"),
                &[ip("10.1.2.5"), ip("8.8.8.8")],
                special
            )
            .is_none()
        );
        // IPv4-mapped IPv6 is the IPv4 address.
        assert!(
            l.permits(
                &target("[::ffff:10.1.2.9]:6379"),
                &[ip("::ffff:10.1.2.9")],
                special
            )
            .is_some()
        );
    }

    #[test]
    fn loopback_link_local_and_own_addresses_need_a_literal_entry() {
        // A broad name entry can't reach the device itself or a metadata
        // service, whatever DNS says the name is.
        let l = list(&["sql.acme.local:5432", "0.0.0.0/0:5432", "[::/0]:5432"]);
        let own = ip("10.1.2.50");
        let is_special = |a: IpAddr| special(a) || a == own;
        for bad in [
            "127.0.0.1",
            "169.254.169.254",
            "::1",
            "fe80::1",
            "10.1.2.50",
        ] {
            let a = [ip(bad)];
            assert!(
                l.permits(&target("sql.acme.local:5432"), &a, is_special)
                    .is_none(),
                "{bad} via a name"
            );
            assert!(
                l.permits(
                    &HostPort {
                        host: Host::Ip(a[0]),
                        port: 5432
                    },
                    &a,
                    is_special
                )
                .is_none(),
                "{bad} as a literal"
            );
        }
        // A name with one LAN and one loopback address keeps the LAN one.
        assert_eq!(
            l.permits(
                &target("sql.acme.local:5432"),
                &[ip("127.0.0.1"), ip("10.1.2.3")],
                is_special
            ),
            Some(vec![ip("10.1.2.3")])
        );
        // Named as a literal: allowed.
        let local = list(&["127.0.0.1:5432"]);
        assert!(
            local
                .permits(&target("127.0.0.1:5432"), &[ip("127.0.0.1")], is_special)
                .is_some()
        );
        // Never: unspecified, multicast, broadcast.
        let wide = list(&["0.0.0.0/0:5432"]);
        for bad in ["0.0.0.0", "224.0.0.1", "255.255.255.255"] {
            assert!(
                wide.permits(&target("x.lan:5432"), &[ip(bad)], is_special)
                    .is_none()
            );
        }
    }

    #[test]
    fn several_lists_allow_only_what_each_allows() {
        let local = list(&["10.1.0.0/16:5432", "sql.acme.local:1433"]);
        let pushed = list(&["10.1.2.0/24:5432"]);
        let lan = [ip("10.1.2.3")];
        assert!(permitted(&[&local, &pushed], &target("10.1.2.3:5432"), &lan, special).is_some());
        // Allowed locally, but not by the pushed list.
        assert!(
            permitted(
                &[&local, &pushed],
                &target("10.1.9.9:5432"),
                &[ip("10.1.9.9")],
                special
            )
            .is_none()
        );
        assert!(
            permitted(
                &[&local, &pushed],
                &target("sql.acme.local:1433"),
                &lan,
                special
            )
            .is_none()
        );
        // Pushed allows what local doesn't: still refused.
        let pushed_wide = list(&["0.0.0.0/0:22"]);
        assert!(
            permitted(
                &[&local, &pushed_wide],
                &target("10.1.2.3:22"),
                &lan,
                special
            )
            .is_none()
        );
        // No lists: nothing.
        assert!(permitted(&[], &target("10.1.2.3:5432"), &lan, special).is_none());
    }

    fn policy(dispatch: &SigningKey, root: &SigningKey) -> Policy {
        Policy {
            version: 1,
            org_id: Uuid::nil(),
            root: root.public(),
            next_root: None,
            issued_at: 0,
            suites: Suites::default(),
            dispatch_keys: vec![DispatchKey {
                key: dispatch.public(),
                not_after: 2_000_000_000,
            }],
            approvers: Vec::new(),
            approvals: ApprovalRules {
                require_post_quantum: true,
                origins: Vec::new(),
                rp_id: "x".into(),
                quorum: Quorum::default(),
                cli_only_scripts: Vec::new(),
                cli_only_adhoc: false,
                client_quorum: std::collections::BTreeMap::new(),
                client_rp: None,
            },
            revoked_approvals: Vec::new(),
            ceilings: Ceilings::default(),
            adhoc: AdHoc::default(),
            discovery: crate::policy::Discovery::default(),
        }
    }

    fn request(device: Uuid, org: Uuid, now: i64) -> TunnelRequest {
        TunnelRequest {
            v: 1,
            tunnel_id: Uuid::now_v7(),
            nonce: "n".repeat(22),
            org_id: org,
            device_id: device,
            for_org_id: org,
            run_id: None,
            step_id: Some("query".into()),
            connection_id: Uuid::now_v7(),
            target: "sql.acme.local:1433".into(),
            not_before: now,
            expires_at: now + 60,
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)] // every refusal in turn
    fn a_request_opens_once_for_its_device_within_its_minute() {
        let dispatch = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        let root = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
        let p = policy(&dispatch, &root);
        let (device, org) = (Uuid::now_v7(), Uuid::now_v7());
        let now = 1_800_000_000;
        let good = request(device, org, now).sign(&dispatch).unwrap();
        let ok = verify_request(&good, &p, device, org, now + 5, |_| false).unwrap();
        assert_eq!(ok.target, "sql.acme.local:1433");
        // Replayed.
        assert_eq!(
            verify_request(&good, &p, device, org, now + 5, |n| n == ok.nonce),
            Err(Refused::Replay)
        );
        // Another device, another organization.
        assert_eq!(
            verify_request(&good, &p, Uuid::now_v7(), org, now, |_| false),
            Err(Refused::WrongDevice)
        );
        assert_eq!(
            verify_request(&good, &p, device, Uuid::now_v7(), now, |_| false),
            Err(Refused::WrongDevice)
        );
        // Expired, or not yet valid.
        assert_eq!(
            verify_request(&good, &p, device, org, now + 60, |_| false),
            Err(Refused::NotNow)
        );
        assert_eq!(
            verify_request(&good, &p, device, org, now - SKEW_SECS - 1, |_| false),
            Err(Refused::NotNow)
        );
        // Valid for more than a minute.
        let mut long = request(device, org, now);
        long.expires_at = now + 61;
        assert_eq!(
            verify_request(&long.sign(&dispatch).unwrap(), &p, device, org, now, |_| {
                false
            }),
            Err(Refused::NotNow)
        );
        // Signed by a key the policy doesn't list, or relabelled.
        let other = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        assert_eq!(
            verify_request(
                &request(device, org, now).sign(&other).unwrap(),
                &p,
                device,
                org,
                now,
                |_| false
            ),
            Err(Refused::Unsigned)
        );
        let as_envelope = Signed::sign(
            Label::Envelope,
            &serde_json::to_vec(&request(device, org, now)).unwrap(),
            &[&dispatch],
        )
        .unwrap();
        assert_eq!(
            verify_request(&as_envelope, &p, device, org, now, |_| false),
            Err(Refused::Unsigned)
        );
        // Tampered target.
        let mut tampered = good.clone();
        let mut r = request(device, org, now);
        r.target = "10.0.0.1:22".into();
        tampered.payload = Signed::unsigned(Label::Tunnel, &serde_json::to_vec(&r).unwrap())
            .unwrap()
            .payload;
        assert_eq!(
            verify_request(&tampered, &p, device, org, now, |_| false),
            Err(Refused::Unsigned)
        );
        // A bad target or nonce.
        let mut bad = request(device, org, now);
        bad.target = "nohost".into();
        assert!(matches!(
            verify_request(&bad.sign(&dispatch).unwrap(), &p, device, org, now, |_| {
                false
            }),
            Err(Refused::Malformed(_))
        ));
        let mut short = request(device, org, now);
        short.nonce = "x".into();
        assert!(matches!(
            verify_request(
                &short.sign(&dispatch).unwrap(),
                &p,
                device,
                org,
                now,
                |_| false
            ),
            Err(Refused::Malformed(_))
        ));
        // An expired dispatch key no longer counts.
        let mut lapsed = p.clone();
        lapsed.dispatch_keys[0].not_after = now - 1;
        assert_eq!(
            verify_request(&good, &lapsed, device, org, now, |_| false),
            Err(Refused::Unsigned)
        );
    }

    #[test]
    fn pushed_allowlists_come_only_from_the_root_for_this_org_and_forwards() {
        let root = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
        let org = Uuid::now_v7();
        let make = |version: u64, org_id: Uuid, allow: Option<Vec<String>>| PushedAllowlist {
            kind: ALLOWLIST_KIND.into(),
            v: 1,
            provider_org_id: Uuid::nil(),
            org_id,
            version,
            issued_at: 0,
            allow,
            shares: std::collections::BTreeMap::new(),
        };
        let entries = Some(vec!["10.1.2.0/24:5432".to_owned()]);
        let signed = make(2, org, entries.clone()).sign(&[&root]).unwrap();
        let ok = PushedAllowlist::verify(&signed, &root.public(), org, None).unwrap();
        assert_eq!(ok.allow, entries);
        assert!(PushedAllowlist::verify(&signed, &root.public(), org, Some(2)).is_err());
        assert!(PushedAllowlist::verify(&signed, &root.public(), org, Some(1)).is_ok());
        assert!(PushedAllowlist::verify(&signed, &root.public(), Uuid::now_v7(), None).is_err());
        let other = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
        assert!(PushedAllowlist::verify(&signed, &other.public(), org, None).is_err());
        // A dispatch key can't push one: only the root.
        let dispatch = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        let by_dispatch = make(3, org, entries).sign(&[&dispatch]).unwrap();
        assert!(PushedAllowlist::verify(&by_dispatch, &dispatch.public(), org, None).is_err());
        let bad = make(4, org, Some(vec!["nope".into()]))
            .sign(&[&root])
            .unwrap();
        assert!(PushedAllowlist::verify(&bad, &root.public(), org, None).is_err());
    }

    #[test]
    fn embedded_ipv4_and_metadata_addresses_get_no_way_round() {
        // NAT64 and 6to4 forms of 10.1.2.3 are checked as 10.1.2.3, and
        // dialled as resolved.
        let l = list(&["10.1.2.0/24:5432"]);
        let nat64 = ip("64:ff9b::a01:203");
        let six_to_four = ip("2002:a01:203::1");
        assert_eq!(canonical(nat64), ip("10.1.2.3"));
        assert_eq!(canonical(six_to_four), ip("10.1.2.3"));
        assert_eq!(
            l.permits(&target("db.lan:5432"), &[nat64], special),
            Some(vec![nat64])
        );
        // And NAT64 of loopback or metadata is special.
        for bad in [
            "64:ff9b::7f00:1",
            "2002:a9fe:a9fe::",
            "168.63.129.16",
            "100.100.100.200",
            "fd00:ec2::254",
            "169.254.169.254",
        ] {
            assert!(special(ip(bad)), "{bad}");
            let wide = list(&["0.0.0.0/0:80", "[::/0]:80"]);
            assert!(
                wide.permits(&target("x.lan:80"), &[ip(bad)], special)
                    .is_none(),
                "{bad}"
            );
        }
    }

    #[test]
    fn only_the_local_list_names_special_addresses() {
        assert!(Allowlist::parse_pushed(&["127.0.0.1:5432"]).is_err());
        assert!(Allowlist::parse_pushed(&["[fd00:ec2::254]:80"]).is_err());
        assert!(Allowlist::parse_pushed(&["168.63.129.16:80"]).is_err());
        let local = list(&["127.0.0.1:5432"]);
        let pushed = Allowlist::parse_pushed(&["0.0.0.0/0:5432"]).unwrap();
        let lo = [ip("127.0.0.1")];
        assert!(
            local
                .permits(&target("127.0.0.1:5432"), &lo, special)
                .is_some()
        );
        assert!(
            pushed
                .permits(&target("127.0.0.1:5432"), &lo, special)
                .is_none()
        );
        assert!(permitted(&[&local, &pushed], &target("127.0.0.1:5432"), &lo, special).is_none());
        let draft = PushedAllowlist {
            kind: ALLOWLIST_KIND.into(),
            v: 1,
            provider_org_id: Uuid::nil(),
            org_id: Uuid::nil(),
            version: 1,
            issued_at: 0,
            allow: Some(vec!["127.0.0.1:5432".into()]),
            shares: std::collections::BTreeMap::new(),
        };
        assert!(draft.check().is_err());
    }
}
