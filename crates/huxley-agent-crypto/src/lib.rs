//! The Huxley agent's cryptography (design §6.10.3.8, ADR-120, ADR-123).
//!
//! Shared by the agent, the agent gateway, the worker and the `huxley` CLI,
//! so every side builds and checks the same bytes.
//!
//! - [`keys`]: hybrid signing keys. A signature is valid only if both its
//!   classical and its post-quantum half verify.
//! - [`signed`]: signed objects. The signature covers the exact payload
//!   bytes plus a label naming what they are, and nothing is parsed before
//!   it's verified.
//! - [`seal`]: secrets encrypted to a device with X25519 + ML-KEM-1024.
//! - [`webauthn`]: an offline check of passkey assertions, for approvals,
//!   without OpenSSL.
//! - [`approval`]: hybrid approvals, a passkey assertion plus ML-DSA-87.
//! - [`wrap`]: seeds wrapped under a passkey's PRF output.
//! - [`fingerprint`]: SHA-384 fingerprints of public keys.
//!
//! Nothing here touches the network, the database or the clock, apart from
//! the system random number generator.

pub mod approval;
pub mod fingerprint;
pub mod keys;
pub mod seal;
pub mod signed;
pub mod suite;
pub mod webauthn;
pub mod wrap;

pub use fingerprint::Fingerprint;
pub use keys::{PublicKey, SigningKey};
pub use seal::{DeviceKemKey, DeviceKemPublic, Sealed};
pub use signed::{Label, Signed};
pub use suite::{KemSuite, SignatureSuite};

/// Why a cryptographic operation failed. Verification failures say which
/// check failed, for the agent's local audit log, but never include key
/// material.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CryptoError {
    #[error("unknown or unsupported suite `{0}`")]
    UnknownSuite(String),
    #[error("suite `{0}` isn't allowed here")]
    SuiteNotAllowed(String),
    #[error("malformed {0}")]
    Malformed(&'static str),
    #[error("the {0} half of the signature doesn't verify")]
    BadSignature(&'static str),
    #[error("signed for `{found}`, expected `{expected}`")]
    WrongLabel { expected: String, found: String },
    #[error("no signature by the required key {0}")]
    MissingSignature(String),
    #[error("passkey assertion rejected: {0}")]
    Assertion(&'static str),
    #[error("can't decrypt the sealed secret")]
    Unseal,
    #[error("key material rejected: {0}")]
    BadKey(&'static str),
    #[error("the system random number generator failed")]
    Random,
}

pub type CryptoResult<T> = Result<T, CryptoError>;

/// Domain prefix for everything the agent signs, hashes into a fingerprint
/// or derives a key from, so agent material can never be confused with a
/// pack signature or anything else Huxley signs.
pub(crate) const DOMAIN: &str = "huxley-agent";

pub(crate) fn random<const N: usize>() -> CryptoResult<[u8; N]> {
    use aws_lc_rs::rand::SecureRandom as _;
    let mut out = [0u8; N];
    aws_lc_rs::rand::SystemRandom::new()
        .fill(&mut out)
        .map_err(|_| CryptoError::Random)?;
    Ok(out)
}

pub(crate) fn random_vec(len: usize) -> CryptoResult<zeroize::Zeroizing<Vec<u8>>> {
    use aws_lc_rs::rand::SecureRandom as _;
    let mut out = zeroize::Zeroizing::new(vec![0u8; len]);
    aws_lc_rs::rand::SystemRandom::new()
        .fill(&mut out)
        .map_err(|_| CryptoError::Random)?;
    Ok(out)
}

/// SHA-384, the agent's digest everywhere (§6.10.3.8).
pub fn sha384(parts: &[&[u8]]) -> [u8; 48] {
    let mut ctx = aws_lc_rs::digest::Context::new(&aws_lc_rs::digest::SHA384);
    for part in parts {
        ctx.update(part);
    }
    let mut out = [0u8; 48];
    out.copy_from_slice(ctx.finish().as_ref());
    out
}
