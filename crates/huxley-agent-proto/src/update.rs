//! Agent updates (design §6.10.6): the client side of The Update
//! Framework, with hybrid post-quantum keys.
//!
//! Four roles, each its own signed object (label `tuf <role> v1`):
//!
//! - **root** (offline, `ed25519+slh-dsa-sha2-256s` or
//!   `p384+slh-dsa-sha2-256s`): lists every role's keys and threshold. A new
//!   root is signed by a threshold of the old root's root keys *and* of its
//!   own, and its version is exactly one more.
//! - **timestamp** (online, `ed25519+ml-dsa-87`): names the current
//!   snapshot by version, length and SHA-384. Short-lived: freeze attacks
//!   end when it expires.
//! - **snapshot**: names the current targets metadata the same way, so
//!   metadata can't be mixed and matched.
//! - **targets**: the release files, by name, length, SHA-384, version and
//!   platform.
//!
//! Versions never go back (rollback), expired metadata is refused
//! (freeze), and after a root changes the timestamp or snapshot keys, the
//! trusted versions of those roles start over (fast-forward recovery).
//! Signatures are checked over the exact bytes before anything is parsed.

use std::collections::BTreeMap;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use huxley_agent_crypto::{Label, PublicKey, SignatureSuite, Signed, SigningKey, sha384};
use serde::{Deserialize, Serialize};

/// Root suites (offline).
const ROOT_SUITES: &[SignatureSuite] = &[
    SignatureSuite::Ed25519SlhDsaSha2_256s,
    SignatureSuite::P384SlhDsaSha2_256s,
];
/// Online role suites.
const ONLINE_SUITES: &[SignatureSuite] = &[SignatureSuite::Ed25519MlDsa87];
/// The largest metadata file accepted.
pub const MAX_METADATA_BYTES: usize = 1024 * 1024;
/// How many root versions one update may walk through.
pub const MAX_ROOT_STEPS: usize = 64;

/// A role's keys (by fingerprint, in the root's `keys`) and how many must
/// sign.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleKeys {
    pub keys: Vec<String>,
    pub threshold: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Roles {
    pub root: RoleKeys,
    pub timestamp: RoleKeys,
    pub snapshot: RoleKeys,
    pub targets: RoleKeys,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Root {
    #[serde(rename = "type")]
    pub kind: String,
    pub version: u64,
    /// Unix seconds.
    pub expires: i64,
    /// Fingerprint → key.
    pub keys: BTreeMap<String, PublicKey>,
    pub roles: Roles,
}

/// Another metadata file, by version, length and SHA-384.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MetaRef {
    pub version: u64,
    pub length: u64,
    /// base64url SHA-384 of the file (the signed object's JSON).
    pub sha384: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Timestamp {
    #[serde(rename = "type")]
    pub kind: String,
    pub version: u64,
    pub expires: i64,
    pub snapshot: MetaRef,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    #[serde(rename = "type")]
    pub kind: String,
    pub version: u64,
    pub expires: i64,
    pub targets: MetaRef,
}

/// A release file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub length: u64,
    /// base64url SHA-384 of the file.
    pub sha384: String,
    /// The agent version it is (`major.minor.patch`).
    pub version: String,
    /// e.g. `linux-x86_64`, `macos-universal`, `windows-x86_64`.
    pub platform: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Targets {
    #[serde(rename = "type")]
    pub kind: String,
    pub version: u64,
    pub expires: i64,
    /// File name → file.
    pub targets: BTreeMap<String, Target>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UpdateError {
    #[error("{role} metadata isn't validly signed: {why}")]
    Signature { role: &'static str, why: String },
    #[error("{0} metadata is malformed")]
    Malformed(&'static str),
    #[error("{role} version {offered} is older than {trusted} (rollback)")]
    Rollback {
        role: &'static str,
        offered: u64,
        trusted: u64,
    },
    #[error("{0} metadata has expired (freeze)")]
    Expired(&'static str),
    #[error("{0} metadata doesn't match what the role above names")]
    Mismatch(&'static str),
    #[error("the root chain is broken: {0}")]
    RootChain(String),
    #[error("no target {0}")]
    NoTarget(String),
    #[error("the file isn't the target {0} (length or SHA-384)")]
    BadTarget(String),
}

type UpdateResult<T> = Result<T, UpdateError>;

/// What a device trusts now: the newest root it accepted, and the newest
/// versions of the other roles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trusted {
    pub root: Root,
    pub timestamp: u64,
    pub snapshot: u64,
    pub targets: u64,
}

fn b64_sha384(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(sha384(&[bytes]))
}

/// The bytes a signed object is stored and named as (its JSON).
pub fn file_bytes(signed: &Signed) -> Vec<u8> {
    serde_json::to_vec(signed).unwrap_or_default()
}

/// A reference to a signed metadata object, for the role above it.
pub fn meta_ref(version: u64, signed: &Signed) -> MetaRef {
    let bytes = file_bytes(signed);
    MetaRef {
        version,
        length: bytes.len() as u64,
        sha384: b64_sha384(&bytes),
    }
}

fn role_keys<'a>(root: &'a Root, role: &RoleKeys) -> Vec<&'a PublicKey> {
    role.keys
        .iter()
        .filter_map(|fp| root.keys.get(fp))
        .collect()
}

fn verify_role(
    signed: &Signed,
    label: Label,
    root: &Root,
    role: &RoleKeys,
    suites: &[SignatureSuite],
    name: &'static str,
) -> UpdateResult<Vec<u8>> {
    let keys = role_keys(root, role);
    let threshold = usize::try_from(role.threshold).unwrap_or(usize::MAX);
    let bytes = signed
        .verify_threshold(label, &keys, threshold, suites)
        .map_err(|e| UpdateError::Signature {
            role: name,
            why: e.to_string(),
        })?;
    if bytes.len() > MAX_METADATA_BYTES {
        return Err(UpdateError::Malformed(name));
    }
    Ok(bytes)
}

fn parse<T>(bytes: &[u8], name: &'static str, kind: &str) -> UpdateResult<T>
where
    T: serde::de::DeserializeOwned + HasKind,
{
    let value: T = serde_json::from_slice(bytes).map_err(|_| UpdateError::Malformed(name))?;
    if value.kind() != kind {
        return Err(UpdateError::Malformed(name));
    }
    Ok(value)
}

trait HasKind {
    fn kind(&self) -> &str;
}
impl HasKind for Root {
    fn kind(&self) -> &str {
        &self.kind
    }
}
impl HasKind for Timestamp {
    fn kind(&self) -> &str {
        &self.kind
    }
}
impl HasKind for Snapshot {
    fn kind(&self) -> &str {
        &self.kind
    }
}
impl HasKind for Targets {
    fn kind(&self) -> &str {
        &self.kind
    }
}

impl Trusted {
    /// Starts from a root the device pinned at install. It's checked to be
    /// signed by its own root keys (it may have expired: a newer root can
    /// still be chained from it).
    pub fn from_pinned(signed: &Signed) -> UpdateResult<Self> {
        let unverified: Root = serde_json::from_slice(
            &signed
                .unverified_payload()
                .map_err(|_| UpdateError::Malformed("root"))?,
        )
        .map_err(|_| UpdateError::Malformed("root"))?;
        let bytes = verify_role(
            signed,
            Label::TufRoot,
            &unverified,
            &unverified.roles.root,
            ROOT_SUITES,
            "root",
        )?;
        let root: Root = parse(&bytes, "root", "root")?;
        Ok(Self {
            root,
            timestamp: 0,
            snapshot: 0,
            targets: 0,
        })
    }

    /// Walks to newer roots, each signed by the previous root's root keys
    /// and its own, one version at a time. If the timestamp or snapshot
    /// keys change, those roles' trusted versions start over.
    pub fn update_root(&mut self, newer: &[Signed], now: i64) -> UpdateResult<()> {
        if newer.len() > MAX_ROOT_STEPS {
            return Err(UpdateError::RootChain(
                "too many root versions at once".into(),
            ));
        }
        for signed in newer {
            // Signed by the trusted root's root role…
            verify_role(
                signed,
                Label::TufRoot,
                &self.root,
                &self.root.roles.root,
                ROOT_SUITES,
                "root",
            )?;
            let bytes = signed
                .unverified_payload()
                .map_err(|_| UpdateError::Malformed("root"))?;
            let next: Root = parse(&bytes, "root", "root")?;
            // …and by its own.
            verify_role(
                signed,
                Label::TufRoot,
                &next,
                &next.roles.root,
                ROOT_SUITES,
                "root",
            )?;
            if next.version != self.root.version + 1 {
                return Err(UpdateError::RootChain(format!(
                    "expected root version {}, got {}",
                    self.root.version + 1,
                    next.version
                )));
            }
            let rotated = |old: &RoleKeys, new: &RoleKeys| old.keys != new.keys;
            if rotated(&self.root.roles.timestamp, &next.roles.timestamp) {
                self.timestamp = 0;
            }
            if rotated(&self.root.roles.snapshot, &next.roles.snapshot) {
                self.snapshot = 0;
                self.timestamp = 0;
            }
            self.root = next;
        }
        if self.root.expires <= now {
            return Err(UpdateError::Expired("root"));
        }
        Ok(())
    }

    /// Checks a timestamp, snapshot and targets set against the trusted
    /// root and versions. Returns the new trusted state and the targets.
    pub fn refresh(
        &self,
        timestamp: &Signed,
        snapshot: &Signed,
        targets: &Signed,
        now: i64,
    ) -> UpdateResult<(Self, Targets)> {
        let root = &self.root;
        if root.expires <= now {
            return Err(UpdateError::Expired("root"));
        }
        // Timestamp.
        let bytes = verify_role(
            timestamp,
            Label::TufTimestamp,
            root,
            &root.roles.timestamp,
            ONLINE_SUITES,
            "timestamp",
        )?;
        let ts: Timestamp = parse(&bytes, "timestamp", "timestamp")?;
        if ts.version < self.timestamp {
            return Err(UpdateError::Rollback {
                role: "timestamp",
                offered: ts.version,
                trusted: self.timestamp,
            });
        }
        if ts.expires <= now {
            return Err(UpdateError::Expired("timestamp"));
        }
        // Snapshot: exactly the one the timestamp names.
        let snap_file = file_bytes(snapshot);
        if snap_file.len() as u64 != ts.snapshot.length
            || b64_sha384(&snap_file) != ts.snapshot.sha384
        {
            return Err(UpdateError::Mismatch("snapshot"));
        }
        let bytes = verify_role(
            snapshot,
            Label::TufSnapshot,
            root,
            &root.roles.snapshot,
            ONLINE_SUITES,
            "snapshot",
        )?;
        let snap: Snapshot = parse(&bytes, "snapshot", "snapshot")?;
        if snap.version != ts.snapshot.version {
            return Err(UpdateError::Mismatch("snapshot"));
        }
        if snap.version < self.snapshot {
            return Err(UpdateError::Rollback {
                role: "snapshot",
                offered: snap.version,
                trusted: self.snapshot,
            });
        }
        if snap.targets.version < self.targets {
            return Err(UpdateError::Rollback {
                role: "targets",
                offered: snap.targets.version,
                trusted: self.targets,
            });
        }
        if snap.expires <= now {
            return Err(UpdateError::Expired("snapshot"));
        }
        // Targets: exactly the one the snapshot names.
        let targets_file = file_bytes(targets);
        if targets_file.len() as u64 != snap.targets.length
            || b64_sha384(&targets_file) != snap.targets.sha384
        {
            return Err(UpdateError::Mismatch("targets"));
        }
        let bytes = verify_role(
            targets,
            Label::TufTargets,
            root,
            &root.roles.targets,
            ONLINE_SUITES,
            "targets",
        )?;
        let tg: Targets = parse(&bytes, "targets", "targets")?;
        if tg.version != snap.targets.version {
            return Err(UpdateError::Mismatch("targets"));
        }
        if tg.expires <= now {
            return Err(UpdateError::Expired("targets"));
        }
        Ok((
            Self {
                root: self.root.clone(),
                timestamp: ts.version,
                snapshot: snap.version,
                targets: tg.version,
            },
            tg,
        ))
    }
}

impl Targets {
    /// Checks a downloaded file against the target it claims to be.
    pub fn verify_file(&self, name: &str, bytes: &[u8]) -> UpdateResult<&Target> {
        let target = self
            .targets
            .get(name)
            .ok_or_else(|| UpdateError::NoTarget(name.to_owned()))?;
        if bytes.len() as u64 != target.length || b64_sha384(bytes) != target.sha384 {
            return Err(UpdateError::BadTarget(name.to_owned()));
        }
        Ok(target)
    }

    /// The newest target for a platform, by version (`major.minor.patch`).
    pub fn newest_for(&self, platform: &str) -> Option<(&String, &Target)> {
        self.targets
            .iter()
            .filter(|(_, t)| t.platform == platform)
            .filter_map(|(n, t)| parse_version(&t.version).map(|v| (v, n, t)))
            .max_by(|a, b| a.0.cmp(&b.0))
            .map(|(_, n, t)| (n, t))
    }
}

/// Whether a release's name is a plain file name: it names the file the
/// download is kept in, on devices and in the repository.
pub fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+'))
}

/// `major.minor.patch` as numbers, for comparing.
pub fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.split('.').map(|p| p.parse::<u64>().ok());
    let v = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(v)
}

/// Signing helpers for the release tooling and tests.
pub mod sign {
    use super::{Label, Root, Signed, SigningKey, Snapshot, Targets, Timestamp};

    fn sign<T: serde::Serialize>(value: &T, label: Label, keys: &[&SigningKey]) -> Signed {
        Signed::sign(label, &serde_json::to_vec(value).unwrap_or_default(), keys).expect("signing")
    }
    pub fn root(root: &Root, keys: &[&SigningKey]) -> Signed {
        sign(root, Label::TufRoot, keys)
    }
    pub fn timestamp(t: &Timestamp, keys: &[&SigningKey]) -> Signed {
        sign(t, Label::TufTimestamp, keys)
    }
    pub fn snapshot(s: &Snapshot, keys: &[&SigningKey]) -> Signed {
        sign(s, Label::TufSnapshot, keys)
    }
    pub fn targets(t: &Targets, keys: &[&SigningKey]) -> Signed {
        sign(t, Label::TufTargets, keys)
    }
}
