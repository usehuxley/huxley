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
    /// Where the identity key is held, fixed once chosen: the certificate
    /// is bound to it.
    #[serde(default)]
    pub identity_backing: Option<crate::identity::Backing>,
    /// The identity key's public key (base64url SEC1 point), to notice a
    /// hardware key that changed (a cleared TPM makes a new one).
    #[serde(default)]
    pub identity_public: Option<String>,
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
    /// The root pinned now (`<suite>:<base64url>`): the config's, or the
    /// next root after a rotation.
    #[serde(default)]
    pub pinned_root: Option<String>,
    /// The policy accepted last, as signed, and its version.
    #[serde(default)]
    pub policy: Option<huxley_agent_crypto::Signed>,
    #[serde(default)]
    pub policy_version: Option<u64>,
    /// Task nonces seen, with when they expire: a task is accepted once.
    #[serde(default)]
    pub nonces: std::collections::BTreeMap<String, i64>,
    /// Accepted tasks waiting for the exec process (secrets still sealed).
    #[serde(default)]
    pub pending_runs: Vec<PendingRun>,
    /// Runs handed to the exec process and not finished.
    #[serde(default)]
    pub in_flight: Vec<uuid::Uuid>,
    /// Reports for the gateway, oldest first.
    #[serde(default)]
    pub reports: Vec<crate::ipc::TaskReport>,
    /// What the update repository is trusted for (TUF).
    #[serde(default)]
    pub update: Option<huxley_agent_proto::update::Trusted>,
    #[serde(default)]
    pub update_download: Option<crate::update::Download>,
    #[serde(default)]
    pub pending_install: Option<crate::update::PendingInstall>,
    /// Relays Huxley pushed for this device's client (sc-249), tried after
    /// the config's own. Kept so a restart without the gateway still has
    /// them.
    #[serde(default)]
    pub pushed_relays: Vec<String>,
    /// Tunnel request nonces seen, with when they expire (ADR-151): a
    /// request opens one tunnel, once.
    #[serde(default)]
    pub tunnel_nonces: std::collections::BTreeMap<String, i64>,
    /// Discovery job nonces seen, with when they expire (ADR-158): a job
    /// runs once.
    #[serde(default)]
    pub scan_nonces: std::collections::BTreeMap<String, i64>,
    /// The tunnel allowlist Huxley pushed for this device's client, as
    /// verified (its version only ever goes up).
    #[serde(default)]
    pub pushed_tunnels: Option<crate::ipc::PushedTunnels>,
    /// The newest pushed allowlist version Huxley said it serves (sc-370):
    /// an older one is refused, and tunnels wait until one at least this
    /// new is held. Only goes up.
    #[serde(default)]
    pub tunnel_allowlist_floor: Option<u64>,
}

/// An accepted task, waiting to run.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingRun {
    pub task_id: uuid::Uuid,
    pub language: String,
    pub source: String,
    pub source_sha384: String,
    pub parameters: serde_json::Value,
    pub secrets: Option<huxley_agent_crypto::Sealed>,
    /// The secret slots the approved statement declares: the only names
    /// the opened secrets may carry.
    #[serde(default)]
    pub secret_slots: Vec<String>,
    pub limits: huxley_agent_proto::task::Limits,
    pub run_as: String,
    pub expires_at: i64,
}

#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
}

/// Key files on Windows are also encrypted with DPAPI for the account the
/// core runs as (SYSTEM): only that account on this machine can read them.
/// Elsewhere the file's permissions (0600, root) do that job.
#[cfg_attr(not(windows), allow(clippy::unnecessary_wraps))] // DPAPI can fail
fn protect(bytes: &[u8]) -> std::io::Result<Vec<u8>> {
    #[cfg(windows)]
    {
        windows_dpapi::encrypt_data(bytes, windows_dpapi::Scope::User, Some(b"huxley-agent"))
            .map_err(|e| std::io::Error::other(e.to_string()))
    }
    #[cfg(not(windows))]
    {
        Ok(bytes.to_vec())
    }
}

#[cfg_attr(not(windows), allow(clippy::unnecessary_wraps))] // DPAPI can fail
fn unprotect(bytes: &[u8]) -> std::io::Result<Zeroizing<Vec<u8>>> {
    #[cfg(windows)]
    {
        windows_dpapi::decrypt_data(bytes, windows_dpapi::Scope::User, Some(b"huxley-agent"))
            .map(Zeroizing::new)
            .map_err(|e| std::io::Error::other(e.to_string()))
    }
    #[cfg(not(windows))]
    {
        Ok(Zeroizing::new(bytes.to_vec()))
    }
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
        match std::fs::read(&path) {
            Ok(bytes) => {
                let plain = unprotect(&bytes)?;
                let pem = std::str::from_utf8(&plain)
                    .map_err(|_| anyhow::anyhow!("identity.key isn't readable"))?;
                Ok(rcgen::KeyPair::from_pem(pem)?)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
                write_private(
                    &path,
                    &protect(Zeroizing::new(key.serialize_pem()).as_bytes())?,
                )?;
                Ok(key)
            }
            Err(e) => Err(e.into()),
        }
    }

    /// The hybrid KEM key (x25519+ml-kem-1024), made on first use.
    pub fn kem_key(&self) -> anyhow::Result<DeviceKemKey> {
        let path = self.path("kem.key");
        match std::fs::read(&path) {
            Ok(bytes) => Ok(DeviceKemKey::from_bytes(&unprotect(&bytes)?)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let key = DeviceKemKey::generate()?;
                write_private(&path, &protect(&key.to_bytes()?)?)?;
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
