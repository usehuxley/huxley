//! Incremental file backups (sc-328, ADR-145 amended).
//!
//! The database is in every backup, whole. Stored files are too in a
//! **full** backup; an **incremental** one holds only the files that are
//! new or changed since the backup before it, and an index of every file
//! with the backup (by file name) that holds its bytes. Every
//! `full_every`th backup is full, so a restore reads at most that many
//! files: the newest, then the earlier ones its index names, back to the
//! full one.
//!
//! - A file is unchanged when its size, last-modified time and entity tag
//!   are what the last backup recorded (`system_backup_files`).
//! - The index is kept in the database for the next backup to compare
//!   with, and only once a backup reached **every** destination, so each
//!   destination has every backup an index points into.
//! - Retention keeps whole chains: a kept incremental keeps the backups
//!   before it back to its full one.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

/// A full backup's file name ends so; an incremental's ends in
/// [`INCREMENTAL_SUFFIX`].
pub const FULL_SUFFIX: &str = ".tar.gz.age";
pub const INCREMENTAL_SUFFIX: &str = "-incremental.tar.gz.age";
const NAME_PREFIX: &str = "huxley-backup-";

/// Whether a backup has every stored file or only the changed ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Full,
    Incremental,
}

impl Kind {
    pub fn key(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Incremental => "incremental",
        }
    }
}

/// The file name for a backup made at `at`.
pub fn file_name(at: OffsetDateTime, kind: Kind) -> String {
    let at = at.to_offset(time::UtcOffset::UTC);
    format!(
        "{NAME_PREFIX}{:04}{:02}{:02}T{:02}{:02}{:02}Z{}",
        at.year(),
        u8::from(at.month()),
        at.day(),
        at.hour(),
        at.minute(),
        at.second(),
        match kind {
            Kind::Full => FULL_SUFFIX,
            Kind::Incremental => INCREMENTAL_SUFFIX,
        }
    )
}

/// When a backup's file was made, and its kind, from its name.
pub fn parse_name(name: &str) -> Option<(OffsetDateTime, Kind)> {
    let rest = name.strip_prefix(NAME_PREFIX)?;
    let (stamp, kind) = if let Some(s) = rest.strip_suffix(INCREMENTAL_SUFFIX) {
        (s, Kind::Incremental)
    } else {
        (rest.strip_suffix(FULL_SUFFIX)?, Kind::Full)
    };
    let format = time::macros::format_description!("[year][month][day]T[hour][minute][second]Z");
    time::PrimitiveDateTime::parse(stamp, &format)
        .ok()
        .map(|t| (t.assume_utc(), kind))
}

/// The backups to delete from `names` (file names under a prefix): past
/// the newest `keep`, or older than `days`, but never the newest, nor any
/// a kept incremental backup needs (those before it, back to the full
/// one). Other files are left alone.
pub fn to_prune(
    names: &[String],
    keep: usize,
    days: Option<i32>,
    now: OffsetDateTime,
) -> Vec<String> {
    let mut dated: Vec<(OffsetDateTime, Kind, &String)> = names
        .iter()
        .filter_map(|n| parse_name(n).map(|(t, k)| (t, k, n)))
        .collect();
    // Newest first.
    dated.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.2.cmp(a.2)));
    let mut kept: Vec<bool> = dated
        .iter()
        .enumerate()
        .map(|(i, (t, _, _))| {
            let too_old = days.is_some_and(|d| *t < now - time::Duration::days(i64::from(d)));
            i == 0 || (i < keep && !too_old)
        })
        .collect();
    // A kept incremental keeps what's before it, to its full backup.
    let mut needed = false;
    for i in 0..dated.len() {
        if needed {
            kept[i] = true;
        }
        needed = kept[i] && dated[i].1 == Kind::Incremental;
    }
    dated
        .iter()
        .zip(kept)
        .filter(|(_, k)| !k)
        .map(|((_, _, n), _)| (*n).clone())
        .collect()
}

/// A stored file, as the last backup saw it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Indexed {
    pub key: String,
    pub size: u64,
    /// Last written, in milliseconds since 1970.
    #[serde(default)]
    pub modified_ms: Option<i64>,
    #[serde(default)]
    pub etag: Option<String>,
    /// The backup (file name) that holds its bytes.
    #[serde(rename = "in")]
    pub held_in: String,
}

impl Indexed {
    /// Whether `file` is this one unchanged.
    pub fn same(&self, file: &huxley_storage::StoredFile) -> bool {
        self.size == file.size
            && self.modified_ms == Some(file.modified_ms)
            && self.etag == file.etag
    }
}

/// What's in a backup's index entries (`index/<n>.jsonl`): one
/// [`Indexed`] a line.
pub const INDEX_DIR: &str = "index/";
/// Index entries go in parts of about this many bytes.
pub const INDEX_PART_BYTES: usize = 8 * 1024 * 1024;

/// The previous backup's files, by key.
pub type Previous = HashMap<String, Indexed>;

/// Which earlier backups a restore must read, and the files wanted from
/// each: those in `index` held in a backup other than `this`.
pub fn wanted(index: &[Indexed], this: &str) -> BTreeMap<String, BTreeSet<String>> {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for f in index {
        if f.held_in != this {
            out.entry(f.held_in.clone())
                .or_default()
                .insert(f.key.clone());
        }
    }
    out
}

/// Whether the next backup is full: files aren't backed up, there's no
/// index to compare with, or `since_full` incrementals have been made
/// since the last full one and `full_every` says it's time.
pub fn next_kind(include_files: bool, has_index: bool, since_full: i64, full_every: i32) -> Kind {
    if !include_files || !has_index || since_full + 1 >= i64::from(full_every.max(1)) {
        Kind::Full
    } else {
        Kind::Incremental
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn names_carry_their_time_and_kind() {
        let at = datetime!(2026-12-24 02:00:05 UTC);
        let full = file_name(at, Kind::Full);
        assert_eq!(full, "huxley-backup-20261224T020005Z.tar.gz.age");
        assert_eq!(parse_name(&full), Some((at, Kind::Full)));
        let inc = file_name(at, Kind::Incremental);
        assert_eq!(inc, "huxley-backup-20261224T020005Z-incremental.tar.gz.age");
        assert_eq!(parse_name(&inc), Some((at, Kind::Incremental)));
        assert_eq!(parse_name("notes.txt"), None);
        assert_eq!(parse_name("huxley-backup-nope.tar.gz.age"), None);
    }

    fn day(d: i64, kind: Kind) -> String {
        file_name(
            datetime!(2026-12-01 02:00 UTC) + time::Duration::days(d - 1),
            kind,
        )
    }

    #[test]
    fn pruning_keeps_the_newest() {
        let now = datetime!(2026-12-05 03:00 UTC);
        let names: Vec<String> = (1..=5)
            .map(|d| day(d, Kind::Full))
            .chain(["readme.txt".to_owned()])
            .collect();
        // 1st … 5th: keep 3 → the 1st and 2nd go.
        let gone = to_prune(&names, 3, None, now);
        assert_eq!(gone, [names[1].clone(), names[0].clone()]);
        // Also none older than 2 days (before the 3rd, 03:00): the 1st,
        // 2nd and 3rd (02:00) go.
        assert_eq!(to_prune(&names, 10, Some(2), now).len(), 3);
        // The newest stays even when it's old.
        let old = vec![file_name(datetime!(2020-01-01 00:00 UTC), Kind::Full)];
        assert_eq!(to_prune(&old, 1, Some(1), now), Vec::<String>::new());
    }

    #[test]
    fn pruning_keeps_whole_chains() {
        let now = datetime!(2026-12-10 03:00 UTC);
        // F1 I2 I3 F4 I5 I6 (6 newest).
        let names: Vec<String> = [
            (1, Kind::Full),
            (2, Kind::Incremental),
            (3, Kind::Incremental),
            (4, Kind::Full),
            (5, Kind::Incremental),
            (6, Kind::Incremental),
        ]
        .iter()
        .map(|(d, k)| day(*d, *k))
        .collect();
        // Keep 2: I6 and I5, which need F4. The first chain goes.
        let mut gone = to_prune(&names, 2, None, now);
        gone.sort();
        assert_eq!(gone, names[..3].to_vec());
        // Keep 4: I6 I5 F4 I3, and I3 needs I2 and F1: nothing goes.
        assert_eq!(to_prune(&names, 4, None, now), Vec::<String>::new());
        // Keep 1, none older than a day: the newest stays, and so does
        // its chain.
        let mut gone = to_prune(&names, 1, Some(1), now);
        gone.sort();
        assert_eq!(gone, names[..3].to_vec());
    }

    #[test]
    fn the_next_backup_is_full_every_so_often() {
        assert_eq!(next_kind(true, true, 0, 7), Kind::Incremental);
        assert_eq!(next_kind(true, true, 5, 7), Kind::Incremental);
        assert_eq!(next_kind(true, true, 6, 7), Kind::Full);
        assert_eq!(next_kind(true, false, 0, 7), Kind::Full, "no index");
        assert_eq!(next_kind(false, true, 0, 7), Kind::Full, "no files");
        assert_eq!(next_kind(true, true, 0, 1), Kind::Full, "always full");
    }

    #[test]
    fn restores_want_files_from_earlier_backups() {
        let f = |key: &str, held_in: &str| Indexed {
            key: key.into(),
            size: 1,
            modified_ms: Some(1),
            etag: None,
            held_in: held_in.into(),
        };
        let index = vec![f("a", "new"), f("b", "old"), f("c", "older"), f("d", "old")];
        let w = wanted(&index, "new");
        assert_eq!(w.len(), 2);
        assert_eq!(w["old"], BTreeSet::from(["b".to_owned(), "d".to_owned()]));
        assert_eq!(w["older"], BTreeSet::from(["c".to_owned()]));
        let file = huxley_storage::StoredFile {
            key: "a".into(),
            size: 1,
            modified_ms: 1,
            etag: None,
        };
        assert!(index[0].same(&file));
        assert!(!index[0].same(&huxley_storage::StoredFile {
            modified_ms: 2,
            ..file
        }));
    }
}
