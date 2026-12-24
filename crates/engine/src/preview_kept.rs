//! Tables loaded by Power Query kept for the next session (`docs/storage-engine.md`, "Tables kept
//! between sessions", gap G270): the rows of a table a session loaded from its query are written
//! to one file of a cache folder of this user, and a later session reads them back instead of
//! running the query, when nothing they came from has changed.
//!
//! Role: cache table rows (import-mode)
//!
//! - **What identifies the rows.** The file's name is a SHA-256 of the table's definition (its
//!   queries, the queries and parameters they reference, its columns, the cultures), the
//!   evaluation's options (file root, privacy levels, local offset, limits) and this build of
//!   BIcraft. The file holds, for each local file or folder the query read, a SHA-256 of its
//!   *content* (and, for a folder, of its entries' names, sizes, times and flags), computed again
//!   before the rows are given: a file rewritten with the same size and time is seen.
//! - **What is never kept.** A query that read a connector (web, databases), the clock or random
//!   numbers, a missing file, or a folder's access times; a source modified while the query ran
//!   or just before; a load that failed; a load that costs about as much as reading the rows back
//!   ([`worth_it`]); anything in server mode.
//! - **Where, and who reads it.** Never the project's folder. The user's own cache folder
//!   ([`folder`]), the files readable by their owner only; not under a Git repository nor in a
//!   portable copy's folder unless `BICRAFT_TABLE_CACHE` names a folder. The file holds the rows and
//!   the paths of the sources, never the text of a query.
//!
//! The file is read as hostile input: every count is checked against the bytes left before
//! anything is allocated, every code must be in its dictionary, and a CRC-32 of the whole must
//! match. A file that does not match is removed and the query runs.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use aws_lc_rs::digest::{Context, SHA256};
use bicraft_data::stamp::{SourceKind, Trace, stamp};
use bicraft_model::{SemanticModel, Table};
use bicraft_vertipaq::CellValue;

use super::store::{Codes, ColData, Derived, LiteralTable};
use crate::Session;

/// The file's first bytes.
const MAGIC: &[u8; 8] = b"BCTABLE\x01";
/// The files' extension.
const EXT: &str = "rows";
/// Most bytes of the folder, and of one file; the least recently used files go first beyond it.
const DEFAULT_MAX_BYTES: u64 = 4 << 30;
/// A file no session read for this long is removed.
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);
/// A temporary file older than this was left by a writer that stopped.
const TMP_AGE: Duration = Duration::from_secs(24 * 3600);
/// A source modified less than this before its load started may be written again under the same
/// time: the coarsest file times step by two seconds.
const SETTLED: Duration = Duration::from_secs(2);
/// A load faster than this is not kept.
const MIN_LOAD: Duration = Duration::from_millis(500);
/// Bytes read (and hashed) or written a second, taken low: what the kept file costs.
const BYTES_PER_SECOND: f64 = 500e6;
/// The load must cost at least this many times what reading the rows back does.
const GAIN: f64 = 3.0;
/// Entries of a folder read at most, and its depth: a larger folder is not kept.
const MAX_ENTRIES: usize = 100_000;
const MAX_DEPTH: usize = 64;
/// Longest text read back (a name, a path, a value).
const MAX_STR: usize = 1 << 30;
/// Columns read back at most.
const MAX_COLUMNS: u64 = 1 << 16;

type Digest = [u8; 32];

/// Where a session keeps tables, and its writes under way.
#[derive(Debug, Default)]
pub(crate) struct KeptTables {
    pub place: Place,
    /// The files being written; the session waits for them when it is dropped, so that a command
    /// that ends right after its answer keeps the rows too.
    writes: Mutex<Vec<std::thread::JoinHandle<()>>>,
}

/// See [`KeptTables`].
#[derive(Debug, Clone, Default)]
pub(crate) enum Place {
    /// [`folder`]; nothing in this crate's tests, which give their own.
    #[default]
    User,
    /// Tests: this folder, every load worth keeping.
    #[cfg(test)]
    Folder(PathBuf),
}

impl Drop for KeptTables {
    fn drop(&mut self) {
        self.finish();
    }
}

impl KeptTables {
    /// Waits for the files being written.
    pub(crate) fn finish(&self) {
        let writes = {
            let mut g = self
                .writes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            std::mem::take(&mut *g)
        };
        for w in writes {
            let _ = w.join();
        }
    }

    /// The folder, and whether every load is worth keeping.
    fn dir(&self) -> Option<(PathBuf, bool)> {
        match &self.place {
            Place::User if cfg!(test) => None,
            Place::User => folder().map(|d| (d, false)),
            #[cfg(test)]
            Place::Folder(d) => Some((d.clone(), true)),
        }
    }
}

/// The folder: `BICRAFT_TABLE_CACHE` (`off` / `0`: none), else `tables` in this user's own cache
/// folder ([`bicraft_env::app_dir_for`]), unless BIcraft runs as a portable copy (a removable or
/// shared drive may not keep owner-only permissions) or that folder is inside a Git repository.
fn folder() -> Option<PathBuf> {
    if let Some(v) = bicraft_env::var_os("BICRAFT_TABLE_CACHE").filter(|v| !v.is_empty()) {
        let off = v
            .to_str()
            .is_some_and(|t| matches!(t.trim().to_ascii_lowercase().as_str(), "0" | "off" | "false"));
        return (!off).then(|| PathBuf::from(v));
    }
    if matches!(bicraft_env::placement(), bicraft_env::Placement::Portable { .. }) {
        return None;
    }
    bicraft_env::app_dir(bicraft_env::Folder::Cache)
        .map(|b| b.join("tables"))
        .filter(|d| !in_git(d))
}

/// Whether `dir` is inside a Git repository (a home folder kept under Git).
fn in_git(dir: &Path) -> bool {
    dir.ancestors().any(|d| d.join(".git").exists())
}

/// Most bytes of the folder (`BICRAFT_TABLE_CACHE_MAX_MB`, default 4 GiB).
fn max_bytes() -> u64 {
    bicraft_env::var("BICRAFT_TABLE_CACHE_MAX_MB")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map_or(DEFAULT_MAX_BYTES, |mb| mb.saturating_mul(1 << 20))
}

/// Whether a load that took `load` is worth keeping, when reading it back reads `bytes` (the
/// sources, checked again, and the rows).
fn worth_it(load: Duration, bytes: u64) -> bool {
    load >= MIN_LOAD && load.as_secs_f64() >= GAIN * (bytes as f64 / BYTES_PER_SECOND)
}

/// One table's place in the folder.
pub(super) struct Slot {
    path: PathBuf,
    /// Tests: keep whatever the load cost.
    always: bool,
}

/// Where the rows of `t` are kept, when its load may be: every partition a Power Query query, a
/// folder to keep it in, not server mode. `root`: the folder its files are read under.
pub(super) fn slot(s: &Session, model: &SemanticModel, t: &Table, root: Option<&Path>) -> Option<Slot> {
    if s.server.is_some()
        || t.partitions.is_empty()
        || !t
            .partitions
            .iter()
            .all(|p| p.source_type.eq_ignore_ascii_case("m"))
    {
        return None;
    }
    let (dir, always) = s.kept_tables.dir()?;
    let mut h = Context::new(&SHA256);
    let mut part = |b: &[u8]| {
        h.update(&(b.len() as u64).to_le_bytes());
        h.update(b);
    };
    part(MAGIC);
    part(env!("CARGO_PKG_VERSION").as_bytes());
    part(&build().to_le_bytes());
    part(t.name.as_bytes());
    part(&crate::refresh::table_fingerprint(model, t).to_le_bytes());
    for p in &t.partitions {
        let expr = p.expression.as_deref().unwrap_or_default();
        // the row cap differs between callers and only refuses a table: `load` checks it
        let limits = bicraft_data::Limits::default();
        let o = crate::datasrc::source_options(Some(model), &s.privacy, &t.name, expr, root, limits);
        let text = crate::refresh_cache::options_text(expr, &o);
        // a folder's access times change without the folder changing
        if text.to_lowercase().contains("date accessed") {
            return None;
        }
        part(text.as_bytes());
    }
    let name: String = h.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect();
    Some(Slot {
        path: dir.join(name).with_extension(EXT),
        always,
    })
}

/// This program's own stamp: another build may evaluate a query otherwise under the same version.
fn build() -> u64 {
    static BUILD: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *BUILD.get_or_init(|| {
        std::env::current_exe()
            .ok()
            .and_then(|e| stamp(SourceKind::File, &e))
            .unwrap_or(0)
    })
}

impl Slot {
    /// The rows kept, when every source still has the content they were read from; `None` when
    /// there are none, or more than `max_rows` (the query then says so itself).
    pub(super) fn load(&self, max_rows: usize) -> Option<LiteralTable> {
        // a folder others may write in could hold rows this user's sessions never loaded
        if !private(self.path.parent()?) {
            return None;
        }
        let f = std::fs::File::open(&self.path).ok()?;
        let len = f.metadata().ok()?.len();
        let mut r = In {
            r: std::io::BufReader::with_capacity(1 << 20, f),
            crc: crc32fast::Hasher::new(),
            left: len.saturating_sub(4),
        };
        let got = match read_file(&mut r, max_rows) {
            Kept::Table(t) => {
                let mut tail = [0u8; 4];
                (r.left == 0
                    && r.r.read_exact(&mut tail).is_ok()
                    && u32::from_le_bytes(tail) == r.crc.finalize())
                .then_some(t)
            }
            Kept::TooManyRows => return None,
            Kept::Stale => None,
        };
        if got.is_none() {
            let _ = std::fs::remove_file(&self.path);
            return None;
        }
        // used now: the folder's trimming keeps it longest
        if let Ok(f) = std::fs::File::options().append(true).open(&self.path) {
            let _ = f.set_modified(SystemTime::now());
        }
        got
    }

    /// Keeps `data`, loaded from `started` on in `took`, whose queries read what `trace` says:
    /// written by a thread of `kept`, so that the visuals do not wait for it.
    pub(super) fn keep(
        self,
        kept: &KeptTables,
        data: &Arc<LiteralTable>,
        trace: Trace,
        started: SystemTime,
        took: Duration,
    ) {
        if trace.is_volatile() || (!self.always && took < MIN_LOAD) {
            return;
        }
        let data = Arc::clone(data);
        let run = move || {
            let _ = self.write(&data, &trace, started, took);
        };
        // without a thread the rows are loaded again by the next session
        if let Ok(h) = std::thread::Builder::new().name("keep-table".into()).spawn(run) {
            let mut g = kept
                .writes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            g.retain(|w| !w.is_finished());
            g.push(h);
        }
    }

    fn write(&self, data: &LiteralTable, trace: &Trace, started: SystemTime, took: Duration) -> Option<()> {
        let max = max_bytes();
        let settled = started.checked_sub(SETTLED)?;
        let read = trace.sources();
        let mut found = Vec::with_capacity(read.len());
        let mut bytes = data
            .columns
            .values()
            .map(|c| (c.codes.len() as u64).saturating_mul(width(c.values.len()) as u64))
            .fold(0u64, u64::saturating_add);
        if bytes > max {
            return None;
        }
        for (kind, path, _) in &read {
            let files = files_of(*kind, path)?;
            bytes = files.iter().fold(bytes, |n, f| n.saturating_add(f.len));
            if files.iter().any(|f| f.modified > settled) {
                return None;
            }
            found.push((*kind, path, files));
        }
        if !self.always && !worth_it(took, bytes) {
            return None;
        }
        let mut sources = Vec::with_capacity(found.len());
        for (kind, path, files) in &found {
            sources.push((*kind, path.to_str()?, digest(files)?));
        }
        // the content hashed is the content the query read: no stamp moved since it first did
        if read
            .iter()
            .any(|(kind, path, at)| at.is_none() || stamp(*kind, path) != *at)
        {
            return None;
        }
        let dir = self.path.parent()?;
        create_private(dir)?;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let tmp = self.path.with_extension(format!(
            "tmp{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let done = owner_only()
            .open(&tmp)
            .and_then(|f| write_file(f, data, &sources, max))
            .and_then(|()| std::fs::rename(&tmp, &self.path));
        if done.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        done.ok()?;
        trim(dir, &self.path, max, SystemTime::now());
        Some(())
    }
}

/// How a new file is opened: never an existing one, readable by its owner only (on Windows, what
/// the user's own `%LOCALAPPDATA%` gives its files).
fn owner_only() -> std::fs::OpenOptions {
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        o.mode(0o600);
    }
    o
}

/// Creates `dir`, for its owner only; `None` when it cannot be, or others may write in it.
fn create_private(dir: &Path) -> Option<()> {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        b.mode(0o700);
    }
    b.create(dir).ok()?;
    private(dir).then_some(())
}

/// Whether only its owner may write in `dir` (always true on Windows, where nothing is read).
fn private(dir: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::metadata(dir).is_ok_and(|m| m.permissions().mode() & 0o022 == 0)
    }
    #[cfg(not(unix))]
    {
        dir.is_dir()
    }
}

/// A file of a source, or an entry of a folder.
struct Found {
    /// What a query sees of it besides its content (a folder's entry), hashed with it.
    seen: String,
    /// The file to read; `None` for a folder's sub-folder or an entry that cannot be read.
    path: Option<PathBuf>,
    len: u64,
    modified: SystemTime,
}

/// What a query reading the source at `path` may see; `None` when it cannot be known.
fn files_of(kind: SourceKind, path: &Path) -> Option<Vec<Found>> {
    let m = std::fs::metadata(path).ok()?;
    let mut out = Vec::new();
    match kind {
        SourceKind::File if m.is_file() => out.push(Found {
            seen: String::new(),
            path: Some(path.to_path_buf()),
            len: m.len(),
            modified: m.modified().ok()?,
        }),
        SourceKind::Folder if m.is_dir() => walk(path, "", 0, &mut out)?,
        _ => return None,
    }
    Some(out)
}

/// The entries under `dir`, recursively; linked folders are listed, not entered, as the folder
/// functions do.
fn walk(dir: &Path, rel: &str, depth: usize, out: &mut Vec<Found>) -> Option<()> {
    if depth > MAX_DEPTH {
        return None;
    }
    let mut items = Vec::new();
    for item in std::fs::read_dir(dir).ok()? {
        let item = item.ok()?;
        items.push((item.file_name().to_str()?.to_string(), item.path()));
        if items.len().saturating_add(out.len()) > MAX_ENTRIES {
            return None;
        }
    }
    items.sort();
    for (name, path) in items {
        let rel = format!("{rel}/{name}");
        let link = std::fs::symlink_metadata(&path).ok()?.file_type().is_symlink();
        let Ok(m) = std::fs::metadata(&path) else {
            // a link to nothing: not listed by the folder functions
            out.push(Found {
                seen: rel,
                path: None,
                len: 0,
                modified: SystemTime::UNIX_EPOCH,
            });
            continue;
        };
        let modified = m.modified().ok()?;
        #[cfg(windows)]
        let flags = std::os::windows::fs::MetadataExt::file_attributes(&m);
        #[cfg(not(windows))]
        let flags = u32::from(m.permissions().readonly());
        out.push(Found {
            seen: format!(
                "{rel}\u{1}{}\u{1}{link}\u{1}{flags}\u{1}{modified:?}\u{1}{:?}",
                m.is_dir(),
                m.created().ok()
            ),
            path: m.is_file().then(|| path.clone()),
            len: if m.is_file() { m.len() } else { 0 },
            modified,
        });
        if m.is_dir() && !link {
            walk(&path, &rel, depth.saturating_add(1), out)?;
        }
    }
    Some(())
}

/// SHA-256 of what a query sees of `files`: their content, and what a folder lists of them.
fn digest(files: &[Found]) -> Option<Digest> {
    let mut h = Context::new(&SHA256);
    let mut buf = vec![0u8; 1 << 20];
    for f in files {
        h.update(&(f.seen.len() as u64).to_le_bytes());
        h.update(f.seen.as_bytes());
        let mut n = 0u64;
        if let Some(p) = &f.path {
            let mut r = std::fs::File::open(p).ok()?;
            loop {
                let got = match r.read(&mut buf) {
                    Ok(0) => break,
                    Ok(got) => got,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => return None,
                };
                h.update(buf.get(..got)?);
                n = n.saturating_add(got as u64);
            }
        }
        h.update(&n.to_le_bytes());
    }
    h.finish().as_ref().try_into().ok()
}

/// Bytes of one code of a column of `values` values.
fn width(values: usize) -> usize {
    match values {
        0..=0x100 => 1,
        0x101..=0x1_0000 => 2,
        _ => 4,
    }
}

fn kind_code(k: SourceKind) -> u8 {
    match k {
        SourceKind::File => 0,
        SourceKind::Folder => 1,
    }
}

fn write_file(
    f: std::fs::File,
    data: &LiteralTable,
    sources: &[(SourceKind, &str, Digest)],
    max: u64,
) -> std::io::Result<()> {
    let mut w = Out {
        w: std::io::BufWriter::with_capacity(1 << 20, f),
        crc: crc32fast::Hasher::new(),
        left: max,
    };
    w.bytes(MAGIC)?;
    w.u64(sources.len() as u64)?;
    for (kind, path, digest) in sources {
        w.bytes(&[kind_code(*kind)])?;
        w.str(path)?;
        w.bytes(digest)?;
    }
    w.u64(data.rows as u64)?;
    w.u64(data.columns.len() as u64)?;
    let mut names: Vec<&String> = data.columns.keys().collect();
    names.sort();
    for name in names {
        let Some(c) = data.columns.get(name) else { continue };
        w.str(name)?;
        w.u64(c.values.len() as u64)?;
        for v in &c.values {
            match v {
                CellValue::Null => w.bytes(&[0])?,
                CellValue::Int(n) => w.tagged(1, &n.to_le_bytes())?,
                CellValue::Real(x) => w.tagged(2, &x.to_bits().to_le_bytes())?,
                CellValue::Decimal(n) => w.tagged(3, &n.to_le_bytes())?,
                CellValue::DateTime(x) => w.tagged(4, &x.to_bits().to_le_bytes())?,
                CellValue::Bool(b) => w.tagged(5, &[u8::from(*b)])?,
                CellValue::Text(s) => {
                    w.bytes(&[6])?;
                    w.str(s)?;
                }
            }
        }
        let codes = c.codes.plain();
        if codes.len() != data.rows {
            return Err(std::io::Error::other("a column without its rows"));
        }
        let width = width(c.values.len());
        let mut buf = Vec::with_capacity(1 << 18);
        for chunk in codes.chunks(1 << 16) {
            buf.clear();
            for x in chunk {
                buf.extend(x.to_le_bytes().iter().take(width));
            }
            w.bytes(&buf)?;
        }
    }
    let crc = w.crc.finalize();
    w.w.write_all(&crc.to_le_bytes())?;
    w.w.flush()
}

struct Out<W: Write> {
    w: W,
    crc: crc32fast::Hasher,
    /// Bytes the file may still take.
    left: u64,
}

impl<W: Write> Out<W> {
    fn bytes(&mut self, b: &[u8]) -> std::io::Result<()> {
        self.left = self
            .left
            .checked_sub(b.len() as u64)
            .ok_or_else(|| std::io::Error::other("larger than the cache folder"))?;
        self.crc.update(b);
        self.w.write_all(b)
    }

    fn u64(&mut self, v: u64) -> std::io::Result<()> {
        self.bytes(&v.to_le_bytes())
    }

    fn str(&mut self, s: &str) -> std::io::Result<()> {
        self.u64(s.len() as u64)?;
        self.bytes(s.as_bytes())
    }

    fn tagged(&mut self, tag: u8, b: &[u8]) -> std::io::Result<()> {
        self.bytes(&[tag])?;
        self.bytes(b)
    }
}

/// What a kept file gave.
enum Kept {
    Table(LiteralTable),
    /// Valid so far, more rows than the caller reads.
    TooManyRows,
    /// A source changed, or the file is damaged.
    Stale,
}

fn read_file(r: &mut In<impl Read>, max_rows: usize) -> Kept {
    let Some(rows) = read_head(r) else {
        return Kept::Stale;
    };
    if rows > max_rows {
        return Kept::TooManyRows;
    }
    read_columns(r, rows).map_or(Kept::Stale, |columns| Kept::Table(LiteralTable { rows, columns }))
}

/// Checks the sources, before any row is read; the number of rows.
fn read_head(r: &mut In<impl Read>) -> Option<usize> {
    if r.array::<8>()? != *MAGIC {
        return None;
    }
    for _ in 0..r.count(41)? {
        let [kind] = r.array::<1>()?;
        let kind = [SourceKind::File, SourceKind::Folder]
            .into_iter()
            .find(|k| kind_code(*k) == kind)?;
        let path = PathBuf::from(r.str()?);
        let was: Digest = r.array()?;
        if digest(&files_of(kind, &path)?)? != was {
            return None;
        }
    }
    usize::try_from(r.u64()?).ok()
}

fn read_columns(r: &mut In<impl Read>, rows: usize) -> Option<HashMap<String, Arc<ColData>>> {
    let n = r.u64().filter(|n| *n <= MAX_COLUMNS)?;
    let mut columns = HashMap::new();
    for _ in 0..n {
        let name = r.str()?;
        let count = r.count(1)?;
        // a value takes more room in memory than its byte in a damaged file: grown as it is read
        let mut values = Vec::with_capacity(count.min(1 << 16));
        for i in 0..count {
            let [tag] = r.array::<1>()?;
            let v = match tag {
                0 => CellValue::Null,
                1 => CellValue::Int(i64::from_le_bytes(r.array()?)),
                2 => CellValue::Real(f64::from_bits(r.u64()?)),
                3 => CellValue::Decimal(i64::from_le_bytes(r.array()?)),
                4 => CellValue::DateTime(f64::from_bits(r.u64()?)),
                5 => CellValue::Bool(r.array::<1>()? != [0]),
                6 => CellValue::Text(r.str()?),
                _ => return None,
            };
            // code 0 is the blank, and only it
            if (i == 0) != (v == CellValue::Null) {
                return None;
            }
            values.push(v);
        }
        let width = width(count);
        let mut left = rows.checked_mul(width)?;
        if count == 0 || left as u64 > r.left {
            return None;
        }
        let mut codes: Vec<u32> = Vec::new();
        codes.try_reserve_exact(rows).ok()?;
        let mut buf = vec![0u8; left.min(1 << 18)];
        while left > 0 {
            let b = buf.get_mut(..left.min(1 << 18))?;
            r.bytes(b)?;
            left = left.saturating_sub(b.len());
            codes.extend(
                b.chunks_exact(width)
                    .map(|c| c.iter().rev().fold(0u32, |x, byte| (x << 8) | u32::from(*byte))),
            );
        }
        if codes.iter().any(|c| *c as usize >= count) {
            return None;
        }
        let column = ColData {
            codes: Codes::Plain(codes),
            values,
            derived: Derived::default(),
        };
        if columns.insert(name, Arc::new(column)).is_some() {
            return None;
        }
    }
    Some(columns)
}

struct In<R: Read> {
    r: R,
    crc: crc32fast::Hasher,
    /// Bytes left before the CRC.
    left: u64,
}

impl<R: Read> In<R> {
    fn bytes(&mut self, b: &mut [u8]) -> Option<()> {
        self.left = self.left.checked_sub(b.len() as u64)?;
        self.r.read_exact(b).ok()?;
        self.crc.update(b);
        Some(())
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut b = [0u8; N];
        self.bytes(&mut b)?;
        Some(b)
    }

    fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }

    /// A count of items of at least `size` bytes each, checked against the bytes left.
    fn count(&mut self, size: u64) -> Option<usize> {
        let n = self.u64()?;
        if n.checked_mul(size)? > self.left {
            return None;
        }
        usize::try_from(n).ok()
    }

    fn str(&mut self) -> Option<String> {
        let n = self.count(1).filter(|n| *n <= MAX_STR)?;
        let mut b = vec![0u8; n];
        self.bytes(&mut b)?;
        String::from_utf8(b).ok()
    }
}

/// Keeps the folder within `max` bytes, the least recently used files going first (never `keep`),
/// and removes what no session read for [`MAX_AGE`] and what a stopped writer left.
fn trim(folder: &Path, keep: &Path, max: u64, now: SystemTime) {
    let Ok(rd) = std::fs::read_dir(folder) else {
        return;
    };
    let mut files: Vec<(SystemTime, u64, bool, PathBuf)> = rd
        .filter_map(Result::ok)
        .filter_map(|e| {
            let path = e.path();
            let m = e.metadata().ok().filter(std::fs::Metadata::is_file)?;
            let ext = path.extension()?.to_str()?;
            let tmp = ext.starts_with("tmp");
            (tmp || ext == EXT).then(|| {
                let t = m.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                (t, m.len(), tmp, path.clone())
            })
        })
        .collect();
    files.sort();
    let mut total = files.iter().map(|f| f.1).fold(0, u64::saturating_add);
    for (used, len, tmp, path) in files {
        let age = now.duration_since(used).unwrap_or_default();
        let old = age > if tmp { TMP_AGE } else { MAX_AGE };
        if path != keep && (old || (total > max && !tmp)) && std::fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

#[cfg(test)]
#[path = "preview_kept_tests.rs"]
mod tests;
