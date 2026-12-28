//! The org policy (design §6.10.3.5): what the agent trusts beyond its
//! pinned root, signed by the org root key. It lists the dispatch keys
//! allowed to sign envelopes, the approvers and their rules, revoked
//! approvals, capability limits per client, and the accepted suites.
//!
//! An agent accepts a policy only if:
//!
//! - it is signed by the root the agent has pinned (and, during a root
//!   rotation, also by the next root it names);
//! - its version is higher than the one the agent holds (no rollback);
//! - it lists only suites the agent supports.
//!
//! On a rotation, the agent pins the next root from then on.

use std::collections::BTreeMap;

use huxley_agent_crypto::approval::ApproverKey;
use huxley_agent_crypto::{CryptoError, Label, PublicKey, SignatureSuite, Signed};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The largest policy accepted (approvers carry ML-DSA-87 keys).
pub const MAX_BYTES: usize = 1024 * 1024;

/// Suite IDs accepted for each role (§6.10.3.8, "Agility").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Suites {
    pub root: Vec<String>,
    pub dispatch: Vec<String>,
    pub approval: Vec<String>,
    pub kem: Vec<String>,
}

impl Default for Suites {
    fn default() -> Self {
        Self {
            root: vec![
                SignatureSuite::Ed25519SlhDsaSha2_256s.id().into(),
                SignatureSuite::P384SlhDsaSha2_256s.id().into(),
            ],
            dispatch: vec![SignatureSuite::Ed25519MlDsa87.id().into()],
            approval: vec![huxley_agent_crypto::approval::SUITE.into()],
            kem: vec![huxley_agent_crypto::KemSuite::X25519MlKem1024.id().into()],
        }
    }
}

/// A key the worker signs envelopes with, until `not_after` (Unix seconds).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DispatchKey {
    pub key: PublicKey,
    pub not_after: i64,
}

/// Someone who may approve scripts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approver {
    pub id: Uuid,
    pub name: String,
    pub key: ApproverKey,
    /// Set for a client's own approver (co-approval, §6.10.8).
    #[serde(default)]
    pub client_org_id: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Quorum {
    /// Approvals a script needs.
    pub default: u32,
    /// Whether a script's author may be one of them.
    pub author_may_approve: bool,
}

impl Default for Quorum {
    fn default() -> Self {
        Self {
            default: 1,
            author_may_approve: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovalRules {
    /// Both halves of every approval (§6.10.3.3). On unless a root-signed
    /// policy says otherwise.
    pub require_post_quantum: bool,
    /// Origins approvals may be made at: the staff app, and `huxley-cli:`.
    pub origins: Vec<String>,
    pub rp_id: String,
    pub quorum: Quorum,
    /// Scripts that must be approved in the CLI (§6.10.3.9).
    #[serde(default)]
    pub cli_only_scripts: Vec<Uuid>,
    /// Ad-hoc runs must be approved in the CLI too.
    #[serde(default)]
    pub cli_only_adhoc: bool,
    /// Co-approval (§6.10.8): approvals a client's own approvers must add,
    /// for scripts on that client's devices.
    #[serde(default)]
    pub client_quorum: BTreeMap<Uuid, u32>,
    /// Where client approvers approve: the portal's relying party and
    /// origins (its passkeys are the portal's, not the staff app's).
    #[serde(default)]
    pub client_rp: Option<RelyingParty>,
}

/// A WebAuthn relying party and the origins approvals may come from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RelyingParty {
    pub rp_id: String,
    pub origins: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ceilings {
    /// The most any device may do, below its own installed ceiling:
    /// `inventory`, `scripts` or `scripts+adhoc`.
    pub default: String,
    /// Lower limits for some clients (a client can lower its own, §6.10.8).
    #[serde(default)]
    pub per_client: BTreeMap<Uuid, String>,
}

impl Default for Ceilings {
    fn default() -> Self {
        Self {
            default: "scripts+adhoc".into(),
            per_client: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdHoc {
    /// Ad-hoc scripts at all (off by default, §6.10.3.4).
    pub enabled: bool,
    /// Per-client switches (a client can turn them off).
    #[serde(default)]
    pub per_client: BTreeMap<Uuid, bool>,
}

/// Network discovery (ADR-158 §8), shaped like [`AdHoc`]. A device scans
/// only the ranges its own config allows; this switch decides whether it
/// scans at all, for every client or for one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Discovery {
    /// Discovery jobs at all (off by default).
    pub enabled: bool,
    /// Per-client switches (a client can turn discovery off).
    #[serde(default)]
    pub per_client: BTreeMap<Uuid, bool>,
}

impl Discovery {
    /// Whether devices of `org` may take discovery jobs.
    pub fn allows(&self, org: Uuid) -> bool {
        self.enabled && self.per_client.get(&org) != Some(&false)
    }

    fn is_unset(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    /// Monotonic: agents refuse a lower or equal version.
    pub version: u64,
    /// The provider organization the root belongs to.
    pub org_id: Uuid,
    /// The root that signs this policy (the one agents pin).
    pub root: PublicKey,
    /// During a rotation, the root that takes over; it signs too.
    #[serde(default)]
    pub next_root: Option<PublicKey>,
    /// Unix seconds when the policy was made.
    pub issued_at: i64,
    #[serde(default)]
    pub suites: Suites,
    #[serde(default)]
    pub dispatch_keys: Vec<DispatchKey>,
    #[serde(default)]
    pub approvers: Vec<Approver>,
    pub approvals: ApprovalRules,
    /// Digests (base64url) of approvals that no longer count.
    #[serde(default)]
    pub revoked_approvals: Vec<String>,
    #[serde(default)]
    pub ceilings: Ceilings,
    #[serde(default)]
    pub adhoc: AdHoc,
    /// Left out while it's off, so agents from before ADR-158 still take
    /// the policy.
    #[serde(default, skip_serializing_if = "Discovery::is_unset")]
    pub discovery: Discovery,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PolicyError {
    #[error("the policy isn't signed by the pinned root: {0}")]
    Signature(CryptoError),
    #[error("the policy isn't valid: {0}")]
    Malformed(String),
    #[error("the policy names another root than the one it was signed with")]
    WrongRoot,
    #[error("policy version {offered} isn't newer than {current}")]
    Rollback { offered: u64, current: u64 },
    #[error("the policy lists a suite this agent doesn't support: {0}")]
    UnsupportedSuite(String),
    #[error("the root rotation isn't signed by the next root: {0}")]
    Rotation(CryptoError),
}

/// Suites this build supports, per role.
fn supported(role: &str, id: &str) -> bool {
    match role {
        "root" => matches!(id, "ed25519+slh-dsa-sha2-256s" | "p384+slh-dsa-sha2-256s"),
        "dispatch" => id == "ed25519+ml-dsa-87",
        "approval" => id == huxley_agent_crypto::approval::SUITE,
        "kem" => id == "x25519+ml-kem-1024",
        _ => false,
    }
}

/// Root suites this build verifies.
pub const ROOT_SUITES: &[SignatureSuite] = &[
    SignatureSuite::Ed25519SlhDsaSha2_256s,
    SignatureSuite::P384SlhDsaSha2_256s,
];

impl Policy {
    /// Signs the policy with the root key (and the next root's, for a
    /// rotation). In practice the root signs in `huxley-root`, offline.
    pub fn sign(&self, keys: &[&huxley_agent_crypto::SigningKey]) -> Result<Signed, PolicyError> {
        let bytes = serde_json::to_vec(self).map_err(|e| PolicyError::Malformed(e.to_string()))?;
        Signed::sign(Label::Policy, &bytes, keys).map_err(PolicyError::Signature)
    }

    /// Verifies a signed policy against the pinned root and the policy held
    /// now. Returns the policy, and the root to pin from now on (the next
    /// root, after a rotation).
    pub fn verify(
        signed: &Signed,
        pinned_root: &PublicKey,
        current_version: Option<u64>,
    ) -> Result<(Self, PublicKey), PolicyError> {
        // Signed by the pinned root before anything is parsed.
        let bytes = signed
            .verify(Label::Policy, &[pinned_root], ROOT_SUITES)
            .map_err(PolicyError::Signature)?;
        if bytes.len() > MAX_BYTES {
            return Err(PolicyError::Malformed("too large".into()));
        }
        let policy: Self =
            serde_json::from_slice(&bytes).map_err(|e| PolicyError::Malformed(e.to_string()))?;
        if policy.root != *pinned_root {
            return Err(PolicyError::WrongRoot);
        }
        if let Some(current) = current_version
            && policy.version <= current
        {
            return Err(PolicyError::Rollback {
                offered: policy.version,
                current,
            });
        }
        for (role, ids) in [
            ("root", &policy.suites.root),
            ("dispatch", &policy.suites.dispatch),
            ("approval", &policy.suites.approval),
            ("kem", &policy.suites.kem),
        ] {
            if let Some(bad) = ids.iter().find(|id| !supported(role, id)) {
                return Err(PolicyError::UnsupportedSuite(bad.clone()));
            }
        }
        for dk in &policy.dispatch_keys {
            if !policy
                .suites
                .dispatch
                .iter()
                .any(|s| s == dk.key.suite().id())
            {
                return Err(PolicyError::UnsupportedSuite(dk.key.suite().id().into()));
            }
        }
        let pin = match &policy.next_root {
            None => pinned_root.clone(),
            Some(next) => {
                if !ROOT_SUITES.contains(&next.suite()) {
                    return Err(PolicyError::UnsupportedSuite(next.suite().id().into()));
                }
                signed
                    .verify(Label::Policy, &[pinned_root, next], ROOT_SUITES)
                    .map_err(PolicyError::Rotation)?;
                next.clone()
            }
        };
        Ok((policy, pin))
    }

    /// The dispatch keys valid at `now` (Unix seconds).
    pub fn dispatch_keys_at(&self, now: i64) -> Vec<&PublicKey> {
        self.dispatch_keys
            .iter()
            .filter(|d| d.not_after > now)
            .map(|d| &d.key)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use huxley_agent_crypto::SigningKey;

    use super::*;

    fn root() -> SigningKey {
        SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap()
    }

    fn policy(root: &SigningKey, version: u64) -> Policy {
        Policy {
            version,
            org_id: Uuid::nil(),
            root: root.public(),
            next_root: None,
            issued_at: 0,
            suites: Suites::default(),
            dispatch_keys: vec![DispatchKey {
                key: SigningKey::generate(SignatureSuite::Ed25519MlDsa87)
                    .unwrap()
                    .public(),
                not_after: 2_000_000_000,
            }],
            approvers: Vec::new(),
            approvals: ApprovalRules {
                require_post_quantum: true,
                origins: vec!["https://huxley.example.com".into(), "huxley-cli:".into()],
                rp_id: "huxley.example.com".into(),
                quorum: Quorum::default(),
                cli_only_scripts: Vec::new(),
                cli_only_adhoc: false,
                client_quorum: std::collections::BTreeMap::new(),
                client_rp: None,
            },
            revoked_approvals: Vec::new(),
            ceilings: Ceilings::default(),
            adhoc: AdHoc::default(),
            discovery: Discovery::default(),
        }
    }

    #[test]
    #[allow(clippy::too_many_lines)] // every refusal in turn; SLH-DSA keys are slow to make
    fn policies_are_accepted_only_from_the_pinned_root_and_only_forwards() {
        let r = root();
        let signed = policy(&r, 1).sign(&[&r]).unwrap();
        let (p, pin) = Policy::verify(&signed, &r.public(), None).unwrap();
        assert_eq!(p.version, 1);
        assert_eq!(pin, r.public());
        assert_eq!(p.dispatch_keys_at(1_000).len(), 1);
        assert_eq!(p.dispatch_keys_at(2_100_000_000).len(), 0);

        // No rollback, no replay.
        assert_eq!(
            Policy::verify(&signed, &r.public(), Some(1)),
            Err(PolicyError::Rollback {
                offered: 1,
                current: 1
            })
        );
        // Another root's policy isn't accepted.
        let other = root();
        let foreign = policy(&other, 5).sign(&[&other]).unwrap();
        assert!(matches!(
            Policy::verify(&foreign, &r.public(), None),
            Err(PolicyError::Signature(_))
        ));
        // Signed by the pinned root but naming another as its root.
        let mut lying = policy(&r, 2);
        lying.root = other.public();
        assert_eq!(
            Policy::verify(&lying.sign(&[&r]).unwrap(), &r.public(), None),
            Err(PolicyError::WrongRoot)
        );
        // A dispatch key in a suite the policy doesn't accept.
        let mut weak = policy(&r, 3);
        weak.suites.dispatch = vec!["ed25519+ml-dsa-65".into()];
        assert!(matches!(
            Policy::verify(&weak.sign(&[&r]).unwrap(), &r.public(), None),
            Err(PolicyError::UnsupportedSuite(_))
        ));

        // Rotation: signed by both, the agent pins the next root.
        let next = root();
        let mut rotate = policy(&r, 4);
        rotate.next_root = Some(next.public());
        let both = rotate.sign(&[&r, &next]).unwrap();
        let (_, pin) = Policy::verify(&both, &r.public(), Some(3)).unwrap();
        assert_eq!(pin, next.public());
        // Only the old root signed: refused.
        let half = rotate.sign(&[&r]).unwrap();
        assert!(matches!(
            Policy::verify(&half, &r.public(), Some(3)),
            Err(PolicyError::Rotation(_))
        ));
    }
}
