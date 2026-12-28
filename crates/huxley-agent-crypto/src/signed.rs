//! Signed objects (§6.10.3.8, "Signed bytes, not canonical JSON").
//!
//! `{label, payload, signatures}`, where `payload` is base64url of the exact
//! bytes that were signed. A verifier checks the required signatures over
//! those bytes first, and only then gets the bytes to parse. Nothing is
//! canonicalised and nothing is parsed before it's authenticated.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};

use crate::{CryptoError, CryptoResult, Fingerprint, PublicKey, SignatureSuite, SigningKey};

/// The largest payload accepted, before decoding. Policies and envelopes
/// are far smaller; scripts travel by hash.
pub const MAX_PAYLOAD_BYTES: usize = 4 * 1024 * 1024;
/// Signatures carried at most (a root rotation needs two, a quorum a few).
pub const MAX_SIGNATURES: usize = 16;

/// What a signed object is. The label is part of the signed message, so a
/// signature for one kind can't be passed off as another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Label {
    /// The org's policy, signed by the org root (§6.10.3.5).
    Policy,
    /// A task envelope, signed by the dispatch key (§6.10.3.4).
    Envelope,
    /// A release artifact's detached signature (§6.10.6).
    Release,
    /// TUF metadata (§6.10.6), one label per role, so one role's signature
    /// can't be passed off as another's.
    TufRoot,
    TufTimestamp,
    TufSnapshot,
    TufTargets,
    /// A request to open a tunnel to the client's network, signed by the
    /// dispatch key (ADR-151).
    Tunnel,
    /// A client's tunnel allowlist, signed by the org root (ADR-151).
    TunnelAllowlist,
    /// A network discovery job for one device, signed by the dispatch key
    /// (ADR-158).
    Discovery,
}

impl Label {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Policy => "policy v1",
            Self::Envelope => "envelope v1",
            Self::Release => "release v1",
            Self::TufRoot => "tuf root v1",
            Self::TufTimestamp => "tuf timestamp v1",
            Self::TufSnapshot => "tuf snapshot v1",
            Self::TufTargets => "tuf targets v1",
            Self::Tunnel => "tunnel v1",
            Self::TunnelAllowlist => "tunnel-allowlist v1",
            Self::Discovery => "discovery v1",
        }
    }
}

/// One signature on a [`Signed`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signature {
    /// The signing key's fingerprint.
    pub key: Fingerprint,
    pub suite: SignatureSuite,
    /// base64url.
    pub sig: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Signed {
    pub label: String,
    /// base64url of the signed bytes.
    pub payload: String,
    pub signatures: Vec<Signature>,
}

impl Signed {
    /// Signs `payload` with every key in `keys`.
    pub fn sign(label: Label, payload: &[u8], keys: &[&SigningKey]) -> CryptoResult<Self> {
        if payload.len() > MAX_PAYLOAD_BYTES {
            return Err(CryptoError::Malformed("payload too large"));
        }
        let mut signed = Self {
            label: label.as_str().to_owned(),
            payload: URL_SAFE_NO_PAD.encode(payload),
            signatures: Vec::new(),
        };
        for key in keys {
            let sig = key.sign(label.as_str(), payload)?;
            signed.signatures.push(Signature {
                key: key.public().fingerprint(),
                suite: key.suite(),
                sig: URL_SAFE_NO_PAD.encode(sig),
            });
        }
        Ok(signed)
    }

    /// An unsigned object, for signers outside this crate (KMS, CLI
    /// ceremony) to add to with [`Self::add_signature`].
    pub fn unsigned(label: Label, payload: &[u8]) -> CryptoResult<Self> {
        Self::sign(label, payload, &[])
    }

    pub fn add_signature(&mut self, key: &PublicKey, signature: &[u8]) {
        self.signatures.push(Signature {
            key: key.fingerprint(),
            suite: key.suite(),
            sig: URL_SAFE_NO_PAD.encode(signature),
        });
    }

    /// The payload bytes, **unauthenticated**. Only for showing someone what
    /// they are about to sign; use [`Self::verify`] for anything else.
    pub fn unverified_payload(&self) -> CryptoResult<Vec<u8>> {
        decode_bounded(&self.payload, MAX_PAYLOAD_BYTES, "payload")
    }

    /// Checks that it is a `label`, and that each key in `required` has a
    /// valid signature on it, with a suite in `allowed`. Returns the payload
    /// bytes. Other signatures present are ignored.
    pub fn verify(
        &self,
        label: Label,
        required: &[&PublicKey],
        allowed: &[SignatureSuite],
    ) -> CryptoResult<Vec<u8>> {
        if self.label != label.as_str() {
            return Err(CryptoError::WrongLabel {
                expected: label.as_str().to_owned(),
                found: self.label.chars().take(64).collect(),
            });
        }
        if required.is_empty() {
            return Err(CryptoError::Malformed("no required keys given"));
        }
        if self.signatures.len() > MAX_SIGNATURES {
            return Err(CryptoError::Malformed("too many signatures"));
        }
        let payload = self.unverified_payload()?;
        for key in required {
            if !allowed.contains(&key.suite()) {
                return Err(CryptoError::SuiteNotAllowed(key.suite().id().into()));
            }
            let fingerprint = key.fingerprint();
            let sig = self
                .signatures
                .iter()
                .find(|s| s.key == fingerprint && s.suite == key.suite())
                .ok_or_else(|| CryptoError::MissingSignature(fingerprint.to_string()))?;
            let raw = decode_bounded(&sig.sig, 64 * 1024, "signature")?;
            key.verify(label.as_str(), &payload, &raw)?;
        }
        Ok(payload)
    }
}

impl Signed {
    /// Checks that it is a `label` and that at least `threshold` distinct
    /// keys of `keys` signed it validly (TUF roles, §6.10.6). Returns the
    /// payload bytes. Signatures by other keys are ignored.
    pub fn verify_threshold(
        &self,
        label: Label,
        keys: &[&PublicKey],
        threshold: usize,
        allowed: &[SignatureSuite],
    ) -> CryptoResult<Vec<u8>> {
        if self.label != label.as_str() {
            return Err(CryptoError::WrongLabel {
                expected: label.as_str().to_owned(),
                found: self.label.chars().take(64).collect(),
            });
        }
        if threshold == 0 {
            return Err(CryptoError::Malformed("a threshold of zero"));
        }
        if self.signatures.len() > MAX_SIGNATURES {
            return Err(CryptoError::Malformed("too many signatures"));
        }
        let payload = self.unverified_payload()?;
        let mut valid: Vec<Fingerprint> = Vec::new();
        for key in keys {
            if !allowed.contains(&key.suite()) {
                continue;
            }
            let fingerprint = key.fingerprint();
            if valid.contains(&fingerprint) {
                continue;
            }
            let Some(sig) = self
                .signatures
                .iter()
                .find(|s| s.key == fingerprint && s.suite == key.suite())
            else {
                continue;
            };
            let Ok(raw) = decode_bounded(&sig.sig, 64 * 1024, "signature") else {
                continue;
            };
            if key.verify(label.as_str(), &payload, &raw).is_ok() {
                valid.push(fingerprint);
            }
        }
        if valid.len() < threshold {
            return Err(CryptoError::MissingSignature(format!(
                "{} of {threshold} required signatures",
                valid.len()
            )));
        }
        Ok(payload)
    }
}

fn decode_bounded(text: &str, max: usize, what: &'static str) -> CryptoResult<Vec<u8>> {
    // base64 expands by 4/3; refuse before decoding anything huge.
    if text.len() > max / 3 * 4 + 4 {
        return Err(CryptoError::Malformed(what));
    }
    URL_SAFE_NO_PAD
        .decode(text)
        .map_err(|_| CryptoError::Malformed(what))
}

#[cfg(test)]
mod tests {

    #[test]
    fn thresholds_count_distinct_valid_keys() {
        let keys: Vec<SigningKey> = (0..3)
            .map(|_| SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap())
            .collect();
        let publics: Vec<PublicKey> = keys.iter().map(SigningKey::public).collect();
        let refs: Vec<&PublicKey> = publics.iter().collect();
        let one = Signed::sign(Label::TufTimestamp, b"t", &[&keys[0]]).unwrap();
        let two = Signed::sign(Label::TufTimestamp, b"t", &[&keys[0], &keys[2]]).unwrap();
        assert!(
            one.verify_threshold(Label::TufTimestamp, &refs, 2, DISPATCH)
                .is_err()
        );
        assert_eq!(
            two.verify_threshold(Label::TufTimestamp, &refs, 2, DISPATCH)
                .unwrap(),
            b"t"
        );
        // The same key twice is one key.
        let twice = Signed::sign(Label::TufTimestamp, b"t", &[&keys[0], &keys[0]]).unwrap();
        assert!(
            twice
                .verify_threshold(Label::TufTimestamp, &refs, 2, DISPATCH)
                .is_err()
        );
        // Another role's label doesn't verify.
        assert!(
            two.verify_threshold(Label::TufSnapshot, &refs, 1, DISPATCH)
                .is_err()
        );
        // A threshold of zero is refused.
        assert!(
            two.verify_threshold(Label::TufTimestamp, &refs, 0, DISPATCH)
                .is_err()
        );
    }

    use super::*;

    const DISPATCH: &[SignatureSuite] = &[SignatureSuite::Ed25519MlDsa87];

    #[test]
    fn verify_returns_the_payload_only_when_signed() {
        let key = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        let signed = Signed::sign(Label::Envelope, b"{\"task\":1}", &[&key]).unwrap();
        let json = serde_json::to_string(&signed).unwrap();
        let back: Signed = serde_json::from_str(&json).unwrap();
        assert_eq!(
            back.verify(Label::Envelope, &[&key.public()], DISPATCH)
                .unwrap(),
            b"{\"task\":1}"
        );
    }

    #[test]
    fn a_policy_signature_is_not_an_envelope() {
        let key = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        let mut signed = Signed::sign(Label::Policy, b"x", &[&key]).unwrap();
        assert!(matches!(
            signed.verify(Label::Envelope, &[&key.public()], DISPATCH),
            Err(CryptoError::WrongLabel { .. })
        ));
        // Relabelling breaks the signature, since the label is signed.
        signed.label = Label::Envelope.as_str().into();
        assert_eq!(
            signed.verify(Label::Envelope, &[&key.public()], DISPATCH),
            Err(CryptoError::BadSignature("classical"))
        );
    }

    #[test]
    fn every_required_key_must_sign() {
        let old = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        let new = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        let both = Signed::sign(Label::Policy, b"rotate", &[&old, &new]).unwrap();
        both.verify(Label::Policy, &[&old.public(), &new.public()], DISPATCH)
            .unwrap();
        let one = Signed::sign(Label::Policy, b"rotate", &[&old]).unwrap();
        assert!(matches!(
            one.verify(Label::Policy, &[&old.public(), &new.public()], DISPATCH),
            Err(CryptoError::MissingSignature(_))
        ));
    }

    #[test]
    fn suites_outside_the_allowed_list_are_refused() {
        let key = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        let signed = Signed::sign(Label::Envelope, b"x", &[&key]).unwrap();
        assert!(matches!(
            signed.verify(
                Label::Envelope,
                &[&key.public()],
                &[SignatureSuite::Ed25519SlhDsaSha2_256s]
            ),
            Err(CryptoError::SuiteNotAllowed(_))
        ));
    }

    #[test]
    fn a_tampered_payload_fails() {
        let key = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        let mut signed = Signed::sign(Label::Envelope, b"run script A", &[&key]).unwrap();
        signed.payload = URL_SAFE_NO_PAD.encode(b"run script B");
        assert!(
            signed
                .verify(Label::Envelope, &[&key.public()], DISPATCH)
                .is_err()
        );
    }

    #[test]
    fn unknown_fields_are_refused() {
        let key = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        let signed = Signed::sign(Label::Envelope, b"x", &[&key]).unwrap();
        let mut v = serde_json::to_value(&signed).unwrap();
        v["extra"] = serde_json::json!(1);
        assert!(serde_json::from_value::<Signed>(v).is_err());
    }
}
