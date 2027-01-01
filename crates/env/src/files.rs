//! Replacing one file whole: the new content goes to a temporary sibling, reaches the disk, then
//! takes the file's place in one rename. A crash, a full disk or a refused write leaves the file
//! as it was, and a sibling a killed process left is removed by the next replacement.
//!
//! [`lock`] makes the processes of one machine wait for each other when they write the same path.
//!
//! Role: write path

use std::cell::RefCell;
use std::ffi::OsString;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use crate::placed::{self, Placed, Stamp};
use crate::quota::{self, Permit};

/// Suffix of the temporary sibling a file is written to before it takes its place.
pub const TMP_SUFFIX: &str = ".bicraft-tmp";
/// What is written between two looks at what ends the work.
const PIECE: usize = 8 << 20;
/// How long a writer waits for another one on the same path.
pub const WAIT: Duration = Duration::from_secs(30);

/// A path held while it is written (or read whole). Let go when dropped, or with the process.
#[derive(Debug)]
pub struct Lock(pub(crate) Option<Arc<File>>);

impl Lock {
    /// Whether the path is really held: `false` where the lock file cannot be made (a temporary
    /// folder of another user, a file system without locks), which never stops a save.
    pub fn held(&self) -> bool {
        self.0.is_some()
    }
}

/// Whether Windows takes `name` for a device (`CON`, `aux.txt`, `NUL .x`, `COM1`), not for a file:
/// also before an extension or spaces, and with the superscript digits it takes for 1 to 3 (Microsoft
/// Learn, "Naming Files, Paths, and Namespaces").
pub fn is_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default();
    let stem = stem.trim_end().to_ascii_uppercase();
    let port = stem.strip_prefix("COM").or(stem.strip_prefix("LPT"));
    let mut number = port.unwrap_or_default().chars();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || matches!(
            (number.next(), number.next()),
            (Some('1'..='9' | '\u{b9}' | '\u{b2}' | '\u{b3}'), None)
        )
}

/// `stem`, a file name made from a title, with a `_` before it when Windows would take it for a
/// device ([`is_device_name`]).
pub fn no_device(stem: String) -> String {
    if is_device_name(&stem) {
        format!("_{stem}")
    } else {
        stem
    }
}

/// FNV-1a, 64 bits: the same on every platform and run.
pub fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Lock files, at most: two paths may share one, and then their writers wait for each other, but for a thread
/// that has one of the two itself ([`MINE`]).
const LOCK_FILES: u64 = 1024;

/// The lock file of `path`: in the temporary folder, never next to the user's file, and never
/// removed (removing it would let two processes hold two files of one name).
fn lock_file(path: &Path) -> Option<(u64, String, File)> {
    let (slot, text) = lock_name(path)?;
    let dir = std::env::temp_dir().join("bicraft-locks");
    std::fs::create_dir_all(&dir).ok()?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(dir.join(format!("{slot:03x}")))
        .ok()?;
    Some((slot, text, file))
}

/// The number of `path`'s lock file, and the one spelling of `path`.
fn lock_name(path: &Path) -> Option<(u64, String)> {
    let absolute = std::path::absolute(path).ok()?;
    let real = std::fs::canonicalize(&absolute).ok().or_else(|| {
        let parent = std::fs::canonicalize(absolute.parent()?).ok()?;
        Some(parent.join(absolute.file_name()?))
    });
    let text = real.unwrap_or(absolute).to_string_lossy().into_owned();
    // two spellings of a file still to come, where they are one
    let text = if cfg!(any(windows, target_os = "macos")) {
        crate::names::key(&text)
    } else {
        text
    };
    Some((fnv(text.as_bytes()) % LOCK_FILES, text))
}

thread_local! {
    /// The lock files this thread has taken, each with the path it was for. A project's folder is held while the
    /// files in it are written: where both share a lock file, the thread would wait for itself.
    static MINE: RefCell<Vec<(u64, String, Weak<File>)>> = const { RefCell::new(Vec::new()) };
}

fn take(path: &Path, wait: Duration, shared: bool) -> io::Result<Lock> {
    let Some((slot, text, file)) = lock_file(path) else {
        return Ok(Lock(None));
    };
    // (an ending thread has no list any more)
    let mine = MINE.try_with(|m| {
        let mut m = m.borrow_mut();
        m.retain(|(.., f)| f.strong_count() > 0);
        m.iter()
            .find(|(s, t, _)| *s == slot && *t != text)
            .and_then(|(.., f)| f.upgrade())
    });
    if let Ok(Some(file)) = mine {
        return Ok(Lock(Some(file)));
    }
    let start = Instant::now();
    loop {
        let got = if shared {
            file.try_lock_shared()
        } else {
            file.try_lock()
        };
        match got {
            Ok(()) => {
                let file = Arc::new(file);
                let _ = MINE.try_with(|m| m.borrow_mut().push((slot, text, Arc::downgrade(&file))));
                return Ok(Lock(Some(file)));
            }
            Err(TryLockError::Error(_)) => return Ok(Lock(None)),
            Err(TryLockError::WouldBlock) if start.elapsed() >= wait => {
                return Err(busy());
            }
            Err(TryLockError::WouldBlock) => {
                crate::deadline::check()?;
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

/// Marks `file`, just made at `path` and to be written there, as being written: until every handle of it is
/// closed, or its process ends, whoever finds it there waits ([`let_go`]). It is for those whose temporary folder,
/// and so whose [`lock`], is another one: two containers on one volume, two users of one folder. `false`: one of
/// them took it for a left one before it was marked, and it is to be made again. Windows removes no folder with an
/// open file in it, and refuses by itself to replace one: nothing is marked there.
pub(crate) fn mark(file: &File, path: &Path) -> bool {
    if !cfg!(unix) {
        return true;
    }
    match file.try_lock() {
        Ok(()) => same_file(file, path),
        Err(TryLockError::WouldBlock) => false,
        // (a file system without locks: as if there were no mark)
        Err(TryLockError::Error(_)) => true,
    }
}

/// Whether `path` is `file` still.
#[cfg(unix)]
fn same_file(file: &File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    matches!((file.metadata(), path.symlink_metadata()), (Ok(a), Ok(b)) if (a.dev(), a.ino()) == (b.dev(), b.ino()))
}

#[cfg(not(unix))]
fn same_file(_: &File, _: &Path) -> bool {
    true
}

/// How many times a file another process takes meanwhile is made again.
pub(crate) const TRIES: usize = 100;

pub(crate) fn busy() -> io::Error {
    io::Error::new(
        io::ErrorKind::ResourceBusy,
        "another BIcraft process is writing it; try again once it is done",
    )
}

/// Whether the file at `path` is one this user may not open, so that nothing says who writes it.
fn unreadable(path: &Path) -> bool {
    File::open(path).is_err_and(|e| e.kind() == io::ErrorKind::PermissionDenied)
}

/// Waits until nobody writes the file at `path` any more ([`mark`]), up to `wait`. The answer keeps it from being
/// marked while it is removed.
pub(crate) fn let_go(path: &Path, wait: Duration) -> io::Result<Option<File>> {
    let start = Instant::now();
    loop {
        // (a link may lead to a file that another program holds)
        if !cfg!(unix) || !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Ok(None);
        }
        let Ok(file) = File::open(path) else {
            return Ok(None);
        };
        match file.try_lock() {
            Err(TryLockError::WouldBlock) => {}
            // (it may have its place by now, and `path` be the next one's)
            _ if same_file(&file, path) => return Ok(Some(file)),
            _ => continue,
        }
        if start.elapsed() >= wait {
            return Err(busy());
        }
        crate::deadline::check()?;
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A file that is there, marked, while something beside it is changed ([`mark`]); removed when dropped.
#[derive(Debug)]
pub(crate) struct Held(Option<(PathBuf, File)>);

impl Held {
    /// Waits for whoever has it. Nothing is held where it cannot be made (a folder nobody may write to, Windows).
    pub(crate) fn beside(path: PathBuf) -> io::Result<Held> {
        if !cfg!(unix) {
            return Ok(Held(None));
        }
        match Replacement::made(&path) {
            Ok(file) => Ok(Held(Some((path, file)))),
            Err(e) if e.kind() == io::ErrorKind::ResourceBusy => Err(e),
            Err(_) => crate::deadline::check().map(|()| Held(None)),
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if let Some((path, _marked)) = self.0.take() {
            // (let go once it is no longer there)
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Holds `path` for writing: waits up to `wait` for the process that holds it, then
/// [`io::ErrorKind::ResourceBusy`]. Not for a thread that already holds a path.
pub fn lock(path: &Path, wait: Duration) -> io::Result<Lock> {
    take(path, wait, false)
}

/// Holds `path` for reading: with other readers, never with a writer.
pub fn lock_shared(path: &Path, wait: Duration) -> io::Result<Lock> {
    take(path, wait, true)
}

/// Waits until what `file` holds is on the disk, so that a power cut does not lose it.
pub fn sync(file: &File) -> io::Result<()> {
    if unsynced() {
        return Ok(());
    }
    file.sync_all()
}

/// Whether the files written need not survive a power cut: those of the tests. Nothing that is shipped has
/// the feature; a build that has it (`--all-targets`) needs the variable too.
fn unsynced() -> bool {
    #[cfg(feature = "unsynced-tests")]
    {
        static SET: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *SET.get_or_init(|| crate::var_os("BICRAFT_TEST_UNSYNCED").is_some())
    }
    #[cfg(not(feature = "unsynced-tests"))]
    false
}

/// Makes the names in `dir` survive a power cut (Unix; elsewhere the file system does it alone).
pub(crate) fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(d) = File::open(if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    }) {
        let _ = sync(&d);
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Renames `from` over `to`. On Windows a scanner or a synchronising client can hold a file for a
/// moment, so a refused rename is tried again for a second.
pub(crate) fn rename(from: &Path, to: &Path) -> io::Result<()> {
    when_let_go(|| std::fs::rename(from, to))
}

/// `act`, tried again for a second on Windows while another program holds the file.
fn when_let_go(act: impl Fn() -> io::Result<()>) -> io::Result<()> {
    // (ERROR_SHARING_VIOLATION)
    let held = |e: &io::Error| e.kind() == io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(32);
    let mut tries = if cfg!(windows) { 20 } else { 0 };
    loop {
        match act() {
            Err(e) if tries > 0 && held(&e) => {
                tries -= 1;
                std::thread::sleep(Duration::from_millis(50));
            }
            r => return r,
        }
    }
}

/// `path` with `suffix` added to its file name.
fn sibling(path: &Path, suffix: &str) -> io::Result<PathBuf> {
    let mut name: OsString = path
        .file_name()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a file path"))?
        .to_os_string();
    name.push(suffix);
    Ok(path.with_file_name(name))
}

/// Why a file marked read-only is not replaced.
#[derive(Debug)]
struct ReadOnly;

impl std::fmt::Display for ReadOnly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "the file is marked read-only: save under another name (Save As), or remove the mark in the \
             file's properties",
        )
    }
}

impl std::error::Error for ReadOnly {}

/// Refuses a file nobody may write to. Linux and macOS would let it be replaced, since only the
/// rights on its folder count there; Windows refuses it, and a mark somebody put is meant.
pub(crate) fn not_read_only(path: &Path) -> io::Result<()> {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() && m.permissions().readonly() => {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, ReadOnly))
        }
        _ => Ok(()),
    }
}

/// A file being replaced: write to [`Replacement::file`], then [`Replacement::commit`]. Dropped
/// before that, the temporary sibling goes and the file stays as it was.
#[derive(Debug)]
pub struct Replacement {
    /// The path as it was asked for, a link maybe.
    asked: PathBuf,
    target: PathBuf,
    tmp: PathBuf,
    file: Option<File>,
    /// Keeps the temporary file marked until it has its place ([`mark`]).
    marked: Option<File>,
    /// The new content has its place: a file at `tmp` is another writer's by now.
    placed: bool,
    _lock: Lock,
}

impl Replacement {
    /// Starts replacing (or creating) `path`; the target of a symbolic link when it is one. A file
    /// marked read-only is refused ([`not_read_only`]).
    pub fn begin(path: &Path) -> io::Result<Replacement> {
        let target = match std::fs::symlink_metadata(path) {
            Ok(m) if m.file_type().is_symlink() => std::fs::canonicalize(path)?,
            _ => path.to_path_buf(),
        };
        not_read_only(&target)?;
        let lock = lock(&target, WAIT)?;
        Self::begin_held(path, target, lock)
    }

    /// The same once the path is held, or cannot be.
    fn begin_held(path: &Path, target: PathBuf, lock: Lock) -> io::Result<Replacement> {
        let tmp = sibling(&target, TMP_SUFFIX)?;
        let file = Self::made(&tmp)?;
        let marked = if cfg!(unix) { file.try_clone().ok() } else { None };
        let r = Replacement {
            asked: path.to_path_buf(),
            target,
            tmp,
            file: Some(file),
            marked,
            placed: false,
            _lock: lock,
        };
        // the owner's access to the file stays what it was
        #[cfg(unix)]
        if let (Ok(m), Some(f)) = (std::fs::metadata(&r.target), &r.file) {
            let _ = f.set_permissions(m.permissions());
        }
        Ok(r)
    }

    /// The temporary file, new and this process's own.
    fn made(tmp: &Path) -> io::Result<File> {
        for _ in 0..TRIES {
            if let Ok(m) = tmp.symlink_metadata() {
                let left = let_go(tmp, WAIT)?;
                // gone meanwhile, or another one by now: looked at again, never removed unheld
                let of_another = left.is_none() && cfg!(unix) && m.is_file();
                if of_another && !unreadable(tmp) {
                    continue;
                }
                // what a killed process left; never written through, it could be a link
                match std::fs::remove_file(tmp) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                    _ => {}
                }
            }
            match OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(tmp)
            {
                Ok(file) if mark(&file, tmp) => return Ok(file),
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            }
        }
        Err(busy())
    }

    /// The file to write to.
    pub fn file(&self) -> io::Result<&File> {
        self.file
            .as_ref()
            .ok_or_else(|| io::Error::other("the temporary file is closed"))
    }

    /// Where the new content is until the commit.
    pub fn temp_path(&self) -> &Path {
        &self.tmp
    }

    /// A handle that keeps the file locked, now and once it has its place: nobody sees it free in between.
    pub fn hold(&mut self) -> io::Result<File> {
        let file = match self.marked.take() {
            // (locked already, by the same handle)
            Some(marked) => marked,
            None => OpenOptions::new().read(true).write(true).open(&self.tmp)?,
        };
        file.try_lock().map_err(io::Error::from)?;
        Ok(file)
    }

    /// Puts the written file in place, once it is on the disk. With `backup`, the file replaced
    /// is kept there (it costs no room: the old file gets that name).
    pub fn commit(self, backup: Option<&Path>) -> io::Result<()> {
        self.ready(backup)?.put()
    }

    /// All that takes a while of [`Replacement::commit`]: the written file is on the disk and closed, and the
    /// one it replaces has its second name. What the caller looks at next, it sees just before
    /// [`Ready::put`].
    pub fn ready(mut self, backup: Option<&Path>) -> io::Result<Ready> {
        let len = |p: &Path| p.symlink_metadata().map_or(0, |m| quota::size(m.len()));
        // the file replaced goes, or takes the place of the backup before it
        let gone = len(backup.filter(|_| self.target.exists()).unwrap_or(&self.target));
        crate::deadline::check()?;
        let permit = quota::permit(&[&self.target], len(&self.tmp), gone, &self.tmp)?;
        sync(self.file()?)?;
        // (the disk may have taken a while)
        crate::deadline::check()?;
        self.file = None;
        let backup = backup.filter(|_| self.target.exists());
        let backup = backup.map(|bak| Backup::of(&self.target, bak)).transpose()?;
        let stamp = placed::wanted().then(|| Stamp::of(&self.tmp)).transpose()?;
        Ok(Ready {
            backup,
            stamp,
            file: self,
            _permit: permit,
        })
    }
}

/// A file about to be replaced: two renames are left ([`Replacement::ready`]). Dropped before, nothing
/// changed.
#[derive(Debug)]
pub struct Ready {
    backup: Option<Backup>,
    stamp: Option<Stamp>,
    file: Replacement,
    _permit: Permit,
}

impl Ready {
    /// Where the new content is until [`Ready::put`].
    pub fn temp_path(&self) -> &Path {
        self.file.temp_path()
    }

    pub fn put(mut self) -> io::Result<()> {
        // (the caller may have looked for a while)
        crate::deadline::check()?;
        crate::pause::here("a step of a save");
        if let Some(backup) = self.backup.take() {
            // (dropped here, while the temporary file still keeps away the writers who share no lock)
            rename(&backup.tmp, &backup.bak)?;
        }
        rename(&self.file.tmp, &self.file.target)?;
        self.file.placed = true;
        crate::pause::here("a written file has its place");
        let r = &self.file;
        placed::note(self.stamp.map(|now| Placed {
            path: r.asked.clone(),
            now: Some(now),
        }));
        if let Some(dir) = r.target.parent() {
            sync_dir(dir);
        }
        Ok(())
    }
}

impl Drop for Replacement {
    fn drop(&mut self) {
        // closed first: Windows does not remove an open file
        self.file = None;
        if !self.placed {
            let _ = std::fs::remove_file(&self.tmp);
        }
        self.marked = None;
    }
}

/// The file being replaced under a second name, `tmp`, about to be the backup `bak`.
#[derive(Debug)]
struct Backup {
    tmp: PathBuf,
    bak: PathBuf,
}

impl Backup {
    /// The file at `path`, whole: a link to it, or a copy where the file system has none.
    fn of(path: &Path, bak: &Path) -> io::Result<Backup> {
        let backup = Backup {
            tmp: sibling(bak, TMP_SUFFIX)?,
            bak: bak.to_path_buf(),
        };
        let _ = std::fs::remove_file(&backup.tmp);
        std::fs::hard_link(path, &backup.tmp).or_else(|_| {
            std::fs::copy(path, &backup.tmp)?;
            sync(&File::options().write(true).open(&backup.tmp)?)
        })?;
        Ok(backup)
    }
}

impl Drop for Backup {
    fn drop(&mut self) {
        // a rename between two names of one file does nothing, and leaves the first
        let _ = std::fs::remove_file(&self.tmp);
    }
}

/// The folders [`create_dirs`] made, the deepest first. Dropped, those that nothing was put in go again: what
/// was to be written there was refused, or cancelled.
#[derive(Debug, Default)]
#[must_use = "the folders go again when it is dropped while they are empty"]
pub struct MadeDirs(Vec<PathBuf>);

impl Drop for MadeDirs {
    fn drop(&mut self) {
        // (one that holds something is not removed)
        let _ = self.0.iter().try_for_each(std::fs::remove_dir);
    }
}

/// Makes `dir` and the folders above it that are missing, which count against a workspace's quota as
/// files do; they stay once something is in them ([`MadeDirs`]).
pub fn create_dirs(dir: &Path) -> io::Result<MadeDirs> {
    if dir.is_dir() {
        return Ok(MadeDirs::default());
    }
    let missing: Vec<PathBuf> = dir
        .ancestors()
        .take_while(|d| !d.as_os_str().is_empty() && !d.exists())
        .map(Path::to_path_buf)
        .collect();
    let room = missing.iter().fold(0u64, |n, _| n.saturating_add(quota::BLOCK));
    let _permit = quota::permit(&[dir], room, 0, Path::new(""))?;
    let made = MadeDirs(missing);
    std::fs::create_dir_all(dir)?;
    Ok(made)
}

/// Writes `bytes` to `file`, a piece at a time: an error once the work is to end ([`crate::deadline`]).
pub fn write_whole(mut file: &File, bytes: &[u8]) -> io::Result<()> {
    for piece in bytes.chunks(PIECE) {
        crate::deadline::check()?;
        file.write_all(piece)?;
    }
    Ok(())
}

/// Replaces (or creates) the file at `path` with `bytes`, whole or not at all. What is not a
/// regular file (a device, a pipe) is written to directly.
pub fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if std::fs::metadata(path).is_ok_and(|m| !m.is_file() && !m.is_dir()) {
        return std::fs::write(path, bytes);
    }
    let r = Replacement::begin(path)?;
    write_whole(r.file()?, bytes)?;
    r.commit(None)
}

/// Copies the file at `from` over `to` (or to a new file), whole or not at all.
pub fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let r = Replacement::begin(to)?;
    io::copy(&mut File::open(from)?, &mut r.file()?)?;
    r.commit(None)
}

/// [`replace`] for a file only its owner may read (0600 on Linux and macOS, the one it replaces
/// too; on Windows the folder's permissions apply).
pub fn replace_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace_private_by(path, |file| write_whole(file, bytes))
}

/// [`replace_private`] of a file that `write` writes.
pub fn replace_private_by(path: &Path, write: impl FnOnce(&mut &File) -> io::Result<()>) -> io::Result<()> {
    let r = Replacement::begin(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        r.file()?
            .set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    write(&mut r.file()?)?;
    r.commit(None)
}

/// Removes the temporary siblings a killed process left next to `path` (its own and its
/// backup's), unless a process is writing it now. Whether any went.
pub fn remove_left(path: &Path) -> bool {
    let mut left = Vec::new();
    for suffix in [TMP_SUFFIX, ".bak.bicraft-tmp"] {
        if let Ok(p) = sibling(path, suffix)
            && p.symlink_metadata().is_ok_and(|m| !m.is_dir())
        {
            left.push(p);
        }
    }
    // Windows frees the locks of a killed process a moment after its end; elsewhere whoever only looks at the
    // locks, to remove the old ones, has this one for an instant
    let wait = Duration::from_millis(if cfg!(windows) { 1000 } else { 100 });
    if left.is_empty() || !lock(path, wait).is_ok_and(|l| l.held()) {
        return false;
    }
    left.retain(|p| let_go(p, Duration::ZERO).is_ok());
    let mut any = false;
    for p in left {
        any |= when_let_go(|| std::fs::remove_file(&p)).is_ok();
    }
    any
}

/// What a failed write means for the user: a full disk and a folder nobody may write to are named.
pub fn explain(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::QuotaExceeded if quota::is_full(e) => e.to_string(),
        _ if e.get_ref().is_some_and(|e| e.is::<ReadOnly>()) => e.to_string(),
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => FULL.into(),
        io::ErrorKind::ReadOnlyFilesystem | io::ErrorKind::PermissionDenied => {
            "it cannot be written, the file or its folder is read-only or in use: choose another folder, or \
             close the program that has it open"
                .into()
        }
        _ => plain(&e.to_string()).into_owned(),
    }
}

const FULL: &str = "the disk is full: free some space, then try again";

/// The words for the system's error `code`, for the ones people meet; the system's own have a number
/// in place of what to do, in the system's language.
fn words(code: i32) -> Option<&'static str> {
    // Windows: ERROR_SHARING_VIOLATION and ERROR_LOCK_VIOLATION, which have no kind of their own
    if cfg!(windows) && (code == 32 || code == 33) {
        return Some("another program has it open: close it there, or work on a copy");
    }
    Some(match io::Error::from_raw_os_error(code).kind() {
        io::ErrorKind::NotFound => "no such file or folder",
        io::ErrorKind::PermissionDenied => {
            "access is denied: check who may use the file or folder, and that no other program has it open"
        }
        io::ErrorKind::ReadOnlyFilesystem => "the disk is read-only: choose another folder",
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => FULL,
        io::ErrorKind::AlreadyExists => "it already exists",
        io::ErrorKind::IsADirectory => "it is a folder, not a file",
        io::ErrorKind::NotADirectory => "a part of the path is a file, not a folder",
        io::ErrorKind::InvalidFilename => "the name is too long or has a character the disk refuses",
        io::ErrorKind::ConnectionRefused => {
            "nothing answers at this address: check the server's name and port, and that it is running"
        }
        io::ErrorKind::ConnectionReset | io::ErrorKind::ConnectionAborted | io::ErrorKind::BrokenPipe => {
            "the connection was closed by the other side: try again"
        }
        io::ErrorKind::HostUnreachable | io::ErrorKind::NetworkUnreachable => {
            "the network does not lead to this address: check the connection, the VPN and the server's name"
        }
        io::ErrorKind::TimedOut => "no answer in time: check the address and the network, then try again",
        io::ErrorKind::AddrInUse => {
            "another program uses this address: choose another port, or stop that program"
        }
        io::ErrorKind::AddrNotAvailable => "this machine does not have this address",
        _ => return None,
    })
}

/// `text` as somebody reads it: the system's errors in it (`… (os error 2)`) said in words ([`words`];
/// one BIcraft has no words for stays as it is), and its large counts of bytes in MB or GB.
pub fn plain(text: &str) -> std::borrow::Cow<'_, str> {
    let said = system_errors(text);
    match sizes(&said) {
        Some(sized) => sized.into(),
        None => said,
    }
}

/// `text` with its counts of 1 MB and more (`104857600 bytes`, `104857600-byte`) in MB or GB.
fn sizes(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut rest = text;
    let mut any = false;
    let mut named = false;
    while let Some(at) = rest.find(" bytes").into_iter().chain(rest.find("-byte")).min() {
        let (before, after) = rest.split_at_checked(at)?;
        let digits = before.bytes().rev().take_while(u8::is_ascii_digit).count();
        let start = before.len().saturating_sub(digits);
        let size = before
            .get(start..)
            .and_then(|d| d.parse::<u64>().ok())
            .filter(|n| *n >= 1 << 20);
        let unit = if after.starts_with(' ') { " bytes" } else { "-byte" };
        // (a name is between backquotes, whatever it says)
        let quotes = |t: &str| t.matches('`').count();
        named ^= quotes(before) % 2 != 0;
        match size.filter(|_| !named) {
            Some(n) => {
                out.push_str(before.get(..start)?);
                out.push_str(&quota::size_text(n));
                any = true;
            }
            None => {
                out.push_str(before);
                out.push_str(unit);
            }
        }
        rest = after.get(unit.len()..)?;
    }
    out.push_str(rest);
    any.then_some(out)
}

fn system_errors(text: &str) -> std::borrow::Cow<'_, str> {
    const MARK: &str = "(os error ";
    let mut out = std::borrow::Cow::Borrowed(text);
    let mut from = 0usize;
    while let Some(at) = out.get(from..).and_then(|t| t.find(MARK)) {
        let after = from.saturating_add(at).saturating_add(MARK.len());
        from = after;
        let digits = out
            .get(after..)
            .and_then(|t| t.split(')').next())
            .and_then(|d| d.parse::<i32>().ok());
        let Some((code, said)) = digits.and_then(|c| Some((c, words(c)?))) else {
            continue;
        };
        let system = io::Error::from_raw_os_error(code).to_string();
        let end = after.saturating_add(code.to_string().len()).saturating_add(1);
        let Some(start) = end
            .checked_sub(system.len())
            .filter(|s| out.get(*s..end) == Some(system.as_str()))
        else {
            continue;
        };
        out.to_mut().replace_range(start..end, said);
        from = start.saturating_add(said.len());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempdir::TempDir;

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        v.sort();
        v
    }

    /// A project's folder is held while the files in it are written: two paths of one thread that share a lock file
    /// do not wait for each other, and another thread still waits for both.
    #[test]
    fn a_thread_never_waits_for_itself() {
        let dir = TempDir::new("env-one-lock-file");
        let held = lock(&dir, WAIT).unwrap();
        let same = (0..100_000)
            .map(|i| dir.join(format!("{i}.txt")))
            .find(|p| lock_name(p).unwrap().0 == lock_name(&dir).unwrap().0)
            .unwrap();
        let inner = lock(&same, Duration::ZERO).unwrap();
        assert!(inner.held());
        let free = |wait| std::thread::scope(|s| s.spawn(|| lock(&dir, wait).is_ok()).join().unwrap());
        drop(held);
        assert!(!free(Duration::ZERO), "held for the other path still");
        drop(inner);
        assert!(free(WAIT));
    }

    /// A file whose command is cancelled is the one of before, at any piece of its writing, and the folders made
    /// for a new one go again; those of a file that came stay.
    #[test]
    fn a_cancelled_file_leaves_the_old_one_and_no_folder() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = TempDir::new("env-cancelled");
        let old = dir.join("a.txt");
        replace(&old, b"old").unwrap();
        let flag = Arc::new(AtomicBool::new(false));
        let new = dir.join("b").join("c").join("d.txt");
        {
            let _ends = crate::deadline::stop_with(vec![Arc::clone(&flag)]);
            let made = create_dirs(new.parent().unwrap()).unwrap();
            let r = Replacement::begin(&old).unwrap();
            write_whole(r.file().unwrap(), b"new").unwrap();
            flag.store(true, Ordering::SeqCst);
            let why = write_whole(r.file().unwrap(), b"er").unwrap_err().to_string();
            assert_eq!(why, crate::deadline::CANCELLED);
            assert!(r.commit(None).is_err());
            assert!(replace(&new, b"new").is_err());
            drop(made);
        }
        assert_eq!(names(&dir), ["a.txt"]);
        assert_eq!(std::fs::read(&old).unwrap(), b"old");
        let made = create_dirs(new.parent().unwrap()).unwrap();
        replace(&new, b"new").unwrap();
        drop(made);
        assert_eq!(std::fs::read(&new).unwrap(), b"new");
    }

    #[test]
    fn a_systems_error_is_said_in_words() {
        let gone = std::fs::read(TempDir::new("env-plain").join("x")).unwrap_err();
        let said = plain(&format!("a.txt: {gone}; b.txt: {gone}")).into_owned();
        assert!(
            !said.contains("os error") && said.starts_with("a.txt: ") && said.contains("; b.txt: "),
            "{said}"
        );
        assert_eq!(said.matches("no such file or folder").count(), 2, "{said}");
        // what is not the system's text of that code, or has no words, stays
        for kept in [
            "(os error 2)",
            "é (os error x)",
            "odd (os error 99999)",
            "(os error ",
        ] {
            assert_eq!(plain(kept), kept);
        }
        assert_eq!(
            plain("104857601 bytes, over the 1048576-byte limit; 12 bytes; 7 bytesize"),
            "100 MB, over the 1 MB limit; 12 bytes; 7 bytesize"
        );
        // a name is no size
        let named = "no table named `Files of 5000000 bytes`; did you mean `5000000-byte`? 5242880 bytes";
        let read = "no table named `Files of 5000000 bytes`; did you mean `5000000-byte`? 5 MB";
        assert_eq!(plain(named), read);
        let full = explain(&io::Error::from(io::ErrorKind::StorageFull));
        assert!(full.contains("the disk is full"), "{full}");
    }

    #[test]
    fn a_replacement_not_committed_leaves_the_file_and_nothing_else() {
        let dir = TempDir::new("env-replace");
        let f = dir.join("a.txt");
        std::fs::write(&f, "old").unwrap();
        // left by a killed process
        std::fs::write(dir.join("a.txt.bicraft-tmp"), "half").unwrap();
        {
            let r = Replacement::begin(&f).unwrap();
            r.file().unwrap().write_all(b"ne").unwrap();
        }
        assert_eq!(std::fs::read(&f).unwrap(), b"old");
        assert_eq!(names(&dir), ["a.txt"]);
        replace(&f, b"new").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"new");
        assert_eq!(names(&dir), ["a.txt"]);
    }

    #[test]
    fn the_backup_is_the_file_replaced_and_is_replaced_whole() {
        let dir = TempDir::new("env-backup");
        let (f, bak) = (dir.join("a.txt"), dir.join("a.txt.bak"));
        for (i, text) in ["one", "two", "three"].iter().enumerate() {
            let r = Replacement::begin(&f).unwrap();
            r.file().unwrap().write_all(text.as_bytes()).unwrap();
            r.commit(Some(&bak)).unwrap();
            if i > 0 {
                assert_eq!(std::fs::read(&bak).unwrap(), ["one", "two"][i - 1].as_bytes());
            }
        }
        // stopped between the backup and the rename: both names are one file, the next save works
        std::fs::remove_file(&bak).unwrap();
        std::fs::hard_link(&f, &bak).unwrap();
        let r = Replacement::begin(&f).unwrap();
        r.file().unwrap().write_all(b"four").unwrap();
        r.commit(Some(&bak)).unwrap();
        assert_eq!(std::fs::read(&bak).unwrap(), b"three");
        assert_eq!(std::fs::read(&f).unwrap(), b"four");
        assert_eq!(names(&dir), ["a.txt", "a.txt.bak"]);
    }

    #[test]
    fn a_writer_waits_for_another_and_leaves_its_temporary_file() {
        let dir = TempDir::new("env-lock");
        let f = dir.join("a.txt");
        let first = Replacement::begin(&f).unwrap();
        let busy = lock(&f, Duration::ZERO).unwrap_err();
        assert_eq!(busy.kind(), io::ErrorKind::ResourceBusy);
        assert!(!remove_left(&f), "in use");
        assert!(first.temp_path().is_file());
        let waiting = std::thread::scope(|s| {
            let t = s.spawn(|| replace(&f, b"second"));
            first.file().unwrap().write_all(b"first").unwrap();
            first.commit(None).unwrap();
            t.join().unwrap()
        });
        waiting.unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"second");
        std::fs::write(dir.join("a.txt.bicraft-tmp"), "half").unwrap();
        assert!(remove_left(&f));
        assert_eq!(names(&dir), ["a.txt"]);
    }

    /// Two containers on one volume have not the same temporary folder, nor so the same locks: the second one took
    /// the first one's file away while it was written, and its own half-written one could take the place.
    #[cfg(unix)]
    #[test]
    fn a_file_being_written_is_left_to_who_shares_no_lock() {
        let dir = TempDir::new("env-marked");
        let path = dir.join("a.txt");
        let r = Replacement::begin(&path).unwrap();
        write_whole(r.file().unwrap(), b"new").unwrap();
        let tmp = r.temp_path().to_path_buf();
        let busy = |r: io::Result<Option<File>>| r.is_err_and(|e| e.kind() == io::ErrorKind::ResourceBusy);
        assert!(busy(let_go(&tmp, Duration::from_millis(30))));
        let ready = r.ready(None).unwrap();
        assert!(busy(let_go(&tmp, Duration::ZERO)), "until it has its place");
        ready.put().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        // what a killed one left is marked by nobody
        std::fs::write(&tmp, b"half").unwrap();
        assert!(let_go(&tmp, Duration::ZERO).unwrap().is_some());
        replace(&path, b"newer").unwrap();
        assert_eq!(names(&dir), ["a.txt"]);
    }

    /// Writers who share no lock, on one path at once: the file is always one of theirs, whole.
    #[cfg(unix)]
    #[test]
    fn writers_who_share_no_lock_never_mix() {
        let dir = TempDir::new("env-apart");
        let tmp = dir.join("a.bicraft-tmp");
        let path = dir.join("a.txt");
        std::thread::scope(|scope| {
            for who in 0..4u8 {
                let (tmp, path) = (&tmp, &path);
                scope.spawn(move || {
                    for _ in 0..150 {
                        let file = Replacement::made(tmp).unwrap();
                        for _ in 0..3 {
                            write_whole(&file, &[b'a' + who; 40]).unwrap();
                        }
                        std::fs::rename(tmp, path).unwrap();
                        let now = std::fs::read(path).unwrap();
                        assert!(now.len() == 120 && now.iter().all(|b| *b == now[0]), "{now:?}");
                    }
                });
            }
        });
    }

    /// Once a file has its place, one of its temporary name is that of the next writer, who shares no lock: it was
    /// taken away, and that writer's save refused.
    #[cfg(all(unix, feature = "test-pauses"))]
    #[test]
    fn what_the_next_writer_began_is_not_taken_away() {
        let dir = TempDir::new("env-next");
        let path = dir.join("a.txt");
        std::fs::write(&path, b"old").unwrap();
        let bak = dir.join("a.bak");
        let r = Replacement::begin(&path).unwrap();
        write_whole(r.file().unwrap(), b"new").unwrap();
        let begun = [r.temp_path().to_path_buf(), sibling(&bak, TMP_SUFFIX).unwrap()];
        let next = begun.clone();
        crate::pause::then("a written file has its place", move || {
            for tmp in next {
                std::fs::write(tmp, b"next").unwrap();
            }
        });
        r.commit(Some(&bak)).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(std::fs::read(&bak).unwrap(), b"old");
        for tmp in begun {
            assert_eq!(std::fs::read(tmp).unwrap(), b"next");
        }
    }

    /// Nor does one remove what another is writing once its own file has its place: the next save then found its
    /// temporary file gone, and said that the file was not there (G1372). With a backup, whose own temporary name
    /// both use too.
    #[cfg(unix)]
    #[test]
    fn writers_who_share_no_lock_all_save() {
        let dir = TempDir::new("env-apart-saves");
        let (path, bak) = (dir.join("a.txt"), dir.join("a.txt.bak"));
        std::fs::write(&path, b"old").unwrap();
        std::thread::scope(|scope| {
            for who in 0..4u8 {
                let (path, bak) = (&path, &bak);
                scope.spawn(move || {
                    for i in 0..150 {
                        let r = Replacement::begin_held(path, path.clone(), Lock(None)).unwrap();
                        write_whole(r.file().unwrap(), &[b'a' + who; 40]).unwrap();
                        r.commit((i % 2 == 0).then_some(bak.as_path())).unwrap();
                    }
                });
            }
        });
        assert_eq!(names(&dir), ["a.txt", "a.txt.bak"]);
    }

    #[cfg(windows)]
    #[test]
    fn what_a_stopped_save_left_goes_once_a_scanner_lets_it_go() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let dir = TempDir::new("env-held");
        let tmp = dir.join("a.txt.bicraft-tmp");
        std::fs::write(&tmp, "half").unwrap();
        let held = File::options().read(true).share_mode(0).open(&tmp).unwrap();
        let removed = std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(150));
                drop(held);
            });
            remove_left(&dir.join("a.txt"))
        });
        assert!(removed && !tmp.exists());
    }

    #[cfg(windows)]
    #[test]
    fn what_a_killed_save_left_goes_once_its_lock_is_free() {
        let dir = TempDir::new("env-killed");
        let f = dir.join("a.txt");
        let tmp = dir.join("a.txt.bicraft-tmp");
        std::fs::write(&tmp, "half").unwrap();
        let held = lock(&f, Duration::ZERO).unwrap();
        assert!(held.held());
        let removed = std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(150));
                drop(held);
            });
            remove_left(&f)
        });
        assert!(removed && !tmp.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_replaced_file_keeps_its_access_and_its_link() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = TempDir::new("env-mode");
        let (f, link) = (dir.join("a.txt"), dir.join("link"));
        std::fs::write(&f, "old").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o640)).unwrap();
        std::os::unix::fs::symlink(&f, &link).unwrap();
        replace(&link, b"new").unwrap();
        assert!(link.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read(&f).unwrap(), b"new");
        assert_eq!(f.metadata().unwrap().permissions().mode() & 0o777, 0o640);
    }

    #[test]
    fn a_file_marked_read_only_is_not_replaced() {
        let dir = TempDir::new("env-read-only");
        let f = dir.join("a.txt");
        std::fs::write(&f, "old").unwrap();
        let mark = |on: bool| {
            let mut p = f.metadata().unwrap().permissions();
            // (the test's own file)
            #[allow(clippy::permissions_set_readonly_false)]
            p.set_readonly(on);
            std::fs::set_permissions(&f, p).unwrap();
        };
        mark(true);
        let e = replace(&f, b"new").unwrap_err();
        assert!(explain(&e).contains("Save As"), "{}", explain(&e));
        assert_eq!(std::fs::read(&f).unwrap(), b"old");
        assert_eq!(names(&dir), ["a.txt"]);
        mark(false);
        replace(&f, b"new").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"new");
    }

    #[test]
    fn device_names_are_told_from_file_names() {
        for device in ["CON", "aux.txt", "nul .x", "com1", "LPT\u{b2}.x"] {
            assert!(is_device_name(device), "{device}");
        }
        for file in ["", "Console", "COM10", "x.CON", "COM", "\u{e9}"] {
            assert!(!is_device_name(file), "{file}");
        }
    }
}
