//! Sealing keys (ADR-136): a generated ECDSA P-256 key with a self-signed
//! certificate, or an operator's PKCS#12 (RSA 2048+, ECDSA P-256/P-384).
//! Signing goes through aws-lc-rs (constant time); the `rsa` crate never
//! touches a private key.

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{
    self, ECDSA_P256_SHA256_ASN1_SIGNING, ECDSA_P384_SHA384_ASN1_SIGNING, EcdsaKeyPair,
    KeyPair as _, RsaKeyPair,
};
use der::Decode as _;
use time::OffsetDateTime;
use x509_cert::Certificate;
use zeroize::Zeroizing;

/// Why a key or certificate can't be used.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum KeyError {
    #[error("the file can't be opened with that password, or isn't a PKCS#12 file")]
    BadPkcs12,
    #[error("the file has no private key with a certificate")]
    NoKey,
    #[error("the key isn't one Huxley can seal with (RSA 2048 bits or more, or ECDSA P-256/P-384)")]
    UnsupportedKey,
    #[error("the private key doesn't match the certificate")]
    Mismatch,
    #[error("the certificate can't be read")]
    BadCertificate,
    #[error("the certificate has expired")]
    Expired,
    #[error("couldn't create the key: {0}")]
    Generate(String),
}

/// Which digest goes with a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Digest {
    Sha256,
    Sha384,
}

impl Digest {
    pub fn hash(self, parts: &[&[u8]]) -> Vec<u8> {
        use sha2::Digest as _;
        match self {
            Self::Sha256 => {
                let mut h = sha2::Sha256::new();
                for p in parts {
                    h.update(p);
                }
                h.finalize().to_vec()
            }
            Self::Sha384 => {
                let mut h = sha2::Sha384::new();
                for p in parts {
                    h.update(p);
                }
                h.finalize().to_vec()
            }
        }
    }
}

enum Pair {
    Ecdsa(EcdsaKeyPair, Digest),
    Rsa(RsaKeyPair),
}

/// A key ready to seal with, and its certificate chain (leaf first).
pub struct SealKey {
    pair: Pair,
    pub chain: Vec<Vec<u8>>,
}

impl std::fmt::Debug for SealKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SealKey")
            .field("chain", &self.chain.len())
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for KeyMaterial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KeyMaterial")
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

/// The parts of a key kept in the database: the PKCS#8 key (to be
/// encrypted) and the chain, plus what's shown about the certificate.
pub struct KeyMaterial {
    pub pkcs8: Zeroizing<Vec<u8>>,
    pub chain: Vec<Vec<u8>>,
    pub info: CertInfo,
}

/// What Settings → Signing shows about a certificate.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
#[schema(as = SealCertificate)]
pub struct CertInfo {
    pub subject: String,
    pub issuer: String,
    pub serial: String,
    #[serde(with = "time::serde::rfc3339")]
    pub not_before: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub not_after: OffsetDateTime,
    /// SHA-256 of the leaf certificate, hex.
    pub fingerprint: String,
    pub self_signed: bool,
    /// `ECDSA P-256`, `RSA 3072`, …
    pub algorithm: String,
}

impl SealKey {
    /// Opens a PKCS#8 key with its chain.
    ///
    /// # Errors
    /// The key isn't usable, or doesn't match the leaf certificate.
    pub fn new(pkcs8: &[u8], chain: Vec<Vec<u8>>) -> Result<Self, KeyError> {
        let leaf = chain.first().ok_or(KeyError::NoKey)?;
        let cert = Certificate::from_der(leaf).map_err(|_| KeyError::BadCertificate)?;
        let spki_key = cert
            .tbs_certificate()
            .subject_public_key_info()
            .subject_public_key
            .raw_bytes()
            .to_vec();
        let pair = if let Ok(k) = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8) {
            Pair::Ecdsa(k, Digest::Sha256)
        } else if let Ok(k) = EcdsaKeyPair::from_pkcs8(&ECDSA_P384_SHA384_ASN1_SIGNING, pkcs8) {
            Pair::Ecdsa(k, Digest::Sha384)
        } else if let Ok(k) = RsaKeyPair::from_pkcs8(pkcs8) {
            if k.public_modulus_len() < 256 {
                return Err(KeyError::UnsupportedKey);
            }
            Pair::Rsa(k)
        } else {
            return Err(KeyError::UnsupportedKey);
        };
        let public = match &pair {
            Pair::Ecdsa(k, _) => k.public_key().as_ref().to_vec(),
            Pair::Rsa(k) => k.public_key().as_ref().to_vec(),
        };
        if public != spki_key {
            return Err(KeyError::Mismatch);
        }
        Ok(Self { pair, chain })
    }

    pub fn digest(&self) -> Digest {
        match &self.pair {
            Pair::Ecdsa(_, d) => *d,
            Pair::Rsa(_) => Digest::Sha256,
        }
    }

    /// The CMS signature algorithm's OID.
    pub(crate) fn signature_oid(&self) -> der::oid::ObjectIdentifier {
        match &self.pair {
            Pair::Ecdsa(_, Digest::Sha256) => crate::seal::oid::ECDSA_SHA256,
            Pair::Ecdsa(_, Digest::Sha384) => crate::seal::oid::ECDSA_SHA384,
            Pair::Rsa(_) => crate::seal::oid::RSA_SHA256,
        }
    }

    /// Signs `msg` (hashing it with the key's digest).
    ///
    /// # Panics
    /// Only if aws-lc-rs fails to sign with a key it accepted.
    pub fn sign(&self, msg: &[u8]) -> Vec<u8> {
        let rng = SystemRandom::new();
        match &self.pair {
            Pair::Ecdsa(k, _) => k.sign(&rng, msg).expect("ecdsa sign").as_ref().to_vec(),
            Pair::Rsa(k) => {
                let mut sig = vec![0; k.public_modulus_len()];
                k.sign(&signature::RSA_PKCS1_SHA256, &rng, msg, &mut sig)
                    .expect("rsa sign");
                sig
            }
        }
    }
}

/// Describes a certificate for settings.
///
/// # Errors
/// It can't be read.
pub fn cert_info(der: &[u8]) -> Result<CertInfo, KeyError> {
    let (_, cert) =
        x509_parser::parse_x509_certificate(der).map_err(|_| KeyError::BadCertificate)?;
    let to_time = |t: x509_parser::time::ASN1Time| {
        OffsetDateTime::from_unix_timestamp(t.timestamp()).unwrap_or(OffsetDateTime::UNIX_EPOCH)
    };
    let algorithm = match cert.public_key().parsed() {
        Ok(x509_parser::public_key::PublicKey::RSA(k)) => format!("RSA {}", k.key_size()),
        Ok(x509_parser::public_key::PublicKey::EC(p)) => match p.key_size() {
            256 => "ECDSA P-256".into(),
            384 => "ECDSA P-384".into(),
            n => format!("ECDSA {n}"),
        },
        _ => "unknown".into(),
    };
    Ok(CertInfo {
        subject: cert.subject().to_string(),
        issuer: cert.issuer().to_string(),
        serial: cert.raw_serial_as_string(),
        not_before: to_time(cert.validity().not_before),
        not_after: to_time(cert.validity().not_after),
        fingerprint: hex(&Digest::Sha256.hash(&[der])),
        self_signed: cert.subject() == cert.issuer(),
        algorithm,
    })
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

/// Generates an ECDSA P-256 key and a self-signed document-seal
/// certificate for `name` (the instance's name), valid ten years.
///
/// # Errors
/// rcgen failed.
pub fn generate(name: &str) -> Result<KeyMaterial, KeyError> {
    use rcgen::{
        CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair,
        KeyUsagePurpose, PKCS_ECDSA_P256_SHA256, SerialNumber,
    };
    let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)
        .map_err(|e| KeyError::Generate(e.to_string()))?;
    let mut params = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    let name: String = name.trim().chars().take(48).collect();
    let name = if name.is_empty() {
        "Huxley".to_owned()
    } else {
        name
    };
    dn.push(DnType::CommonName, format!("{name} Document Seal"));
    dn.push(DnType::OrganizationName, name);
    params.distinguished_name = dn;
    params.is_ca = IsCa::ExplicitNoCa;
    params.key_usages = vec![
        KeyUsagePurpose::DigitalSignature,
        KeyUsagePurpose::ContentCommitment,
    ];
    params.extended_key_usages = vec![
        // Microsoft document signing, and id-kp-documentSigning (RFC 9336).
        ExtendedKeyUsagePurpose::Other(vec![1, 3, 6, 1, 4, 1, 311, 10, 3, 12]),
        ExtendedKeyUsagePurpose::Other(vec![1, 3, 6, 1, 5, 5, 7, 3, 36]),
    ];
    let now = OffsetDateTime::now_utc();
    params.not_before = now - time::Duration::hours(1);
    params.not_after = now + time::Duration::days(3653);
    let mut serial = [0u8; 16];
    getrandom::fill(&mut serial).map_err(|e| KeyError::Generate(e.to_string()))?;
    serial[0] &= 0x7f;
    params.serial_number = Some(SerialNumber::from_slice(&serial));
    let cert = params
        .self_signed(&key)
        .map_err(|e| KeyError::Generate(e.to_string()))?;
    let der = cert.der().to_vec();
    let info = cert_info(&der)?;
    Ok(KeyMaterial {
        pkcs8: Zeroizing::new(key.serialize_der()),
        chain: vec![der],
        info,
    })
}

/// Reads an operator's PKCS#12 file: the first private key with its
/// chain. The key must match the leaf certificate, be a supported kind,
/// and the certificate must still be valid.
///
/// # Errors
/// Why the file can't be used.
pub fn from_pkcs12(data: &[u8], password: &str) -> Result<KeyMaterial, KeyError> {
    if data.len() > 256 * 1024 {
        return Err(KeyError::BadPkcs12);
    }
    let store = std::panic::catch_unwind(|| {
        p12_keystore::KeyStore::from_pkcs12(
            data,
            password,
            p12_keystore::Pkcs12ImportPolicy::Relaxed,
        )
    })
    .map_err(|_| KeyError::BadPkcs12)?
    .map_err(|_| KeyError::BadPkcs12)?;
    let (_, chain) = store.private_key_chain().ok_or(KeyError::NoKey)?;
    let pkcs8 = Zeroizing::new(chain.key().as_der().to_vec());
    let certs: Vec<Vec<u8>> = chain.certs().iter().map(|c| c.as_der().to_vec()).collect();
    // Check it opens and matches.
    SealKey::new(&pkcs8, certs.clone())?;
    let info = cert_info(certs.first().ok_or(KeyError::NoKey)?)?;
    if info.not_after < OffsetDateTime::now_utc() {
        return Err(KeyError::Expired);
    }
    Ok(KeyMaterial {
        pkcs8,
        chain: certs,
        info,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_generated_key_opens_and_signs() {
        let m = generate("Acme IT").unwrap();
        assert!(
            m.info.subject.contains("Acme IT Document Seal"),
            "{}",
            m.info.subject
        );
        assert!(m.info.self_signed);
        assert_eq!(m.info.algorithm, "ECDSA P-256");
        let key = SealKey::new(&m.pkcs8, m.chain.clone()).unwrap();
        assert_eq!(key.digest(), Digest::Sha256);
        assert_ne!(key.sign(b"hello").len(), 0);
    }

    #[test]
    fn a_key_with_someone_elses_certificate_is_refused() {
        let a = generate("A").unwrap();
        let b = generate("B").unwrap();
        assert_eq!(
            SealKey::new(&a.pkcs8, b.chain).unwrap_err(),
            KeyError::Mismatch
        );
    }

    #[test]
    fn pkcs12_round_trip() {
        let m = generate("Acme").unwrap();
        let key = p12_keystore::PrivateKey::from_der(&m.pkcs8).unwrap();
        let cert = p12_keystore::Certificate::from_der(&m.chain[0]).unwrap();
        let mut store = p12_keystore::KeyStore::new();
        store.add_entry(
            "seal",
            p12_keystore::KeyStoreEntry::PrivateKeyChain(p12_keystore::PrivateKeyChain::new(
                b"1".to_vec(),
                key,
                vec![cert],
            )),
        );
        let p12 = store.writer("s3cret").write().unwrap();
        let got = from_pkcs12(&p12, "s3cret").unwrap();
        assert_eq!(got.info.fingerprint, m.info.fingerprint);
        assert_eq!(from_pkcs12(&p12, "wrong").err(), Some(KeyError::BadPkcs12));
    }
}
