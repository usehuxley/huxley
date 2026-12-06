//! Secrets sealed to a device: X25519 + ML-KEM-1024 (§6.10.3.8).
//!
//! The sender makes a fresh X25519 key and encapsulates to the device's
//! ML-KEM-1024 key. The AES-256-GCM key is HKDF-SHA-384 over both shared
//! secrets, the X25519 ciphertext (the sender's public key) and the
//! device's X25519 public key, following X-Wing's combiner with ML-KEM-1024.
//! Either half being broken leaves the other protecting the secret.
//!
//! `context` (e.g. the task and device IDs) is bound in as associated data,
//! so a sealed secret can't be moved to another task.

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use aws_lc_rs::agreement::{self, X25519};
use aws_lc_rs::hkdf::{HKDF_SHA384, Salt};
use aws_lc_rs::kem::{Ciphertext, DecapsulationKey, EncapsulationKey, ML_KEM_1024};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{CryptoError, CryptoResult, DOMAIN, Fingerprint, KemSuite, random};

const X25519_LEN: usize = 32;
const ML_KEM_1024_EK: usize = 1568;
const ML_KEM_1024_CT: usize = 1568;
/// Secrets in an envelope are small (a credential, a token).
pub const MAX_SECRET_BYTES: usize = 64 * 1024;

/// The device's private KEM key. Stored sealed on the device (TPM, DPAPI,
/// Keychain or a root-only file, §6.10.4.1).
pub struct DeviceKemKey {
    x25519: Zeroizing<[u8; X25519_LEN]>,
    ml_kem: DecapsulationKey<aws_lc_rs::kem::AlgorithmId>,
    /// aws-lc can't derive the encapsulation key from a restored
    /// decapsulation key, so it's kept alongside.
    ml_kem_public: Vec<u8>,
}

impl std::fmt::Debug for DeviceKemKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceKemKey").finish_non_exhaustive()
    }
}

impl DeviceKemKey {
    pub fn generate() -> CryptoResult<Self> {
        let x25519 = Zeroizing::new(random::<X25519_LEN>()?);
        let ml_kem = DecapsulationKey::generate(&ML_KEM_1024).map_err(|_| CryptoError::Random)?;
        let ml_kem_public = ml_kem
            .encapsulation_key()
            .and_then(|k| k.key_bytes())
            .map_err(|_| CryptoError::BadKey("ML-KEM-1024 key"))?
            .as_ref()
            .to_vec();
        Ok(Self {
            x25519,
            ml_kem,
            ml_kem_public,
        })
    }

    /// The private key as bytes (X25519 seed, ML-KEM-1024 public key, then
    /// its private key), for the device to store sealed.
    pub fn to_bytes(&self) -> CryptoResult<Zeroizing<Vec<u8>>> {
        let dk = self
            .ml_kem
            .key_bytes()
            .map_err(|_| CryptoError::BadKey("ML-KEM-1024 key"))?;
        let mut out = Zeroizing::new(Vec::with_capacity(
            X25519_LEN + ML_KEM_1024_EK + dk.as_ref().len(),
        ));
        out.extend_from_slice(&*self.x25519);
        out.extend_from_slice(&self.ml_kem_public);
        out.extend_from_slice(dk.as_ref());
        Ok(out)
    }

    pub fn from_bytes(bytes: &[u8]) -> CryptoResult<Self> {
        let split = X25519_LEN + ML_KEM_1024_EK;
        if bytes.len() <= split {
            return Err(CryptoError::BadKey("KEM key too short"));
        }
        let mut x25519 = Zeroizing::new([0u8; X25519_LEN]);
        x25519.copy_from_slice(&bytes[..X25519_LEN]);
        let ml_kem_public = bytes[X25519_LEN..split].to_vec();
        EncapsulationKey::new(&ML_KEM_1024, &ml_kem_public)
            .map_err(|_| CryptoError::BadKey("ML-KEM-1024 public key"))?;
        let ml_kem = DecapsulationKey::new(&ML_KEM_1024, &bytes[split..])
            .map_err(|_| CryptoError::BadKey("ML-KEM-1024 key"))?;
        let key = Self {
            x25519,
            ml_kem,
            ml_kem_public,
        };
        // The stored public key must belong to the private key: seal to it
        // and open.
        let probe = key.public()?.seal(b"probe", b"key check")?;
        key.open(&probe, b"key check")
            .map_err(|_| CryptoError::BadKey("KEM public and private keys don't match"))?;
        Ok(key)
    }

    fn x25519_private(&self) -> CryptoResult<agreement::PrivateKey> {
        agreement::PrivateKey::from_private_key(&X25519, &*self.x25519)
            .map_err(|_| CryptoError::BadKey("X25519 key"))
    }

    pub fn public(&self) -> CryptoResult<DeviceKemPublic> {
        let x = self
            .x25519_private()?
            .compute_public_key()
            .map_err(|_| CryptoError::BadKey("X25519 key"))?;
        let mut x25519 = [0u8; X25519_LEN];
        x25519.copy_from_slice(x.as_ref());
        Ok(DeviceKemPublic {
            x25519,
            ml_kem: self.ml_kem_public.clone(),
        })
    }

    /// Opens a secret sealed to this device with the same `context`.
    pub fn open(&self, sealed: &Sealed, context: &[u8]) -> CryptoResult<Zeroizing<Vec<u8>>> {
        if sealed.suite != KemSuite::X25519MlKem1024 {
            return Err(CryptoError::SuiteNotAllowed(sealed.suite.id().into()));
        }
        let ct_x = decode(&sealed.x25519, X25519_LEN)?;
        let ct_m = decode(&sealed.ml_kem, ML_KEM_1024_CT)?;
        let nonce: [u8; 12] = decode(&sealed.nonce, 12)?
            .try_into()
            .map_err(|_| CryptoError::Unseal)?;
        let mut data = URL_SAFE_NO_PAD
            .decode(&sealed.ciphertext)
            .map_err(|_| CryptoError::Unseal)?;
        if data.len() > MAX_SECRET_BYTES + 16 {
            return Err(CryptoError::Unseal);
        }

        let ss_m = self
            .ml_kem
            .decapsulate(Ciphertext::from(&ct_m[..]))
            .map_err(|_| CryptoError::Unseal)?;
        let ss_x = agreement::agree(
            &self.x25519_private()?,
            agreement::UnparsedPublicKey::new(&X25519, &ct_x),
            CryptoError::Unseal,
            |ss| Ok(Zeroizing::new(ss.to_vec())),
        )?;
        let pk_x = self.public()?.x25519;
        let key = combine(ss_m.as_ref(), &ss_x, &ct_x, &pk_x)?;
        let plain = key
            .open_in_place(Nonce::assume_unique_for_key(nonce), aad(context), &mut data)
            .map_err(|_| CryptoError::Unseal)?;
        Ok(Zeroizing::new(plain.to_vec()))
    }
}

/// A device's public KEM key, sent at enrolment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceKemPublic {
    x25519: [u8; X25519_LEN],
    ml_kem: Vec<u8>,
}

impl DeviceKemPublic {
    pub fn suite(&self) -> KemSuite {
        KemSuite::X25519MlKem1024
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = self.x25519.to_vec();
        out.extend_from_slice(&self.ml_kem);
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> CryptoResult<Self> {
        if bytes.len() != X25519_LEN + ML_KEM_1024_EK {
            return Err(CryptoError::Malformed("KEM public key length"));
        }
        let mut x25519 = [0u8; X25519_LEN];
        x25519.copy_from_slice(&bytes[..X25519_LEN]);
        // Rejects keys ML-KEM's encapsulation-key check refuses.
        EncapsulationKey::new(&ML_KEM_1024, &bytes[X25519_LEN..])
            .map_err(|_| CryptoError::Malformed("ML-KEM-1024 public key"))?;
        Ok(Self {
            x25519,
            ml_kem: bytes[X25519_LEN..].to_vec(),
        })
    }

    pub fn fingerprint(&self) -> Fingerprint {
        Fingerprint::of_kem_key(self)
    }

    /// Seals `secret` to this device, bound to `context`.
    pub fn seal(&self, secret: &[u8], context: &[u8]) -> CryptoResult<Sealed> {
        if secret.len() > MAX_SECRET_BYTES {
            return Err(CryptoError::Malformed("secret too large"));
        }
        let ek = EncapsulationKey::new(&ML_KEM_1024, &self.ml_kem)
            .map_err(|_| CryptoError::Malformed("ML-KEM-1024 public key"))?;
        let (ct_m, ss_m) = ek.encapsulate().map_err(|_| CryptoError::Random)?;

        let eph = agreement::PrivateKey::generate(&X25519).map_err(|_| CryptoError::Random)?;
        let ct_x = eph
            .compute_public_key()
            .map_err(|_| CryptoError::Random)?
            .as_ref()
            .to_vec();
        let ss_x = agreement::agree(
            &eph,
            agreement::UnparsedPublicKey::new(&X25519, &self.x25519),
            CryptoError::Malformed("X25519 public key"),
            |ss| Ok(Zeroizing::new(ss.to_vec())),
        )?;
        let key = combine(ss_m.as_ref(), &ss_x, &ct_x, &self.x25519)?;
        let nonce: [u8; 12] = random()?;
        let mut data = secret.to_vec();
        key.seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), aad(context), &mut data)
            .map_err(|_| CryptoError::Random)?;
        Ok(Sealed {
            suite: KemSuite::X25519MlKem1024,
            x25519: URL_SAFE_NO_PAD.encode(&ct_x),
            ml_kem: URL_SAFE_NO_PAD.encode(ct_m.as_ref()),
            nonce: URL_SAFE_NO_PAD.encode(nonce),
            ciphertext: URL_SAFE_NO_PAD.encode(data),
        })
    }
}

/// A sealed secret, as it travels in an envelope. All fields base64url.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sealed {
    pub suite: KemSuite,
    /// The sender's ephemeral X25519 public key.
    pub x25519: String,
    /// The ML-KEM-1024 ciphertext.
    pub ml_kem: String,
    pub nonce: String,
    /// AES-256-GCM ciphertext and tag.
    pub ciphertext: String,
}

fn decode(text: &str, len: usize) -> CryptoResult<Vec<u8>> {
    let bytes = URL_SAFE_NO_PAD
        .decode(text)
        .map_err(|_| CryptoError::Unseal)?;
    if bytes.len() == len {
        Ok(bytes)
    } else {
        Err(CryptoError::Unseal)
    }
}

fn aad(context: &[u8]) -> Aad<Vec<u8>> {
    let mut out = format!("{DOMAIN}\nseal v1\n").into_bytes();
    out.extend_from_slice(context);
    Aad::from(out)
}

fn combine(ss_m: &[u8], ss_x: &[u8], ct_x: &[u8], pk_x: &[u8]) -> CryptoResult<LessSafeKey> {
    let salt = format!("{DOMAIN}\nseal v1\n{}", KemSuite::X25519MlKem1024.id());
    let mut ikm = Zeroizing::new(Vec::with_capacity(ss_m.len() + ss_x.len() + 64));
    ikm.extend_from_slice(ss_m);
    ikm.extend_from_slice(ss_x);
    ikm.extend_from_slice(ct_x);
    ikm.extend_from_slice(pk_x);
    let prk = Salt::new(HKDF_SHA384, salt.as_bytes()).extract(&ikm);
    let okm = prk
        .expand(&[b"aes-256-gcm key"], &AES_256_GCM)
        .map_err(|_| CryptoError::Unseal)?;
    Ok(LessSafeKey::new(UnboundKey::from(okm)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_and_open() {
        let device = DeviceKemKey::generate().unwrap();
        let public = device.public().unwrap();
        let sealed = public.seal(b"vault secret", b"task-1/device-1").unwrap();
        let json = serde_json::to_string(&sealed).unwrap();
        let sealed: Sealed = serde_json::from_str(&json).unwrap();
        assert_eq!(
            &device.open(&sealed, b"task-1/device-1").unwrap()[..],
            b"vault secret"
        );
    }

    #[test]
    fn stored_keys_still_open() {
        let device = DeviceKemKey::generate().unwrap();
        let sealed = device.public().unwrap().seal(b"s", b"c").unwrap();
        let restored = DeviceKemKey::from_bytes(&device.to_bytes().unwrap()).unwrap();
        assert_eq!(&restored.open(&sealed, b"c").unwrap()[..], b"s");
        assert_eq!(restored.public().unwrap(), device.public().unwrap());
        // A stored key whose public half belongs to another key is refused.
        let other = DeviceKemKey::generate().unwrap();
        let mut mixed = device.to_bytes().unwrap().to_vec();
        mixed[32..32 + 1568].copy_from_slice(&other.ml_kem_public);
        assert!(DeviceKemKey::from_bytes(&mixed).is_err());
    }

    #[test]
    fn context_and_device_are_bound() {
        let device = DeviceKemKey::generate().unwrap();
        let other = DeviceKemKey::generate().unwrap();
        let sealed = device.public().unwrap().seal(b"s", b"task-1").unwrap();
        assert!(matches!(
            device.open(&sealed, b"task-2"),
            Err(CryptoError::Unseal)
        ));
        assert!(other.open(&sealed, b"task-1").is_err());
    }

    #[test]
    fn each_half_matters() {
        let device = DeviceKemKey::generate().unwrap();
        let public = device.public().unwrap();
        let a = public.seal(b"s", b"c").unwrap();
        let b = public.seal(b"s", b"c").unwrap();
        // Swap in another seal's X25519 or ML-KEM half: the key changes.
        let mut mixed = a.clone();
        mixed.x25519 = b.x25519.clone();
        assert!(device.open(&mixed, b"c").is_err());
        let mut mixed = a.clone();
        mixed.ml_kem = b.ml_kem.clone();
        assert!(device.open(&mixed, b"c").is_err());
    }

    #[test]
    fn public_keys_round_trip() {
        let public = DeviceKemKey::generate().unwrap().public().unwrap();
        let back = DeviceKemPublic::from_bytes(&public.to_bytes()).unwrap();
        assert_eq!(back, public);
        assert_eq!(back.fingerprint(), public.fingerprint());
        assert!(DeviceKemPublic::from_bytes(&public.to_bytes()[1..]).is_err());
    }
}
