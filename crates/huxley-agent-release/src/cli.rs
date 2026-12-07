//! `huxley agent …` (and `huxley agent release …`).

use std::path::PathBuf;

use clap::Subcommand;
use huxley_agent_crypto::PublicKey;

use crate::{OnlineKeys, Repo, keygen, load_key, sign_file, verify_file};

#[derive(Debug, Subcommand)]
pub enum AgentCommand {
    /// Checks a release file against its detached signature
    /// (`<file>.hxsig`) and a release public key.
    Verify {
        file: PathBuf,
        /// `ed25519+ml-dsa-87:<base64url>`.
        #[arg(long)]
        key: String,
    },
    /// Re-signs a genuine release with your own code-signing certificate
    /// and release key (design §6.10.7.1). Run it where your keys live.
    Sign(SignArgs),
    /// The update repository and release signatures.
    Release {
        #[command(subcommand)]
        command: ReleaseCommand,
    },
}

/// `huxley agent sign`'s arguments.
#[derive(Debug, clap::Args)]
pub struct SignArgs {
    /// The release file (an .msi, .pkg, .deb or .rpm).
    pub file: PathBuf,
    /// The update repository the release must be listed in (Huxley's)…
    #[arg(long, requires = "upstream_root", conflicts_with = "upstream_key")]
    pub upstream_repo: Option<PathBuf>,
    /// …checked from this pinned root (e.g. Huxley's update-root.json).
    #[arg(long, requires = "upstream_repo")]
    pub upstream_root: Option<PathBuf>,
    /// Or: the upstream release key that signed `<file>.hxsig`.
    #[arg(long, required_unless_present = "upstream_repo")]
    pub upstream_key: Option<String>,
    /// Your signing command, run through the shell with the copy to
    /// sign in place in `HUXLEY_SIGN_FILE`, e.g.
    /// `signtool sign /fd sha256 /tr http://timestamp.digicert.com /td sha256 /a "$HUXLEY_SIGN_FILE"`.
    /// Leave it out for Linux packages (the detached signature is theirs).
    #[arg(long)]
    pub sign_with: Option<String>,
    /// Your release key (`huxley agent release keygen`), for `<file>.hxsig`.
    #[arg(long)]
    pub key: PathBuf,
    /// Where the signed file and its .hxsig go.
    #[arg(long)]
    pub out: PathBuf,
}

#[derive(Debug, Subcommand)]
pub enum ReleaseCommand {
    /// Makes an online role key (timestamp, snapshot, targets or release).
    Keygen {
        #[arg(long)]
        out: PathBuf,
    },
    /// Writes an unsigned root naming these keys, for the offline root
    /// holder to sign (`huxley-root tuf-sign`).
    RootDraft {
        #[arg(long)]
        repo: PathBuf,
        /// The root role's keys (`<suite>:<base64url>`), one or more.
        #[arg(long = "root-key", required = true)]
        root_keys: Vec<String>,
        #[arg(long, default_value_t = 1)]
        root_threshold: u32,
        #[arg(long)]
        timestamp: String,
        #[arg(long)]
        snapshot: String,
        #[arg(long)]
        targets: String,
        #[arg(long, default_value_t = 365)]
        days: i64,
        #[arg(long)]
        out: PathBuf,
    },
    /// Adds a signed root after checking it continues the chain.
    RootAdd {
        #[arg(long)]
        repo: PathBuf,
        signed: PathBuf,
    },
    /// Adds a release file and signs new targets, snapshot and timestamp.
    Add {
        #[arg(long)]
        repo: PathBuf,
        file: PathBuf,
        #[arg(long)]
        version: String,
        /// linux-x86_64-deb, linux-aarch64-rpm, macos-universal-pkg,
        /// windows-x86_64-msi, …
        #[arg(long)]
        platform: String,
        #[arg(long)]
        timestamp_key: PathBuf,
        #[arg(long)]
        snapshot_key: PathBuf,
        #[arg(long)]
        targets_key: PathBuf,
    },
    /// Signs a fresh timestamp (it lasts a week: run it on a schedule).
    Timestamp {
        #[arg(long)]
        repo: PathBuf,
        #[arg(long)]
        key: PathBuf,
    },
    /// Checks the whole repository as an agent would.
    Check {
        #[arg(long)]
        repo: PathBuf,
    },
    /// Writes `<file>.hxsig`, a detached release signature.
    SignFile {
        file: PathBuf,
        #[arg(long)]
        key: PathBuf,
    },
}

fn key(text: &str) -> anyhow::Result<PublicKey> {
    Ok(PublicKey::from_text(text)?)
}

/// `huxley agent sign`.
fn sign(args: SignArgs) -> anyhow::Result<()> {
    let SignArgs {
        file,
        upstream_repo,
        upstream_root,
        upstream_key,
        sign_with,
        key: own,
        out,
    } = args;
    let upstream = match (upstream_repo, upstream_root, upstream_key) {
        (Some(dir), Some(root), _) => crate::resign::Upstream::Repo {
            dir,
            root: serde_json::from_slice(&std::fs::read(&root)?)?,
        },
        (_, _, Some(k)) => crate::resign::Upstream::Key(key(&k)?),
        _ => anyhow::bail!("give --upstream-repo and --upstream-root, or --upstream-key"),
    };
    let (signed, genuine) = crate::resign::resign(
        &file,
        &upstream,
        sign_with.as_deref(),
        &load_key(&own)?,
        &out,
    )?;
    println!(
        "Genuine release: {} ({} bytes)",
        genuine.name, genuine.length
    );
    println!(
        "Signed: {} and {}.hxsig",
        signed.display(),
        signed.display()
    );
    println!("Next, add it to your own update repository:");
    println!(
        "  huxley agent release add --repo <your repo> {} --version {} --platform {} \\\n    --timestamp-key … --snapshot-key … --targets-key …",
        signed.display(),
        genuine.version.as_deref().unwrap_or("<version>"),
        genuine.platform.as_deref().unwrap_or("<platform>"),
    );
    Ok(())
}

/// Runs a command.
pub fn run(command: AgentCommand) -> anyhow::Result<()> {
    match command {
        AgentCommand::Verify { file, key: k } => {
            let statement = verify_file(&file, &key(&k)?)?;
            println!(
                "{}: signed release file ({} bytes)",
                statement.name, statement.length
            );
        }
        AgentCommand::Sign(args) => sign(args)?,
        AgentCommand::Release { command } => match command {
            ReleaseCommand::Keygen { out } => {
                let public = keygen(&out)?;
                println!("{}", public.to_text());
            }
            ReleaseCommand::RootDraft {
                repo,
                root_keys,
                root_threshold,
                timestamp,
                snapshot,
                targets,
                days,
                out,
            } => {
                let root_keys = root_keys
                    .iter()
                    .map(|k| key(k))
                    .collect::<anyhow::Result<Vec<_>>>()?;
                let draft = Repo::new(repo).root_draft(
                    &root_keys,
                    root_threshold,
                    &[
                        ("timestamp", key(&timestamp)?),
                        ("snapshot", key(&snapshot)?),
                        ("targets", key(&targets)?),
                    ],
                    days,
                )?;
                std::fs::write(&out, serde_json::to_vec_pretty(&draft)?)?;
                println!(
                    "Wrote root version {} to {}: sign it offline with huxley-root tuf-sign.",
                    draft.version,
                    out.display()
                );
            }
            ReleaseCommand::RootAdd { repo, signed } => {
                let signed = serde_json::from_slice(&std::fs::read(signed)?)?;
                let version = Repo::new(repo).root_add(&signed)?;
                println!("Added root version {version}.");
            }
            ReleaseCommand::Add {
                repo,
                file,
                version,
                platform,
                timestamp_key,
                snapshot_key,
                targets_key,
            } => {
                let keys = OnlineKeys {
                    timestamp: load_key(&timestamp_key)?,
                    snapshot: load_key(&snapshot_key)?,
                    targets: load_key(&targets_key)?,
                };
                let name = Repo::new(repo).add(&file, &version, &platform, &keys)?;
                println!("Added {name} ({version}, {platform}).");
            }
            ReleaseCommand::Timestamp { repo, key: k } => {
                Repo::new(repo).timestamp(&load_key(&k)?)?;
                println!("Signed a fresh timestamp.");
            }
            ReleaseCommand::Check { repo } => {
                let targets = Repo::new(repo).check()?;
                for (name, t) in &targets.targets {
                    println!("{name}  {}  {}  {} bytes", t.version, t.platform, t.length);
                }
                println!(
                    "The repository checks out (targets version {}).",
                    targets.version
                );
            }
            ReleaseCommand::SignFile { file, key: k } => {
                let out = sign_file(&file, &load_key(&k)?)?;
                println!("Wrote {}", out.display());
            }
        },
    }
    Ok(())
}
