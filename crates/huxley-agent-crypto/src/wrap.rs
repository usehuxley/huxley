//! Seeds wrapped under a passkey's PRF or a security key's `hmac-secret`
//! output (§6.10.3.2, §6.10.3.3).
//!
//! The org root's seeds are wrapped once per enrolled hardware key, and an
//! approver's ML-DSA-87 seed once per passkey. The server stores only the
//! wrapped form; the key that unwraps it never leaves the authenticator,
//! which releases the PRF output only on a touch.
//!
//! Key = HKDF-SHA-384(salt = domain ‖ purpose, ikm = PRF output), then
//! AES-256-GCM with the credential ID and purpose as associated data, so a
//! wrapped seed can't be moved to another credential or used for another
//! purpose.

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use aws_lc_rs::hkdf::{HKDF_SHA384, Salt};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{CryptoError, CryptoResult, DOMAIN, random};

/// What a wrapped seed is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// An org root key's seeds (both halves).
    RootKey,
    /// An approver's ML-DSA-87 seed.
    ApproverKey,
}

impl Purpose {
    const fn label(self) -> &'static str {
        match self {
            Self::RootKey => "wrap root key v1",
            Self::ApproverKey => "wrap approver key v1",
        }
    }
}

/// The salt the browser or CLI sends as the PRF / `hmac-secret` input. It's
/// public; the authenticator mixes it with a secret only it holds.
pub fn prf_salt(purpose: Purpose) -> [u8; 32] {
    let digest = crate::sha384(&[
        DOMAIN.as_bytes(),
        b"\nprf salt\n",
        purpose.label().as_bytes(),
    ]);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest[..32]);
    out
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Wrapped {
    /// base64url credential ID of the passkey or security key.
    pub credential_id: String,
    pub nonce: String,
    pub ciphertext: String,
}

fn key(prf_output: &[u8], purpose: Purpose) -> CryptoResult<LessSafeKey> {
    if prf_output.len() < 32 {
        return Err(CryptoError::BadKey("PRF output too short"));
    }
    let salt = format!("{DOMAIN}\n{}", purpose.label());
    let prk = Salt::new(HKDF_SHA384, salt.as_bytes()).extract(prf_output);
    let okm = prk
        .expand(&[b"aes-256-gcm key"], &AES_256_GCM)
        .map_err(|_| CryptoError::BadKey("PRF output"))?;
    Ok(LessSafeKey::new(UnboundKey::from(okm)))
}

fn aad(purpose: Purpose, credential_id: &str) -> Aad<Vec<u8>> {
    Aad::from(format!("{DOMAIN}\n{}\n{credential_id}", purpose.label()).into_bytes())
}

pub fn wrap(
    prf_output: &[u8],
    purpose: Purpose,
    credential_id: &str,
    seed: &[u8],
) -> CryptoResult<Wrapped> {
    let nonce: [u8; 12] = random()?;
    let mut data = seed.to_vec();
    key(prf_output, purpose)?
        .seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            aad(purpose, credential_id),
            &mut data,
        )
        .map_err(|_| CryptoError::Random)?;
    Ok(Wrapped {
        credential_id: credential_id.to_owned(),
        nonce: URL_SAFE_NO_PAD.encode(nonce),
        ciphertext: URL_SAFE_NO_PAD.encode(data),
    })
}

pub fn unwrap(
    prf_output: &[u8],
    purpose: Purpose,
    wrapped: &Wrapped,
) -> CryptoResult<Zeroizing<Vec<u8>>> {
    let nonce: [u8; 12] = URL_SAFE_NO_PAD
        .decode(&wrapped.nonce)
        .ok()
        .and_then(|n| n.try_into().ok())
        .ok_or(CryptoError::Unseal)?;
    let mut data = URL_SAFE_NO_PAD
        .decode(&wrapped.ciphertext)
        .map_err(|_| CryptoError::Unseal)?;
    let plain = key(prf_output, purpose)?
        .open_in_place(
            Nonce::assume_unique_for_key(nonce),
            aad(purpose, &wrapped.credential_id),
            &mut data,
        )
        .map_err(|_| CryptoError::Unseal)?;
    Ok(Zeroizing::new(plain.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_and_unwraps() {
        let prf = [9u8; 32];
        let w = wrap(&prf, Purpose::ApproverKey, "cred-1", b"seed").unwrap();
        assert_eq!(
            &unwrap(&prf, Purpose::ApproverKey, &w).unwrap()[..],
            b"seed"
        );
    }

    #[test]
    fn bound_to_prf_purpose_and_credential() {
        let prf = [9u8; 32];
        let w = wrap(&prf, Purpose::ApproverKey, "cred-1", b"seed").unwrap();
        assert!(unwrap(&[8u8; 32], Purpose::ApproverKey, &w).is_err());
        assert!(unwrap(&prf, Purpose::RootKey, &w).is_err());
        let mut moved = w.clone();
        moved.credential_id = "cred-2".into();
        assert!(unwrap(&prf, Purpose::ApproverKey, &moved).is_err());
        assert!(wrap(&[1u8; 16], Purpose::RootKey, "c", b"s").is_err());
        assert_ne!(prf_salt(Purpose::RootKey), prf_salt(Purpose::ApproverKey));
    }
}
