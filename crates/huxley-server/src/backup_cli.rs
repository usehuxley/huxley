//! `huxley backup`: system backups (ADR-145, `docs/backup.md`). Make a
//! key pair, back up now, and restore.

use std::io::{IsTerminal as _, Read, Write as _};
use std::path::PathBuf;

use anyhow::{Context as _, bail};
use clap::Subcommand;
use huxley_engine::backup::{self, RestoreOptions, archive};

use crate::config::Config;

#[derive(Debug, Subcommand)]
pub enum BackupCommand {
    /// Make a key pair for backups. Paste the public key into Settings →
    /// Backups; keep the private key offline (a password manager, a safe):
    /// restoring needs it, and Huxley never has it.
    Keygen {
        /// Write the private key to this file (made readable by you only)
        /// instead of printing it.
        #[arg(long, short)]
        out: Option<PathBuf>,
        /// A classic X25519 key (`age1…`) instead of a post-quantum one
        /// (`age1pq1…`), for age tools older than 1.3.
        #[arg(long)]
        classic: bool,
    },
    /// Back up now, from this machine, with the settings in Settings →
    /// Backups. Waits until it's uploaded.
    Now,
    /// Restore a backup into the configured database and file storage.
    /// Restore into an empty database (after `huxley admin prepare-restore`
    /// when it's a new PostgreSQL server); configure the same key-encryption
    /// key the backed-up instance used.
    Restore {
        /// The backup: a file, `-` for standard input, or `s3://bucket/key`
        /// or `az://container/key` (credentials from the usual environment
        /// variables, as for `storage.url`).
        source: String,
        /// The private key file (`huxley backup keygen`, `age-keygen`).
        #[arg(long, short)]
        identity: PathBuf,
        /// Replace what's in a database that isn't empty (Huxley's tables
        /// are emptied first). It mustn't be at a later migration than
        /// the backup.
        #[arg(long)]
        replace: bool,
        /// Restore the database only, not the stored files.
        #[arg(long)]
        no_files: bool,
    },
}

pub async fn run(config: &Config, command: BackupCommand) -> anyhow::Result<()> {
    match command {
        BackupCommand::Keygen { out, classic } => keygen(out, classic),
        BackupCommand::Now => now(config).await,
        BackupCommand::Restore {
            source,
            identity,
            replace,
            no_files,
        } => {
            restore(
                config,
                &source,
                &identity,
                RestoreOptions {
                    replace,
                    files: !no_files,
                },
            )
            .await
        }
    }
}

fn keygen(out: Option<PathBuf>, classic: bool) -> anyhow::Result<()> {
    use age::secrecy::ExposeSecret as _;
    let (secret, public) = if classic {
        #[allow(deprecated)] // classic keys, on request, for age before 1.3
        let id = age::x25519::Identity::generate();
        (id.to_string(), id.to_public().to_string())
    } else {
        let id = age::pq::Identity::generate();
        (id.to_string(), id.to_public().to_string())
    };
    let created = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default();
    let text = format!(
        "# created: {created}\n# public key: {public}\n{}\n",
        secret.expose_secret()
    );
    if let Some(path) = out {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options
            .open(&path)
            .with_context(|| format!("couldn't create {}", path.display()))?;
        file.write_all(text.as_bytes())?;
        eprintln!("Private key written to {}.", path.display());
    } else {
        if std::io::stdout().is_terminal() {
            eprintln!("Your private key (keep it offline; restoring needs it):");
        }
        print!("{text}");
    }
    eprintln!("Public key (paste it into Settings → Backups): {public}");
    Ok(())
}

async fn now(config: &Config) -> anyhow::Result<()> {
    let db_config = config.database()?;
    let db = huxley_db::connect(db_config)?;
    let owner = huxley_db::connect_owner(db_config)?;
    let crypto = huxley_crypto::Crypto::new(db.clone(), config.crypto.key_ring()?);
    let storage = huxley_storage::Storage::from_config(&config.storage)?;
    let engine = huxley_engine::Engine::with_config(db, crypto, &config.engine)
        .with_storage(storage.clone());
    eprintln!("Backing up…");
    let run = backup::back_up_now(&engine, &owner, &storage).await?;
    match run.status.as_str() {
        "succeeded" => {
            println!(
                "Backed up to {}/{}: {} bytes; {} tables, {} rows; {} files.",
                run.bucket.unwrap_or_default(),
                run.object_key.unwrap_or_default(),
                run.size_bytes.unwrap_or_default(),
                run.tables.unwrap_or_default(),
                run.rows.unwrap_or_default(),
                run.files.unwrap_or_default()
            );
            Ok(())
        }
        _ => bail!(
            "the backup failed: {}",
            run.error.unwrap_or_else(|| "no reason given".into())
        ),
    }
}

fn identities(path: &PathBuf) -> anyhow::Result<Vec<Box<dyn age::Identity + Send + Sync>>> {
    let file =
        std::fs::File::open(path).with_context(|| format!("couldn't open {}", path.display()))?;
    let identities = age::IdentityFile::from_buffer(std::io::BufReader::new(file))
        .with_context(|| format!("{} isn't an age identity file", path.display()))?
        .into_identities()
        .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    if identities.is_empty() {
        bail!("{} has no private keys", path.display());
    }
    Ok(identities)
}

/// Opens the backup for reading on a blocking thread.
async fn open(source: &str) -> anyhow::Result<Box<dyn Read + Send>> {
    if source == "-" {
        return Ok(Box::new(std::io::stdin()));
    }
    if !source.contains("://") {
        let file =
            std::fs::File::open(source).with_context(|| format!("couldn't open {source}"))?;
        return Ok(Box::new(file));
    }
    let (folder, name) = source
        .rsplit_once('/')
        .filter(|(_, n)| !n.is_empty())
        .with_context(|| format!("{source} doesn't name a file"))?;
    let store = huxley_storage::Storage::from_config(&huxley_storage::StorageConfig {
        url: format!("{folder}/"),
        ..huxley_storage::StorageConfig::default()
    })?;
    let (size, mut stream) = store
        .get_stream(name)
        .await
        .with_context(|| format!("couldn't read {source}"))?;
    eprintln!("Downloading {source} ({size} bytes) as it restores…");
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    tokio::spawn(async move {
        use futures_util::StreamExt as _;
        while let Some(chunk) = stream.next().await {
            let item = chunk.map_err(|e| e.to_string());
            let stop = item.is_err();
            if tx.send(item).await.is_err() || stop {
                return;
            }
        }
    });
    Ok(Box::new(archive::ChannelReader::new(rx)))
}

async fn restore(
    config: &Config,
    source: &str,
    identity: &PathBuf,
    options: RestoreOptions,
) -> anyhow::Result<()> {
    let identities = identities(identity)?;
    let owner = huxley_db::connect_owner(config.database()?)?;
    let storage = if options.files {
        Some(huxley_storage::Storage::from_config(&config.storage)?)
    } else {
        None
    };
    let input = open(source).await?;
    let say = |line: String| eprintln!("{line}");
    let restored = backup::restore(&owner, storage.as_ref(), input, identities, options, &say)
        .await
        .map_err(|e| anyhow::anyhow!("the restore failed, and no rows were restored (the database may have been migrated first): {e}"))?;
    println!(
        "Restored {} tables ({} rows) and {} files from the backup made {}.",
        restored.summary.tables,
        restored.summary.rows,
        restored.summary.files,
        restored.manifest.created_at
    );
    println!(
        "Next: run `huxley migrate` if this Huxley is newer, then `huxley admin verify-restore`."
    );
    Ok(())
}
