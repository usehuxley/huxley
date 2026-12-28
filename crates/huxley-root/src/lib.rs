//! The org root, offline (design §6.10.3.2, §6.10.3.9).
//!
//! The root's private key exists only here, and only for a moment: its
//! seeds are stored wrapped, once per hardware security key, under a key
//! that security key releases on a touch (CTAP2 `hmac-secret`). At least
//! two security keys are required, so losing one doesn't lose the root.
//!
//! Signing a policy shows what changes from the current one first, and
//! asks for confirmation, so the person holding the key sees what they
//! sign; the Huxley server never handles the root.
//!
//! This crate makes no network calls.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use huxley_agent_crypto::wrap::{self, Purpose, Wrapped};
use huxley_agent_crypto::{PublicKey, SignatureSuite, Signed, SigningKey};
use huxley_agent_proto::policy::Policy;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[cfg(feature = "fido2")]
pub mod fido2;

/// How many security keys a root needs at least (§6.10.3.7).
pub const MIN_KEYS: usize = 2;
/// The relying party the root's security-key credentials belong to.
pub const RP_ID: &str = "huxley-root";

/// A hardware security key that can make a credential and release its
/// `hmac-secret` for a salt.
pub trait SecurityKey {
    /// Makes a (non-discoverable) credential with `hmac-secret` on; returns
    /// its ID.
    fn enroll(&mut self, label: &str) -> anyhow::Result<Vec<u8>>;
    /// The `hmac-secret` output for `salt`, from whichever of `credential_ids`
    /// this key holds; returns that ID too.
    fn hmac_secret(
        &mut self,
        credential_ids: &[Vec<u8>],
        salt: &[u8; 32],
    ) -> anyhow::Result<(Vec<u8>, [u8; 32])>;
}

/// The root's seeds, wrapped under one security key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WrappedKey {
    /// What the key is called (e.g. "the key in the office safe").
    pub label: String,
    /// base64url credential ID.
    pub credential_id: String,
    pub wrapped: Wrapped,
}

/// `root.json`: the root's public key and its wrapped seeds. Safe to back
/// up anywhere: without one of the security keys, it's useless.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RootFile {
    pub format: u32,
    /// The provider organization the root is for.
    pub org_id: Uuid,
    /// `<suite>:<base64url>`, as Huxley registers it and agents pin it.
    pub public_key: String,
    pub fingerprint: String,
    pub created_at: String,
    pub keys: Vec<WrappedKey>,
}

impl RootFile {
    pub fn public(&self) -> anyhow::Result<PublicKey> {
        Ok(PublicKey::from_text(&self.public_key)?)
    }
}

fn credential_ids(root: &RootFile) -> anyhow::Result<Vec<Vec<u8>>> {
    root.keys
        .iter()
        .map(|k| Ok(URL_SAFE_NO_PAD.decode(&k.credential_id)?))
        .collect()
}

fn wrap_under(key: &mut dyn SecurityKey, label: &str, seeds: &[u8]) -> anyhow::Result<WrappedKey> {
    let credential = key.enroll(label)?;
    let (_, secret) = key.hmac_secret(
        std::slice::from_ref(&credential),
        &wrap::prf_salt(Purpose::RootKey),
    )?;
    let secret = zeroize::Zeroizing::new(secret);
    let id = URL_SAFE_NO_PAD.encode(&credential);
    Ok(WrappedKey {
        label: label.to_owned(),
        wrapped: wrap::wrap(&*secret, Purpose::RootKey, &id, seeds)?,
        credential_id: id,
    })
}

/// Makes a root for `org_id`, wrapped under each of `keys` (at least
/// [`MIN_KEYS`]). The private key exists only inside this call.
pub fn init<'k>(
    org_id: Uuid,
    keys: impl IntoIterator<Item = (String, &'k mut dyn SecurityKey)>,
) -> anyhow::Result<RootFile> {
    let mut keys: Vec<(String, &'k mut dyn SecurityKey)> = keys.into_iter().collect();
    anyhow::ensure!(
        keys.len() >= MIN_KEYS,
        "a root needs at least {MIN_KEYS} security keys, so losing one doesn't lose it"
    );
    let root = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s)?;
    let public = root.public();
    let wrapped = keys
        .iter_mut()
        .map(|(label, key)| wrap_under(&mut **key, label, root.seeds()))
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(RootFile {
        format: 1,
        org_id,
        public_key: public.to_text(),
        fingerprint: public.fingerprint().to_string(),
        created_at: time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default(),
        keys: wrapped,
    })
}

/// Unlocks the root with whichever enrolled security key is present.
pub fn unlock(root: &RootFile, key: &mut dyn SecurityKey) -> anyhow::Result<SigningKey> {
    let (used, secret) =
        key.hmac_secret(&credential_ids(root)?, &wrap::prf_salt(Purpose::RootKey))?;
    let secret = zeroize::Zeroizing::new(secret);
    let used = URL_SAFE_NO_PAD.encode(used);
    let wrapped = root
        .keys
        .iter()
        .find(|k| k.credential_id == used)
        .ok_or_else(|| anyhow::anyhow!("that security key isn't enrolled for this root"))?;
    let seeds = wrap::unwrap(&*secret, Purpose::RootKey, &wrapped.wrapped)
        .map_err(|_| anyhow::anyhow!("that security key can't unlock this root"))?;
    let signing = SigningKey::from_seeds(SignatureSuite::Ed25519SlhDsaSha2_256s, &seeds)?;
    anyhow::ensure!(
        signing.public() == root.public()?,
        "the unlocked key isn't this root (the file was changed)"
    );
    Ok(signing)
}

/// Wraps the root under one more security key (needs one already enrolled).
pub fn add_key(
    root: &mut RootFile,
    existing: &mut dyn SecurityKey,
    new: &mut dyn SecurityKey,
    label: &str,
) -> anyhow::Result<()> {
    let signing = unlock(root, existing)?;
    root.keys.push(wrap_under(new, label, signing.seeds())?);
    Ok(())
}

/// What the server's `GET /api/v1/agents/policy` returns (the fields this
/// tool uses).
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PolicyState {
    pub current: Option<Signed>,
    pub draft: Option<Policy>,
}

/// The upload body for `POST /api/v1/agents/policy`.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Upload {
    pub org_id: Uuid,
    pub signed: Signed,
}

fn key_fp(key: &PublicKey) -> String {
    key.fingerprint().to_string()
}

/// What changes from `current` to `draft`, in words, with warnings marked
/// `!`: what the person holding the root should read before signing.
#[allow(clippy::too_many_lines)] // one section per part of the policy
pub fn diff(current: Option<&Policy>, draft: &Policy) -> Vec<String> {
    let mut out = Vec::new();
    let mut warn = |s: String| out.push(format!("! {s}"));
    let Some(cur) = current else {
        let mut first = vec![format!(
            "  first policy for {} (version {})",
            draft.org_id, draft.version
        )];
        for d in &draft.dispatch_keys {
            first.push(format!("! dispatch key {} can sign tasks", key_fp(&d.key)));
        }
        for a in &draft.approvers {
            first.push(format!("! approver {} ({})", a.name, a.key.fingerprint()));
        }
        if !draft.approvals.require_post_quantum {
            first.push("! approvals don't need their post-quantum half".into());
        }
        first.push(format!("  ceiling limit: {}", draft.ceilings.default));
        first.push(format!(
            "  ad-hoc scripts: {}",
            if draft.adhoc.enabled { "on" } else { "off" }
        ));
        return first;
    };
    let mut info = Vec::new();
    info.push(format!("  version {} -> {}", cur.version, draft.version));
    if let Some(next) = &draft.next_root {
        warn(format!("the root rotates to {}", key_fp(next)));
    }
    let fps =
        |p: &Policy| -> Vec<String> { p.dispatch_keys.iter().map(|d| key_fp(&d.key)).collect() };
    let (old, new) = (fps(cur), fps(draft));
    for fp in new.iter().filter(|f| !old.contains(f)) {
        warn(format!("new dispatch key {fp} can sign tasks"));
    }
    for fp in old.iter().filter(|f| !new.contains(f)) {
        info.push(format!("  dispatch key {fp} removed"));
    }
    let approvers = |p: &Policy| -> Vec<(String, String)> {
        p.approvers
            .iter()
            .map(|a| (a.key.fingerprint().to_string(), a.name.clone()))
            .collect()
    };
    let (old_a, new_a) = (approvers(cur), approvers(draft));
    for (fp, name) in new_a.iter().filter(|a| !old_a.contains(a)) {
        warn(format!("new approver {name} ({fp})"));
    }
    for (fp, name) in old_a.iter().filter(|a| !new_a.contains(a)) {
        info.push(format!("  approver {name} ({fp}) removed"));
    }
    if cur.approvals.require_post_quantum && !draft.approvals.require_post_quantum {
        warn("approvals would no longer need their post-quantum half".into());
    }
    if draft.approvals.quorum.default < cur.approvals.quorum.default {
        warn(format!(
            "approvals needed drops from {} to {}",
            cur.approvals.quorum.default, draft.approvals.quorum.default
        ));
    }
    if !cur.approvals.quorum.author_may_approve && draft.approvals.quorum.author_may_approve {
        warn("authors may approve their own scripts".into());
    }
    for o in draft
        .approvals
        .origins
        .iter()
        .filter(|o| !cur.approvals.origins.contains(o))
    {
        warn(format!("approvals accepted from a new origin: {o}"));
    }
    if draft.approvals.rp_id != cur.approvals.rp_id {
        warn(format!(
            "approvals' relying party changes from {} to {}",
            cur.approvals.rp_id, draft.approvals.rp_id
        ));
    }
    for s in cur
        .approvals
        .cli_only_scripts
        .iter()
        .filter(|s| !draft.approvals.cli_only_scripts.contains(s))
    {
        warn(format!("script {s} no longer needs approval in the CLI"));
    }
    if cur.approvals.cli_only_adhoc && !draft.approvals.cli_only_adhoc {
        warn("ad-hoc runs no longer need approval in the CLI".into());
    }
    for r in cur
        .revoked_approvals
        .iter()
        .filter(|r| !draft.revoked_approvals.contains(r))
    {
        warn(format!("revoked approval {r} would count again"));
    }
    let revoked = draft
        .revoked_approvals
        .iter()
        .filter(|r| !cur.revoked_approvals.contains(r))
        .count();
    if revoked > 0 {
        info.push(format!("  {revoked} approval(s) revoked"));
    }
    if draft.ceilings != cur.ceilings {
        info.push(format!(
            "  ceilings: {} -> {} (per client: {} -> {})",
            cur.ceilings.default,
            draft.ceilings.default,
            cur.ceilings.per_client.len(),
            draft.ceilings.per_client.len()
        ));
    }
    if !cur.adhoc.enabled && draft.adhoc.enabled {
        warn("ad-hoc scripts turned on".into());
    }
    if !cur.discovery.enabled && draft.discovery.enabled {
        warn(
            "network discovery turned on (devices scan only the ranges their own config allows)"
                .into(),
        );
    }
    if draft.suites != cur.suites {
        warn("accepted suites change".into());
    }
    out.extend(info);
    if out.len() == 1 {
        out.push("  (nothing else changes)".into());
    }
    out
}

/// Signs `draft` with the root (and the next root, for a rotation), after
/// checking it's for this root and organization.
pub fn sign(
    root_file: &RootFile,
    root: &SigningKey,
    draft: &Policy,
    next: Option<&SigningKey>,
) -> anyhow::Result<Upload> {
    anyhow::ensure!(
        draft.org_id == root_file.org_id,
        "the draft is for another organization"
    );
    anyhow::ensure!(draft.root == root.public(), "the draft names another root");
    match (&draft.next_root, next) {
        (Some(n), Some(k)) => {
            anyhow::ensure!(*n == k.public(), "the draft rotates to another root");
        }
        (None, None) => {}
        (Some(_), None) => anyhow::bail!("the draft rotates the root: unlock the next root too"),
        (None, Some(_)) => anyhow::bail!("the draft doesn't name the next root"),
    }
    let mut keys = vec![root];
    keys.extend(next);
    Ok(Upload {
        org_id: draft.org_id,
        signed: draft.sign(&keys)?,
    })
}

/// What Huxley holds for a client's tunnel allowlist (ADR-151): the JSON
/// from `GET /api/v1/agents/tunnels/allowlists/{orgId}`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelAllowlistState {
    /// Shown, not signed: the signed list names the organization's ID.
    #[serde(default)]
    pub org_name: Option<String>,
    pub current: Option<Signed>,
    pub draft: Option<huxley_agent_proto::tunnels::PushedAllowlist>,
}

/// The upload body for `POST /api/v1/agents/tunnels/allowlists`.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelAllowlistUpload {
    pub signed: Signed,
}

/// What a tunnel allowlist draft changes, for the person holding the key
/// to read before signing: every entry and share added or removed.
pub fn tunnel_diff(
    current: Option<&huxley_agent_proto::tunnels::PushedAllowlist>,
    draft: &huxley_agent_proto::tunnels::PushedAllowlist,
    org_name: Option<&str>,
) -> Vec<String> {
    let mut out = vec![format!(
        "  tunnel allowlist for {} ({}), version {}",
        org_name.map_or_else(|| "organization".to_owned(), |n| format!("{n:?}")),
        draft.org_id,
        draft.version
    )];
    let mut shares = Vec::new();
    let none = std::collections::BTreeMap::new();
    let before_shares = current.map_or(&none, |c| &c.shares);
    for (device, orgs) in &draft.shares {
        let had = before_shares.get(device);
        for org in orgs.iter().filter(|o| !had.is_some_and(|h| h.contains(o))) {
            shares.push(format!(
                "    + device {device} shared with organization {org}"
            ));
        }
    }
    for (device, orgs) in before_shares {
        let has = draft.shares.get(device);
        for org in orgs.iter().filter(|o| !has.is_some_and(|h| h.contains(o))) {
            shares.push(format!(
                "    - device {device} no longer shared with organization {org}"
            ));
        }
    }
    let before = current.and_then(|c| c.allow.clone());
    match (&before, &draft.allow) {
        (_, None) => {
            out.push(
                "  ! LIFTS the pushed list: devices follow their local allowlist alone".into(),
            );
        }
        (None, Some(after)) => {
            out.push(
                "  ! narrows every device's local allowlist to these; devices without one may reach exactly these:"
                    .into(),
            );
            out.extend(after.iter().map(|e| format!("    + {e}")));
        }
        (Some(before), Some(after)) => {
            for e in after.iter().filter(|e| !before.contains(e)) {
                out.push(format!("    + {e}"));
            }
            for e in before.iter().filter(|e| !after.contains(e)) {
                out.push(format!("    - {e}"));
            }
            if out.len() == 1 {
                out.push("  (no entries change)".into());
            }
        }
    }
    if !shares.is_empty() {
        out.push("  sharing: steps of these organizations may use these devices' tunnels:".into());
        out.extend(shares);
    }
    out
}

/// Signs a tunnel allowlist draft with the root, after checking it's
/// valid and for this root's provider, and newer than `current` (which
/// must verify against this root).
pub fn tunnel_sign(
    root_file: &RootFile,
    root: &SigningKey,
    draft: &huxley_agent_proto::tunnels::PushedAllowlist,
    current: Option<&Signed>,
) -> anyhow::Result<TunnelAllowlistUpload> {
    anyhow::ensure!(
        draft.provider_org_id == root_file.org_id,
        "the draft is for another provider"
    );
    draft.check().map_err(|e| anyhow::anyhow!(e))?;
    if let Some(signed) = current {
        let held = huxley_agent_proto::tunnels::PushedAllowlist::verify(
            signed,
            &root.public(),
            draft.org_id,
            None,
        )
        .map_err(|e| anyhow::anyhow!("the current allowlist doesn't verify: {e}"))?;
        anyhow::ensure!(
            draft.version > held.version,
            "the draft isn't newer than the current allowlist"
        );
    }
    Ok(TunnelAllowlistUpload {
        signed: draft.sign(&[root]).map_err(|e| anyhow::anyhow!(e))?,
    })
}

/// A software stand-in for a security key (tests only).
#[doc(hidden)]
pub mod testing {
    use std::collections::HashMap;

    use aws_lc_rs::rand::SecureRandom as _;

    /// Each credential gets a random secret; `hmac_secret` is
    /// HMAC-SHA-256(secret, salt), as CTAP2's hmac-secret is.
    #[derive(Debug, Default)]
    pub struct SoftKey {
        credentials: HashMap<Vec<u8>, [u8; 32]>,
    }

    impl super::SecurityKey for SoftKey {
        fn enroll(&mut self, _label: &str) -> anyhow::Result<Vec<u8>> {
            let rng = aws_lc_rs::rand::SystemRandom::new();
            let mut id = vec![0u8; 32];
            let mut secret = [0u8; 32];
            rng.fill(&mut id).map_err(|_| anyhow::anyhow!("rng"))?;
            rng.fill(&mut secret).map_err(|_| anyhow::anyhow!("rng"))?;
            self.credentials.insert(id.clone(), secret);
            Ok(id)
        }

        fn hmac_secret(
            &mut self,
            credential_ids: &[Vec<u8>],
            salt: &[u8; 32],
        ) -> anyhow::Result<(Vec<u8>, [u8; 32])> {
            let (id, secret) = credential_ids
                .iter()
                .find_map(|id| self.credentials.get(id).map(|s| (id.clone(), *s)))
                .ok_or_else(|| anyhow::anyhow!("no matching credential on this key"))?;
            let key = aws_lc_rs::hmac::Key::new(aws_lc_rs::hmac::HMAC_SHA256, &secret);
            let mut out = [0u8; 32];
            out.copy_from_slice(aws_lc_rs::hmac::sign(&key, salt).as_ref());
            Ok((id, out))
        }
    }
}

/// The update repository's root (design §6.10.6): what a draft says, for
/// the person holding the key to read before signing.
pub fn tuf_summary(draft: &huxley_agent_proto::update::Root) -> Vec<String> {
    let mut out = vec![
        format!("  update root version {}", draft.version),
        format!(
            "  expires {}",
            time::OffsetDateTime::from_unix_timestamp(draft.expires)
                .map_or_default(|t| t.date().to_string())
        ),
    ];
    let roles = &draft.roles;
    for (name, role) in [
        ("root", &roles.root),
        ("timestamp", &roles.timestamp),
        ("snapshot", &roles.snapshot),
        ("targets", &roles.targets),
    ] {
        out.push(format!(
            "  {name}: {} of {} key(s)",
            role.threshold,
            role.keys.len()
        ));
        for fp in &role.keys {
            out.push(format!("    {fp}"));
        }
    }
    out
}

/// Signs an update-repository root draft with this root (adding to the
/// signatures already on it, for a rotation that needs two roots).
pub fn tuf_sign(
    root: &SigningKey,
    draft: &huxley_agent_proto::update::Root,
    existing: Option<Signed>,
) -> anyhow::Result<Signed> {
    let payload = serde_json::to_vec(draft)?;
    let mut signed = match existing {
        Some(s) => {
            anyhow::ensure!(
                s.unverified_payload()? == payload,
                "the signed file is for another draft"
            );
            s
        }
        None => Signed::unsigned(huxley_agent_crypto::Label::TufRoot, &payload)?,
    };
    let sig = root.sign(huxley_agent_crypto::Label::TufRoot.as_str(), &payload)?;
    signed.add_signature(&root.public(), &sig);
    Ok(signed)
}

#[cfg(test)]
mod tests {

    #[test]
    fn two_root_holders_sign_an_update_root_rotation_together() {
        use huxley_agent_proto::update::{RoleKeys, Roles, Root as TufRoot, Trusted};
        let old = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
        let new = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
        let online = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        let doc = |version: u64, root: &SigningKey| {
            let fp = |k: &SigningKey| k.public().fingerprint().to_string();
            let role = |k: &SigningKey| RoleKeys {
                keys: vec![fp(k)],
                threshold: 1,
            };
            TufRoot {
                kind: "root".into(),
                version,
                expires: 4_000_000_000,
                keys: [(fp(root), root.public()), (fp(&online), online.public())].into(),
                roles: Roles {
                    root: role(root),
                    timestamp: role(&online),
                    snapshot: role(&online),
                    targets: role(&online),
                },
            }
        };
        let first = tuf_sign(&old, &doc(1, &old), None).unwrap();
        let mut trusted = Trusted::from_pinned(&first).unwrap();
        assert_eq!(tuf_summary(&doc(1, &old))[0], "  update root version 1");
        // The new holder signs first, then the old one adds theirs.
        let partly = tuf_sign(&new, &doc(2, &new), None).unwrap();
        assert!(
            trusted
                .clone()
                .update_root(std::slice::from_ref(&partly), 0)
                .is_err()
        );
        let both = tuf_sign(&old, &doc(2, &new), Some(partly)).unwrap();
        trusted.update_root(&[both], 0).unwrap();
        // A signature can't be added to another draft's file.
        let other = tuf_sign(&new, &doc(3, &new), None).unwrap();
        assert!(tuf_sign(&old, &doc(2, &new), Some(other)).is_err());
    }

    use huxley_agent_proto::policy::{ApprovalRules, DispatchKey, Quorum};

    use super::testing::SoftKey;
    use super::*;

    fn policy(root: &PublicKey, org: Uuid, version: u64) -> Policy {
        Policy {
            version,
            org_id: org,
            root: root.clone(),
            next_root: None,
            issued_at: 0,
            suites: huxley_agent_proto::policy::Suites::default(),
            dispatch_keys: Vec::new(),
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
            ceilings: huxley_agent_proto::policy::Ceilings::default(),
            adhoc: huxley_agent_proto::policy::AdHoc::default(),
            discovery: huxley_agent_proto::policy::Discovery::default(),
        }
    }

    #[test]
    fn a_tunnel_allowlist_is_signed_only_for_this_provider_and_only_newer() {
        use huxley_agent_proto::tunnels::PushedAllowlist;
        let provider = Uuid::now_v7();
        let client = Uuid::now_v7();
        let (mut a, mut b) = (SoftKey::default(), SoftKey::default());
        let file = init(
            provider,
            [
                ("a".to_owned(), &mut a as &mut dyn SecurityKey),
                ("b".to_owned(), &mut b as &mut dyn SecurityKey),
            ],
        )
        .unwrap();
        let root = unlock(&file, &mut a).unwrap();
        let draft = |version: u64, allow: Option<Vec<String>>| PushedAllowlist {
            kind: huxley_agent_proto::tunnels::ALLOWLIST_KIND.into(),
            v: 1,
            provider_org_id: provider,
            org_id: client,
            version,
            issued_at: 0,
            allow,
            shares: std::collections::BTreeMap::new(),
        };
        let first = draft(1, Some(vec!["10.1.2.0/24:5432".into()]));
        let diff = tunnel_diff(None, &first, Some("Acme"));
        assert!(
            diff.iter().any(|l| l == "    + 10.1.2.0/24:5432"),
            "{diff:?}"
        );
        let upload = tunnel_sign(&file, &root, &first, None).unwrap();
        let held = PushedAllowlist::verify(&upload.signed, &root.public(), client, None).unwrap();
        assert_eq!(held, first);
        // Not newer than what Huxley holds.
        assert!(tunnel_sign(&file, &root, &draft(1, None), Some(&upload.signed)).is_err());
        let second = draft(2, None);
        assert!(tunnel_diff(Some(&first), &second, None)[1].contains("LIFTS"));
        tunnel_sign(&file, &root, &second, Some(&upload.signed)).unwrap();
        // Another provider's draft, or an entry that doesn't parse.
        let mut theirs = draft(2, None);
        theirs.provider_org_id = Uuid::now_v7();
        assert!(tunnel_sign(&file, &root, &theirs, None).is_err());
        assert!(tunnel_sign(&file, &root, &draft(2, Some(vec!["*:5432".into()])), None).is_err());
    }

    #[test]
    fn a_root_needs_two_keys_and_any_one_unlocks_it() {
        let org = Uuid::now_v7();
        let (mut a, mut b, mut stranger) =
            (SoftKey::default(), SoftKey::default(), SoftKey::default());
        assert!(init(org, [("a".to_owned(), &mut a as &mut dyn SecurityKey)]).is_err());
        let mut file = init(
            org,
            [
                ("a".to_owned(), &mut a as &mut dyn SecurityKey),
                ("b".to_owned(), &mut b as &mut dyn SecurityKey),
            ],
        )
        .unwrap();
        assert_eq!(file.keys.len(), 2);
        let root = unlock(&file, &mut a).unwrap();
        assert_eq!(root.public(), file.public().unwrap());
        assert_eq!(unlock(&file, &mut b).unwrap().public(), root.public());
        assert!(unlock(&file, &mut stranger).is_err());

        // A third key, added with one already enrolled, unlocks it too.
        let mut c = SoftKey::default();
        add_key(&mut file, &mut b, &mut c, "c").unwrap();
        assert_eq!(unlock(&file, &mut c).unwrap().public(), root.public());

        // A file whose public key was swapped refuses to unlock.
        let mut tampered = file.clone();
        tampered.public_key = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s)
            .unwrap()
            .public()
            .to_text();
        assert!(unlock(&tampered, &mut a).is_err());

        // The file holds nothing usable without a key.
        let text = serde_json::to_string(&file).unwrap();
        assert!(!text.contains(&URL_SAFE_NO_PAD.encode(root.seeds())));

        // Signing: the draft must be for this root and organization.
        let draft = policy(&root.public(), org, 1);
        let upload = sign(&file, &root, &draft, None).unwrap();
        let (verified, _) = Policy::verify(&upload.signed, &root.public(), None).unwrap();
        assert_eq!(verified, draft);
        assert!(
            sign(
                &file,
                &root,
                &policy(&root.public(), Uuid::now_v7(), 1),
                None
            )
            .is_err()
        );
        let mut rotate = draft.clone();
        rotate.next_root = Some(
            SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s)
                .unwrap()
                .public(),
        );
        assert!(sign(&file, &root, &rotate, None).is_err());
    }

    #[test]
    fn the_diff_warns_about_what_matters() {
        let root = SigningKey::generate(SignatureSuite::Ed25519MlDsa87)
            .unwrap()
            .public();
        let org = Uuid::now_v7();
        let cur = policy(&root, org, 3);
        let mut next = policy(&root, org, 4);
        next.dispatch_keys.push(DispatchKey {
            key: SigningKey::generate(SignatureSuite::Ed25519MlDsa87)
                .unwrap()
                .public(),
            not_after: 2_000_000_000,
        });
        next.approvals.require_post_quantum = false;
        next.approvals.origins.push("https://evil.example".into());
        next.adhoc.enabled = true;
        let lines = diff(Some(&cur), &next);
        let warnings: Vec<&String> = lines.iter().filter(|l| l.starts_with('!')).collect();
        assert_eq!(warnings.len(), 4, "{lines:#?}");
        assert!(lines.iter().any(|l| l.contains("version 3 -> 4")));
        let same = diff(Some(&cur), &policy(&root, org, 4));
        assert!(
            same.iter().any(|l| l.contains("nothing else changes")),
            "{same:#?}"
        );
    }
}
