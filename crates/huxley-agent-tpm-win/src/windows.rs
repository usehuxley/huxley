//! The `NCrypt` calls. Every handle is owned by a [`PlatformKey`] (freed on
//! drop) or freed before returning; every buffer is a live Rust allocation
//! whose length is passed with it.
#![allow(unsafe_code)]

use windows_sys::Win32::Foundation::{NTE_BAD_KEYSET, NTE_NOT_FOUND};
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_ECCKEY_BLOB, BCRYPT_ECCPUBLIC_BLOB, BCRYPT_ECDSA_P256_ALGORITHM,
    BCRYPT_ECDSA_PUBLIC_P256_MAGIC, BCRYPT_RSAKEY_BLOB, BCRYPT_RSAPUBLIC_MAGIC,
    MS_PLATFORM_CRYPTO_PROVIDER, NCRYPT_KEY_HANDLE, NCRYPT_MACHINE_KEY_FLAG,
    NCRYPT_PCP_EKPUB_PROPERTY, NCRYPT_PROV_HANDLE, NCRYPT_SILENT_FLAG, NCryptCreatePersistedKey,
    NCryptExportKey, NCryptFinalizeKey, NCryptFreeObject, NCryptGetProperty, NCryptOpenKey,
    NCryptOpenStorageProvider, NCryptSignHash,
};

use crate::Error;

fn check(doing: &'static str, code: i32) -> Result<(), Error> {
    if code == 0 {
        Ok(())
    } else {
        Err(Error { doing, code })
    }
}

/// A NUL-terminated UTF-16 string.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The provider, freed on drop.
struct Provider(NCRYPT_PROV_HANDLE);

impl Drop for Provider {
    fn drop(&mut self) {
        // SAFETY: the handle came from NCryptOpenStorageProvider and is
        // freed once, here.
        let _ = unsafe { NCryptFreeObject(self.0) };
    }
}

/// The public part of the TPM's endorsement key (the RSA EK Windows
/// provisions), as the RSA modulus, big-endian. `None` when there's no TPM
/// or it has no endorsement key to read.
pub fn endorsement_key() -> Result<Option<Vec<u8>>, Error> {
    let mut provider: NCRYPT_PROV_HANDLE = 0;
    // SAFETY: `provider` is a valid out pointer; the provider name is a
    // static NUL-terminated wide string.
    let opened =
        unsafe { NCryptOpenStorageProvider(&raw mut provider, MS_PLATFORM_CRYPTO_PROVIDER, 0) };
    if opened != 0 {
        return Ok(None);
    }
    let provider = Provider(provider);
    let mut size = 0u32;
    // SAFETY: a live provider handle; the property name is a static wide
    // string; a null output with zero length asks for the size only, into
    // a valid out pointer.
    let sized = unsafe {
        NCryptGetProperty(
            provider.0,
            NCRYPT_PCP_EKPUB_PROPERTY,
            std::ptr::null_mut(),
            0,
            &raw mut size,
            0,
        )
    };
    if sized == NTE_NOT_FOUND {
        return Ok(None);
    }
    check("reading the endorsement key's size", sized)?;
    if size as usize > 4096 {
        return Err(Error {
            doing: "reading the endorsement key (too large)",
            code: 0,
        });
    }
    let mut blob = vec![0u8; size as usize];
    // SAFETY: the buffer is `size` bytes long and lives through the call;
    // `size` is a valid out pointer.
    let read = unsafe {
        NCryptGetProperty(
            provider.0,
            NCRYPT_PCP_EKPUB_PROPERTY,
            blob.as_mut_ptr(),
            size,
            &raw mut size,
            0,
        )
    };
    check("reading the endorsement key", read)?;
    blob.truncate(size as usize);
    crate::rsa_modulus(
        &blob,
        BCRYPT_RSAPUBLIC_MAGIC,
        std::mem::size_of::<BCRYPT_RSAKEY_BLOB>(),
    )
    .map(Some)
    .ok_or(Error {
        doing: "reading the endorsement key (not an RSA public key)",
        code: 0,
    })
}

/// The identity key in the TPM: a persisted machine key, freed on drop.
#[derive(Debug)]
pub struct PlatformKey {
    key: NCRYPT_KEY_HANDLE,
    public: Vec<u8>,
}

impl Drop for PlatformKey {
    fn drop(&mut self) {
        // SAFETY: the handle came from NCryptOpenKey or
        // NCryptCreatePersistedKey and is freed once, here (the persisted
        // key itself stays in the TPM).
        let _ = unsafe { NCryptFreeObject(self.key) };
    }
}

impl PlatformKey {
    /// Opens the machine key `name` in the TPM, making it the first time.
    /// `None` when there's no TPM to make it in.
    pub fn open_or_create(name: &str) -> Result<Option<Self>, Error> {
        let mut provider: NCRYPT_PROV_HANDLE = 0;
        // SAFETY: `provider` is a valid out pointer; the provider name is a
        // static NUL-terminated wide string.
        let opened =
            unsafe { NCryptOpenStorageProvider(&raw mut provider, MS_PLATFORM_CRYPTO_PROVIDER, 0) };
        if opened != 0 {
            // No TPM, or no provider for it: no hardware key here.
            return Ok(None);
        }
        let provider = Provider(provider);
        let name = wide(name);
        let mut key: NCRYPT_KEY_HANDLE = 0;
        // SAFETY: a live provider handle, a valid out pointer and a
        // NUL-terminated name that outlives the call.
        let found = unsafe {
            NCryptOpenKey(
                provider.0,
                &raw mut key,
                name.as_ptr(),
                0,
                NCRYPT_MACHINE_KEY_FLAG | NCRYPT_SILENT_FLAG,
            )
        };
        if found == NTE_BAD_KEYSET || found == NTE_NOT_FOUND {
            // SAFETY: as above; the algorithm is a static wide string.
            let created = unsafe {
                NCryptCreatePersistedKey(
                    provider.0,
                    &raw mut key,
                    BCRYPT_ECDSA_P256_ALGORITHM,
                    name.as_ptr(),
                    0,
                    NCRYPT_MACHINE_KEY_FLAG | NCRYPT_SILENT_FLAG,
                )
            };
            check("making the key in the TPM", created)?;
            // Own it now, so it's freed if finalizing fails.
            let pending = Self {
                key,
                public: Vec::new(),
            };
            // SAFETY: a key handle just made, not yet finalized.
            let finalized = unsafe { NCryptFinalizeKey(pending.key, NCRYPT_SILENT_FLAG) };
            check("finishing the key in the TPM", finalized)?;
            return pending.with_public().map(Some);
        }
        check("opening the key in the TPM", found)?;
        Self {
            key,
            public: Vec::new(),
        }
        .with_public()
        .map(Some)
    }

    /// Reads the public point (SEC1, uncompressed) out of the TPM.
    fn with_public(mut self) -> Result<Self, Error> {
        let mut size = 0u32;
        // SAFETY: a live key handle; a null output with zero length asks
        // for the size only, into a valid out pointer.
        let sized = unsafe {
            NCryptExportKey(
                self.key,
                0,
                BCRYPT_ECCPUBLIC_BLOB,
                std::ptr::null(),
                std::ptr::null_mut(),
                0,
                &raw mut size,
                0,
            )
        };
        check("reading the public key's size", sized)?;
        let mut blob = vec![0u8; size as usize];
        // SAFETY: the buffer is `size` bytes long and lives through the
        // call; `size` is a valid out pointer.
        let exported = unsafe {
            NCryptExportKey(
                self.key,
                0,
                BCRYPT_ECCPUBLIC_BLOB,
                std::ptr::null(),
                blob.as_mut_ptr(),
                size,
                &raw mut size,
                0,
            )
        };
        check("reading the public key", exported)?;
        blob.truncate(size as usize);
        // BCRYPT_ECCKEY_BLOB { magic, cbKey } then X and Y, little-endian
        // header fields.
        let header = std::mem::size_of::<BCRYPT_ECCKEY_BLOB>();
        let bad = Error {
            doing: "reading the public key (not a P-256 point)",
            code: 0,
        };
        if blob.len() != header + 64 {
            return Err(bad);
        }
        let magic = u32::from_le_bytes([blob[0], blob[1], blob[2], blob[3]]);
        let len = u32::from_le_bytes([blob[4], blob[5], blob[6], blob[7]]);
        if magic != BCRYPT_ECDSA_PUBLIC_P256_MAGIC || len != 32 {
            return Err(bad);
        }
        let mut point = vec![0x04];
        point.extend_from_slice(&blob[header..]);
        self.public = point;
        Ok(self)
    }

    /// The public key, an uncompressed SEC1 point.
    pub fn public_key(&self) -> &[u8] {
        &self.public
    }

    /// Signs a SHA-256 digest: the raw signature, r then s (32 bytes each).
    pub fn sign_digest(&self, digest: &[u8; 32]) -> Result<Vec<u8>, Error> {
        let mut signature = vec![0u8; 64];
        let mut written = 0u32;
        // SAFETY: a live key handle; no padding info (ECDSA); the digest
        // and the 64-byte signature buffer live through the call, with
        // their lengths; `written` is a valid out pointer.
        let signed = unsafe {
            NCryptSignHash(
                self.key,
                std::ptr::null(),
                digest.as_ptr(),
                32,
                signature.as_mut_ptr(),
                64,
                &raw mut written,
                NCRYPT_SILENT_FLAG,
            )
        };
        check("signing in the TPM", signed)?;
        signature.truncate(written as usize);
        Ok(signature)
    }
}
