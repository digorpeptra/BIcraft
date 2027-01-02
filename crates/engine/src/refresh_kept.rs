//! What the refreshes of a PBIX read, kept for the next session (gap G126): the entries of [`crate::refresh_cache`],
//! so that `model.refresh` keeps the tables whose sources did not change after the file is opened again, as it does
//! within a session.
//! Role: cache table source (import-mode)
//!
//! - **What is kept** of a file: its path and stamp, the version that refreshed it, and of each table its name, a
//!   fingerprint and the paths of the files and folders its query read. No row, query text, parameter or credential. It is never
//!   written in the PBIX, which travels: these are paths of this computer.
//! - **When it is used**: by the same version, while the file has the stamp it had once written, and only when it is the file
//!   this session opened. A session that holds older rows than the file has must not find them current.
//! - **A save of the report alone** keeps the tables' storage as it is, so the entries follow the file. A save that writes the model
//!   does not: it may write a table without its rows.
//! - **Where**: `refreshes` in this user's cache folder ([`crate::kept_here`]); nothing in server mode.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use aws_lc_rs::digest::{SHA256, digest};
use bicraft_data::stamp::{SourceKind, stamp};
use serde_json::{Value, json};

use crate::Session;
use crate::disk::State;
use crate::kept_here::{Kind, private, used};
use crate::refresh_cache::{Entry, MAX_NOTES, NOTE, PbixReuse};

/// Most bytes of a record; a longer one is neither written nor read.
const MAX_FILE: u64 = 16 << 20;

/// What a record says.
struct Record {
    version: String,
    path: String,
    file: u64,
    entries: Vec<Entry>,
}

impl Record {
    /// `None` when any of it does not read.
    fn parse(bytes: &[u8]) -> Option<Record> {
        let v: Value = serde_json::from_slice(bytes).ok()?;
        let text = |k: &str| v.get(k)?.as_str().map(str::to_string);
        let notes = v.get("entries")?.as_array()?;
        if notes.len() > MAX_NOTES {
            return None;
        }
        let entries = notes.iter().map(|n| Entry::from_note(NOTE, n.as_str()?));
        Some(Record {
            version: text("version")?,
            path: text("path")?,
            file: u64::from_str_radix(&text("file")?, 16).ok()?,
            entries: entries.collect::<Option<_>>()?,
        })
    }

    fn bytes(&self) -> Vec<u8> {
        let entries: Vec<String> = self.entries.iter().map(|e| e.note().1).collect();
        json!({
            "version": self.version,
            "path": self.path,
            "file": format!("{:016x}", self.file),
            "entries": entries,
        })
        .to_string()
        .into_bytes()
    }

    fn read(file: &Path) -> Option<Record> {
        let mut bytes = Vec::new();
        let f = std::fs::File::open(file).ok()?;
        f.take(MAX_FILE).read_to_end(&mut bytes).ok()?;
        Record::parse(&bytes)
    }
}

/// The fuzzers' entry ([`crate::fuzz`]): `data` as a record. One that reads is written, and reads back as itself.
pub(crate) fn fuzz(data: &[u8]) {
    let Some(r) = Record::parse(data) else { return };
    assert!(r.entries.len() <= MAX_NOTES);
    let again = Record::parse(&r.bytes());
    assert!(again.is_some_and(|a| {
        (a.version, a.path, a.file, a.entries) == (r.version, r.path, r.file, r.entries)
    }));
}

/// The files the record at `path` is about: the PBIX, then what its tables were read from. `None`: it does not read.
pub(crate) fn sources_of(path: &Path) -> Option<Vec<String>> {
    let r = Record::read(path)?;
    let read = r.entries.iter().flat_map(|e| &e.sources);
    let read = read.map(|(_, p)| p.to_string_lossy().into_owned());
    let mut all: Vec<String> = std::iter::once(r.path).chain(read).collect();
    all.sort();
    all.dedup();
    Some(all)
}

/// The record of the PBIX at `path` and the whole path it is kept under; `None`: nothing is kept.
fn place(s: &Session, path: &Path) -> Option<(PathBuf, String)> {
    if s.server.is_some() {
        return None;
    }
    let dir = s.kept_home().dir(Kind::Refreshes)?;
    let whole = std::fs::canonicalize(path).ok()?.to_str()?.to_string();
    let name = digest(&SHA256, whole.as_bytes());
    let name = bicraft_env::encode::hex(name.as_ref());
    Some((Kind::Refreshes.file(&dir, &name), whole))
}

fn kept(s: &Session, path: &Path) -> Option<Vec<Entry>> {
    let (file, whole) = place(s, path)?;
    if !private(file.parent()?) {
        return None;
    }
    let r = Record::read(&file)?;
    let current = r.version == env!("CARGO_PKG_VERSION")
        && r.path == whole
        && stamp(SourceKind::File, path) == Some(r.file);
    current.then(|| {
        used(&file);
        r.entries
    })
}

/// Whether the open file is on the disk as this session read or wrote it.
fn as_opened(s: &Session) -> bool {
    s.source.as_ref().is_some_and(|source| {
        s.disk
            .as_ref()
            .is_some_and(|seen| seen.identity_of(source).is_some())
            && matches!(crate::disk::check(s.disk.as_ref(), source), Ok(State::Same))
    })
}

/// What the tables stored in the open PBIX, at `path`, were read from: this session's last refresh of it, else the
/// one kept. Empty when the file is not the one they describe.
pub(crate) fn entries(s: &Session, path: &Path) -> Vec<Entry> {
    if !as_opened(s) {
        return Vec::new();
    }
    let own = s.refresh_reuse.as_ref().and_then(|r| r.valid_for(path));
    own.map(<[_]>::to_vec)
        .or_else(|| kept(s, path))
        .unwrap_or_default()
}

/// Remembers what the tables of the PBIX just written at `path` were read from, in this session and for the next.
/// Nothing is said when it cannot be kept: their queries run again.
pub(crate) fn remember(s: &mut Session, path: &Path, entries: Vec<Entry>) {
    s.refresh_reuse = stamp(SourceKind::File, path).map(|file| PbixReuse {
        path: path.to_path_buf(),
        file,
        entries,
    });
    if let Some(r) = &s.refresh_reuse {
        let _ = keep(s, r);
    }
}

fn keep(s: &Session, r: &PbixReuse) -> Option<()> {
    let (file, whole) = place(s, &r.path)?;
    let record = Record {
        version: env!("CARGO_PKG_VERSION").to_string(),
        path: whole,
        file: r.file,
        entries: r.entries.clone(),
    };
    let bytes = record.bytes();
    if r.entries.is_empty() || r.entries.len() > MAX_NOTES || bytes.len() as u64 >= MAX_FILE {
        // (what is there describes the file before)
        return std::fs::remove_file(&file).ok();
    }
    let home = s.kept_home();
    home.ready(Kind::Refreshes, file.parent()?)?;
    bicraft_env::files::replace_private(&file, &bytes).ok()?;
    home.tidy(Kind::Refreshes, &file);
    Some(())
}

#[cfg(test)]
#[path = "refresh_kept_tests.rs"]
pub(crate) mod tests;
