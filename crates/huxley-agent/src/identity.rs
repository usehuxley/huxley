//! The device's identity key (ECDSA P-256): it signs the certificate
//! request at enrolment and the TLS 1.3 `CertificateVerify` of each
//! connection, and nothing else.
//!
//! Where the device has one, the key lives in hardware (a TPM; the Secure
//! Enclave once the agent is signed), made there and never leaving it.
//! Otherwise it's a file in the core's state directory (encrypted with
//! DPAPI on Windows). A device keeps the backing it enrolled with: its
//! certificate is bound to that key, so a device whose hardware key goes
//! missing stops, rather than quietly making a new one.

use aws_lc_rs::signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair as _};
use zeroize::Zeroizing;

use crate::state::Store;

/// How the identity key is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backing {
    /// A file in the state directory.
    File,
    /// A TPM 2.0.
    Tpm,
}

impl Backing {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Tpm => "tpm",
        }
    }
}

/// An ECDSA P-256 key that signs with SHA-256.
pub trait IdentityKey: Send + Sync {
    /// The public key as an uncompressed SEC1 point (65 bytes).
    fn public_key(&self) -> &[u8];
    /// An ASN.1 DER ECDSA signature over SHA-256 of `message`.
    fn sign(&self, message: &[u8]) -> anyhow::Result<Vec<u8>>;
    fn backing(&self) -> Backing;
}

/// A file-backed key.
pub struct FileKey {
    key: EcdsaKeyPair,
}

impl std::fmt::Debug for FileKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileKey").finish_non_exhaustive()
    }
}

impl FileKey {
    pub fn from_pkcs8(pkcs8: &[u8]) -> anyhow::Result<Self> {
        Ok(Self {
            key: EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8)
                .map_err(|e| anyhow::anyhow!("identity key: {e}"))?,
        })
    }
}

impl IdentityKey for FileKey {
    fn public_key(&self) -> &[u8] {
        self.key.public_key().as_ref()
    }

    fn sign(&self, message: &[u8]) -> anyhow::Result<Vec<u8>> {
        Ok(self
            .key
            .sign(&aws_lc_rs::rand::SystemRandom::new(), message)
            .map_err(|_| anyhow::anyhow!("signing failed"))?
            .as_ref()
            .to_vec())
    }

    fn backing(&self) -> Backing {
        Backing::File
    }
}

/// The identity key, whatever holds it; usable as rcgen's signing key for
/// certificate requests.
pub struct Identity(Box<dyn IdentityKey>);

impl std::fmt::Debug for Identity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Identity")
            .field("backing", &self.0.backing())
            .finish_non_exhaustive()
    }
}

impl Identity {
    pub fn new(key: Box<dyn IdentityKey>) -> Self {
        Self(key)
    }

    pub fn public_key(&self) -> &[u8] {
        self.0.public_key()
    }

    pub fn sign(&self, message: &[u8]) -> anyhow::Result<Vec<u8>> {
        self.0.sign(message)
    }

    pub fn backing(&self) -> Backing {
        self.0.backing()
    }
}

impl rcgen::PublicKeyData for Identity {
    fn der_bytes(&self) -> &[u8] {
        self.0.public_key()
    }

    fn algorithm(&self) -> &'static rcgen::SignatureAlgorithm {
        &rcgen::PKCS_ECDSA_P256_SHA256
    }
}

impl rcgen::SigningKey for Identity {
    fn sign(&self, msg: &[u8]) -> Result<Vec<u8>, rcgen::Error> {
        self.0.sign(msg).map_err(|e| {
            // rcgen's error has no room for why.
            tracing::error!(error = %e, "the identity key couldn't sign");
            rcgen::Error::RemoteKeyError
        })
    }
}

/// A hardware key provider for this platform, if there is one.
pub type Hardware = Box<dyn Fn() -> anyhow::Result<Option<Box<dyn IdentityKey>>> + Send + Sync>;

/// The identity key in the TPM on Windows, through CNG
/// (`huxley-agent-tpm-win`, the one crate with unsafe code).
#[derive(Debug)]
pub struct WindowsTpmKey(huxley_agent_tpm_win::PlatformKey);

impl IdentityKey for WindowsTpmKey {
    fn public_key(&self) -> &[u8] {
        self.0.public_key()
    }

    fn sign(&self, message: &[u8]) -> anyhow::Result<Vec<u8>> {
        let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, message);
        let mut d = [0u8; 32];
        d.copy_from_slice(digest.as_ref());
        let raw = self.0.sign_digest(&d)?;
        anyhow::ensure!(raw.len() == 64, "the TPM's signature isn't P-256's size");
        Ok(crate::tpm::der_signature(&raw[..32], &raw[32..]))
    }

    fn backing(&self) -> Backing {
        Backing::Tpm
    }
}

/// This platform's hardware: the TPM on Linux (the kernel's resource
/// manager) and on Windows (CNG's Platform Crypto Provider). Apple's
/// Secure Enclave comes once the agent is signed.
pub fn platform_hardware() -> Hardware {
    Box::new(|| {
        if cfg!(windows) {
            return match huxley_agent_tpm_win::PlatformKey::open_or_create(
                huxley_agent_tpm_win::KEY_NAME,
            ) {
                Ok(Some(key)) => Ok(Some(Box::new(WindowsTpmKey(key)) as Box<dyn IdentityKey>)),
                Ok(None) => Ok(None),
                Err(e) => {
                    tracing::warn!(error = %e, "the TPM can't hold the identity key; using a key file");
                    Ok(None)
                }
            };
        }
        if !cfg!(target_os = "linux") {
            return Ok(None);
        }
        let Some(device) = crate::tpm::Device::open() else {
            return Ok(None);
        };
        match crate::tpm::TpmKey::open(Box::new(device)) {
            Ok(key) => Ok(Some(Box::new(key) as Box<dyn IdentityKey>)),
            // A TPM that won't make the key (an owner password set, say):
            // a new device uses a key file instead.
            Err(e) => {
                tracing::warn!(error = %e, "the TPM can't hold the identity key; using a key file");
                Ok(None)
            }
        }
    })
}

/// The public part of this platform's TPM endorsement key, for clone
/// detection (§6.10.4.4): the ECC P-256 EK's point on Linux, the RSA EK's
/// modulus on Windows. Stable on one TPM, different on every other. `None`
/// without a TPM, when it won't say, and on macOS (the Secure Enclave has
/// no endorsement key); the gateway then has nothing to compare.
pub fn platform_endorsement_key() -> Option<Vec<u8>> {
    if cfg!(windows) {
        return match huxley_agent_tpm_win::endorsement_key() {
            Ok(ek) => ek,
            Err(e) => {
                tracing::warn!(error = %e, "couldn't read the TPM's endorsement key");
                None
            }
        };
    }
    if !cfg!(target_os = "linux") {
        return None;
    }
    let mut device = crate::tpm::Device::open()?;
    match crate::tpm::endorsement_key(&mut device) {
        Ok(ek) => Some(ek),
        Err(e) => {
            tracing::warn!(error = %e, "couldn't read the TPM's endorsement key");
            None
        }
    }
}

/// The identity key: the backing the device enrolled with, or for a new
/// device, hardware when there is any and a file otherwise. Returns it and
/// the backing to record.
pub fn open(
    store: &Store,
    enrolled_with: Option<Backing>,
    hardware: &Hardware,
) -> anyhow::Result<Identity> {
    let file = || -> anyhow::Result<Identity> {
        let key = store.identity_key()?;
        let pkcs8 = Zeroizing::new(key.serialize_der());
        Ok(Identity::new(Box::new(FileKey::from_pkcs8(&pkcs8)?)))
    };
    match enrolled_with {
        Some(Backing::File) => file(),
        Some(Backing::Tpm) => match hardware()? {
            Some(key) if key.backing() == Backing::Tpm => Ok(Identity::new(key)),
            _ => anyhow::bail!(
                "this device enrolled with a key in its TPM, which isn't available: the agent can't prove who it is without it"
            ),
        },
        // Devices enrolled before hardware keys have a key file.
        None if store.path("identity.key").exists() => file(),
        None => match hardware()? {
            Some(key) => Ok(Identity::new(key)),
            None => file(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in for a hardware key.
    struct FakeTpm(FileKey);

    impl IdentityKey for FakeTpm {
        fn public_key(&self) -> &[u8] {
            self.0.public_key()
        }
        fn sign(&self, message: &[u8]) -> anyhow::Result<Vec<u8>> {
            self.0.sign(message)
        }
        fn backing(&self) -> Backing {
            Backing::Tpm
        }
    }

    fn fake_tpm() -> Hardware {
        let pkcs8 = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)
            .unwrap()
            .serialize_der();
        Box::new(move || {
            Ok(Some(
                Box::new(FakeTpm(FileKey::from_pkcs8(&pkcs8)?)) as Box<dyn IdentityKey>
            ))
        })
    }

    #[test]
    fn new_devices_prefer_hardware_and_keep_what_they_enrolled_with() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path()).unwrap();
        let none: Hardware = Box::new(|| Ok(None));
        // No hardware: a key file.
        assert_eq!(open(&store, None, &none).unwrap().backing(), Backing::File);
        // A device with a key file keeps it, even once hardware shows up.
        assert_eq!(
            open(&store, None, &fake_tpm()).unwrap().backing(),
            Backing::File
        );
        // A new device with hardware uses it.
        let fresh = tempfile::tempdir().unwrap();
        let store = Store::open(fresh.path()).unwrap();
        assert_eq!(
            open(&store, None, &fake_tpm()).unwrap().backing(),
            Backing::Tpm
        );
        // Enrolled with the TPM, and it's gone: no quiet fallback.
        assert!(open(&store, Some(Backing::Tpm), &none).is_err());
        assert!(!fresh.path().join("identity.key").exists());
    }

    #[test]
    fn certificate_requests_and_signatures_use_the_key_wherever_it_is() {
        let fresh = tempfile::tempdir().unwrap();
        let store = Store::open(fresh.path()).unwrap();
        let identity = open(&store, None, &fake_tpm()).unwrap();
        let csr = rcgen::CertificateParams::default()
            .serialize_request(&identity)
            .unwrap();
        let (_, parsed) =
            <x509_parser::certification_request::X509CertificationRequest as x509_parser::prelude::FromDer<_>>::from_der(csr.der())
                .unwrap();
        parsed.verify_signature().unwrap();
        assert_eq!(
            parsed
                .certification_request_info
                .subject_pki
                .subject_public_key
                .data
                .as_ref(),
            identity.public_key()
        );
        let sig = identity.sign(b"hello").unwrap();
        aws_lc_rs::signature::UnparsedPublicKey::new(
            &aws_lc_rs::signature::ECDSA_P256_SHA256_ASN1,
            identity.public_key(),
        )
        .verify(b"hello", &sig)
        .unwrap();
    }
}
