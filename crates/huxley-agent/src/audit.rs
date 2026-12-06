//! The local audit log (§6.10.4.6): append-only, one JSON object a line,
//! each carrying the SHA-384 of the previous line, so a removed or edited
//! entry breaks the chain. It records every enrolment step, certificate,
//! status change and (later) every envelope received and why it was
//! accepted or refused. It can be checked against Huxley's audit log.

use std::fs::{File, OpenOptions};
use std::io::{BufReader, Write as _};
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const GENESIS: &str = "huxley-agent local log v1";

#[derive(Debug, Serialize, Deserialize)]
struct Entry {
    seq: u64,
    at: String,
    kind: String,
    detail: Value,
    /// base64url SHA-384 of the previous line (or of the genesis label).
    prev: String,
}

#[derive(Debug)]
pub struct LocalLog {
    path: PathBuf,
    seq: u64,
    prev: String,
}

fn hash(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(huxley_agent_crypto::sha384(&[bytes]))
}

impl LocalLog {
    /// Opens the log, checking the chain so far.
    pub fn open(path: &Path) -> std::io::Result<Self> {
        let (seq, prev) = match File::open(path) {
            Ok(file) => verify_reader(BufReader::new(file))
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (0, hash(GENESIS.as_bytes())),
            Err(e) => return Err(e),
        };
        Ok(Self {
            path: path.to_owned(),
            seq,
            prev,
        })
    }

    /// Appends an entry and flushes it to disk.
    pub fn append(&mut self, kind: &str, detail: Value) -> std::io::Result<()> {
        let entry = Entry {
            seq: self.seq + 1,
            at: time::OffsetDateTime::now_utc()
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_default(),
            kind: kind.to_owned(),
            detail,
            prev: self.prev.clone(),
        };
        let line = serde_json::to_string(&entry)?;
        let mut file = open_append(&self.path)?;
        file.write_all(line.as_bytes())?;
        file.write_all(b"\n")?;
        file.sync_data()?;
        self.seq = entry.seq;
        self.prev = hash(line.as_bytes());
        tracing::info!(target: "huxley_agent::audit", kind, seq = entry.seq, "local audit log");
        Ok(())
    }
}

fn open_append(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)
}

/// Checks the chain; returns the last sequence number and line hash.
fn verify_reader(reader: impl std::io::BufRead) -> Result<(u64, String), String> {
    let mut prev = hash(GENESIS.as_bytes());
    let mut seq = 0;
    for (n, line) in reader.lines().enumerate() {
        let line = line.map_err(|e| e.to_string())?;
        let entry: Entry =
            serde_json::from_str(&line).map_err(|e| format!("line {}: {e}", n + 1))?;
        if entry.seq != seq + 1 {
            return Err(format!(
                "line {}: sequence {} after {seq}",
                n + 1,
                entry.seq
            ));
        }
        if entry.prev != prev {
            return Err(format!("line {}: the chain is broken", n + 1));
        }
        seq = entry.seq;
        prev = hash(line.as_bytes());
    }
    Ok((seq, prev))
}

/// Checks a log file's chain; returns how many entries it has.
pub fn verify(path: &Path) -> Result<u64, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    verify_reader(BufReader::new(file)).map(|(seq, _)| seq)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_chain_and_tampering_is_caught() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("audit.log");
        let mut log = LocalLog::open(&path).unwrap();
        log.append("enrolment.started", serde_json::json!({"a": 1}))
            .unwrap();
        log.append("certificate.stored", serde_json::json!({}))
            .unwrap();
        drop(log);
        // Reopening continues the chain.
        let mut log = LocalLog::open(&path).unwrap();
        log.append("status", serde_json::json!({"status": "active"}))
            .unwrap();
        assert_eq!(verify(&path).unwrap(), 3);

        let text = std::fs::read_to_string(&path).unwrap();
        // Edit an entry.
        std::fs::write(&path, text.replacen("\"a\":1", "\"a\":2", 1)).unwrap();
        assert!(verify(&path).is_err());
        // Remove one.
        let lines: Vec<&str> = text.lines().collect();
        std::fs::write(&path, format!("{}\n{}\n", lines[0], lines[2])).unwrap();
        assert!(verify(&path).is_err());
        assert!(LocalLog::open(&path).is_err());
    }
}
