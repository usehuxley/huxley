//! Re-signing a genuine release with an implementor's own code-signing
//! certificate (`huxley agent sign`, design §6.10.7.1). It runs where their
//! key lives (their CI, a signing machine, an HSM or cloud signer), never
//! on the Huxley server:
//!
//! 1. The file must be a genuine release: listed in the upstream update
//!    repository, checked from a pinned root, or carrying a detached
//!    signature by the upstream release key.
//! 2. Those checked bytes are copied out, and the implementor's own signing
//!    command signs the copy (signtool, osslsigncode, Azure Trusted
//!    Signing, productsign and notarytool…). It gets the file's path in
//!    `HUXLEY_SIGN_FILE`, never spliced into the command.
//! 3. The result gets a detached signature by the implementor's own release
//!    key (`<file>.hxsig`), ready to add to their own update repository.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, bail, ensure};
use huxley_agent_crypto::{PublicKey, Signed, SigningKey};
use huxley_agent_proto::update::{Targets, Trusted};

use crate::{Repo, b64_sha384, now, sign_file, verify_file};

/// What a release must be checked against before it's re-signed.
#[derive(Debug)]
pub enum Upstream {
    /// Listed in this update repository, checked from this pinned root
    /// (not from the repository's own first root).
    Repo { dir: PathBuf, root: Signed },
    /// A detached signature (`<file>.hxsig`) by this release key.
    Key(PublicKey),
}

/// A release found genuine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Genuine {
    pub name: String,
    /// From the upstream repository's targets (not known from a detached
    /// signature alone).
    pub version: Option<String>,
    pub platform: Option<String>,
    pub length: u64,
    pub sha384: String,
}

impl Repo {
    /// Checks the repository from a root pinned elsewhere: the chain from
    /// that root, then the online metadata. Returns the targets.
    pub fn check_from(&self, pinned: &Signed) -> anyhow::Result<Targets> {
        let mut trusted = Trusted::from_pinned(pinned)?;
        let held = usize::try_from(trusted.root.version).unwrap_or(usize::MAX);
        let roots = self.roots()?;
        trusted.update_root(roots.get(held..).unwrap_or_default(), now())?;
        let (_, targets) = trusted.refresh(
            &self.read_signed("timestamp.json")?,
            &self.read_signed("snapshot.json")?,
            &self.read_signed("targets.json")?,
            now(),
        )?;
        Ok(targets)
    }
}

/// Checks that `bytes` (read from `file`) are a genuine release.
fn genuine(file: &Path, bytes: &[u8], upstream: &Upstream) -> anyhow::Result<Genuine> {
    let sha384 = b64_sha384(bytes);
    let length = bytes.len() as u64;
    match upstream {
        Upstream::Repo { dir, root } => {
            let targets = Repo::new(dir)
                .check_from(root)
                .context("the upstream repository doesn't verify from the pinned root")?;
            let (name, target) = targets
                .targets
                .iter()
                .find(|(_, t)| t.length == length && t.sha384 == sha384)
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "{} isn't a release in the upstream repository",
                        file.display()
                    )
                })?;
            Ok(Genuine {
                name: name.clone(),
                version: Some(target.version.clone()),
                platform: Some(target.platform.clone()),
                length,
                sha384,
            })
        }
        Upstream::Key(key) => {
            let statement = verify_file(file, key)?;
            // The signature covers these very bytes (verify_file read the
            // file again: make sure it didn't change in between).
            ensure!(
                statement.sha384 == sha384 && statement.length == length,
                "{} changed while it was being checked",
                file.display()
            );
            Ok(Genuine {
                name: statement.name,
                version: None,
                platform: None,
                length,
                sha384,
            })
        }
    }
}

/// Re-signs a genuine release into `out_dir`: checks it, copies the checked
/// bytes, runs `sign_with` on the copy (if given), then writes the
/// implementor's detached signature. Returns the signed file and what the
/// original was.
pub fn resign(
    file: &Path,
    upstream: &Upstream,
    sign_with: Option<&str>,
    key: &SigningKey,
    out_dir: &Path,
) -> anyhow::Result<(PathBuf, Genuine)> {
    let bytes = std::fs::read(file).with_context(|| format!("reading {}", file.display()))?;
    let genuine = genuine(file, &bytes, upstream)?;
    ensure!(
        huxley_agent_proto::update::plain_name(&genuine.name),
        "the release's name isn't a plain file name: {}",
        genuine.name
    );
    std::fs::create_dir_all(out_dir)?;
    let out = out_dir.join(&genuine.name);
    ensure!(
        out.canonicalize().ok() != file.canonicalize().ok(),
        "--out must not hold the original file: it would be overwritten"
    );
    std::fs::write(&out, &bytes)?;
    if let Some(command) = sign_with {
        run_signer(command, &out, genuine.platform.as_deref())?;
        let signed = std::fs::read(&out)
            .with_context(|| format!("the signing command left no {}", out.display()))?;
        if signed == bytes {
            bail!("the signing command didn't change {}", out.display());
        }
    }
    sign_file(&out, key)?;
    Ok((out, genuine))
}

/// Runs the implementor's signing command through the shell, with the file
/// to sign in place in `HUXLEY_SIGN_FILE` (and the platform, when known, in
/// `HUXLEY_SIGN_PLATFORM`).
fn run_signer(command: &str, file: &Path, platform: Option<&str>) -> anyhow::Result<()> {
    let mut shell = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.arg("/C").arg(command);
        c
    } else {
        let mut c = Command::new("sh");
        c.arg("-c").arg(command);
        c
    };
    shell.env("HUXLEY_SIGN_FILE", file);
    if let Some(p) = platform {
        shell.env("HUXLEY_SIGN_PLATFORM", p);
    }
    let status = shell
        .status()
        .context("couldn't start the signing command")?;
    ensure!(status.success(), "the signing command failed ({status})");
    Ok(())
}
