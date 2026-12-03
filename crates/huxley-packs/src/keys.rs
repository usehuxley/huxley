//! Signing keys for packs and registry indexes (ADR-120): hybrid
//! Ed25519 + ML-DSA-65. A signature is valid only if both halves verify,
//! so it holds as long as either algorithm does.
//!
//! - A **public key** (`hxpk_…`) is both halves' public keys. It travels in
//!   `signature.json`; people rarely need to copy it.
//! - A **fingerprint** (`hxfp_…`) is the SHA-256 of the public key. It's
//!   what instances trust (`packs.trusted_keys`, a registry's `key`).
//! - A **private key** is two 32-byte seeds, one per algorithm.
//!
//! Both halves sign the same message: a label naming what is signed (a
//! pack's manifest or a registry index) and the algorithm, then the bytes.
//! A signature for one can't be passed off as the other.

use aws_lc_rs::signature::{
    ED25519, Ed25519KeyPair, KeyPair as _, ML_DSA_65, ML_DSA_65_SIGNING, PqdsaKeyPair,
    UnparsedPublicKey,
};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use zeroize::Zeroizing;

use crate::{PackError, PackResult};

/// The only algorithm packs and indexes are signed with.
pub const ALGORITHM: &str = "ed25519+ml-dsa-65";
/// A public key as text.
pub const KEY_PREFIX: &str = "hxpk_";
/// A fingerprint as text.
pub const FINGERPRINT_PREFIX: &str = "hxfp_";

const ED25519_PUBLIC: usize = 32;
const ED25519_SIGNATURE: usize = 64;
const ML_DSA_65_PUBLIC: usize = 1952;
const ML_DSA_65_SIGNATURE: usize = 3309;
const SEED: usize = 32;

/// What a signature covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Signed {
    /// A pack's `manifest.json`.
    PackManifest,
    /// A registry's `index.json`.
    RegistryIndex,
}

impl Signed {
    const fn label(self) -> &'static str {
        match self {
            Self::PackManifest => "huxley pack manifest",
            Self::RegistryIndex => "huxley registry index",
        }
    }
}

fn message(what: Signed, bytes: &[u8]) -> Vec<u8> {
    let label = what.label();
    let mut out = Vec::with_capacity(label.len() + ALGORITHM.len() + 2 + bytes.len());
    out.extend_from_slice(label.as_bytes());
    out.push(b'\n');
    out.extend_from_slice(ALGORITHM.as_bytes());
    out.push(b'\n');
    out.extend_from_slice(bytes);
    out
}

/// A signing key. Its text form is secret.
#[derive(Clone)]
pub struct SigningKey {
    /// The Ed25519 seed, then the ML-DSA-65 seed.
    seeds: Zeroizing<[u8; 2 * SEED]>,
}

impl std::fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SigningKey")
            .field("fingerprint", &self.fingerprint())
            .finish_non_exhaustive()
    }
}

const PRIVATE_HEADER: &str = "huxley-signing-key ed25519+ml-dsa-65";

impl SigningKey {
    pub fn generate() -> PackResult<Self> {
        let mut seeds = Zeroizing::new([0u8; 2 * SEED]);
        aws_lc_rs::rand::fill(seeds.as_mut()).map_err(|e| PackError::BadKey(e.to_string()))?;
        let key = Self { seeds };
        key.halves()?;
        Ok(key)
    }

    /// The key file's text (keep it secret).
    pub fn to_text(&self) -> String {
        format!(
            "{PRIVATE_HEADER}\n{}\n",
            STANDARD.encode(self.seeds.as_ref())
        )
    }

    pub fn from_text(text: &str) -> PackResult<Self> {
        let mut lines = text.lines();
        if lines.next().map(str::trim) != Some(PRIVATE_HEADER) {
            return Err(PackError::BadKey(
                "not a Huxley signing key (make a new one with `huxley pack keygen`)".into(),
            ));
        }
        let raw = Zeroizing::new(
            STANDARD
                .decode(lines.next().unwrap_or_default().trim())
                .map_err(|_| PackError::BadKey("damaged key file".into()))?,
        );
        let mut seeds = Zeroizing::new([0u8; 2 * SEED]);
        if raw.len() != seeds.len() {
            return Err(PackError::BadKey("damaged key file".into()));
        }
        seeds.copy_from_slice(&raw);
        let key = Self { seeds };
        key.halves()?;
        Ok(key)
    }

    fn halves(&self) -> PackResult<(Ed25519KeyPair, PqdsaKeyPair)> {
        let bad = |e: aws_lc_rs::error::KeyRejected| PackError::BadKey(e.to_string());
        let ed25519 = Ed25519KeyPair::from_seed_unchecked(&self.seeds[..SEED]).map_err(bad)?;
        let ml_dsa =
            PqdsaKeyPair::from_seed(&ML_DSA_65_SIGNING, &self.seeds[SEED..]).map_err(bad)?;
        Ok((ed25519, ml_dsa))
    }

    fn public_bytes(&self) -> Vec<u8> {
        let (ed25519, ml_dsa) = self.halves().expect("checked when made or loaded");
        let mut out = ed25519.public_key().as_ref().to_vec();
        out.extend_from_slice(ml_dsa.public_key().as_ref());
        out
    }

    /// `hxpk_…`: the public key, as signatures carry it.
    pub fn public(&self) -> String {
        format!(
            "{KEY_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(self.public_bytes())
        )
    }

    /// `hxfp_…`: what instances that should trust this key list.
    pub fn fingerprint(&self) -> String {
        fingerprint_bytes(&self.public_bytes())
    }

    /// Both halves' signatures over `bytes`, as base64.
    pub(crate) fn sign(&self, what: Signed, bytes: &[u8]) -> PackResult<String> {
        let (ed25519, ml_dsa) = self.halves()?;
        let message = message(what, bytes);
        let mut out = ed25519.sign(&message).as_ref().to_vec();
        let mut pq = vec![0u8; ML_DSA_65_SIGNATURE];
        let len = ml_dsa
            .sign(&message, &mut pq)
            .map_err(|e| PackError::BadKey(e.to_string()))?;
        out.extend_from_slice(&pq[..len]);
        Ok(STANDARD.encode(out))
    }
}

fn fingerprint_bytes(public: &[u8]) -> String {
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, public);
    format!(
        "{FINGERPRINT_PREFIX}{}",
        URL_SAFE_NO_PAD.encode(digest.as_ref())
    )
}

fn public_key_bytes(key: &str) -> PackResult<Vec<u8>> {
    let raw = key
        .trim()
        .strip_prefix(KEY_PREFIX)
        .ok_or_else(|| PackError::BadKey("public keys start with hxpk_".into()))?;
    let bytes = URL_SAFE_NO_PAD
        .decode(raw)
        .map_err(|_| PackError::BadKey("not base64url".into()))?;
    if bytes.len() == ED25519_PUBLIC + ML_DSA_65_PUBLIC {
        Ok(bytes)
    } else {
        Err(PackError::BadKey(format!(
            "not an {ALGORITHM} public key (make a new key with `huxley pack keygen`)"
        )))
    }
}

/// `hxfp_…` for a public key (`hxpk_…`).
pub fn fingerprint(public_key: &str) -> PackResult<String> {
    public_key_bytes(public_key).map(|b| fingerprint_bytes(&b))
}

/// Checks `signature` (base64, from [`SigningKey::sign`]) over `bytes` by
/// `public_key`, for `algorithm`. Both halves must verify.
pub(crate) fn verify(
    what: Signed,
    bytes: &[u8],
    algorithm: &str,
    public_key: &str,
    signature: &str,
) -> PackResult<()> {
    if algorithm != ALGORITHM {
        return Err(PackError::BadSignature);
    }
    let public = public_key_bytes(public_key).map_err(|_| PackError::BadSignature)?;
    let signature = STANDARD
        .decode(signature)
        .map_err(|_| PackError::BadSignature)?;
    if signature.len() != ED25519_SIGNATURE + ML_DSA_65_SIGNATURE {
        return Err(PackError::BadSignature);
    }
    let message = message(what, bytes);
    let (ed_public, pq_public) = public.split_at(ED25519_PUBLIC);
    let (ed_signature, pq_signature) = signature.split_at(ED25519_SIGNATURE);
    UnparsedPublicKey::new(&ED25519, ed_public)
        .verify(&message, ed_signature)
        .map_err(|_| PackError::BadSignature)?;
    UnparsedPublicKey::new(&ML_DSA_65, pq_public)
        .verify(&message, pq_signature)
        .map_err(|_| PackError::BadSignature)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_and_verifies_with_both_halves() {
        let key = SigningKey::generate().unwrap();
        let again = SigningKey::from_text(&key.to_text()).unwrap();
        assert_eq!(key.public(), again.public());
        assert!(key.fingerprint().starts_with(FINGERPRINT_PREFIX));
        assert_eq!(fingerprint(&key.public()).unwrap(), key.fingerprint());

        let sig = key.sign(Signed::PackManifest, b"hello").unwrap();
        let ok = |what, bytes: &[u8], alg, sig: &str| verify(what, bytes, alg, &key.public(), sig);
        ok(Signed::PackManifest, b"hello", ALGORITHM, &sig).unwrap();
        // Other bytes, another use, another algorithm name: refused.
        assert!(ok(Signed::PackManifest, b"hellO", ALGORITHM, &sig).is_err());
        assert!(ok(Signed::RegistryIndex, b"hello", ALGORITHM, &sig).is_err());
        assert!(ok(Signed::PackManifest, b"hello", "ed25519", &sig).is_err());

        // Either half alone, damaged, is enough to refuse it.
        let raw = STANDARD.decode(&sig).unwrap();
        for at in [0, ED25519_SIGNATURE + 10] {
            let mut bad = raw.clone();
            bad[at] ^= 1;
            assert!(
                ok(
                    Signed::PackManifest,
                    b"hello",
                    ALGORITHM,
                    &STANDARD.encode(bad)
                )
                .is_err()
            );
        }
        // An Ed25519-only signature (the old format) is refused.
        assert!(
            ok(
                Signed::PackManifest,
                b"hello",
                ALGORITHM,
                &STANDARD.encode(&raw[..ED25519_SIGNATURE])
            )
            .is_err()
        );
    }

    #[test]
    fn another_key_is_refused() {
        let key = SigningKey::generate().unwrap();
        let other = SigningKey::generate().unwrap();
        assert_ne!(key.fingerprint(), other.fingerprint());
        let sig = key.sign(Signed::RegistryIndex, b"index").unwrap();
        assert!(
            verify(
                Signed::RegistryIndex,
                b"index",
                ALGORITHM,
                &other.public(),
                &sig
            )
            .is_err()
        );
    }

    #[test]
    fn old_keys_are_refused_with_a_hint() {
        let err = SigningKey::from_text("huxley-pack-signing-key v1\nAAAA\n").unwrap_err();
        assert!(err.to_string().contains("keygen"));
        assert!(fingerprint("hxpk_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA").is_err());
    }
}
