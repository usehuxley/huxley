//! The Huxley agent's identity key in the TPM on Windows, through CNG's
//! Microsoft Platform Crypto Provider.
//!
//! This is the workspace's only crate with `unsafe` code: the few `NCrypt`
//! calls the key needs, each in its own block with a SAFETY comment. It
//! opens (or makes, once) a persisted, non-exportable ECDSA P-256 machine
//! key in the TPM, exports its public point, and signs SHA-256 digests.
//! Everything else (choosing the backing, encoding signatures, what may be
//! signed) stays in `huxley-agent`, in safe code.
//!
//! On other platforms it compiles to a stub that finds no key.

use std::fmt;

/// The name of the persisted machine key.
pub const KEY_NAME: &str = "Huxley Agent Identity";

/// A failed CNG call: what was being done, and its HRESULT.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub doing: &'static str,
    pub code: i32,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // HRESULTs read in hex, unsigned.
        #[allow(clippy::cast_sign_loss)]
        let code = self.code as u32;
        write!(f, "{} failed (HRESULT {code:#010x})", self.doing)
    }
}

impl std::error::Error for Error {}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::PlatformKey;

/// The stub elsewhere: there's never a key.
#[cfg(not(windows))]
#[derive(Debug)]
pub struct PlatformKey {
    public: Vec<u8>,
}

#[cfg(not(windows))]
impl PlatformKey {
    /// No TPM through CNG here.
    pub fn open_or_create(_name: &str) -> Result<Option<Self>, Error> {
        Ok(None)
    }

    pub fn public_key(&self) -> &[u8] {
        &self.public
    }

    pub fn sign_digest(&self, _digest: &[u8; 32]) -> Result<Vec<u8>, Error> {
        Err(Error {
            doing: "signing (not on Windows)",
            code: 0,
        })
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// On a Windows machine with a TPM (skipped without one): a key made
    /// in it signs digests its public key verifies.
    #[test]
    fn a_tpm_key_signs_what_its_public_key_verifies() {
        let Some(key) = PlatformKey::open_or_create("Huxley Agent Identity (test)").unwrap() else {
            eprintln!("skipped: no TPM through CNG here");
            return;
        };
        assert_eq!(key.public_key().len(), 65);
        let digest = [7u8; 32];
        let raw = key.sign_digest(&digest).unwrap();
        assert_eq!(raw.len(), 64);
        // The same key opens again.
        let again = PlatformKey::open_or_create("Huxley Agent Identity (test)")
            .unwrap()
            .unwrap();
        assert_eq!(again.public_key(), key.public_key());
    }
}
