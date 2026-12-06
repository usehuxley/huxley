//! What the core keeps on disk, in its state directory (root only, 0700):
//! the identity key, the hybrid KEM key, the device's enrolment state and
//! certificate, and the local audit log. Hardware-backed keys (TPM, Secure
//! Enclave) replace the key files in a later slice; the rest stays.

use std::path::{Path, PathBuf};

use huxley_agent_crypto::DeviceKemKey;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct State {
    pub device_id: Option<Uuid>,
    pub org_id: Option<Uuid>,
    /// Proves this device made its enrolment; spent with the first
    /// certificate.
    pub poll_secret: Option<String>,
    /// pending, active, quarantined, revoked or rejected.
    pub status: Option<String>,
    pub cert_pem: Option<String>,
    pub cert_expires_at: Option<i64>,
    /// The CA bundle trusted for the gateway now (starts as the install's).
    pub ca_pem: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp)?;
        std::io::Write::write_all(&mut file, bytes)?;
        file.sync_all()?;
    }
    std::fs::rename(tmp, path)
}

impl Store {
    /// Opens (creating, 0700) the state directory.
    pub fn open(dir: &Path) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self {
            dir: dir.to_owned(),
        })
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// The identity key (ECDSA P-256, PKCS#8 PEM), made on first use.
    pub fn identity_key(&self) -> anyhow::Result<rcgen::KeyPair> {
        let path = self.path("identity.key");
        match std::fs::read_to_string(&path) {
            Ok(pem) => Ok(rcgen::KeyPair::from_pem(&Zeroizing::new(pem))?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
                write_private(&path, Zeroizing::new(key.serialize_pem()).as_bytes())?;
                Ok(key)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// The hybrid KEM key (x25519+ml-kem-1024), made on first use.
    pub fn kem_key(&self) -> anyhow::Result<DeviceKemKey> {
        let path = self.path("kem.key");
        match std::fs::read(&path) {
            Ok(bytes) => Ok(DeviceKemKey::from_bytes(&Zeroizing::new(bytes))?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let key = DeviceKemKey::generate()?;
                write_private(&path, &key.to_bytes()?)?;
                Ok(key)
            }
            Err(e) => Err(e.into()),
        }
    }

    pub fn load(&self) -> anyhow::Result<State> {
        match std::fs::read(self.path("state.json")) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn save(&self, state: &State) -> anyhow::Result<()> {
        write_private(&self.path("state.json"), &serde_json::to_vec_pretty(state)?)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_persist_and_files_are_private() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("state")).unwrap();
        let a = store.identity_key().unwrap();
        let b = store.identity_key().unwrap();
        assert_eq!(a.public_key_raw(), b.public_key_raw());
        let k1 = store.kem_key().unwrap().public().unwrap();
        let k2 = store.kem_key().unwrap().public().unwrap();
        assert_eq!(k1, k2);
        let state = State {
            status: Some("pending".into()),
            ..State::default()
        };
        store.save(&state).unwrap();
        assert_eq!(store.load().unwrap().status.as_deref(), Some("pending"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            for f in ["identity.key", "kem.key", "state.json"] {
                let mode = std::fs::metadata(store.path(f))
                    .unwrap()
                    .permissions()
                    .mode();
                assert_eq!(mode & 0o077, 0, "{f} is readable by others");
            }
        }
    }
}
