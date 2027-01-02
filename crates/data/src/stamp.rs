//! What an M evaluation read, so a caller can tell whether running it again could give other
//! rows (gap G126, the cache between refreshes).
//!
//! A [`Trace`] set in [`crate::SourceOptions::trace`] is shared by every interpreter the
//! evaluation starts (fast paths, threads). It records each local file and folder the query
//! resolved, through the file sandbox every file function goes through (`File.Contents`,
//! `Folder.Files`, `Folder.Contents`), and marks the evaluation *volatile* when it read anything
//! that cannot be stamped: a connector (network, databases), or the clock (`DateTime.LocalNow`,
//! `DateTimeZone.UtcNow`, unseeded random numbers, evaluation ids, which all derive from it).
//!
//! [`stamp`] gives a source's stamp: a file's size and modification time; a folder's, every
//! entry under it (relative name, kind, size, modification time). The trace takes each stamp
//! when the query first resolves the source, before reading it, so a source written during the
//! evaluation has another stamp the next time. The same rows come back when the query text, its
//! options and every stamp are the same.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// A local source an evaluation read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceKind {
    /// A file (`File.Contents`).
    File,
    /// A folder listing, recursively (`Folder.Files`, `Folder.Contents`).
    Folder,
}

impl SourceKind {
    /// The kind's name (`file`, `folder`).
    pub fn name(self) -> &'static str {
        match self {
            SourceKind::File => "file",
            SourceKind::Folder => "folder",
        }
    }

    /// The kind of a [`Self::name`].
    pub fn from_name(s: &str) -> Option<Self> {
        match s {
            "file" => Some(SourceKind::File),
            "folder" => Some(SourceKind::Folder),
            _ => None,
        }
    }
}

/// Sources kept at most: a query reading more is volatile (never reused).
const MAX_SOURCES: usize = 4_096;
/// Cut answers told at most.
const MAX_CUTS: usize = 20;
/// Entries a folder's stamp walks at most; a larger folder has no stamp.
const MAX_FOLDER_ENTRIES: usize = 200_000;
/// Folder depth a folder's stamp walks at most; a deeper folder has no stamp.
const MAX_FOLDER_DEPTH: usize = 64;

#[derive(Debug, Default)]
struct Inner {
    sources: Vec<(SourceKind, PathBuf, Option<u64>)>,
    volatile: bool,
    /// The columns with values that did not read as their type, and how many.
    unread: Vec<(String, usize)>,
    /// The columns a type step makes whole numbers, each with what it rounded.
    losing: Vec<(String, Losing)>,
    /// The columns a type step makes dates, each with a time of day it dropped, when asked for.
    timed: Vec<(String, Losing)>,
    watching_times: bool,
    /// What the services left out of their answers, each in its words.
    cuts: Vec<String>,
}

/// What the type step of a column changed: a number it rounded, as it came (of a column of dates, a moment whose
/// time of day it dropped), one it read from a text whose separators are not where thousands are (`1,5`, read as 15), and
/// a code it read as a number without its zeros in front (`00123`).
#[derive(Debug, Clone)]
pub(crate) struct Losing {
    rounded: Least,
    grouped: Least,
    zeros: LeastCode,
    /// Whether the type is one of whole numbers.
    rounds: bool,
    /// Whether it notes the dates that lose a time of day, not the numbers.
    times: bool,
}

impl Losing {
    fn new(times: bool) -> Self {
        Self {
            rounded: Least::new(),
            grouped: Least::new(),
            zeros: LeastCode::new(),
            rounds: false,
            times,
        }
    }

    /// Whether it notes the dates that lose a time of day, not the numbers that lose decimals.
    pub(crate) fn times(&self) -> bool {
        self.times
    }

    /// Whether the type step rounds, so that the numbers with decimals are to be noted.
    pub(crate) fn rounds(&self) -> bool {
        self.rounds
    }

    /// Whether [`Losing::note`] of `x` would change what is told: a smaller number was not noted before it.
    pub(crate) fn would_note(&self, x: f64) -> bool {
        self.rounded.is_over(x)
    }

    /// Notes that `x` was rounded.
    pub(crate) fn note(&self, x: f64) {
        self.rounded.note(x);
    }

    /// Notes that `x` was read from a text with a separator out of place.
    pub(crate) fn note_grouped(&self, x: f64) {
        self.grouped.note(x);
    }

    /// Notes the digits `b`, read as a number, when they start with a zero that the number does not keep.
    #[inline]
    pub(crate) fn note_zeros(&self, b: &[u8]) {
        if !self.times
            && let [b'0', b'0'..=b'9', ..] = b
            && b.iter().all(u8::is_ascii_digit)
        {
            self.zeros.note(b);
        }
    }
}

/// The first of some codes that start with zeros, by the number of zeros then by their digits, in one word as
/// [`Least`]: 7 bits of zeros, then the first 17 digits after them.
#[derive(Debug, Clone)]
struct LeastCode(Arc<AtomicU64>);

impl LeastCode {
    const NONE: u64 = u64::MAX;
    const DIGITS: usize = 17;
    const SHIFT: u32 = 57;

    fn new() -> Self {
        Self(Arc::new(AtomicU64::new(Self::NONE)))
    }

    /// `code`: two ASCII digits or more, the first a zero.
    fn note(&self, code: &[u8]) {
        // (the last digit is the number's, be it a zero)
        let zeros = code.iter().take_while(|c| **c == b'0').count();
        let zeros = zeros.min(code.len().saturating_sub(1));
        let digits = code.iter().skip(zeros).take(Self::DIGITS);
        let value = digits.fold(0u64, |v, c| {
            v.saturating_mul(10)
                .saturating_add(u64::from(c.saturating_sub(b'0')))
        });
        let key = ((zeros.min(126) as u64) << Self::SHIFT) | value;
        if key < self.0.load(Ordering::Relaxed) {
            self.0.fetch_min(key, Ordering::Relaxed);
        }
    }

    /// The code as it was written; one of more digits than are kept ends with `…`.
    fn noted(&self) -> Option<String> {
        let key = self.0.load(Ordering::Relaxed);
        if key == Self::NONE {
            return None;
        }
        let zeros = usize::try_from(key >> Self::SHIFT).ok()?;
        let value = (key & ((1 << Self::SHIFT) - 1)).to_string();
        let cut = if value.len() < Self::DIGITS { "" } else { "…" };
        Some(format!("{}{value}{cut}", "0".repeat(zeros)))
    }
}

/// The first of some numbers in their order, so that the threads of a load say the same whichever is ahead.
#[derive(Debug, Clone)]
struct Least(Arc<AtomicU64>);

impl Least {
    /// Of no number yet: above every one.
    const NONE: u64 = u64::MAX;
    const SIGN: u64 = 1 << 63;

    fn new() -> Self {
        Self(Arc::new(AtomicU64::new(Self::NONE)))
    }

    /// `x` as a word in the order of the numbers.
    fn key(x: f64) -> u64 {
        let bits = x.to_bits();
        if bits & Self::SIGN == 0 {
            bits | Self::SIGN
        } else {
            !bits
        }
    }

    /// Whether `x` is under the least noted.
    fn is_over(&self, x: f64) -> bool {
        Self::key(x) < self.0.load(Ordering::Relaxed)
    }

    fn note(&self, x: f64) {
        let key = Self::key(x);
        if self.is_over(x) {
            self.0.fetch_min(key, Ordering::Relaxed);
        }
    }

    fn noted(&self) -> Option<f64> {
        let key = self.0.load(Ordering::Relaxed);
        let bits = if key & Self::SIGN == 0 {
            !key
        } else {
            key & !Self::SIGN
        };
        (key != Self::NONE).then(|| f64::from_bits(bits))
    }
}

/// What an evaluation read; clones share the same record.
#[derive(Debug, Clone, Default)]
pub struct Trace(Arc<Mutex<Inner>>);

impl PartialEq for Trace {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Trace {
    /// A new, empty record.
    pub fn new() -> Self {
        Self::default()
    }

    fn with<R>(&self, f: impl FnOnce(&mut Inner) -> R) -> R {
        let mut g = match self.0.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        f(&mut g)
    }

    /// Records a local source and its stamp now, the first time it is read.
    pub(crate) fn source(&self, kind: SourceKind, path: &Path) {
        let known = self.with(|i| {
            if i.sources.iter().any(|(k, p, _)| *k == kind && p == path) {
                return true;
            }
            if i.sources.len() >= MAX_SOURCES {
                i.volatile = true;
                return true;
            }
            false
        });
        if known {
            return;
        }
        let now = stamp(kind, path);
        self.with(|i| {
            if !i.sources.iter().any(|(k, p, _)| *k == kind && p == path) {
                i.sources.push((kind, path.to_path_buf(), now));
            }
        });
    }

    /// Marks the evaluation as reading something without a stamp.
    pub(crate) fn volatile(&self) {
        self.with(|i| i.volatile = true);
    }

    /// Whether the evaluation read something without a stamp.
    pub fn is_volatile(&self) -> bool {
        self.with(|i| i.volatile)
    }

    /// Counts the error values of the columns `names`, which the load makes blank.
    pub(crate) fn unread<'a>(&self, names: impl Iterator<Item = &'a str>, errors: &[usize]) {
        for (name, n) in names.zip(errors).filter(|(_, n)| **n > 0) {
            self.with(|i| match i.unread.iter_mut().find(|(c, _)| c == name) {
                Some((_, all)) => *all = all.saturating_add(*n),
                None => i.unread.push((name.to_string(), *n)),
            });
        }
    }

    /// The query's columns with values that did not read as their type, left blank by the load, and how
    /// many of them.
    pub fn unread_columns(&self) -> Vec<(String, usize)> {
        self.with(|i| i.unread.clone())
    }

    /// Where the type step of the column `name` notes the numbers it changes; `rounds`: to whole ones too.
    pub(crate) fn losing(&self, name: &str, rounds: bool) -> Losing {
        self.with(|i| {
            if let Some((_, l)) = i.losing.iter().find(|(c, _)| c == name) {
                return Losing { rounds, ..l.clone() };
            }
            let made = Losing::new(false);
            i.losing.push((name.to_string(), made.clone()));
            Losing { rounds, ..made }
        })
    }

    /// A record of the times of day that a type of dates drops too ([`Trace::timed_columns`]): a query that asks
    /// for dates of moments is right to, so a load does not note them.
    pub(crate) fn with_times() -> Self {
        let t = Self::new();
        t.with(|i| i.watching_times = true);
        t
    }

    /// Where the type step to dates of the column `name` notes a time of day, when that is asked for.
    pub(crate) fn timed(&self, name: &str) -> Option<Losing> {
        self.with(|i| {
            if !i.watching_times {
                return None;
            }
            if let Some((_, l)) = i.timed.iter().find(|(c, _)| c == name) {
                return Some(l.clone());
            }
            let made = Losing::new(true);
            i.timed.push((name.to_string(), made.clone()));
            Some(made)
        })
    }

    /// The columns whose type step to dates met a time of day.
    pub(crate) fn timed_columns(&self) -> Vec<String> {
        self.with(|i| {
            let noted = i.timed.iter().filter(|(_, l)| l.rounded.noted().is_some());
            noted.map(|(c, _)| c.clone()).collect()
        })
    }

    /// The columns whose type step made whole numbers of numbers with decimals, in the order of the steps,
    /// each with the smallest number so rounded. (`Int64.Type` does so without an error.)
    pub fn rounded_columns(&self) -> Vec<(String, f64)> {
        self.with(|i| {
            let noted = i.losing.iter();
            noted
                .filter_map(|(c, l)| Some((c.clone(), l.rounded.noted()?)))
                .collect()
        })
    }

    /// The columns with texts read as numbers although their separators are not where thousands are, each
    /// with the smallest number so read.
    pub fn misgrouped_columns(&self) -> Vec<(String, f64)> {
        self.with(|i| {
            let noted = i.losing.iter();
            noted
                .filter_map(|(c, l)| Some((c.clone(), l.grouped.noted()?)))
                .collect()
        })
    }

    /// The columns with codes read as numbers without their zeros in front (`00123`, read as 123), each with one of
    /// them as it is written.
    pub fn unzeroed_columns(&self) -> Vec<(String, String)> {
        self.with(|i| {
            let noted = i.losing.iter();
            noted
                .filter_map(|(c, l)| Some((c.clone(), l.zeros.noted()?)))
                .collect()
        })
    }

    /// Notes that a service left rows out of its answer, as `said` tells it.
    pub(crate) fn cut(&self, said: String) {
        self.with(|i| {
            if i.cuts.len() < MAX_CUTS && !i.cuts.contains(&said) {
                i.cuts.push(said);
            }
        });
    }

    /// What the services left out of their answers ([`crate::connect::Source::cut`]), in the order they were read.
    pub fn cuts(&self) -> Vec<String> {
        self.with(|i| i.cuts.clone())
    }

    /// The local sources read, in the order first read, with their stamps when first read
    /// (`None`: missing or without a stamp).
    pub fn sources(&self) -> Vec<(SourceKind, PathBuf, Option<u64>)> {
        self.with(|i| i.sources.clone())
    }
}

fn mtime_text(m: &std::fs::Metadata) -> Option<String> {
    let t = m.modified().ok()?;
    Some(match t.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => format!("{}.{:09}", d.as_secs(), d.subsec_nanos()),
        Err(e) => format!("-{}.{:09}", e.duration().as_secs(), e.duration().subsec_nanos()),
    })
}

/// The stamp of a source now: a file's size and modification time, a folder's entries (names,
/// kinds, sizes and times, recursively; linked folders listed, not entered, as the folder
/// functions do). `None` when it cannot be read, has no modification time, or a folder is too
/// large or deep: such a source is never reused.
pub fn stamp(kind: SourceKind, path: &Path) -> Option<u64> {
    let mut parts: Vec<String> = vec!["bicraft-stamp/1".into(), kind.name().into()];
    match kind {
        SourceKind::File => {
            let m = std::fs::metadata(path).ok()?;
            if !m.is_file() {
                return None;
            }
            parts.push(m.len().to_string());
            parts.push(mtime_text(&m)?);
        }
        SourceKind::Folder => {
            let m = std::fs::metadata(path).ok()?;
            if !m.is_dir() {
                return None;
            }
            let mut count = 0usize;
            walk(path, "", 0, &mut count, &mut parts)?;
        }
    }
    let refs: Vec<&str> = parts.iter().map(String::as_str).collect();
    Some(crate::store::fingerprint(&refs))
}

fn walk(dir: &Path, rel: &str, depth: usize, count: &mut usize, parts: &mut Vec<String>) -> Option<()> {
    if depth > MAX_FOLDER_DEPTH {
        return None;
    }
    let mut items: Vec<(String, PathBuf)> = Vec::new();
    for item in std::fs::read_dir(dir).ok()? {
        let item = item.ok()?;
        *count = count.saturating_add(1);
        if *count > MAX_FOLDER_ENTRIES {
            return None;
        }
        items.push((item.file_name().to_string_lossy().into_owned(), item.path()));
    }
    items.sort();
    for (name, path) in items {
        let rel = format!("{rel}/{name}");
        let link = std::fs::symlink_metadata(&path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        match std::fs::metadata(&path) {
            Ok(m) => {
                parts.push(rel.clone());
                parts.push(if m.is_dir() { "d" } else { "f" }.into());
                parts.push(m.len().to_string());
                parts.push(mtime_text(&m).unwrap_or_default());
                if m.is_dir() && !link {
                    walk(&path, &rel, depth.saturating_add(1), count, parts)?;
                }
            }
            Err(_) => {
                parts.push(rel);
                parts.push("?".into());
            }
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_stamp_follows_its_size_and_time_and_a_folder_its_entries() {
        let dir = crate::tempdir::TempDir::new("stamp");
        let f = dir.path().join("a.csv");
        std::fs::write(&f, "x\n1\n").unwrap();
        let a = stamp(SourceKind::File, &f).unwrap();
        let folder = stamp(SourceKind::Folder, dir.path()).unwrap();
        assert_eq!(stamp(SourceKind::File, &f), Some(a));
        std::fs::write(&f, "x\n12\n").unwrap();
        assert_ne!(stamp(SourceKind::File, &f), Some(a));
        assert_ne!(stamp(SourceKind::Folder, dir.path()), Some(folder));
        let now = stamp(SourceKind::Folder, dir.path());
        std::fs::write(dir.path().join("b.csv"), "x\n").unwrap();
        assert_ne!(stamp(SourceKind::Folder, dir.path()), now);
        assert_eq!(stamp(SourceKind::File, &dir.path().join("missing")), None);
    }
}
