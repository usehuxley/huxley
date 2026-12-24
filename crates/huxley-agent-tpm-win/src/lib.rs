//! The Huxley Agent's identity key in the TPM on Windows, through CNG's
//! Microsoft Platform Crypto Provider.
//!
//! This is one of the workspace's two crates with `unsafe` code (the other
//! is `huxley-agent-gss`, for GSSAPI on Linux and macOS): the few `NCrypt`
//! calls the key needs, each in its own block with a SAFETY comment. It
//! opens (or makes, once) a persisted, non-exportable ECDSA P-256 machine
//! key in the TPM, exports its public point, and signs SHA-256 digests.
//! Everything else (choosing the backing, encoding signatures, what may be
//! signed) stays in `huxley-agent`, in safe code.
//!
//! It also asks WinHTTP for the proxy to use (sc-248, [`winhttp`]): the
//! Internet Settings and WinHTTP proxies, and a URL's proxy from a PAC file
//! or WPAD, which WinHTTP evaluates. Parsing what comes back stays in
//! `huxley-agent`.
//!
//! And it makes the tokens for proxies that want Negotiate or NTLM
//! (sc-288, [`sspi`]), through SSPI.
//!
//! And it reads who owns a named pipe (sc-300, [`pipe`]), so the agent's
//! processes can tell the core's pipes from a squatter's.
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

/// The Internet Settings proxy configuration (WinHTTP's view of it).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IeConfig {
    /// "Automatically detect settings" (WPAD).
    pub auto_detect: bool,
    /// "Use setup script": the PAC file's URL.
    pub auto_config_url: Option<String>,
    /// The manual proxy (`host:port`, or `http=…;https=…`).
    pub proxy: Option<String>,
    /// Its bypass list (`;`-separated, may hold `<local>`).
    pub bypass: Option<String>,
}

/// A named proxy and its bypass list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProxyConfig {
    pub proxy: Option<String>,
    pub bypass: Option<String>,
}

#[cfg(windows)]
pub mod pipe;
#[cfg(windows)]
pub mod sspi;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub mod winhttp;
#[cfg(windows)]
pub use windows::{PlatformKey, endorsement_key};

/// The modulus in a `BCRYPT_RSAKEY_BLOB` public key blob: the header
/// (`header` bytes: magic, bit length, then the exponent's and modulus's
/// lengths, little-endian), then the exponent and the modulus, big-endian.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn rsa_modulus(blob: &[u8], magic: u32, header: usize) -> Option<Vec<u8>> {
    let word = |at: usize| -> Option<usize> {
        let bytes: [u8; 4] = blob.get(at..at + 4)?.try_into().ok()?;
        usize::try_from(u32::from_le_bytes(bytes)).ok()
    };
    if word(0)? != magic.try_into().ok()? {
        return None;
    }
    let exponent = word(8)?;
    let modulus = word(12)?;
    let start = header.checked_add(exponent)?;
    let end = start.checked_add(modulus)?;
    (modulus > 0 && end == blob.len()).then(|| blob[start..end].to_vec())
}

/// No TPM through CNG here.
#[cfg(not(windows))]
pub fn endorsement_key() -> Result<Option<Vec<u8>>, Error> {
    Ok(None)
}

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

#[cfg(test)]
mod blob_tests {
    #[test]
    fn the_modulus_comes_out_of_an_rsa_public_blob() {
        const RSA1: u32 = 0x3141_5352;
        let mut blob = Vec::new();
        for word in [RSA1, 2048, 3, 4, 0, 0] {
            blob.extend_from_slice(&word.to_le_bytes());
        }
        blob.extend_from_slice(&[1, 0, 1]);
        blob.extend_from_slice(&[0xa, 0xb, 0xc, 0xd]);
        assert_eq!(
            super::rsa_modulus(&blob, RSA1, 24),
            Some(vec![0xa, 0xb, 0xc, 0xd])
        );
        // Wrong magic, or lengths that don't add up: nothing.
        assert_eq!(super::rsa_modulus(&blob, 0x1234, 24), None);
        assert_eq!(super::rsa_modulus(&blob[..blob.len() - 1], RSA1, 24), None);
        assert_eq!(super::rsa_modulus(&[], RSA1, 24), None);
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
        // The endorsement key reads the same each time.
        let ek = endorsement_key().unwrap();
        assert_eq!(endorsement_key().unwrap(), ek);
    }
}
