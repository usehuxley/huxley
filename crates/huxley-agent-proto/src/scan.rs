//! Network discovery jobs (ADR-158 §3–§4): what Huxley asks a collector to
//! scan, and the rules that bound it on the device.
//!
//! A scan runs only when three things agree, and the device checks the
//! first two itself:
//!
//! - **The job**, a `discovery v1` object signed by a dispatch key the
//!   policy lists: this device, this organization, once, within an hour
//!   ([`verify_job`]). The policy's `discovery` switch must be on for the
//!   device's organization.
//! - **The device's own config** (`[discovery]` in agent.toml,
//!   [`LocalRules`]): the job's ranges are cut down to what it allows,
//!   minus what it excludes ([`plan`]). Whatever is left out is reported
//!   as refused, never probed. Huxley can't widen it.
//! - **The server's opt-in** for the client (off by default), which the
//!   server checks before it signs anything.
//!
//! Some addresses are never probed whatever the config says: loopback,
//! multicast, broadcast, unspecified, a subnet's network and broadcast
//! addresses, the device's own addresses, and public addresses unless
//! `allow_public` is set. IPv6 is never swept wider than a /112.
//!
//! Everything here is pure: the caller supplies the clock and the
//! device's own addresses.

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use huxley_agent_crypto::{Label, PublicKey, Signed};
use ipnet::{IpNet, Ipv4Net, Ipv6Net};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::policy::Policy;

/// The longest a job may be valid for.
pub const MAX_VALIDITY_SECS: i64 = 3600;
/// Clock skew tolerated on `notBefore` (a device's clock may lag).
pub const SKEW_SECS: i64 = 30;
/// The largest job accepted, as JSON.
pub const MAX_JOB_BYTES: usize = 64 * 1024;
/// Ranges (and exclusions) in one job, and entries in a local list.
pub const MAX_RANGES: usize = 64;
/// TCP ports one job may probe.
pub const MAX_TCP_PORTS: usize = 64;
/// The fastest any job may go, in probes a second.
pub const MAX_RATE_PPS: u32 = 1000;
/// The longest any job may run.
pub const MAX_DURATION_SECS: u32 = 86_400;
/// The most addresses one job may cover (a local `max_hosts` may be lower).
pub const MAX_ADDRESSES: u32 = 65_536;
/// The widest network an `allow` entry may be: /16 for IPv4, and /112 for
/// IPv6 (never a /64 sweep).
pub const MIN_PREFIX_V4: u8 = 16;
pub const MIN_PREFIX_V6: u8 = 112;
/// The most results chunks one scan may send (`seq` 0 to this).
pub const MAX_CHUNK_SEQ: u32 = 255;
/// SNMP credentials one job may carry (slice D5).
pub const MAX_SNMP: usize = 4;

/// Ports a job probes when it names none: remote access, the web, file
/// sharing, printing, cameras and NAS admin pages.
pub const DEFAULT_TCP_PORTS: &[u16] = &[
    22, 23, 80, 443, 445, 515, 554, 631, 3389, 5000, 5001, 8080, 8443, 9100,
];

/// The `kind` every job carries.
pub const KIND: &str = "discovery";

/// Dispatch suites this build verifies (as for task envelopes).
const DISPATCH_SUITES: &[huxley_agent_crypto::SignatureSuite] =
    &[huxley_agent_crypto::SignatureSuite::Ed25519MlDsa87];

/// A way of finding hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    /// The device's ARP and NDP neighbour tables.
    Neighbours,
    /// One UDP datagram to port 9 of each address on attached subnets,
    /// then the neighbour tables again.
    Nudge,
    /// ICMP echo over unprivileged datagram sockets.
    Icmp,
    /// A TCP connect to each port, closed at once.
    Tcp,
    Snmp,
    Mdns,
    Ssdp,
    Netbios,
}

impl Method {
    pub const ALL: [Self; 8] = [
        Self::Neighbours,
        Self::Nudge,
        Self::Icmp,
        Self::Tcp,
        Self::Snmp,
        Self::Mdns,
        Self::Ssdp,
        Self::Netbios,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Neighbours => "neighbours",
            Self::Nudge => "nudge",
            Self::Icmp => "icmp",
            Self::Tcp => "tcp",
            Self::Snmp => "snmp",
            Self::Mdns => "mdns",
            Self::Ssdp => "ssdp",
            Self::Netbios => "netbios",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.as_str() == text)
    }
}

impl std::fmt::Display for Method {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One SNMP credential the job carries, by slot in its sealed secrets
/// (slice D5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SnmpSlot {
    pub slot: String,
    /// `v2c` or `v3`.
    pub version: String,
}

/// What the dispatch key signs to start one scan (`discovery v1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DiscoveryJob {
    pub v: u32,
    /// Always [`KIND`].
    pub kind: String,
    pub scan_id: Uuid,
    /// Single use: the device keeps it until `expires_at`.
    pub nonce: String,
    /// The device's organization.
    pub org_id: Uuid,
    pub device_id: Uuid,
    /// The discovery profile the scan is for, if any.
    #[serde(default)]
    pub profile_id: Option<Uuid>,
    /// Networks to scan (CIDR, or one address).
    pub ranges: Vec<String>,
    /// Networks inside them to leave alone.
    #[serde(default)]
    pub exclude: Vec<String>,
    pub methods: Vec<Method>,
    /// For `tcp`; none means [`DEFAULT_TCP_PORTS`].
    #[serde(default)]
    pub tcp_ports: Vec<u16>,
    /// A `HEAD /` on open web ports, for the `Server` header and the page
    /// title.
    #[serde(default)]
    pub http_head: bool,
    /// Probes a second, all methods together (the device's own limit may
    /// be lower).
    pub rate_pps: u32,
    pub max_duration_secs: u32,
    /// SNMP credentials, by slot (slice D5).
    #[serde(default)]
    pub snmp: Vec<SnmpSlot>,
    /// base64url SHA-384 of the sealed secrets that go with the job.
    #[serde(default)]
    pub secrets_sha384: Option<String>,
    pub not_before: i64,
    pub expires_at: i64,
}

impl DiscoveryJob {
    /// Signs the job with a dispatch key (the server does this).
    pub fn sign(&self, key: &huxley_agent_crypto::SigningKey) -> Result<Signed, Refused> {
        let bytes = serde_json::to_vec(self).map_err(|e| Refused::Malformed(e.to_string()))?;
        Signed::sign(Label::Discovery, &bytes, &[key])
            .map_err(|e| Refused::Malformed(e.to_string()))
    }

    /// The TCP ports to probe.
    pub fn ports(&self) -> &[u16] {
        if self.tcp_ports.is_empty() {
            DEFAULT_TCP_PORTS
        } else {
            &self.tcp_ports
        }
    }

    /// Checks the job's shape: sizes, ranges, methods and limits.
    ///
    /// # Errors
    /// What's wrong with it.
    pub fn check(&self) -> Result<(), String> {
        if self.v != 1 {
            return Err(format!("version {}", self.v));
        }
        if self.kind != KIND {
            return Err(format!("kind {:?}", self.kind));
        }
        if self.nonce.len() < 16
            || self.nonce.len() > 128
            || !self.nonce.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err("nonce".into());
        }
        if self.ranges.is_empty() {
            return Err("no ranges".into());
        }
        if self.ranges.len() > MAX_RANGES || self.exclude.len() > MAX_RANGES {
            return Err(format!("more than {MAX_RANGES} ranges"));
        }
        for r in self.ranges.iter().chain(&self.exclude) {
            parse_net(r)?;
        }
        if self.methods.is_empty() {
            return Err("no methods".into());
        }
        if self.methods.iter().collect::<BTreeSet<_>>().len() != self.methods.len() {
            return Err("a method is named twice".into());
        }
        if self.tcp_ports.len() > MAX_TCP_PORTS || self.tcp_ports.contains(&0) {
            return Err(format!("tcpPorts: 1 to {MAX_TCP_PORTS} ports, none 0"));
        }
        if !(1..=MAX_RATE_PPS).contains(&self.rate_pps) {
            return Err(format!("ratePps must be 1 to {MAX_RATE_PPS}"));
        }
        if !(10..=MAX_DURATION_SECS).contains(&self.max_duration_secs) {
            return Err(format!("maxDurationSecs must be 10 to {MAX_DURATION_SECS}"));
        }
        if self.snmp.len() > MAX_SNMP
            || self.snmp.iter().any(|s| {
                s.slot.is_empty()
                    || s.slot.len() > 64
                    || !s
                        .slot
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    || !matches!(s.version.as_str(), "v2c" | "v3")
            })
        {
            return Err("snmp".into());
        }
        if self
            .secrets_sha384
            .as_deref()
            .is_some_and(|s| s.len() > 128 || !s.bytes().all(|b| b.is_ascii_graphic()))
        {
            return Err("secretsSha384".into());
        }
        Ok(())
    }
}

/// Why a job was refused before anything was probed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("the discovery job is malformed: {0}")]
    Malformed(String),
    #[error("no dispatch key in the policy signed the discovery job")]
    Unsigned,
    #[error("the discovery job is for another device or organization")]
    WrongDevice,
    #[error("the discovery job isn't valid now")]
    NotNow,
    #[error("the discovery job was already used (replay)")]
    Replay,
    #[error("the signed policy doesn't turn network discovery on")]
    PolicyOff,
    #[error("the signed policy turns network discovery off for this client")]
    ClientOff,
}

/// Checks a signed job's signature (by one of `keys`), shape and validity
/// at `now`. The device's own check ([`verify_job`]) builds on this.
///
/// # Errors
/// The first check that fails.
pub fn check_signed(
    signed: &Signed,
    keys: &[&PublicKey],
    now: i64,
) -> Result<DiscoveryJob, Refused> {
    let bytes = keys
        .iter()
        .find_map(|k| signed.verify(Label::Discovery, &[k], DISPATCH_SUITES).ok())
        .ok_or(Refused::Unsigned)?;
    if bytes.len() > MAX_JOB_BYTES {
        return Err(Refused::Malformed("too large".into()));
    }
    let job: DiscoveryJob =
        serde_json::from_slice(&bytes).map_err(|e| Refused::Malformed(e.to_string()))?;
    job.check().map_err(Refused::Malformed)?;
    if job.expires_at <= job.not_before
        || job.expires_at - job.not_before > MAX_VALIDITY_SECS
        || now + SKEW_SECS < job.not_before
        || now >= job.expires_at
    {
        return Err(Refused::NotNow);
    }
    Ok(job)
}

/// The device's check of a job: signed by a live dispatch key in
/// `policy`, for this device and its organization, valid now, not seen
/// before (`seen(nonce)`; the caller keeps the nonce until the job
/// expires), and allowed by the policy's `discovery` section.
///
/// # Errors
/// The first check that fails.
pub fn verify_job(
    signed: &Signed,
    policy: &Policy,
    device_id: Uuid,
    org_id: Uuid,
    now: i64,
    seen: impl Fn(&str) -> bool,
) -> Result<DiscoveryJob, Refused> {
    let keys = policy.dispatch_keys_at(now);
    let job = check_signed(signed, &keys, now)?;
    if job.device_id != device_id || job.org_id != org_id {
        return Err(Refused::WrongDevice);
    }
    if seen(&job.nonce) {
        return Err(Refused::Replay);
    }
    if !policy.discovery.enabled {
        return Err(Refused::PolicyOff);
    }
    if !policy.discovery.allows(org_id) {
        return Err(Refused::ClientOff);
    }
    Ok(job)
}

// ---------------------------------------------------------------------------
// Ranges

/// A network in text: CIDR, or one address (a /32 or /128). Host bits are
/// cleared.
///
/// # Errors
/// Text that isn't one.
pub fn parse_net(text: &str) -> Result<IpNet, String> {
    let text = text.trim();
    let net = if text.contains('/') {
        text.parse::<IpNet>()
            .map_err(|_| format!("{text:?} isn't a network like 192.168.1.0/24"))?
    } else {
        IpNet::from(
            text.parse::<IpAddr>()
                .map_err(|_| format!("{text:?} isn't a network like 192.168.1.0/24"))?,
        )
    };
    if let IpNet::V6(v6) = net
        && v6.network().to_ipv4_mapped().is_some()
    {
        return Err(format!(
            "{text:?} is an IPv4-mapped IPv6 network: write the IPv4 one"
        ));
    }
    Ok(net.trunc())
}

const fn v4(octets: [u8; 4], prefix: u8) -> Ipv4Net {
    match Ipv4Net::new(Ipv4Addr::from_octets(octets), prefix) {
        Ok(net) => net,
        Err(_) => panic!("bad constant network"),
    }
}

const fn v6(segments: [u16; 8], prefix: u8) -> Ipv6Net {
    match Ipv6Net::new(Ipv6Addr::from_segments(segments), prefix) {
        Ok(net) => net,
        Err(_) => panic!("bad constant network"),
    }
}

/// Private (RFC 1918), CGNAT (RFC 6598), link-local, and IPv6 unique local
/// and link-local: what a scan may cover without `allow_public`.
const NON_PUBLIC_V4: [Ipv4Net; 5] = [
    v4([10, 0, 0, 0], 8),
    v4([172, 16, 0, 0], 12),
    v4([192, 168, 0, 0], 16),
    v4([100, 64, 0, 0], 10),
    v4([169, 254, 0, 0], 16),
];
const NON_PUBLIC_V6: [Ipv6Net; 2] = [
    v6([0xfc00, 0, 0, 0, 0, 0, 0, 0], 7),
    v6([0xfe80, 0, 0, 0, 0, 0, 0, 0], 10),
];

/// Whether `net` is wholly private, CGNAT, link-local or unique local.
pub fn is_non_public(net: &IpNet) -> bool {
    match net {
        IpNet::V4(n) => NON_PUBLIC_V4.iter().any(|p| p.contains(n)),
        IpNet::V6(n) => NON_PUBLIC_V6.iter().any(|p| p.contains(n)),
    }
}

/// Addresses no scan ever probes: unspecified, loopback, multicast, the
/// limited broadcast, reserved IPv4 (240/4) and `0.0.0.0/8`, and IPv6 that
/// embeds IPv4.
pub fn never(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            a.octets()[0] == 0 || a.is_loopback() || a.is_multicast() || a.octets()[0] >= 240
        }
        IpAddr::V6(a) => {
            a.is_unspecified()
                || a.is_loopback()
                || a.is_multicast()
                || a.to_ipv4_mapped().is_some()
                || a.segments()[..6] == [0x64, 0xff9b, 0, 0, 0, 0]
        }
    }
}

/// `[discovery]` in the device's config, as the core checks it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalRules {
    pub allow: Vec<IpNet>,
    pub exclude: Vec<IpNet>,
    pub allow_public: bool,
    /// Addresses in one job, after allow and exclude.
    pub max_hosts: u32,
}

impl LocalRules {
    /// # Errors
    /// An entry that isn't a network, an `allow` entry wider than /16
    /// (/112 for IPv6) or covering addresses never probed, or a public one
    /// without `allow_public`.
    pub fn parse<S: AsRef<str>>(
        allow: &[S],
        exclude: &[S],
        allow_public: bool,
        max_hosts: u32,
    ) -> Result<Self, String> {
        if allow.is_empty() {
            return Err("allow lists no networks".into());
        }
        if allow.len() > MAX_RANGES || exclude.len() > MAX_RANGES {
            return Err(format!("at most {MAX_RANGES} entries in allow and exclude"));
        }
        if !(1..=MAX_ADDRESSES).contains(&max_hosts) {
            return Err(format!("max_hosts must be 1 to {MAX_ADDRESSES}"));
        }
        let mut nets = Vec::new();
        for entry in allow {
            let text = entry.as_ref().trim();
            if !text.contains('/') {
                return Err(format!(
                    "allow: {text:?} must be a network in CIDR form, like 192.168.1.0/24"
                ));
            }
            let net = parse_net(text).map_err(|e| format!("allow: {e}"))?;
            let min = if net.addr().is_ipv4() {
                MIN_PREFIX_V4
            } else {
                MIN_PREFIX_V6
            };
            if net.prefix_len() < min {
                return Err(format!(
                    "allow: {text:?} is wider than /{min}: list the subnets to scan"
                ));
            }
            if never(net.network()) || never(net.broadcast()) {
                return Err(format!("allow: {text:?} can never be scanned"));
            }
            if !allow_public && !is_non_public(&net) {
                return Err(format!(
                    "allow: {text:?} isn't a private network (set allow_public = true to scan public addresses)"
                ));
            }
            nets.push(net);
        }
        let exclude = exclude
            .iter()
            .map(|e| parse_net(e.as_ref()).map_err(|e| format!("exclude: {e}")))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            allow: IpNet::aggregate(&nets),
            exclude: IpNet::aggregate(&exclude),
            allow_public,
            max_hosts,
        })
    }
}

/// What a job may scan on this device.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// The job's ranges cut down to the local `allow` list, minus both
    /// exclude lists.
    pub nets: Vec<IpNet>,
    /// Parts of the job's ranges the local config doesn't allow.
    pub refused: Vec<String>,
    /// Addresses in `nets`, before the per-address rules.
    pub addresses: u64,
    pub allow_public: bool,
}

fn overlaps(a: &IpNet, b: &IpNet) -> bool {
    a.contains(b) || b.contains(a)
}

/// `a` minus `b`, as networks.
fn subtract(a: IpNet, b: &IpNet) -> Vec<IpNet> {
    if !overlaps(&a, b) {
        return vec![a];
    }
    if b.contains(&a) {
        return Vec::new();
    }
    // `b` is inside `a`: halve `a` until the halves either miss `b` or
    // are inside it.
    let Ok(halves) = a.subnets(a.prefix_len() + 1) else {
        return Vec::new();
    };
    halves.flat_map(|h| subtract(h, b)).collect()
}

fn subtract_all(nets: Vec<IpNet>, minus: &[IpNet]) -> Vec<IpNet> {
    let mut out = nets;
    for m in minus {
        out = out.into_iter().flat_map(|n| subtract(n, m)).collect();
    }
    IpNet::aggregate(&out)
}

fn size(net: &IpNet) -> u64 {
    let host_bits = u32::from(net.max_prefix_len() - net.prefix_len());
    1u64.checked_shl(host_bits).unwrap_or(u64::MAX)
}

/// Cuts a job's ranges down to what `local` allows.
///
/// # Errors
/// The job's ranges aren't networks, or what's left covers more than
/// `max_hosts` addresses.
pub fn plan(job: &DiscoveryJob, local: &LocalRules) -> Result<Plan, String> {
    let mut allowed = Vec::new();
    let mut refused = Vec::new();
    for r in &job.ranges {
        let r = parse_net(r)?;
        let pieces: Vec<IpNet> = local
            .allow
            .iter()
            .filter_map(|a| {
                if a.contains(&r) {
                    Some(r)
                } else if r.contains(a) {
                    Some(*a)
                } else {
                    None
                }
            })
            .collect();
        let pieces = IpNet::aggregate(&pieces);
        refused.extend(subtract_all(vec![r], &pieces));
        allowed.extend(pieces);
    }
    let mut minus = local.exclude.clone();
    for e in &job.exclude {
        minus.push(parse_net(e)?);
    }
    let nets = subtract_all(IpNet::aggregate(&allowed), &minus);
    let addresses = nets.iter().map(size).fold(0u64, u64::saturating_add);
    if addresses > u64::from(local.max_hosts) {
        return Err(format!(
            "the job covers {addresses} addresses this device allows, more than its max_hosts ({})",
            local.max_hosts
        ));
    }
    Ok(Plan {
        nets,
        refused: IpNet::aggregate(&refused)
            .iter()
            .map(ToString::to_string)
            .collect(),
        addresses,
        allow_public: local.allow_public,
    })
}

impl Plan {
    /// Whether `ip` may be probed: in the plan, and not an address that's
    /// never probed (see [`never`]), one of the device's own, a network or
    /// broadcast address of a subnet it's attached to, or public without
    /// `allow_public`.
    pub fn permits(&self, ip: IpAddr, own: &[IpAddr], attached: &[IpNet]) -> bool {
        if never(ip) || own.contains(&ip) {
            return false;
        }
        if !self.allow_public && !is_non_public(&IpNet::from(ip)) {
            return false;
        }
        if attached.iter().any(|n| {
            matches!(n, IpNet::V4(v) if v.prefix_len() <= 30)
                && (n.network() == ip || n.broadcast() == ip)
        }) {
            return false;
        }
        self.nets.iter().any(|n| n.contains(&ip))
    }

    /// Every address to probe, in order (see [`Self::permits`]).
    pub fn targets(&self, own: &[IpAddr], attached: &[IpNet]) -> Vec<IpAddr> {
        self.nets
            .iter()
            .flat_map(IpNet::hosts)
            .filter(|ip| self.permits(*ip, own, attached))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use huxley_agent_crypto::{SignatureSuite, SigningKey};

    use super::*;
    use crate::policy::{AdHoc, ApprovalRules, Ceilings, Discovery, DispatchKey, Quorum, Suites};

    fn rules(allow: &[&str], exclude: &[&str]) -> LocalRules {
        LocalRules::parse(allow, exclude, false, 4096).unwrap()
    }

    fn job(ranges: &[&str], exclude: &[&str]) -> DiscoveryJob {
        DiscoveryJob {
            v: 1,
            kind: KIND.into(),
            scan_id: Uuid::now_v7(),
            nonce: "n".repeat(22),
            org_id: Uuid::nil(),
            device_id: Uuid::nil(),
            profile_id: None,
            ranges: ranges.iter().map(|s| (*s).to_owned()).collect(),
            exclude: exclude.iter().map(|s| (*s).to_owned()).collect(),
            methods: vec![Method::Neighbours, Method::Tcp],
            tcp_ports: vec![],
            http_head: false,
            rate_pps: 25,
            max_duration_secs: 900,
            snmp: vec![],
            secrets_sha384: None,
            not_before: 1000,
            expires_at: 1600,
        }
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn local_rules_refuse_wide_public_and_odd_entries() {
        assert!(LocalRules::parse(&["192.168.10.0/24"], &[], false, 4096).is_ok());
        assert!(LocalRules::parse::<&str>(&[], &[], false, 4096).is_err());
        let wide = LocalRules::parse(&["10.0.0.0/8"], &[], false, 4096).unwrap_err();
        assert!(wide.contains("wider than /16"), "{wide}");
        assert!(LocalRules::parse(&["10.0.0.0/16"], &[], false, 4096).is_ok());
        let public = LocalRules::parse(&["8.8.8.0/24"], &[], false, 4096).unwrap_err();
        assert!(public.contains("allow_public"), "{public}");
        assert!(LocalRules::parse(&["8.8.8.0/24"], &[], true, 4096).is_ok());
        // A network straddling private and public space is public.
        assert!(LocalRules::parse(&["172.15.0.0/16"], &[], false, 4096).is_err());
        // One address must be written as CIDR in allow.
        assert!(LocalRules::parse(&["192.168.1.5"], &[], false, 4096).is_err());
        assert!(LocalRules::parse(&["192.168.1.5/32"], &[], false, 4096).is_ok());
        assert!(LocalRules::parse(&["127.0.0.0/16"], &[], true, 4096).is_err());
        assert!(LocalRules::parse(&["224.0.0.0/24"], &[], true, 4096).is_err());
        assert!(LocalRules::parse(&["fd00::/64"], &[], false, 4096).is_err());
        assert!(LocalRules::parse(&["fd00::/112"], &[], false, 4096).is_ok());
        assert!(LocalRules::parse(&["::ffff:10.0.0.0/120"], &[], false, 4096).is_err());
        assert!(LocalRules::parse(&["192.168.1.0/24"], &["nonsense"], false, 4096).is_err());
        assert!(LocalRules::parse(&["192.168.1.0/24"], &[], false, 0).is_err());
    }

    #[test]
    fn ranges_are_cut_to_the_allow_list_and_the_rest_refused() {
        let local = rules(&["192.168.10.0/24", "10.20.0.0/16"], &["10.20.99.0/24"]);
        // Wholly allowed.
        let p = plan(&job(&["192.168.10.0/24"], &[]), &local).unwrap();
        assert_eq!(p.nets, vec!["192.168.10.0/24".parse::<IpNet>().unwrap()]);
        assert_eq!(p.refused, Vec::<String>::new());
        assert_eq!(p.addresses, 256);
        // Wider than allowed: only the allowed part, the rest refused.
        let p = plan(&job(&["192.168.10.0/23"], &[]), &local).unwrap();
        assert_eq!(p.nets, vec!["192.168.10.0/24".parse::<IpNet>().unwrap()]);
        assert_eq!(p.refused, vec!["192.168.11.0/24"]);
        // Not allowed at all.
        let p = plan(&job(&["172.16.0.0/24", "192.168.10.128/25"], &[]), &local).unwrap();
        assert_eq!(p.refused, vec!["172.16.0.0/24"]);
        assert_eq!(p.addresses, 128);
        // The local exclusions and the job's own come out (not refused).
        let p = plan(&job(&["10.20.98.0/23"], &["10.20.98.0/25"]), &local).unwrap();
        assert_eq!(p.nets, vec!["10.20.98.128/25".parse::<IpNet>().unwrap()]);
        assert_eq!(p.refused, Vec::<String>::new());
        // More than max_hosts after cutting: refused outright.
        let big = plan(&job(&["10.20.0.0/16"], &[]), &local).unwrap_err();
        assert!(big.contains("max_hosts"), "{big}");
    }

    #[test]
    fn some_addresses_are_never_probed() {
        let local = rules(&["192.168.10.0/24", "fd00::/120"], &[]);
        let p = plan(&job(&["192.168.10.0/24", "fd00::/120"], &[]), &local).unwrap();
        let own = [ip("192.168.10.5")];
        let attached = ["192.168.10.0/24".parse::<IpNet>().unwrap()];
        let targets = p.targets(&own, &attached);
        assert!(!targets.contains(&ip("192.168.10.0")), "network address");
        assert!(
            !targets.contains(&ip("192.168.10.255")),
            "broadcast address"
        );
        assert!(!targets.contains(&ip("192.168.10.5")), "own address");
        assert!(targets.contains(&ip("192.168.10.1")));
        assert!(targets.contains(&ip("fd00::1")));
        assert_eq!(targets.len(), 253 + 256);
        assert!(!p.permits(ip("192.168.11.1"), &own, &attached));
        assert!(!p.permits(ip("127.0.0.1"), &own, &attached));
        // A /16 allowed, with a /24 attached: that /24's broadcast stays out.
        let local = rules(&["10.1.0.0/16"], &[]);
        let p = plan(
            &job(&["10.1.2.0/24"], &[]),
            &LocalRules {
                max_hosts: 65_536,
                ..local
            },
        )
        .unwrap();
        let attached = ["10.1.2.0/24".parse::<IpNet>().unwrap()];
        assert!(!p.permits(ip("10.1.2.255"), &[], &attached));
        assert!(p.permits(ip("10.1.2.254"), &[], &attached));
        // Public addresses only with allow_public.
        let pub_rules = LocalRules::parse(&["8.8.8.0/30"], &[], true, 16).unwrap();
        let p = plan(&job(&["8.8.8.0/30"], &[]), &pub_rules).unwrap();
        assert_eq!(p.targets(&[], &[]), vec![ip("8.8.8.1"), ip("8.8.8.2")]);
        let sneaky = Plan {
            allow_public: false,
            ..p
        };
        assert_eq!(sneaky.targets(&[], &[]), Vec::<IpAddr>::new());
        assert!(never(ip("::ffff:192.168.1.1")));
        assert!(never(ip("0.1.2.3")));
        assert!(never(ip("255.255.255.255")));
        assert!(never(ip("ff02::1")));
    }

    fn policy(dispatch: &SigningKey, discovery: Discovery) -> Policy {
        Policy {
            version: 1,
            org_id: Uuid::nil(),
            root: dispatch.public(),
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
                origins: vec![],
                rp_id: "x".into(),
                quorum: Quorum::default(),
                cli_only_scripts: vec![],
                cli_only_adhoc: false,
                client_quorum: std::collections::BTreeMap::new(),
                client_rp: None,
            },
            revoked_approvals: vec![],
            ceilings: Ceilings::default(),
            adhoc: AdHoc::default(),
            discovery,
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)] // every refusal in turn
    fn jobs_are_checked_like_tunnel_requests() {
        let key = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        let (device, org) = (Uuid::now_v7(), Uuid::now_v7());
        let on = Discovery {
            enabled: true,
            per_client: std::collections::BTreeMap::new(),
        };
        let p = policy(&key, on.clone());
        let mut good = job(&["192.168.10.0/24"], &[]);
        good.device_id = device;
        good.org_id = org;
        let now = 1100;
        let signed = good.sign(&key).unwrap();
        let ok = verify_job(&signed, &p, device, org, now, |_| false).unwrap();
        assert_eq!(ok, good);

        // Another device or organization.
        assert_eq!(
            verify_job(&signed, &p, Uuid::now_v7(), org, now, |_| false),
            Err(Refused::WrongDevice)
        );
        assert_eq!(
            verify_job(&signed, &p, device, Uuid::now_v7(), now, |_| false),
            Err(Refused::WrongDevice)
        );
        // Expired, and not yet valid.
        assert_eq!(
            verify_job(&signed, &p, device, org, 1600, |_| false),
            Err(Refused::NotNow)
        );
        assert_eq!(
            verify_job(&signed, &p, device, org, 900, |_| false),
            Err(Refused::NotNow)
        );
        // Valid for longer than an hour.
        let mut long = good.clone();
        long.expires_at = long.not_before + MAX_VALIDITY_SECS + 1;
        assert_eq!(
            verify_job(&long.sign(&key).unwrap(), &p, device, org, now, |_| false),
            Err(Refused::NotNow)
        );
        // Replayed.
        assert_eq!(
            verify_job(&signed, &p, device, org, now, |n| n == good.nonce),
            Err(Refused::Replay)
        );
        // Signed by a key the policy doesn't list, or under another label.
        let other = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        assert_eq!(
            verify_job(&good.sign(&other).unwrap(), &p, device, org, now, |_| false),
            Err(Refused::Unsigned)
        );
        let as_tunnel =
            Signed::sign(Label::Tunnel, &serde_json::to_vec(&good).unwrap(), &[&key]).unwrap();
        assert_eq!(
            verify_job(&as_tunnel, &p, device, org, now, |_| false),
            Err(Refused::Unsigned)
        );
        // The policy's switch is off, or off for this client.
        let off = policy(&key, Discovery::default());
        assert_eq!(
            verify_job(&signed, &off, device, org, now, |_| false),
            Err(Refused::PolicyOff)
        );
        let mut client_off = on;
        client_off.per_client.insert(org, false);
        assert_eq!(
            verify_job(&signed, &policy(&key, client_off), device, org, now, |_| {
                false
            }),
            Err(Refused::ClientOff)
        );
        // Shapes that aren't allowed.
        for bad in [
            DiscoveryJob {
                ranges: vec![],
                ..good.clone()
            },
            DiscoveryJob {
                ranges: vec!["nope".into()],
                ..good.clone()
            },
            DiscoveryJob {
                methods: vec![],
                ..good.clone()
            },
            DiscoveryJob {
                methods: vec![Method::Tcp, Method::Tcp],
                ..good.clone()
            },
            DiscoveryJob {
                tcp_ports: vec![0],
                ..good.clone()
            },
            DiscoveryJob {
                rate_pps: 0,
                ..good.clone()
            },
            DiscoveryJob {
                rate_pps: MAX_RATE_PPS + 1,
                ..good.clone()
            },
            DiscoveryJob {
                nonce: "short".into(),
                ..good.clone()
            },
            DiscoveryJob {
                kind: "tunnel".into(),
                ..good.clone()
            },
        ] {
            assert!(
                matches!(
                    verify_job(&bad.sign(&key).unwrap(), &p, device, org, now, |_| false),
                    Err(Refused::Malformed(_))
                ),
                "{bad:?}"
            );
        }
        // Unknown fields are refused.
        let mut value = serde_json::to_value(&good).unwrap();
        value["scanEverything"] = true.into();
        let extra = Signed::sign(
            Label::Discovery,
            &serde_json::to_vec(&value).unwrap(),
            &[&key],
        )
        .unwrap();
        assert!(matches!(
            verify_job(&extra, &p, device, org, now, |_| false),
            Err(Refused::Malformed(_))
        ));
    }

    #[test]
    fn policies_without_discovery_parse_and_leave_it_out() {
        let key = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        let p = policy(&key, Discovery::default());
        let json = serde_json::to_value(&p).unwrap();
        assert!(json.get("discovery").is_none(), "off: not written");
        let back: Policy = serde_json::from_value(json).unwrap();
        assert_eq!(back.discovery, Discovery::default());
        let on = policy(
            &key,
            Discovery {
                enabled: true,
                per_client: std::collections::BTreeMap::new(),
            },
        );
        assert_eq!(
            serde_json::to_value(&on).unwrap()["discovery"]["enabled"],
            true
        );
    }
}
