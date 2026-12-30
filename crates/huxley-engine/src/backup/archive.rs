//! The backup file (ADR-145): a tar archive, gzipped, encrypted with age.
//!
//! `age -d -i key.txt huxley-backup-….tar.gz.age | tar tz` lists it: the
//! manifest (`huxley-backup.json`) first, then each table's rows in
//! PostgreSQL's `COPY` text format (`db/<schema>.<table>/<part>.copy`),
//! then the stored files (`files/<key>`), then (format 2) the index of
//! every stored file and the backup holding it (`index/<n>.jsonl`), then
//! `end.json`. An incremental backup (sc-328) has only the files that
//! changed; its index names the earlier backups that have the rest.
//!
//! Writing and reading are synchronous (`tar`, `flate2` and `age` are) and
//! run on a blocking thread; the async side sends [`Piece`]s in and gets
//! encrypted bytes out (or the reverse), over bounded channels, so nothing
//! is held in memory but a part at a time.

use std::io::{self, Read, Write};

use bytes::{Bytes, BytesMut};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;

/// The manifest's path in the archive.
pub const MANIFEST: &str = "huxley-backup.json";
/// The summary's path: the last entry.
pub const END: &str = "end.json";
/// The archive format this version writes. Format 1 (no index: every
/// backup full) still reads.
pub const FORMAT: u32 = 2;
/// The oldest format this version reads.
pub const OLDEST_FORMAT: u32 = 1;
/// How much encrypted output is sent on at a time.
const OUT_CHUNK: usize = 1024 * 1024;
/// How much of an entry is read at a time when restoring.
const IN_CHUNK: usize = 1024 * 1024;

/// One entry, as a header and then its bytes in `Data` pieces adding up
/// to exactly `size`.
#[derive(Debug)]
pub enum Piece {
    File {
        path: String,
        size: u64,
    },
    Data(Bytes),
    /// The sender failed: stop, and fail with this.
    Abort(String),
}

/// What the archive holds, written first.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub format: u32,
    pub huxley_version: String,
    pub created_at: String,
    pub postgres_version: String,
    /// The migrations applied to the database, in order.
    pub migrations: Vec<i64>,
    pub tables: Vec<Table>,
    pub partitions: Vec<Partition>,
    pub sequences: Vec<Sequence>,
    /// Whether stored files follow the tables.
    pub files: bool,
    /// Where files were kept (for people: `local filesystem at …`).
    pub storage: String,
    /// This backup's file name (format 2), which its index uses for the
    /// files it holds.
    #[serde(default)]
    pub name: String,
    /// `full`, or `incremental`: only changed files are in it (format 2).
    #[serde(default)]
    pub kind: super::incremental::Kind,
    /// Whether the data keys are in it (`keys.age`, sc-328).
    #[serde(default)]
    pub keys: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Table {
    pub schema: String,
    pub name: String,
    /// The columns in each row, in order (generated columns left out).
    pub columns: Vec<String>,
}

impl Table {
    /// `schema.name`, as in archive paths.
    pub fn label(&self) -> String {
        format!("{}.{}", self.schema, self.name)
    }
}

/// A partition the database made after migrating (a month of runs).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Partition {
    pub schema: String,
    pub name: String,
    pub parent: String,
    /// `FOR VALUES FROM (…) TO (…)`, or `DEFAULT`.
    pub bound: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sequence {
    pub schema: String,
    pub name: String,
    pub value: i64,
    pub called: bool,
}

/// What the archive held, written last.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub tables: u32,
    pub rows: u64,
    /// Files in this archive.
    pub files: u32,
    pub file_bytes: u64,
    /// Files its index has that earlier backups hold (incremental).
    #[serde(default)]
    pub files_unchanged: u32,
}

/// An age public key, `age1…` (X25519) or `age1pq1…` (ML-KEM-768 with
/// X25519).
pub fn recipient(text: &str) -> Result<Box<dyn age::Recipient + Send>, String> {
    let text = text.trim();
    if text.starts_with("age1pq1") {
        return text
            .parse::<age::pq::Recipient>()
            .map(|r| Box::new(r) as Box<dyn age::Recipient + Send>)
            .map_err(|e| format!("{}: {e}", short(text)));
    }
    // Classic keys are allowed for age tools older than 1.3; the settings
    // and `huxley backup keygen` default to post-quantum ones.
    #[allow(deprecated)]
    let classic = text.parse::<age::x25519::Recipient>();
    classic
        .map(|r| Box::new(r) as Box<dyn age::Recipient + Send>)
        .map_err(|e| format!("{}: {e}", short(text)))
}

fn short(text: &str) -> String {
    let head: String = text.chars().take(16).collect();
    if text.chars().count() > 16 {
        format!("{head}…")
    } else {
        head
    }
}

/// Checks a list of public keys: at least one, each valid, and all of one
/// kind (age won't mix post-quantum and classic keys in one file).
pub fn check_recipients(keys: &[String]) -> Result<(), String> {
    if keys.is_empty() {
        return Err("add at least one public key".into());
    }
    let parsed = keys
        .iter()
        .map(|k| recipient(k))
        .collect::<Result<Vec<_>, _>>()?;
    age::Encryptor::with_recipients(parsed.iter().map(|r| r.as_ref() as &dyn age::Recipient))
        .map(|_| ())
        .map_err(|e| format!("these keys can't be used together: {e}"))
}

/// Sends what it's given on, in chunks.
struct ChannelWriter {
    tx: mpsc::Sender<Result<Bytes, String>>,
    buf: BytesMut,
    written: u64,
}

impl ChannelWriter {
    fn push(&mut self) -> io::Result<()> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let chunk = self.buf.split().freeze();
        self.tx
            .blocking_send(Ok(chunk))
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "the upload stopped"))
    }
}

impl Write for ChannelWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(data);
        self.written += data.len() as u64;
        if self.buf.len() >= OUT_CHUNK {
            self.push()?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.push()
    }
}

/// Reads one entry's bytes from the pieces that follow its header.
struct EntryReader<'a> {
    rx: &'a mut mpsc::Receiver<Piece>,
    left: u64,
    buf: Bytes,
}

impl Read for EntryReader<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.buf.is_empty() {
            if self.left == 0 {
                return Ok(0);
            }
            match self.rx.blocking_recv() {
                Some(Piece::Data(bytes)) => {
                    if bytes.len() as u64 > self.left {
                        return Err(io::Error::other("an entry is longer than it said"));
                    }
                    self.left -= bytes.len() as u64;
                    self.buf = bytes;
                }
                Some(Piece::Abort(message)) => return Err(io::Error::other(message)),
                Some(Piece::File { .. }) | None => {
                    return Err(io::Error::other("an entry ended early"));
                }
            }
        }
        let n = out.len().min(self.buf.len());
        out[..n].copy_from_slice(&self.buf.split_to(n));
        Ok(n)
    }
}

/// Writes the archive from `pieces`, encrypted to `recipients`, to `out`
/// in chunks. Returns the encrypted size. Run on a blocking thread.
pub fn write(
    mut pieces: mpsc::Receiver<Piece>,
    recipients: &[String],
    out: mpsc::Sender<Result<Bytes, String>>,
) -> Result<u64, String> {
    let parsed = recipients
        .iter()
        .map(|k| recipient(k))
        .collect::<Result<Vec<_>, _>>()?;
    let encryptor =
        age::Encryptor::with_recipients(parsed.iter().map(|r| r.as_ref() as &dyn age::Recipient))
            .map_err(|e| format!("encrypting: {e}"))?;
    let sink = ChannelWriter {
        tx: out,
        buf: BytesMut::with_capacity(OUT_CHUNK * 2),
        written: 0,
    };
    let io_err = |e: io::Error| e.to_string();
    let encrypted = encryptor.wrap_output(sink).map_err(io_err)?;
    let mut tar = tar::Builder::new(GzEncoder::new(encrypted, Compression::new(3)));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or_default(|d| d.as_secs());
    while let Some(piece) = pieces.blocking_recv() {
        match piece {
            Piece::File { path, size } => {
                let mut header = tar::Header::new_gnu();
                header.set_size(size);
                header.set_mode(0o600);
                header.set_mtime(now);
                header.set_entry_type(tar::EntryType::Regular);
                let mut reader = EntryReader {
                    rx: &mut pieces,
                    left: size,
                    buf: Bytes::new(),
                };
                tar.append_data(&mut header, &path, &mut reader)
                    .map_err(|e| format!("{path}: {e}"))?;
            }
            Piece::Data(_) => return Err("data outside an entry".into()),
            Piece::Abort(message) => return Err(message),
        }
    }
    let gz = tar.into_inner().map_err(io_err)?;
    let encrypted = gz.finish().map_err(io_err)?;
    let mut sink = encrypted.finish().map_err(io_err)?;
    sink.flush().map_err(io_err)?;
    Ok(sink.written)
}

/// Reads bytes sent over a channel.
impl std::fmt::Debug for ChannelReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChannelReader")
            .field("buffered", &self.buf.len())
            .finish_non_exhaustive()
    }
}

pub struct ChannelReader {
    rx: mpsc::Receiver<Result<Bytes, String>>,
    buf: Bytes,
}

impl ChannelReader {
    pub fn new(rx: mpsc::Receiver<Result<Bytes, String>>) -> Self {
        Self {
            rx,
            buf: Bytes::new(),
        }
    }
}

impl Read for ChannelReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.buf.is_empty() {
            match self.rx.blocking_recv() {
                Some(Ok(bytes)) => self.buf = bytes,
                Some(Err(e)) => return Err(io::Error::other(e)),
                None => return Ok(0),
            }
        }
        let n = out.len().min(self.buf.len());
        out[..n].copy_from_slice(&self.buf.split_to(n));
        Ok(n)
    }
}

/// Decrypts `input` with `identities` and sends its entries as pieces.
/// Reads to the end, so a cut-off file fails. Run on a blocking thread.
pub fn read(
    input: impl Read,
    identities: &[Box<dyn age::Identity + Send + Sync>],
    pieces: &mpsc::Sender<Piece>,
) -> Result<(), String> {
    let decryptor = age::Decryptor::new(io::BufReader::new(input))
        .map_err(|e| format!("this isn't an age file: {e}"))?;
    let plain = decryptor
        .decrypt(identities.iter().map(|i| i.as_ref() as &dyn age::Identity))
        .map_err(|e| format!("decrypting: {e}"))?;
    let mut archive = tar::Archive::new(GzDecoder::new(plain));
    let sent = |piece: Piece| {
        pieces
            .blocking_send(piece)
            .map_err(|_| "the restore stopped".to_owned())
    };
    for entry in archive.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| format!("reading the archive: {e}"))?;
        let path = entry
            .path()
            .map_err(|e| e.to_string())?
            .to_string_lossy()
            .into_owned();
        let size = entry.header().size().map_err(|e| e.to_string())?;
        sent(Piece::File {
            path: path.clone(),
            size,
        })?;
        let mut left = size;
        while left > 0 {
            let want = usize::try_from(left.min(IN_CHUNK as u64)).unwrap_or(IN_CHUNK);
            let mut buf = vec![0u8; want];
            entry
                .read_exact(&mut buf)
                .map_err(|e| format!("{path}: {e}"))?;
            left -= want as u64;
            sent(Piece::Data(Bytes::from(buf)))?;
        }
    }
    // The rest of the stream: gzip's checksum and age's last chunk.
    let mut rest = archive.into_inner();
    io::copy(&mut rest, &mut io::sink()).map_err(|e| format!("the end of the file: {e}"))?;
    Ok(())
}

#[cfg(test)]
#[allow(deprecated)] // classic X25519 keys are tested too
mod tests {
    use super::*;
    use age::secrecy::ExposeSecret as _;

    fn round_trip(
        identity: Box<dyn age::Identity + Send + Sync>,
        cut_identity: Box<dyn age::Identity + Send + Sync>,
        public: String,
    ) {
        let (piece_tx, piece_rx) = mpsc::channel(4);
        let (out_tx, mut out_rx) = mpsc::channel(4);
        let writer = std::thread::spawn(move || write(piece_rx, &[public], out_tx));
        let feeder = std::thread::spawn(move || {
            for (path, body) in [
                ("a.txt", b"hello".to_vec()),
                ("b/c.bin", vec![7u8; 300_000]),
            ] {
                piece_tx
                    .blocking_send(Piece::File {
                        path: path.into(),
                        size: body.len() as u64,
                    })
                    .unwrap();
                for chunk in body.chunks(100_000) {
                    piece_tx
                        .blocking_send(Piece::Data(Bytes::copy_from_slice(chunk)))
                        .unwrap();
                }
            }
        });
        let mut file = Vec::new();
        while let Some(chunk) = out_rx.blocking_recv() {
            file.extend_from_slice(&chunk.unwrap());
        }
        feeder.join().unwrap();
        let size = writer.join().unwrap().unwrap();
        assert_eq!(size, file.len() as u64);

        let (tx, mut rx) = mpsc::channel(64);
        let ids = vec![identity];
        let input = file.clone();
        let reader = std::thread::spawn(move || read(input.as_slice(), &ids, &tx));
        let mut got = Vec::new();
        while let Some(piece) = rx.blocking_recv() {
            match piece {
                Piece::File { path, size } => got.push((path, size, 0u64)),
                Piece::Data(b) => got.last_mut().unwrap().2 += b.len() as u64,
                Piece::Abort(m) => panic!("{m}"),
            }
        }
        reader.join().unwrap().unwrap();
        assert_eq!(
            got,
            [("a.txt".into(), 5, 5), ("b/c.bin".into(), 300_000, 300_000)]
        );

        // A cut-off file doesn't read as whole.
        let (tx, mut rx) = mpsc::channel(64);
        let cut = file[..file.len() - 20].to_vec();
        let reader = std::thread::spawn(move || read(cut.as_slice(), &[cut_identity], &tx));
        while rx.blocking_recv().is_some() {}
        assert!(reader.join().unwrap().is_err());
    }

    #[test]
    fn archives_round_trip_with_classic_and_pq_keys() {
        let x = age::x25519::Identity::generate();
        let public = x.to_public().to_string();
        round_trip(Box::new(x.clone()), Box::new(x), public);
        let pq = age::pq::Identity::generate();
        let public = pq.to_public().to_string();
        assert!(public.starts_with("age1pq1"), "{public}");
        let text = pq.to_string();
        assert!(text.expose_secret().starts_with("AGE-SECRET-KEY-PQ-"));
        let again: age::pq::Identity = text.expose_secret().parse().unwrap();
        round_trip(Box::new(pq), Box::new(again), public);
    }

    #[test]
    fn recipients_are_checked() {
        assert!(check_recipients(&[]).is_err());
        assert!(check_recipients(&["age1nope".into()]).is_err());
        let x = age::x25519::Identity::generate().to_public().to_string();
        let pq = age::pq::Identity::generate().to_public().to_string();
        assert!(check_recipients(std::slice::from_ref(&x)).is_ok());
        assert!(check_recipients(std::slice::from_ref(&pq)).is_ok());
        assert!(check_recipients(&[x, pq]).is_err(), "mixed");
    }
}
