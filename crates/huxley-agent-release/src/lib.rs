//! The agent's update repository and release signatures (design §6.10.6,
//! §6.10.7), on disk:
//!
//! ```text
//! repo/
//!   1.root.json 2.root.json …   every root, signed offline (huxley-root tuf-sign)
//!   timestamp.json snapshot.json targets.json
//!   targets/<file>              the release files
//! ```
//!
//! The online roles' keys are files (CI secrets); the root's is never
//! here: `root-draft` writes an unsigned root for the offline root holder
//! to sign, and `root-add` checks the signed one against the chain before
//! keeping it. Every artifact can also carry a detached
//! `ed25519+ml-dsa-87` signature (`<file>.hxsig`), which Linux packages and
//! `huxley agent verify` check.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail, ensure};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use huxley_agent_crypto::{Label, PublicKey, SignatureSuite, Signed, SigningKey, sha384};
use huxley_agent_proto::update::{
    RoleKeys, Roles, Root, Snapshot, Target, Targets, Timestamp, Trusted, meta_ref, sign,
};
use serde::{Deserialize, Serialize};

const DAY: i64 = 86_400;
/// How long online metadata lasts by default.
pub const TIMESTAMP_DAYS: i64 = 7;
pub const SNAPSHOT_DAYS: i64 = 30;
pub const TARGETS_DAYS: i64 = 90;

fn now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

fn b64_sha384(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(sha384(&[bytes]))
}

/// An online role key, as a file: the suite and the seeds.
#[derive(Serialize, Deserialize)]
struct KeyFile {
    suite: String,
    seeds: String,
}

/// Makes an online role key (`ed25519+ml-dsa-87`), writes it (0600), and
/// returns its public key.
pub fn keygen(out: &Path) -> anyhow::Result<PublicKey> {
    ensure!(!out.exists(), "{} exists already", out.display());
    let key = SigningKey::generate(SignatureSuite::Ed25519MlDsa87)?;
    let file = KeyFile {
        suite: key.suite().id().into(),
        seeds: URL_SAFE_NO_PAD.encode(key.seeds()),
    };
    write_private(out, &serde_json::to_vec_pretty(&file)?)?;
    Ok(key.public())
}

fn write_private(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    std::fs::write(path, bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Reads an online role key file.
pub fn load_key(path: &Path) -> anyhow::Result<SigningKey> {
    let file: KeyFile = serde_json::from_slice(
        &std::fs::read(path).with_context(|| format!("reading {}", path.display()))?,
    )?;
    let suite: SignatureSuite = file.suite.parse()?;
    Ok(SigningKey::from_seeds(
        suite,
        &URL_SAFE_NO_PAD.decode(file.seeds)?,
    )?)
}

/// The repository on disk.
#[derive(Debug, Clone)]
pub struct Repo {
    pub dir: PathBuf,
}

impl Repo {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn read_signed(&self, name: &str) -> anyhow::Result<Signed> {
        Ok(serde_json::from_slice(
            &std::fs::read(self.path(name)).with_context(|| format!("reading {name}"))?,
        )?)
    }

    fn write_signed(&self, name: &str, signed: &Signed) -> anyhow::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        std::fs::write(
            self.path(name),
            huxley_agent_proto::update::file_bytes(signed),
        )?;
        Ok(())
    }

    /// Every root, oldest first.
    pub fn roots(&self) -> anyhow::Result<Vec<Signed>> {
        let mut out = Vec::new();
        for version in 1.. {
            let name = format!("{version}.root.json");
            if !self.path(&name).exists() {
                break;
            }
            out.push(self.read_signed(&name)?);
        }
        Ok(out)
    }

    /// The newest root, checked from the first along the chain.
    pub fn trusted(&self) -> anyhow::Result<Trusted> {
        let roots = self.roots()?;
        let first = roots
            .first()
            .ok_or_else(|| anyhow::anyhow!("no 1.root.json yet"))?;
        let mut trusted = Trusted::from_pinned(first)?;
        trusted.update_root(&roots[1..], now())?;
        Ok(trusted)
    }

    /// An unsigned root (version one up) naming the role keys, for the
    /// offline root holder to sign. `root_keys` and `threshold` are the
    /// root role's.
    pub fn root_draft(
        &self,
        root_keys: &[PublicKey],
        root_threshold: u32,
        online: &[(&str, PublicKey)],
        days: i64,
    ) -> anyhow::Result<Root> {
        let version = u64::try_from(self.roots()?.len())? + 1;
        let mut keys = BTreeMap::new();
        let mut role = |key: &PublicKey| {
            let fp = key.fingerprint().to_string();
            keys.insert(fp.clone(), key.clone());
            fp
        };
        let root_role = RoleKeys {
            keys: root_keys.iter().map(&mut role).collect(),
            threshold: root_threshold,
        };
        let find = |name: &str| {
            online
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, k)| k.clone())
                .ok_or_else(|| anyhow::anyhow!("no {name} key"))
        };
        let (ts, snap, tg) = (find("timestamp")?, find("snapshot")?, find("targets")?);
        Ok(Root {
            kind: "root".into(),
            version,
            expires: now() + days * DAY,
            roles: Roles {
                root: root_role,
                timestamp: RoleKeys {
                    keys: vec![role(&ts)],
                    threshold: 1,
                },
                snapshot: RoleKeys {
                    keys: vec![role(&snap)],
                    threshold: 1,
                },
                targets: RoleKeys {
                    keys: vec![role(&tg)],
                    threshold: 1,
                },
            },
            keys,
        })
    }

    /// Keeps a signed root after checking it continues the chain (or is a
    /// valid first root).
    pub fn root_add(&self, signed: &Signed) -> anyhow::Result<u64> {
        let roots = self.roots()?;
        let version = if roots.is_empty() {
            Trusted::from_pinned(signed)?.root.version
        } else {
            let mut trusted = self.trusted()?;
            trusted.update_root(std::slice::from_ref(signed), now())?;
            trusted.root.version
        };
        ensure!(
            version == u64::try_from(roots.len())? + 1,
            "expected root version {}, got {version}",
            roots.len() + 1
        );
        self.write_signed(&format!("{version}.root.json"), signed)?;
        Ok(version)
    }

    fn current_targets(&self) -> anyhow::Result<Targets> {
        if !self.path("targets.json").exists() {
            return Ok(Targets {
                kind: "targets".into(),
                version: 0,
                expires: 0,
                targets: BTreeMap::new(),
            });
        }
        let signed = self.read_signed("targets.json")?;
        Ok(serde_json::from_slice(&signed.unverified_payload()?)?)
    }

    fn version_of<T: serde::de::DeserializeOwned>(
        &self,
        name: &str,
        get: fn(&T) -> u64,
    ) -> anyhow::Result<u64> {
        if !self.path(name).exists() {
            return Ok(0);
        }
        let signed = self.read_signed(name)?;
        Ok(get(&serde_json::from_slice(&signed.unverified_payload()?)?))
    }

    /// Adds a release file: copies it in, and signs new targets, snapshot
    /// and timestamp metadata.
    pub fn add(
        &self,
        file: &Path,
        version: &str,
        platform: &str,
        keys: &OnlineKeys,
    ) -> anyhow::Result<String> {
        ensure!(
            huxley_agent_proto::update::parse_version(version).is_some(),
            "the version is major.minor.patch"
        );
        let bytes = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
        let name = file
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| anyhow::anyhow!("the file needs a name"))?
            .to_owned();
        ensure!(
            huxley_agent_proto::update::plain_name(&name),
            "a plain file name, please: letters, digits, '.', '-', '_' and '+'"
        );
        std::fs::create_dir_all(self.path("targets"))?;
        std::fs::write(self.path("targets").join(&name), &bytes)?;
        let mut targets = self.current_targets()?;
        targets.targets.insert(
            name.clone(),
            Target {
                length: bytes.len() as u64,
                sha384: b64_sha384(&bytes),
                version: version.into(),
                platform: platform.into(),
            },
        );
        targets.version += 1;
        targets.expires = now() + TARGETS_DAYS * DAY;
        let signed = sign::targets(&targets, &[&keys.targets]);
        self.write_signed("targets.json", &signed)?;
        self.snapshot(&keys.snapshot, &keys.timestamp)?;
        Ok(name)
    }

    /// Signs a new snapshot (naming the current targets) and timestamp.
    pub fn snapshot(
        &self,
        snapshot_key: &SigningKey,
        timestamp_key: &SigningKey,
    ) -> anyhow::Result<()> {
        let targets = self.read_signed("targets.json")?;
        let targets_version = self.current_targets()?.version;
        let version = self.version_of::<Snapshot>("snapshot.json", |s| s.version)? + 1;
        let snapshot = sign::snapshot(
            &Snapshot {
                kind: "snapshot".into(),
                version,
                expires: now() + SNAPSHOT_DAYS * DAY,
                targets: meta_ref(targets_version, &targets),
            },
            &[snapshot_key],
        );
        self.write_signed("snapshot.json", &snapshot)?;
        self.timestamp(timestamp_key)
    }

    /// Signs a new timestamp naming the current snapshot (run often: it
    /// expires in a week).
    pub fn timestamp(&self, key: &SigningKey) -> anyhow::Result<()> {
        let snapshot = self.read_signed("snapshot.json")?;
        let snapshot_version = self.version_of::<Snapshot>("snapshot.json", |s| s.version)?;
        let version = self.version_of::<Timestamp>("timestamp.json", |t| t.version)? + 1;
        let timestamp = sign::timestamp(
            &Timestamp {
                kind: "timestamp".into(),
                version,
                expires: now() + TIMESTAMP_DAYS * DAY,
                snapshot: meta_ref(snapshot_version, &snapshot),
            },
            &[key],
        );
        self.write_signed("timestamp.json", &timestamp)
    }

    /// Checks the whole repository as an agent would, from the first root:
    /// the chain, the metadata, and every file. Returns the targets.
    pub fn check(&self) -> anyhow::Result<Targets> {
        let trusted = self.trusted()?;
        let (_, targets) = trusted.refresh(
            &self.read_signed("timestamp.json")?,
            &self.read_signed("snapshot.json")?,
            &self.read_signed("targets.json")?,
            now(),
        )?;
        for name in targets.targets.keys() {
            let bytes = std::fs::read(self.path("targets").join(name))
                .with_context(|| format!("reading targets/{name}"))?;
            targets.verify_file(name, &bytes)?;
        }
        Ok(targets)
    }
}

/// The online roles' keys.
#[derive(Debug)]
pub struct OnlineKeys {
    pub timestamp: SigningKey,
    pub snapshot: SigningKey,
    pub targets: SigningKey,
}

/// What a detached release signature covers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseStatement {
    pub name: String,
    pub length: u64,
    pub sha384: String,
}

/// Signs `file` with a release key; writes `<file>.hxsig`.
pub fn sign_file(file: &Path, key: &SigningKey) -> anyhow::Result<PathBuf> {
    let bytes = std::fs::read(file)?;
    let statement = ReleaseStatement {
        name: file
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_owned(),
        length: bytes.len() as u64,
        sha384: b64_sha384(&bytes),
    };
    let signed = Signed::sign(Label::Release, &serde_json::to_vec(&statement)?, &[key])?;
    let mut out = file.as_os_str().to_owned();
    out.push(".hxsig");
    let out = PathBuf::from(out);
    std::fs::write(&out, serde_json::to_vec_pretty(&signed)?)?;
    Ok(out)
}

/// Checks `file` against `<file>.hxsig` and a release public key.
pub fn verify_file(file: &Path, key: &PublicKey) -> anyhow::Result<ReleaseStatement> {
    let mut sig = file.as_os_str().to_owned();
    sig.push(".hxsig");
    let signed: Signed = serde_json::from_slice(
        &std::fs::read(&sig)
            .with_context(|| format!("reading {}", PathBuf::from(&sig).display()))?,
    )?;
    let bytes = signed.verify(Label::Release, &[key], &[SignatureSuite::Ed25519MlDsa87])?;
    let statement: ReleaseStatement = serde_json::from_slice(&bytes)?;
    let file_bytes = std::fs::read(file)?;
    if statement.length != file_bytes.len() as u64 || statement.sha384 != b64_sha384(&file_bytes) {
        bail!("the file isn't the one that was signed");
    }
    Ok(statement)
}

pub mod cli;
pub mod resign;
