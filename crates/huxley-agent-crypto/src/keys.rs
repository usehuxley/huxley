//! Hybrid signing keys (§6.10.3.8). Both halves sign the same message, and a
//! signature is valid only if both verify.
//!
//! The message is `huxley-agent\n<label>\n<suite>\n<payload>`: the label says
//! what is signed (a policy, an envelope, …) and the suite which algorithms
//! signed it, so a signature can't be moved to another kind of object or
//! reinterpreted under another suite.
//!
//! A signature's bytes are `len(classical) as u16 BE ‖ classical ‖ pq`.
//! Ed25519 signatures are always 64 bytes; P-384 ones are DER and vary.

use aws_lc_rs::signature::{
    ECDSA_P384_SHA384_ASN1, ED25519, Ed25519KeyPair, KeyPair as _, ML_DSA_87, ML_DSA_87_SIGNING,
    PqdsaKeyPair, UnparsedPublicKey,
};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use slh_dsa::Sha2_256s;
use zeroize::Zeroizing;

use crate::suite::{Classical, PostQuantum};
use crate::{CryptoError, CryptoResult, DOMAIN, Fingerprint, SignatureSuite, random};

const ED25519_SEED: usize = 32;

/// The exact bytes both halves sign.
pub(crate) fn message(label: &str, suite: SignatureSuite, payload: &[u8]) -> Vec<u8> {
    let mut out =
        Vec::with_capacity(DOMAIN.len() + label.len() + suite.id().len() + 3 + payload.len());
    out.extend_from_slice(DOMAIN.as_bytes());
    out.push(b'\n');
    out.extend_from_slice(label.as_bytes());
    out.push(b'\n');
    out.extend_from_slice(suite.id().as_bytes());
    out.push(b'\n');
    out.extend_from_slice(payload);
    out
}

/// A private signing key: the Ed25519 seed followed by the post-quantum
/// seed. Only Ed25519 suites can sign here; the P-384 suite's classical half
/// signs in a KMS ([`assemble_signature`]).
pub struct SigningKey {
    suite: SignatureSuite,
    seeds: Zeroizing<Vec<u8>>,
}

impl std::fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SigningKey")
            .field("suite", &self.suite)
            .field("public", &self.public().fingerprint())
            .finish_non_exhaustive()
    }
}

impl SigningKey {
    /// A new random key.
    pub fn generate(suite: SignatureSuite) -> CryptoResult<Self> {
        if suite.classical() != Classical::Ed25519 {
            return Err(CryptoError::SuiteNotAllowed(suite.id().into()));
        }
        let len = ED25519_SEED + suite.post_quantum().seed_len();
        let seeds = crate::random_vec(len)?;
        Self::from_seeds(suite, &seeds)
    }

    /// Rebuilds a key from its seeds ([`Self::seeds`]).
    pub fn from_seeds(suite: SignatureSuite, seeds: &[u8]) -> CryptoResult<Self> {
        if suite.classical() != Classical::Ed25519 {
            return Err(CryptoError::SuiteNotAllowed(suite.id().into()));
        }
        if seeds.len() != ED25519_SEED + suite.post_quantum().seed_len() {
            return Err(CryptoError::BadKey("wrong seed length for the suite"));
        }
        let key = Self {
            suite,
            seeds: Zeroizing::new(seeds.to_vec()),
        };
        // Fail now, not at the first signature.
        key.ed25519()?;
        if suite.post_quantum() == PostQuantum::MlDsa87 {
            key.ml_dsa()?;
        }
        Ok(key)
    }

    pub fn suite(&self) -> SignatureSuite {
        self.suite
    }

    /// The private seeds, for wrapping (hardware key, KMS, Shamir shares).
    /// Handle with care: whoever has them can sign.
    pub fn seeds(&self) -> &[u8] {
        &self.seeds
    }

    fn ed25519(&self) -> CryptoResult<Ed25519KeyPair> {
        Ed25519KeyPair::from_seed_unchecked(&self.seeds[..ED25519_SEED])
            .map_err(|_| CryptoError::BadKey("Ed25519 seed"))
    }

    fn ml_dsa(&self) -> CryptoResult<PqdsaKeyPair> {
        PqdsaKeyPair::from_seed(&ML_DSA_87_SIGNING, &self.seeds[ED25519_SEED..])
            .map_err(|_| CryptoError::BadKey("ML-DSA-87 seed"))
    }

    fn slh_dsa(&self) -> slh_dsa::SigningKey<Sha2_256s> {
        let s = &self.seeds[ED25519_SEED..];
        slh_dsa::SigningKey::<Sha2_256s>::slh_keygen_internal(&s[..32], &s[32..64], &s[64..96])
    }

    /// Both public halves.
    pub fn public(&self) -> PublicKey {
        let mut bytes = self
            .ed25519()
            .expect("checked when made")
            .public_key()
            .as_ref()
            .to_vec();
        match self.suite.post_quantum() {
            PostQuantum::MlDsa87 => {
                bytes.extend_from_slice(self.ml_dsa().expect("checked").public_key().as_ref());
            }
            PostQuantum::SlhDsaSha2_256s => {
                bytes.extend_from_slice(&self.slh_dsa().as_ref().to_bytes());
            }
        }
        PublicKey {
            suite: self.suite,
            bytes,
        }
    }

    /// Signs `payload` as a `label`. SLH-DSA-SHA2-256s takes seconds; the
    /// keys that use it sign a few times a year.
    pub fn sign(&self, label: &str, payload: &[u8]) -> CryptoResult<Vec<u8>> {
        let message = message(label, self.suite, payload);
        let classical = self.ed25519()?.sign(&message).as_ref().to_vec();
        let pq = match self.suite.post_quantum() {
            PostQuantum::MlDsa87 => {
                let mut sig = vec![0u8; PostQuantum::MlDsa87.signature_len()];
                let len = self
                    .ml_dsa()?
                    .sign(&message, &mut sig)
                    .map_err(|_| CryptoError::BadKey("ML-DSA-87 signing failed"))?;
                sig.truncate(len);
                sig
            }
            PostQuantum::SlhDsaSha2_256s => {
                // Hedged signing: fresh randomness, as FIPS 205 recommends.
                let rand: [u8; 32] = random()?;
                self.slh_dsa()
                    .try_sign_with_context(&message, b"", Some(&rand))
                    .map_err(|_| CryptoError::BadKey("SLH-DSA signing failed"))?
                    .to_vec()
            }
        };
        assemble_signature(self.suite, &classical, &pq)
    }
}

/// Joins halves made elsewhere (a KMS for the classical half, the CLI for
/// the post-quantum one) into one signature. Each half must sign
/// [`signing_message`].
pub fn assemble_signature(
    suite: SignatureSuite,
    classical: &[u8],
    pq: &[u8],
) -> CryptoResult<Vec<u8>> {
    let len = u16::try_from(classical.len()).map_err(|_| CryptoError::Malformed("signature"))?;
    if pq.len() != suite.post_quantum().signature_len() {
        return Err(CryptoError::Malformed("post-quantum signature length"));
    }
    let mut out = Vec::with_capacity(2 + classical.len() + pq.len());
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(classical);
    out.extend_from_slice(pq);
    Ok(out)
}

/// The message both halves sign, for signers outside this crate (a KMS).
pub fn signing_message(label: &str, suite: SignatureSuite, payload: &[u8]) -> Vec<u8> {
    message(label, suite, payload)
}

/// Both public halves of a hybrid key, concatenated.
#[derive(Clone, PartialEq, Eq)]
pub struct PublicKey {
    suite: SignatureSuite,
    bytes: Vec<u8>,
}

impl std::fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PublicKey({})", self.fingerprint())
    }
}

impl PublicKey {
    /// From the raw halves: Ed25519 (32 bytes) or uncompressed P-384 (97),
    /// then the post-quantum public key.
    pub fn from_bytes(suite: SignatureSuite, bytes: &[u8]) -> CryptoResult<Self> {
        if bytes.len() != suite.public_len() {
            return Err(CryptoError::Malformed("public key length"));
        }
        if suite.classical() == Classical::P384 && bytes[0] != 0x04 {
            return Err(CryptoError::Malformed(
                "P-384 public key must be uncompressed",
            ));
        }
        Ok(Self {
            suite,
            bytes: bytes.to_vec(),
        })
    }

    pub fn suite(&self) -> SignatureSuite {
        self.suite
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn fingerprint(&self) -> Fingerprint {
        Fingerprint::of_signature_key(self)
    }

    /// Checks `signature` over `payload` signed as a `label`. Both halves
    /// must verify.
    pub fn verify(&self, label: &str, payload: &[u8], signature: &[u8]) -> CryptoResult<()> {
        let message = message(label, self.suite, payload);
        let (len, rest) = signature
            .split_first_chunk::<2>()
            .ok_or(CryptoError::Malformed("signature"))?;
        let len = usize::from(u16::from_be_bytes(*len));
        if rest.len() < len {
            return Err(CryptoError::Malformed("signature"));
        }
        let (classical, pq) = rest.split_at(len);
        let split = self.suite.classical().public_len();
        let (classical_pub, pq_pub) = self.bytes.split_at(split);

        // Check both halves even if the first fails, so timing says nothing
        // about which one did; report the classical failure first.
        let classical_ok = match self.suite.classical() {
            Classical::Ed25519 => {
                classical.len() == 64
                    && UnparsedPublicKey::new(&ED25519, classical_pub)
                        .verify(&message, classical)
                        .is_ok()
            }
            Classical::P384 => UnparsedPublicKey::new(&ECDSA_P384_SHA384_ASN1, classical_pub)
                .verify(&message, classical)
                .is_ok(),
        };
        let pq_ok = pq.len() == self.suite.post_quantum().signature_len()
            && match self.suite.post_quantum() {
                PostQuantum::MlDsa87 => UnparsedPublicKey::new(&ML_DSA_87, pq_pub)
                    .verify(&message, pq)
                    .is_ok(),
                PostQuantum::SlhDsaSha2_256s => verify_slh_dsa(pq_pub, &message, pq),
            };
        match (classical_ok, pq_ok) {
            (true, true) => Ok(()),
            (false, _) => Err(CryptoError::BadSignature("classical")),
            (true, false) => Err(CryptoError::BadSignature("post-quantum")),
        }
    }
}

fn verify_slh_dsa(public: &[u8], message: &[u8], signature: &[u8]) -> bool {
    let Ok(vk) = slh_dsa::VerifyingKey::<Sha2_256s>::try_from(public) else {
        return false;
    };
    let Ok(sig) = slh_dsa::Signature::<Sha2_256s>::try_from(signature) else {
        return false;
    };
    vk.try_verify_with_context(message, b"", &sig).is_ok()
}

impl PublicKey {
    /// Text form for configs: `<suite>:<base64url of both halves>`, e.g.
    /// `ed25519+slh-dsa-sha2-256s:AbC…` (the root key an agent pins).
    pub fn to_text(&self) -> String {
        format!(
            "{}:{}",
            self.suite.id(),
            URL_SAFE_NO_PAD.encode(&self.bytes)
        )
    }

    pub fn from_text(text: &str) -> CryptoResult<Self> {
        let (suite, key) = text.trim().split_once(':').ok_or(CryptoError::Malformed(
            "public key (expected <suite>:<key>)",
        ))?;
        let bytes = URL_SAFE_NO_PAD
            .decode(key)
            .map_err(|_| CryptoError::Malformed("public key"))?;
        Self::from_bytes(suite.parse()?, &bytes)
    }
}

/// JSON form: `{"suite": "...", "key": "<base64url of both halves>"}`.
#[derive(Serialize, Deserialize)]
struct PublicKeyJson {
    suite: SignatureSuite,
    key: String,
}

impl Serialize for PublicKey {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        PublicKeyJson {
            suite: self.suite,
            key: URL_SAFE_NO_PAD.encode(&self.bytes),
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for PublicKey {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let j = PublicKeyJson::deserialize(d)?;
        let bytes = URL_SAFE_NO_PAD
            .decode(j.key)
            .map_err(serde::de::Error::custom)?;
        Self::from_bytes(j.suite, &bytes).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use aws_lc_rs::signature::{ECDSA_P384_SHA384_ASN1_SIGNING, EcdsaKeyPair};

    use super::*;

    #[test]
    fn ml_dsa_suite_signs_and_verifies() {
        let key = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        let public = key.public();
        let sig = key.sign("envelope v1", b"payload").unwrap();
        public.verify("envelope v1", b"payload", &sig).unwrap();
        assert_eq!(
            public.verify("policy v1", b"payload", &sig),
            Err(CryptoError::BadSignature("classical"))
        );
        assert!(public.verify("envelope v1", b"payloaD", &sig).is_err());
    }

    #[test]
    fn each_half_is_required() {
        let key = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        let public = key.public();
        let sig = key.sign("envelope v1", b"x").unwrap();

        let mut bad_classical = sig.clone();
        bad_classical[2 + 10] ^= 1;
        assert_eq!(
            public.verify("envelope v1", b"x", &bad_classical),
            Err(CryptoError::BadSignature("classical"))
        );

        let mut bad_pq = sig.clone();
        let last = bad_pq.len() - 1;
        bad_pq[last - 100] ^= 1;
        assert_eq!(
            public.verify("envelope v1", b"x", &bad_pq),
            Err(CryptoError::BadSignature("post-quantum"))
        );

        // A valid classical half with the post-quantum half cut off.
        assert!(public.verify("envelope v1", b"x", &sig[..2 + 64]).is_err());
        // Halves from another key of the same suite.
        let other = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        let other_sig = other.sign("envelope v1", b"x").unwrap();
        let mut mixed = sig[..2 + 64].to_vec();
        mixed.extend_from_slice(&other_sig[2 + 64..]);
        assert_eq!(
            public.verify("envelope v1", b"x", &mixed),
            Err(CryptoError::BadSignature("post-quantum"))
        );
    }

    #[test]
    fn slh_dsa_suite_signs_and_verifies() {
        let key = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
        let again = SigningKey::from_seeds(key.suite(), key.seeds()).unwrap();
        assert_eq!(key.public(), again.public());
        let sig = key.sign("policy v1", b"policy").unwrap();
        assert_eq!(sig.len(), 2 + 64 + 29_792);
        key.public().verify("policy v1", b"policy", &sig).unwrap();
        let mut bad = sig.clone();
        bad[2 + 64 + 5] ^= 1;
        assert_eq!(
            key.public().verify("policy v1", b"policy", &bad),
            Err(CryptoError::BadSignature("post-quantum"))
        );
    }

    #[test]
    fn p384_kms_suite_verifies_assembled_halves() {
        // Stand-ins for the KMS (classical) and the CLI (SLH-DSA).
        let rng = aws_lc_rs::rand::SystemRandom::new();
        let p384 = EcdsaKeyPair::generate(&ECDSA_P384_SHA384_ASN1_SIGNING).unwrap();
        let slh = SigningKey::generate(SignatureSuite::Ed25519SlhDsaSha2_256s).unwrap();
        let suite = SignatureSuite::P384SlhDsaSha2_256s;
        let msg = signing_message("policy v1", suite, b"policy");
        let classical = p384.sign(&rng, &msg).unwrap();
        let rand = [7u8; 32];
        let pq = slh
            .slh_dsa()
            .try_sign_with_context(&msg, b"", Some(&rand))
            .unwrap()
            .to_vec();
        let sig = assemble_signature(suite, classical.as_ref(), &pq).unwrap();

        let mut public = p384.public_key().as_ref().to_vec();
        public.extend_from_slice(&slh.public().as_bytes()[32..]);
        let public = PublicKey::from_bytes(suite, &public).unwrap();
        public.verify("policy v1", b"policy", &sig).unwrap();
        assert!(public.verify("policy v2", b"policy", &sig).is_err());
        // The P-384 suite can't make keys here: its classical half lives in a KMS.
        assert!(SigningKey::generate(suite).is_err());
    }

    #[test]
    fn public_keys_round_trip_as_text() {
        let key = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        let text = key.public().to_text();
        assert!(text.starts_with("ed25519+ml-dsa-87:"));
        assert_eq!(PublicKey::from_text(&text).unwrap(), key.public());
        assert!(PublicKey::from_text("nonsense").is_err());
        assert!(PublicKey::from_text(&text.replace("ml-dsa-87", "ml-dsa-65")).is_err());
    }

    #[test]
    fn public_keys_round_trip_as_json() {
        let key = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        let json = serde_json::to_string(&key.public()).unwrap();
        let back: PublicKey = serde_json::from_str(&json).unwrap();
        assert_eq!(back, key.public());
        let wrong_suite = json.replace("ed25519+ml-dsa-87", "ed25519+slh-dsa-sha2-256s");
        assert!(serde_json::from_str::<PublicKey>(&wrong_suite).is_err());
    }

    #[test]
    fn truncated_signatures_are_malformed_not_panics() {
        let key = SigningKey::generate(SignatureSuite::Ed25519MlDsa87).unwrap();
        for sig in [&[][..], &[0][..], &[0xff, 0xff, 1, 2][..]] {
            assert!(key.public().verify("x", b"y", sig).is_err());
        }
    }
}
