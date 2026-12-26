//! The agent CA (§6.10.5.2): ECDSA P-384, separate from the runner CA, so
//! an agent certificate can never be used at the runner gateway or the
//! reverse. Its key is kept sealed by the caller ([`crate::registry`]).

use rcgen::{
    BasicConstraints, CertificateParams, CertificateSigningRequestParams, DistinguishedName,
    DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair, KeyUsagePurpose,
    PKCS_ECDSA_P256_SHA256, PKCS_ECDSA_P384_SHA384, PublicKeyData as _, SanType, SerialNumber,
};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

/// How long a device certificate is valid (like runners).
pub const DEVICE_CERT_DAYS: i64 = 7;
/// How long the gateway's server certificate is valid.
pub const SERVER_CERT_DAYS: i64 = 90;
/// How long a CA is valid; a new one takes over after a year.
pub const CA_DAYS: i64 = 730;

#[derive(Debug, thiserror::Error)]
pub enum CaError {
    #[error("certificate error: {0}")]
    Rcgen(#[from] rcgen::Error),
    #[error("{0}")]
    Invalid(String),
}

pub struct NewCa {
    pub cert_pem: String,
    pub key_pem: String,
    pub not_after: OffsetDateTime,
}

impl std::fmt::Debug for NewCa {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewCa").finish_non_exhaustive()
    }
}

/// A self-signed P-384 CA named with its date.
pub fn create() -> Result<NewCa, CaError> {
    let key = KeyPair::generate_for(&PKCS_ECDSA_P384_SHA384)?;
    let mut params = CertificateParams::default();
    let mut name = DistinguishedName::new();
    let now = OffsetDateTime::now_utc();
    name.push(
        DnType::CommonName,
        format!("Huxley Agent CA {}", now.date()),
    );
    params.distinguished_name = name;
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    params.not_before = now - Duration::hours(1);
    params.not_after = now + Duration::days(CA_DAYS);
    let not_after = params.not_after;
    let cert = params.self_signed(&key)?;
    Ok(NewCa {
        cert_pem: cert.pem(),
        key_pem: key.serialize_pem(),
        not_after,
    })
}

pub struct Ca {
    issuer: Issuer<'static, KeyPair>,
    pub cert_pem: String,
}

impl std::fmt::Debug for Ca {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ca").finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub struct Issued {
    pub cert_pem: String,
    /// The serial as `x509-parser` prints it (`raw_serial_as_string`).
    pub serial: String,
    pub expires_at: OffsetDateTime,
}

pub struct ServerCert {
    pub cert_pem: String,
    pub key_pem: String,
    pub expires_at: OffsetDateTime,
}

impl std::fmt::Debug for ServerCert {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerCert")
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// A parsed, signature-checked CSR and the hash of its key.
pub struct Csr {
    params: CertificateSigningRequestParams,
    /// SHA-256 of the `SubjectPublicKeyInfo`.
    pub key_hash: Vec<u8>,
}

impl std::fmt::Debug for Csr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Csr").finish_non_exhaustive()
    }
}

/// Parses a device CSR. Only ECDSA P-256 (hardware-backed keys) and P-384
/// identity keys are accepted.
pub fn parse_csr(csr_pem: &str) -> Result<Csr, CaError> {
    if csr_pem.len() > 8 * 1024 {
        return Err(CaError::Invalid(
            "certificate signing request too large".into(),
        ));
    }
    let params = CertificateSigningRequestParams::from_pem(csr_pem)
        .map_err(|e| CaError::Invalid(format!("not a certificate signing request: {e}")))?;
    let alg = params.public_key.algorithm();
    if alg != &PKCS_ECDSA_P256_SHA256 && alg != &PKCS_ECDSA_P384_SHA384 {
        return Err(CaError::Invalid(
            "the identity key must be ECDSA P-256 or P-384".into(),
        ));
    }
    let spki = params.public_key.subject_public_key_info();
    let key_hash = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &spki)
        .as_ref()
        .to_vec();
    Ok(Csr { params, key_hash })
}

/// A random 128-bit serial. rcgen otherwise derives the serial from the
/// public key, and renewals reuse the key: the old certificate would keep
/// matching the device's current serial.
fn random_serial() -> SerialNumber {
    use aws_lc_rs::rand::SecureRandom as _;
    let mut bytes = [0u8; 16];
    aws_lc_rs::rand::SystemRandom::new()
        .fill(&mut bytes)
        .expect("the OS random source works");
    bytes[0] &= 0x7f; // positive
    bytes[0] |= 0x01; // no leading zero byte
    SerialNumber::from_slice(&bytes)
}

/// The URI SAN of the certificate the Huxley server presents to the
/// gateway's tunnel broker (ADR-151). No device certificate carries it.
pub const BROKER_CLIENT_URI: &str = "urn:huxley:tunnel-broker-client";
/// How long a broker client certificate is good for.
pub const BROKER_CLIENT_DAYS: i64 = 7;

/// The URI SAN a device certificate carries.
pub fn device_uri(org_id: Uuid, device_id: Uuid) -> String {
    format!("urn:huxley:agent:{org_id}:{device_id}")
}

impl Ca {
    pub fn load(cert_pem: &str, key_pem: &str) -> Result<Self, CaError> {
        let key = KeyPair::from_pem(key_pem)?;
        let issuer = Issuer::from_ca_cert_pem(cert_pem, key)?;
        Ok(Self {
            issuer,
            cert_pem: cert_pem.to_owned(),
        })
    }

    /// A client certificate binding {device, org} to the CSR's key. The
    /// CSR's own names and extensions are replaced.
    pub fn issue_device(&self, csr: Csr, org_id: Uuid, device_id: Uuid) -> Result<Issued, CaError> {
        let mut params = csr.params;
        let mut name = DistinguishedName::new();
        name.push(DnType::CommonName, device_id.to_string());
        params.params.distinguished_name = name;
        params.params.subject_alt_names = vec![SanType::URI(
            device_uri(org_id, device_id)
                .try_into()
                .map_err(|_| CaError::Invalid("device uri".into()))?,
        )];
        params.params.is_ca = IsCa::ExplicitNoCa;
        params.params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
        params.params.custom_extensions = Vec::new();
        params.params.serial_number = Some(random_serial());
        let now = OffsetDateTime::now_utc();
        params.params.not_before = now - Duration::minutes(5);
        params.params.not_after = now + Duration::days(DEVICE_CERT_DAYS);
        let expires_at = params.params.not_after;
        let cert = params.signed_by(&self.issuer)?;
        let serial = crate::registry::serial_of(cert.der())
            .ok_or_else(|| CaError::Invalid("issued certificate unreadable".into()))?;
        Ok(Issued {
            cert_pem: cert.pem(),
            serial,
            expires_at,
        })
    }

    /// The gateway's server certificate (P-384) for `hosts`.
    pub fn issue_server(&self, hosts: &[String]) -> Result<ServerCert, CaError> {
        let key = KeyPair::generate_for(&PKCS_ECDSA_P384_SHA384)?;
        let mut params = CertificateParams::new(hosts.to_vec())?;
        let mut name = DistinguishedName::new();
        name.push(DnType::CommonName, "Huxley Agent gateway");
        params.distinguished_name = name;
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        params.serial_number = Some(random_serial());
        let now = OffsetDateTime::now_utc();
        params.not_before = now - Duration::minutes(5);
        params.not_after = now + Duration::days(SERVER_CERT_DAYS);
        let expires_at = params.not_after;
        let cert = params.signed_by(&key, &self.issuer)?;
        Ok(ServerCert {
            cert_pem: cert.pem(),
            key_pem: key.serialize_pem(),
            expires_at,
        })
    }
}

impl Ca {
    /// The Huxley server's client certificate (P-384) for the gateway's
    /// tunnel broker: [`BROKER_CLIENT_URI`] and client authentication only.
    pub fn issue_broker_client(&self) -> Result<ServerCert, CaError> {
        let key = KeyPair::generate_for(&PKCS_ECDSA_P384_SHA384)?;
        let mut params = CertificateParams::default();
        let mut name = DistinguishedName::new();
        name.push(DnType::CommonName, "Huxley tunnel broker client");
        params.distinguished_name = name;
        params.subject_alt_names = vec![SanType::URI(
            BROKER_CLIENT_URI
                .try_into()
                .map_err(|_| CaError::Invalid("broker uri".into()))?,
        )];
        params.is_ca = IsCa::ExplicitNoCa;
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
        params.serial_number = Some(random_serial());
        let now = OffsetDateTime::now_utc();
        params.not_before = now - Duration::minutes(5);
        params.not_after = now + Duration::days(BROKER_CLIENT_DAYS);
        let expires_at = params.not_after;
        let cert = params.signed_by(&key, &self.issuer)?;
        Ok(ServerCert {
            cert_pem: cert.pem(),
            key_pem: key.serialize_pem(),
            expires_at,
        })
    }
}

/// A device identity key (P-256) and its CSR: the agent side of enrolment,
/// for software keys and tests. Hardware-backed keys make their CSR in the
/// platform key store.
pub fn device_key_and_csr() -> Result<(String, String), CaError> {
    let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)?;
    let csr = CertificateParams::default().serialize_request(&key)?;
    Ok((key.serialize_pem(), csr.pem()?))
}

/// A CSR for an existing key (renewal).
pub fn csr_for_key(key_pem: &str) -> Result<String, CaError> {
    let key = KeyPair::from_pem(key_pem)?;
    Ok(CertificateParams::default()
        .serialize_request(&key)?
        .pem()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issues_device_certificates_with_the_binding() {
        let new = create().unwrap();
        let ca = Ca::load(&new.cert_pem, &new.key_pem).unwrap();
        let (key, csr) = device_key_and_csr().unwrap();
        let parsed = parse_csr(&csr).unwrap();
        let hash = parsed.key_hash.clone();
        let (org, dev) = (Uuid::now_v7(), Uuid::now_v7());
        let issued = ca.issue_device(parsed, org, dev).unwrap();
        let der = rustls::pki_types::CertificateDer::from(pem_der(&issued.cert_pem));
        let (_, cert) = x509_parser::parse_x509_certificate(&der).unwrap();
        assert_eq!(cert.raw_serial_as_string(), issued.serial);
        let uris: Vec<String> = cert
            .subject_alternative_name()
            .unwrap()
            .unwrap()
            .value
            .general_names
            .iter()
            .filter_map(|n| match n {
                x509_parser::extensions::GeneralName::URI(u) => Some((*u).to_owned()),
                _ => None,
            })
            .collect();
        assert_eq!(uris, vec![device_uri(org, dev)]);
        // Renewal CSRs for the same key hash the same, but get a new serial.
        let again = parse_csr(&csr_for_key(&key).unwrap()).unwrap();
        assert_eq!(again.key_hash, hash);
        assert_ne!(
            ca.issue_device(again, org, dev).unwrap().serial,
            issued.serial
        );
    }

    #[test]
    fn rsa_and_garbage_csrs_are_refused() {
        assert!(parse_csr("nope").is_err());
        let rsa = KeyPair::generate_for(&rcgen::PKCS_ED25519).unwrap();
        let csr = CertificateParams::default()
            .serialize_request(&rsa)
            .unwrap()
            .pem()
            .unwrap();
        assert!(parse_csr(&csr).is_err());
    }

    pub(crate) fn pem_der(pem: &str) -> Vec<u8> {
        use base64::Engine as _;
        let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
        base64::engine::general_purpose::STANDARD
            .decode(body)
            .unwrap()
    }
}
