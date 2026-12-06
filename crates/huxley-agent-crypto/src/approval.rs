//! Hybrid approvals (§6.10.3.3, ADR-123): a passkey assertion and an
//! ML-DSA-87 signature over the same SHA-384 digest of an approval
//! statement. Both must verify, unless the root-signed policy allows
//! classical-only approvals.
//!
//! The statement's bytes are what the approver approved (script hash,
//! parameter schema, scopes, `run_as`, version; or, for an ad-hoc run, the
//! envelope). This module only checks that they were approved; the caller
//! parses them afterwards, as with [`crate::Signed`].

use aws_lc_rs::signature::{ML_DSA_87, ML_DSA_87_SIGNING, PqdsaKeyPair, UnparsedPublicKey};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::webauthn::{self, Assertion, Expected, PasskeyCredential};
use crate::{CryptoError, CryptoResult, DOMAIN, Fingerprint, sha384};

/// The approval suite: a WebAuthn assertion plus ML-DSA-87.
pub const SUITE: &str = "webauthn+ml-dsa-87";
const LABEL: &str = "approval v1";
const ML_DSA_87_PUBLIC: usize = 2592;
const ML_DSA_87_SIGNATURE: usize = 4627;
/// Statements are small JSON documents.
pub const MAX_STATEMENT_BYTES: usize = 256 * 1024;

/// The digest a passkey signs as its WebAuthn challenge.
pub fn digest(statement: &[u8]) -> [u8; 48] {
    sha384(&[DOMAIN.as_bytes(), b"\n", LABEL.as_bytes(), b"\n", statement])
}

fn pq_message(digest: &[u8; 48]) -> Vec<u8> {
    let mut out = format!("{DOMAIN}\n{LABEL}\n{SUITE}\n").into_bytes();
    out.extend_from_slice(digest);
    out
}

/// An approver as listed in the policy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApproverKey {
    pub passkey: PasskeyCredential,
    /// base64url ML-DSA-87 public key. Absent only for approvers allowed to
    /// approve classically, which a policy must opt into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ml_dsa_87: Option<String>,
}

impl ApproverKey {
    pub fn fingerprint(&self) -> Fingerprint {
        let json = serde_json::to_vec(self).expect("serialisable");
        Fingerprint::of_approver(&json)
    }
}

/// An approval as stored with a script version or ad-hoc run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Approval {
    /// base64url of the approved statement.
    pub statement: String,
    pub assertion: Assertion,
    /// base64url ML-DSA-87 signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ml_dsa_87: Option<String>,
}

/// An approver's ML-DSA-87 key, unlocked for one signature.
pub struct ApproverPqKey(PqdsaKeyPair);

impl std::fmt::Debug for ApproverPqKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApproverPqKey").finish_non_exhaustive()
    }
}

impl ApproverPqKey {
    /// A new key; returns it and its 32-byte seed to wrap ([`crate::wrap`]).
    pub fn generate() -> CryptoResult<(Self, Zeroizing<[u8; 32]>)> {
        let seed = Zeroizing::new(crate::random::<32>()?);
        Ok((Self::from_seed(&seed[..])?, seed))
    }

    pub fn from_seed(seed: &[u8]) -> CryptoResult<Self> {
        PqdsaKeyPair::from_seed(&ML_DSA_87_SIGNING, seed)
            .map(Self)
            .map_err(|_| CryptoError::BadKey("ML-DSA-87 seed"))
    }

    /// base64url public key, for [`ApproverKey::ml_dsa_87`].
    pub fn public(&self) -> String {
        use aws_lc_rs::signature::KeyPair as _;
        URL_SAFE_NO_PAD.encode(self.0.public_key().as_ref())
    }

    /// The post-quantum half for `statement`, base64url.
    pub fn sign(&self, statement: &[u8]) -> CryptoResult<String> {
        let mut sig = vec![0u8; ML_DSA_87_SIGNATURE];
        let len = self
            .0
            .sign(&pq_message(&digest(statement)), &mut sig)
            .map_err(|_| CryptoError::BadKey("ML-DSA-87 signing failed"))?;
        Ok(URL_SAFE_NO_PAD.encode(&sig[..len]))
    }
}

/// What to check an approval against.
#[derive(Debug)]
pub struct Check<'a> {
    pub rp_id: &'a str,
    pub origins: &'a [&'a str],
    pub user_verification: bool,
    /// The policy requires hybrid approvals (the default).
    pub require_post_quantum: bool,
}

/// What a verified approval says.
#[derive(Debug, PartialEq, Eq)]
pub struct Verified {
    pub statement: Vec<u8>,
    pub origin: String,
    /// Both halves verified.
    pub post_quantum: bool,
}

/// Verifies `approval` by `approver`.
pub fn verify(
    approver: &ApproverKey,
    approval: &Approval,
    check: &Check<'_>,
) -> CryptoResult<Verified> {
    if approval.statement.len() > MAX_STATEMENT_BYTES / 3 * 4 + 4 {
        return Err(CryptoError::Malformed("approval statement too large"));
    }
    let statement = URL_SAFE_NO_PAD
        .decode(&approval.statement)
        .map_err(|_| CryptoError::Malformed("approval statement"))?;
    let digest = digest(&statement);
    let origin = webauthn::verify_assertion(
        &approver.passkey,
        &approval.assertion,
        &Expected {
            rp_id: check.rp_id,
            challenge: &digest,
            origins: check.origins,
            user_verification: check.user_verification,
        },
    )?;

    let post_quantum = match (&approver.ml_dsa_87, &approval.ml_dsa_87) {
        (Some(public), Some(sig)) => {
            let public = URL_SAFE_NO_PAD
                .decode(public)
                .map_err(|_| CryptoError::Malformed("approver ML-DSA-87 key"))?;
            let sig = URL_SAFE_NO_PAD
                .decode(sig)
                .map_err(|_| CryptoError::Malformed("approval ML-DSA-87 signature"))?;
            if public.len() != ML_DSA_87_PUBLIC || sig.len() != ML_DSA_87_SIGNATURE {
                return Err(CryptoError::BadSignature("post-quantum"));
            }
            UnparsedPublicKey::new(&ML_DSA_87, &public)
                .verify(&pq_message(&digest), &sig)
                .map_err(|_| CryptoError::BadSignature("post-quantum"))?;
            true
        }
        // An approver with a PQ key always signs with it; a missing half is
        // a stripped signature, not a classical approval.
        (Some(_), None) => return Err(CryptoError::BadSignature("post-quantum")),
        (None, _) => false,
    };
    if check.require_post_quantum && !post_quantum {
        return Err(CryptoError::BadSignature("post-quantum"));
    }
    Ok(Verified {
        statement,
        origin,
        post_quantum,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::webauthn::testing::{SoftPasskey, UP_UV};

    const RP: &str = "huxley.example.com";
    const ORIGIN: &str = "https://huxley.example.com";

    fn check(require_post_quantum: bool) -> Check<'static> {
        Check {
            rp_id: RP,
            origins: &[ORIGIN],
            user_verification: true,
            require_post_quantum,
        }
    }

    fn approve(pk: &SoftPasskey, pq: Option<&ApproverPqKey>, statement: &[u8]) -> Approval {
        Approval {
            statement: URL_SAFE_NO_PAD.encode(statement),
            assertion: pk.assert(RP, ORIGIN, &digest(statement), UP_UV),
            ml_dsa_87: pq.map(|k| k.sign(statement).unwrap()),
        }
    }

    #[test]
    fn hybrid_approvals_verify() {
        let pk = SoftPasskey::new();
        let (pq, _seed) = ApproverPqKey::generate().unwrap();
        let approver = ApproverKey {
            passkey: pk.credential(),
            ml_dsa_87: Some(pq.public()),
        };
        let approval = approve(&pk, Some(&pq), b"{\"script\":\"abc\"}");
        let v = verify(&approver, &approval, &check(true)).unwrap();
        assert_eq!(v.statement, b"{\"script\":\"abc\"}");
        assert!(v.post_quantum);
        assert_eq!(v.origin, ORIGIN);
    }

    #[test]
    fn either_half_alone_is_refused() {
        let pk = SoftPasskey::new();
        let (pq, _) = ApproverPqKey::generate().unwrap();
        let approver = ApproverKey {
            passkey: pk.credential(),
            ml_dsa_87: Some(pq.public()),
        };
        // Stripped post-quantum half, even when the policy is relaxed.
        let stripped = approve(&pk, None, b"s");
        for require in [true, false] {
            assert_eq!(
                verify(&approver, &stripped, &check(require)),
                Err(CryptoError::BadSignature("post-quantum"))
            );
        }
        // Post-quantum half for another statement.
        let mut wrong = approve(&pk, Some(&pq), b"s");
        wrong.ml_dsa_87 = Some(pq.sign(b"t").unwrap());
        assert_eq!(
            verify(&approver, &wrong, &check(true)),
            Err(CryptoError::BadSignature("post-quantum"))
        );
        // Assertion for another statement, valid PQ half.
        let mut wrong = approve(&pk, Some(&pq), b"s");
        wrong.assertion = pk.assert(RP, ORIGIN, &digest(b"t"), UP_UV);
        assert!(matches!(
            verify(&approver, &wrong, &check(true)),
            Err(CryptoError::Assertion(_))
        ));
        // Another approver's PQ key.
        let (other, _) = ApproverPqKey::generate().unwrap();
        let mut wrong = approve(&pk, Some(&pq), b"s");
        wrong.ml_dsa_87 = Some(other.sign(b"s").unwrap());
        assert!(verify(&approver, &wrong, &check(true)).is_err());
    }

    #[test]
    fn classical_only_needs_the_policy_to_allow_it() {
        let pk = SoftPasskey::new();
        let approver = ApproverKey {
            passkey: pk.credential(),
            ml_dsa_87: None,
        };
        let approval = approve(&pk, None, b"s");
        assert_eq!(
            verify(&approver, &approval, &check(true)),
            Err(CryptoError::BadSignature("post-quantum"))
        );
        let v = verify(&approver, &approval, &check(false)).unwrap();
        assert!(!v.post_quantum);
    }

    #[test]
    fn approver_fingerprints_cover_both_keys() {
        let pk = SoftPasskey::new();
        let (a, _) = ApproverPqKey::generate().unwrap();
        let (b, _) = ApproverPqKey::generate().unwrap();
        let ka = ApproverKey {
            passkey: pk.credential(),
            ml_dsa_87: Some(a.public()),
        };
        let kb = ApproverKey {
            passkey: pk.credential(),
            ml_dsa_87: Some(b.public()),
        };
        assert_ne!(ka.fingerprint(), kb.fingerprint());
    }
}
