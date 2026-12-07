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
    /// The update repository and release signatures.
    Release {
        #[command(subcommand)]
        command: ReleaseCommand,
    },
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
        /// e.g. linux-x86_64, macos-universal, windows-x86_64.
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
