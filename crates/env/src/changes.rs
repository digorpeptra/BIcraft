//! Changing several files of a folder as one: all of the changes, or none. The new contents and a
//! copy of what they replace are staged in a `.bicraft-save` folder next to the items, a list of
//! the changes is committed there by one rename, and only then are the files replaced. A process
//! stopped before the commit has changed nothing; one stopped after it left a list that
//! [`recover`] finishes, so the folder is the old one or the new one whole once it is opened again.
//!
//! The list is read back from a folder anyone may have written: it only names plain paths inside
//! the folder that the caller allows, never through a link.
//!
//! Role: write folder

use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::files::{self, Held, Lock, WAIT, fnv, lock, rename, replace, sync_dir};
use crate::placed::{self, Placed, Stamp};
use crate::quota::{self, Permit};
use crate::{deadline, names};

/// The staging folder, in the folder whose files change.
pub const STAGING: &str = ".bicraft-save";
/// The committed list: the changes are to be finished.
const COMMIT: &str = "commit";
/// The committed list of a save that failed: the changes are to be taken back.
const UNDO: &str = "undo";
/// The file beside the staging folder that is there while a save is made ([`files::Held`]).
pub(crate) const HELD: &str = ".bicraft-save.held";
const HEADER: &str = "bicraft-save 1";
/// Largest list read back.
const MAX_LIST_BYTES: u64 = 64 << 20;
const MAX_DEPTH: usize = 32;
const MAX_WORKERS: usize = 8;

/// Files to write and to remove, gathered before anything is touched.
#[derive(Debug, Default)]
pub struct Changes {
    writes: Vec<(PathBuf, Vec<u8>)>,
    removes: Vec<PathBuf>,
    /// Folders removed at the end when nothing is left in them.
    prune: Vec<PathBuf>,
}

impl Changes {
    pub fn new() -> Changes {
        Changes::default()
    }

    pub fn write(&mut self, path: PathBuf, bytes: Vec<u8>) {
        self.writes.push((path, bytes));
    }

    pub fn remove(&mut self, path: PathBuf) {
        self.removes.push(path);
    }

    pub fn prune(&mut self, dir: PathBuf) {
        self.prune.push(dir);
    }

    /// Whether `path` is written.
    pub fn writes(&self, path: &Path) -> bool {
        self.writes.iter().any(|(p, _)| p == path)
    }

    /// Leaves out the files that already hold these bytes and the removals of files not there.
    fn drop_same(&mut self) {
        let same = parallel(&self.writes, |(p, b)| {
            std::fs::symlink_metadata(p)
                .is_ok_and(|m| m.is_file() && u64::try_from(b.len()).is_ok_and(|n| n == m.len()))
                && std::fs::read(p).is_ok_and(|old| old == *b)
        });
        // a name that only changes its case, or the form of its accents, is one file where that
        // does not count
        let written: std::collections::HashMap<String, &Path> = self
            .writes
            .iter()
            .map(|(p, _)| (names::key(&p.to_string_lossy()), p.as_path()))
            .collect();
        self.removes.retain(|p| {
            p.symlink_metadata().is_ok()
                && !written
                    .get(&names::key(&p.to_string_lossy()))
                    .is_some_and(|w| matches!((w.canonicalize(), p.canonicalize()), (Ok(a), Ok(b)) if a == b))
        });
        let mut same = same.into_iter();
        self.writes.retain(|_| !same.next().unwrap_or(false));
    }

    /// Writes them plainly into a folder nobody else sees yet ([`Commit::new_items`], whose commit
    /// puts it on the disk).
    pub fn apply_new(self) -> Result<(), CommitError> {
        for (p, b) in &self.writes {
            if let Some(d) = p.parent() {
                std::fs::create_dir_all(d).map_err(|e| CommitError::io(d, e))?;
            }
            File::create(p)
                .and_then(|f| files::write_whole(&f, b))
                .map_err(|e| CommitError::io(p, e))?;
        }
        for p in &self.removes {
            gone(std::fs::remove_file(p)).map_err(|e| CommitError::io(p, e))?;
        }
        prune(&self.prune);
        Ok(())
    }

    /// Whether there is still time and room for the changes and for `items`, new ones of `more`
    /// bytes, all staged in `staging`, and none of the files they change is marked read-only.
    fn permit(&self, more: u64, items: &[PathBuf], staging: &Path) -> Result<Permit, CommitError> {
        let len = |p: &PathBuf| p.symlink_metadata().map_or(0, |m| quota::size(m.len()));
        let written = self.writes.iter().map(|(p, _)| p);
        for p in written.clone().chain(&self.removes) {
            files::not_read_only(p).map_err(|e| CommitError::io(p, e))?;
        }
        let gone = written.clone().chain(&self.removes).map(len);
        let new = self
            .writes
            .iter()
            .map(|(_, b)| quota::size(u64::try_from(b.len()).unwrap_or(u64::MAX)));
        let targets: Vec<&Path> = written.chain(items).map(PathBuf::as_path).collect();
        let sum = |a: u64, b: u64| a.saturating_add(b);
        deadline::check()
            .and_then(|()| quota::permit(&targets, new.fold(more, sum), gone.fold(0, sum), staging))
            .map_err(|e| CommitError::io(targets.first().copied().unwrap_or(staging), e))
    }

    /// Makes the changes file by file, each one whole but not all of them together: where a
    /// staging folder cannot be used.
    pub fn apply_each(mut self) -> Result<(), CommitError> {
        self.drop_same();
        let _permit = self.permit(0, &[], Path::new(""))?;
        // (once one is in its place, the others follow)
        let _ends = deadline::unhurried();
        let dirs: BTreeSet<&Path> = self.writes.iter().filter_map(|(p, _)| p.parent()).collect();
        for d in dirs {
            std::fs::create_dir_all(d).map_err(|e| CommitError::io(d, e))?;
        }
        let noted = placed::wanted();
        let written = parallel(&self.writes, |(p, b)| {
            // (noted by the worker, for the thread that saves)
            let (done, files) = placed::during(|| replace(p, b));
            done.map(|()| files).map_err(|e| (p.clone(), e))
        });
        if noted {
            placed::note(written.iter().flatten().flatten().cloned());
        }
        let any = written.iter().any(Result::is_ok);
        let fail = |(p, e): (PathBuf, io::Error)| match any {
            true => CommitError::Partly(p, e),
            false => CommitError::Io(p, e),
        };
        for r in written {
            r.map_err(fail)?;
        }
        for p in &self.removes {
            gone(std::fs::remove_file(p)).map_err(|e| CommitError::Partly(p.clone(), e))?;
            placed::note([Placed {
                path: p.clone(),
                now: None,
            }]);
        }
        prune(&self.prune);
        Ok(())
    }
}

/// Why a commit did not happen.
#[derive(Debug)]
pub enum CommitError {
    /// The caller's check refused it. Nothing changed.
    Refused(String),
    /// A file could not be written. What was changed has been taken back.
    Io(PathBuf, io::Error),
    /// A file could not be written where each is written alone ([`Changes::apply_each`]): others
    /// have been.
    Partly(PathBuf, io::Error),
    /// A file could not be written, and what was changed could not be taken back: the next
    /// [`recover`] does it.
    Unfinished(PathBuf, io::Error),
}

impl CommitError {
    fn io(path: &Path, e: io::Error) -> CommitError {
        CommitError::Io(path.to_path_buf(), e)
    }
}

impl std::fmt::Display for CommitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CommitError::Refused(why) => f.write_str(why),
            CommitError::Io(p, e) => write!(f, "{}: {}", p.display(), crate::files::explain(e)),
            CommitError::Partly(p, e) => write!(
                f,
                "{}: {}; other files of the project have been saved",
                p.display(),
                crate::files::explain(e)
            ),
            CommitError::Unfinished(p, e) => write!(
                f,
                "{}: {}; the files already replaced could not be put back yet, which is done the \
                 next time the project is opened or saved",
                p.display(),
                crate::files::explain(e)
            ),
        }
    }
}

impl std::error::Error for CommitError {}

/// One change about to be committed, for the caller's check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    /// The path from the folder, `/`-separated.
    pub path: String,
    /// The size and [`fnv`] of the new content; `None`: the file is removed.
    pub content: Option<(u64, u64)>,
}

/// What [`recover`] did about a save that was interrupted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recovered {
    /// It was committed: its last files are in place now.
    Finished,
    /// It had failed: the files are back as they were.
    Undone,
    /// It had not changed any file yet: only its staged files were removed.
    Dropped,
    /// It was committed, but files changed since: they are left as they are, and the staged files
    /// are kept in this folder.
    KeptAside(PathBuf),
}

impl Recovered {
    /// What became of the save, for a log.
    pub fn became(&self) -> String {
        match self {
            Recovered::Finished => "it is finished now".into(),
            Recovered::Undone | Recovered::Dropped => "the project is as it was before it".into(),
            Recovered::KeptAside(dir) => format!(
                "its files changed since and were left as they are, what was being saved is in {}",
                dir.display()
            ),
        }
    }
}

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Op {
    /// `new-<n>` takes the place of the file; `old`: a copy of it is in `old-<n>`.
    Write {
        n: usize,
        old: bool,
        sum: u64,
        rel: String,
    },
    /// The file goes; a copy is in `old-<n>`.
    Remove {
        n: usize,
        rel: String,
    },
    /// `new/<rel>`, a file or a folder whose [`tree_sum`] is `sum`, comes to a place where nothing
    /// was.
    Move {
        sum: u64,
        rel: String,
    },
    Prune {
        rel: String,
    },
}

impl Op {
    fn rel(&self) -> &str {
        match self {
            Op::Write { rel, .. } | Op::Remove { rel, .. } | Op::Move { rel, .. } | Op::Prune { rel } => rel,
        }
    }
}

/// Size and time of a file to replace or to remove, before its copy was made; `None`: it was not there.
type Was = Option<(u64, Option<SystemTime>)>;

fn was(path: &Path) -> Was {
    let m = path.symlink_metadata().ok()?;
    Some((m.len(), m.modified().ok()))
}

/// What [`Commit::stage`] made ready.
struct Staged {
    ops: Vec<Op>,
    planned: Vec<Planned>,
    /// By the number of the change.
    was: Vec<Was>,
    placed: Vec<Placed>,
    _permit: Permit,
}

/// A set of changes being prepared in `root`, held against other processes.
#[derive(Debug)]
pub struct Commit {
    root: PathBuf,
    staging: PathBuf,
    /// For those who do not share the lock.
    _held: Held,
    _lock: Lock,
}

impl Commit {
    /// Holds `root` and makes its staging folder, after finishing what an interrupted save left.
    pub fn begin(root: &Path, allowed: &dyn Fn(&str) -> bool) -> Result<Commit, CommitError> {
        let lock = lock(root, WAIT).map_err(|e| CommitError::io(root, e))?;
        Self::begin_with(root, allowed, lock)
    }

    /// [`Commit::begin`], `root` held by `lock` against those who share it.
    fn begin_with(root: &Path, allowed: &dyn Fn(&str) -> bool, lock: Lock) -> Result<Commit, CommitError> {
        let held = Held::beside(root.join(HELD)).map_err(|e| CommitError::io(root, e))?;
        recover_held(root, allowed).map_err(|e| CommitError::io(root, e))?;
        let staging = root.join(STAGING);
        std::fs::create_dir(&staging).map_err(|e| CommitError::io(&staging, e))?;
        Ok(Commit {
            root: root.to_path_buf(),
            staging,
            _held: held,
            _lock: lock,
        })
    }

    /// The folder to build new items in ([`Commit::finish`]'s `items`).
    pub fn new_items(&self) -> Result<PathBuf, CommitError> {
        let dir = self.staging.join("new");
        std::fs::create_dir_all(&dir).map_err(|e| CommitError::io(&dir, e))?;
        Ok(dir)
    }

    /// Whether `dir` is being built in a staging folder.
    pub fn is_new(dir: &Path) -> bool {
        dir.components().any(|c| c.as_os_str() == STAGING)
    }

    /// Gives up: nothing changed.
    pub fn abandon(self) {
        let _ = std::fs::remove_dir_all(&self.staging);
    }

    /// Makes the changes and moves `items` (names in [`Commit::new_items`]) into the folder, all
    /// or none. `check` runs once everything is written and before anything changes.
    pub fn finish(
        self,
        mut changes: Changes,
        items: &[String],
        check: &mut dyn FnMut(&[Planned]) -> Result<(), String>,
    ) -> Result<(), CommitError> {
        let staged = self
            .stage(&mut changes, items)
            .and_then(|staged| match check(&staged.planned) {
                // staging takes a while: the time is asked about once more before anything changes
                Ok(()) => deadline::check()
                    .map(|()| staged)
                    .map_err(|e| CommitError::io(&self.root, e)),
                Err(why) => Err(CommitError::Refused(why)),
            });
        let Staged {
            ops,
            was,
            placed,
            _permit,
            ..
        } = match staged {
            Ok(ops) => ops,
            Err(e) => {
                self.abandon();
                return Err(e);
            }
        };
        // (made, or taken back: not left between the two)
        let _ends = deadline::unhurried();
        if ops.is_empty() {
            self.abandon();
            return Ok(());
        }
        if let Err(e) = self.write_list(&ops) {
            let e = CommitError::io(&self.staging, e);
            self.abandon();
            return Err(e);
        }
        crate::pause::here("the files are about to be replaced");
        let Err((path, e)) = forward(&self.root, &self.staging, &ops, &was) else {
            placed::note(placed);
            clear(&self.staging, COMMIT);
            return Ok(());
        };
        let undone = rename(&self.staging.join(COMMIT), &self.staging.join(UNDO))
            .and_then(|()| back(&self.root, &self.staging, &ops));
        match undone {
            Ok(()) => {
                clear(&self.staging, UNDO);
                Err(CommitError::Io(path, e))
            }
            Err(_) => Err(CommitError::Unfinished(path, e)),
        }
    }

    /// Writes the new contents and the copies of the old ones, on the disk.
    fn stage(&self, changes: &mut Changes, items: &[String]) -> Result<Staged, CommitError> {
        changes.drop_same();
        let new = self.staging.join("new");
        let mut files = Vec::new();
        if !items.is_empty() {
            tree(&new, 0, &mut files).map_err(|e| CommitError::io(&new, e))?;
        }
        let more = files
            .iter()
            .filter_map(|p| p.symlink_metadata().ok())
            .fold(0u64, |n, m| n.saturating_add(quota::size(m.len())));
        let places: Vec<PathBuf> = items.iter().map(|i| self.root.join(i)).collect();
        let permit = changes.permit(more, &places, &self.staging)?;
        // (before their copies are made: what changes meanwhile is seen as a change)
        let was: Vec<Was> = changes
            .writes
            .iter()
            .map(|(p, _)| p)
            .chain(&changes.removes)
            .map(|p| was(p))
            .collect();
        let mut ops = Vec::new();
        let mut planned = Vec::new();
        let mut copies: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut news: Vec<(PathBuf, &[u8], Option<&Path>)> = Vec::new();
        for (n, (path, bytes)) in changes.writes.iter().enumerate() {
            let rel = relative(&self.root, path)?;
            let old = path.symlink_metadata().is_ok();
            if old {
                copies.push((path.clone(), self.staging.join(format!("old-{n}"))));
            }
            let sum = fnv(bytes);
            news.push((
                self.staging.join(format!("new-{n}")),
                bytes,
                old.then_some(path.as_path()),
            ));
            planned.push(Planned {
                path: rel.clone(),
                content: Some((u64::try_from(bytes.len()).unwrap_or(u64::MAX), sum)),
            });
            ops.push(Op::Write { n, old, sum, rel });
        }
        for (i, path) in changes.removes.iter().enumerate() {
            let n = changes.writes.len().saturating_add(i);
            let rel = relative(&self.root, path)?;
            copies.push((path.clone(), self.staging.join(format!("old-{n}"))));
            planned.push(Planned {
                path: rel.clone(),
                content: None,
            });
            ops.push(Op::Remove { n, rel });
        }
        for r in parallel(&news, |(to, bytes, like)| {
            step()
                .and_then(|()| write_new(to, bytes, *like))
                .map_err(|e| CommitError::io(to, e))
        }) {
            r?;
        }
        for r in parallel(&copies, |(from, to)| {
            step()
                .and_then(|()| copy_exact(from, to))
                .map_err(|e| CommitError::io(from, e))
        }) {
            r?;
        }
        for r in parallel(&files, |p| sync_file(p).map_err(|e| CommitError::io(p, e))) {
            r?;
        }
        let placed = match placed::wanted() {
            true => self.to_place(changes, &new, &files)?,
            false => Vec::new(),
        };
        for name in items {
            let to = self.root.join(name);
            if to.symlink_metadata().is_ok() {
                return Err(CommitError::io(&to, io::ErrorKind::AlreadyExists.into()));
            }
            let new = new.join(name);
            let sum = tree_sum(&new, name, 0).map_err(|e| CommitError::io(&new, e))?;
            ops.push(Op::Move {
                sum,
                rel: name.clone(),
            });
        }
        for dir in &changes.prune {
            ops.push(Op::Prune {
                rel: relative(&self.root, dir)?,
            });
        }
        // folders to tidy and nothing else: no save to make whole
        if planned.is_empty() && items.is_empty() {
            ops.clear();
        }
        Ok(Staged {
            ops,
            planned,
            was,
            placed,
            _permit: permit,
        })
    }

    /// The changes as they will be noted once made ([`placed`]): a rename keeps a file's time. `new`: the
    /// folder of the new items, whose files are `items`.
    fn to_place(&self, changes: &Changes, new: &Path, items: &[PathBuf]) -> Result<Vec<Placed>, CommitError> {
        let mut placed = Vec::new();
        for (n, (path, bytes)) in changes.writes.iter().enumerate() {
            let staged = self.staging.join(format!("new-{n}"));
            let m = std::fs::metadata(&staged).map_err(|e| CommitError::io(&staged, e))?;
            placed.push(Placed {
                path: path.clone(),
                now: Some(Stamp {
                    len: m.len(),
                    modified: m.modified().ok(),
                    print: placed::print_of(bytes),
                }),
            });
        }
        placed.extend(changes.removes.iter().map(|path| Placed {
            path: path.clone(),
            now: None,
        }));
        for file in items {
            let Ok(rel) = file.strip_prefix(new) else { continue };
            placed.push(Placed {
                path: self.root.join(rel),
                now: Some(Stamp::of(file).map_err(|e| CommitError::io(file, e))?),
            });
        }
        Ok(placed)
    }

    fn write_list(&self, ops: &[Op]) -> io::Result<()> {
        step()?;
        let tmp = self.staging.join("list");
        write_new(&tmp, list_text(ops).as_bytes(), None)?;
        sync_dir(&self.staging);
        step()?;
        rename(&tmp, &self.staging.join(COMMIT))?;
        sync_dir(&self.staging);
        sync_dir(&self.root);
        Ok(())
    }
}

/// Finishes or takes back what a save that was interrupted in `root` left. `allowed`: which paths
/// of the folder (`/`-separated) a save may have changed. `Ok(None)`: there was nothing. A save
/// another process is making is waited for.
pub fn recover(root: &Path, allowed: &dyn Fn(&str) -> bool) -> io::Result<Option<Recovered>> {
    let staging = root.join(STAGING);
    let there = |p: &Path| p.symlink_metadata().is_ok();
    if !there(&staging) && !there(&root.join(HELD)) {
        return Ok(None);
    }
    let _lock = lock(root, WAIT)?;
    let _held = Held::beside(root.join(HELD))?;
    match recover_held(root, allowed) {
        // staged files nobody committed change nothing: a folder that cannot be written opens
        Err(_) if !staging.join(COMMIT).exists() && !staging.join(UNDO).exists() => Ok(None),
        r => r,
    }
}

/// Whether [`recover`] has a save to finish or to take back in `root`.
pub fn is_unfinished(root: &Path) -> bool {
    let staging = root.join(STAGING);
    [COMMIT, UNDO].iter().any(|list| staging.join(list).exists())
}

fn recover_held(root: &Path, allowed: &dyn Fn(&str) -> bool) -> io::Result<Option<Recovered>> {
    let staging = root.join(STAGING);
    match staging.symlink_metadata() {
        Err(_) => return Ok(None),
        Ok(m) if !m.is_dir() => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{STAGING} is not a folder: remove it"),
            ));
        }
        Ok(_) => {}
    }
    for (name, done) in [(COMMIT, Recovered::Finished), (UNDO, Recovered::Undone)] {
        let list = staging.join(name);
        if list.symlink_metadata().is_err() {
            continue;
        }
        let ops = read_list(&list)?.filter(|ops| {
            ops.iter().all(|op| {
                plain(op.rel()) && allowed(op.rel()) && !linked(root, op.rel()) && !staged_link(&staging, op)
            })
        });
        let Some(ops) = ops else {
            return aside(root, &staging).map(Some);
        };
        let changed = if name == UNDO {
            changed_since_undo
        } else {
            changed_since
        };
        if ops.iter().any(|op| changed(root, &staging, op)) {
            return aside(root, &staging).map(Some);
        }
        if name == UNDO {
            back(root, &staging, &ops)?;
        } else {
            forward(root, &staging, &ops, &[])
                .map_err(|(p, e)| io::Error::new(e.kind(), format!("{}: {e}", p.display())))?;
        }
        clear(&staging, name);
        return Ok(Some(done));
    }
    std::fs::remove_dir_all(&staging)?;
    Ok(Some(Recovered::Dropped))
}

/// Puts the staging folder of a save that cannot be finished under a name of its own.
fn aside(root: &Path, staging: &Path) -> io::Result<Recovered> {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs();
    let mut to = root.join(format!("{STAGING}-{secs}"));
    let mut n = 1u32;
    while to.symlink_metadata().is_ok() {
        n = n.saturating_add(1);
        to = root.join(format!("{STAGING}-{secs}-{n}"));
    }
    rename(staging, &to)?;
    Ok(Recovered::KeptAside(to))
}

/// Whether what a change has in the staging folder is reached through a link.
fn staged_link(staging: &Path, op: &Op) -> bool {
    match op {
        Op::Write { n, .. } => linked(staging, &format!("new-{n}")) || linked(staging, &format!("old-{n}")),
        Op::Remove { n, .. } => linked(staging, &format!("old-{n}")),
        Op::Move { rel, .. } => linked(staging, &format!("new/{rel}")),
        Op::Prune { .. } => false,
    }
}

/// Whether the file is the one copied in `old-<n>`.
fn is_old(target: &Path, staging: &Path, n: usize) -> bool {
    match (
        std::fs::read(target),
        std::fs::read(staging.join(format!("old-{n}"))),
    ) {
        (Ok(now), Ok(old)) => now == old,
        _ => false,
    }
}

/// Whether the item, moved in part or whole, is not what the save made: its files here and those
/// still staged do not add up to it.
fn item_changed(target: &Path, staged: &Path, name: &str, sum: u64) -> bool {
    match (tree_sum(target, name, 0), tree_sum(staged, name, 0)) {
        (Ok(a), Ok(b)) => a.wrapping_add(b) != sum,
        _ => true,
    }
}

/// Whether a folder on the way to `rel` is something else than a folder.
fn way_taken(root: &Path, rel: &str) -> bool {
    Path::new(rel)
        .ancestors()
        .skip(1)
        .any(|d| root.join(d).symlink_metadata().is_ok_and(|m| !m.is_dir()))
}

/// Whether someone else changed the file of a change still to be taken back, or the copy to put
/// back is not there.
fn changed_since_undo(root: &Path, staging: &Path, op: &Op) -> bool {
    let target = root.join(op.rel());
    let there = target.symlink_metadata().is_ok();
    let copy = |n: usize| staging.join(format!("old-{n}")).is_file();
    match op {
        Op::Write {
            n, old: true, sum, ..
        } if !staging.join(format!("new-{n}")).is_file() => {
            let new = std::fs::read(&target).is_ok_and(|b| fnv(&b) == *sum);
            if copy(*n) {
                there && !new && !is_old(&target, staging, *n)
            } else {
                new
            }
        }
        Op::Remove { n, .. } => !there && !copy(*n),
        Op::Move { sum, rel } => there && item_changed(&target, &staging.join("new").join(rel), rel, *sum),
        _ => false,
    }
}

/// Whether someone else changed the file of a change still to be made.
fn changed_since(root: &Path, staging: &Path, op: &Op) -> bool {
    let target = root.join(op.rel());
    match op {
        Op::Write { n, old, sum, .. } => {
            if !staging.join(format!("new-{n}")).is_file() {
                // in place already, and maybe worked on since; or it never came here (a folder
                // synchronised from another machine)
                let copy = staging.join(format!("old-{n}")).is_file();
                return !std::fs::read(&target)
                    .is_ok_and(|b| fnv(&b) == *sum || (copy && !is_old(&target, staging, *n)));
            }
            if target.symlink_metadata().is_err() {
                return *old || way_taken(root, op.rel());
            }
            !(*old && is_old(&target, staging, *n)) && !std::fs::read(&target).is_ok_and(|b| fnv(&b) == *sum)
        }
        Op::Remove { n, .. } => target.symlink_metadata().is_ok() && !is_old(&target, staging, *n),
        Op::Move { sum, rel } => {
            let staged = staging.join("new").join(rel);
            match staged.symlink_metadata() {
                Ok(_) => item_changed(&target, &staged, rel, *sum),
                // in place already, or it never came here
                Err(_) => target.symlink_metadata().is_err(),
            }
        }
        Op::Prune { .. } => false,
    }
}

/// Makes the changes not made yet. Doing it twice is doing it once. `before`: what each file was when it was
/// copied; one that is something else now was saved meanwhile by a program that waits for nobody, and is an error.
fn forward(root: &Path, staging: &Path, ops: &[Op], before: &[Was]) -> Result<(), (PathBuf, io::Error)> {
    let mut dirs = BTreeSet::new();
    let same = |n: &usize, target: &Path| match before.get(*n) {
        Some(before) if *before != was(target) => Err((
            target.to_path_buf(),
            io::Error::other("another program changed it while it was being saved"),
        )),
        _ => Ok(()),
    };
    for op in ops {
        let target = root.join(op.rel());
        let fail = |e| (target.clone(), e);
        step().map_err(fail)?;
        if let Some(d) = target.parent() {
            dirs.insert(d.to_path_buf());
        }
        match op {
            Op::Write { n, .. } => {
                let new = staging.join(format!("new-{n}"));
                if new.is_file() {
                    if let Some(d) = target.parent() {
                        std::fs::create_dir_all(d).map_err(fail)?;
                    }
                    same(n, &target)?;
                    rename(&new, &target).map_err(fail)?;
                }
            }
            Op::Remove { n, .. } => {
                same(n, &target)?;
                gone(std::fs::remove_file(&target)).map_err(fail)?;
            }
            Op::Move { rel, .. } => move_tree(&staging.join("new").join(rel), &target, 0).map_err(fail)?,
            Op::Prune { .. } => prune(std::slice::from_ref(&target)),
        }
    }
    for d in &dirs {
        sync_dir(d);
    }
    Ok(())
}

/// Takes back the changes made. Doing it twice is doing it once.
fn back(root: &Path, staging: &Path, ops: &[Op]) -> io::Result<()> {
    for op in ops.iter().rev() {
        let target = root.join(op.rel());
        step()?;
        match op {
            Op::Write { n, old, sum, .. } => {
                if staging.join(format!("new-{n}")).is_file() {
                    continue; // never put in place
                }
                let copy = staging.join(format!("old-{n}"));
                if *old {
                    // (what another program saved over the new one stays)
                    let ours = !std::fs::read(&target).is_ok_and(|b| fnv(&b) != *sum);
                    if copy.is_file() && ours {
                        rename(&copy, &target)?;
                    }
                } else if std::fs::read(&target).is_ok_and(|b| fnv(&b) == *sum) {
                    gone(std::fs::remove_file(&target))?;
                    // the folders made for it, up to the item's own
                    for d in Path::new(op.rel()).ancestors().skip(1) {
                        if d.components().count() < 2 || std::fs::remove_dir(root.join(d)).is_err() {
                            break;
                        }
                    }
                }
            }
            Op::Remove { n, .. } => {
                let copy = staging.join(format!("old-{n}"));
                if copy.is_file() && target.symlink_metadata().is_err() {
                    if let Some(d) = target.parent() {
                        std::fs::create_dir_all(d)?;
                    }
                    rename(&copy, &target)?;
                }
            }
            Op::Move { rel, .. } => move_tree(&target, &staging.join("new").join(rel), 0)?,
            Op::Prune { .. } => {}
        }
    }
    Ok(())
}

/// Moves a file or a folder; a folder that cannot be renamed (a program has one of its files
/// open, on Windows) goes file by file. Nothing to do when it is there already.
fn move_tree(from: &Path, to: &Path, depth: usize) -> io::Result<()> {
    let Ok(m) = from.symlink_metadata() else {
        return Ok(());
    };
    match to.symlink_metadata() {
        Err(_) => match rename(from, to) {
            Err(_) if m.is_dir() => {}
            r => return r,
        },
        // into a folder only, never through a link to one
        Ok(there) if !m.is_dir() || !there.is_dir() => {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        Ok(_) => {}
    }
    if depth > MAX_DEPTH {
        return Err(io::Error::other("folders are nested too deeply"));
    }
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        move_tree(&e.path(), &to.join(e.file_name()), depth.saturating_add(1))?;
    }
    std::fs::remove_dir(from)
}

/// Removes the list, then the rest: a process stopped in between leaves staged files only.
fn clear(staging: &Path, list: &str) {
    if gone(std::fs::remove_file(staging.join(list))).is_ok() {
        let _ = step();
        let _ = std::fs::remove_dir_all(staging);
    }
}

fn prune(dirs: &[PathBuf]) {
    for d in dirs {
        // refused, and left, when something is in it
        let _ = std::fs::remove_dir(d);
    }
}

fn gone(r: io::Result<()>) -> io::Result<()> {
    match r {
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Ok(()),
        r => r,
    }
}

fn write_new(to: &Path, bytes: &[u8], like: Option<&Path>) -> io::Result<()> {
    let f = OpenOptions::new().write(true).create_new(true).open(to)?;
    files::write_whole(&f, bytes)?;
    #[cfg(unix)]
    if let Some(m) = like.and_then(|p| std::fs::metadata(p).ok()) {
        let _ = f.set_permissions(m.permissions());
    }
    #[cfg(not(unix))]
    let _ = like;
    crate::files::sync(&f)
}

/// A copy with the same time, so a file put back is the file it was.
fn copy_exact(from: &Path, to: &Path) -> io::Result<()> {
    deadline::check()?;
    let time = std::fs::metadata(from)?.modified();
    std::fs::copy(from, to)?;
    // a read-only file's copy cannot be opened for writing: it is a copy all the same
    if let Ok(f) = File::options().write(true).open(to) {
        if let Ok(t) = time {
            f.set_modified(t)?;
        }
        crate::files::sync(&f)?;
    }
    Ok(())
}

fn sync_file(p: &Path) -> io::Result<()> {
    deadline::check()?;
    crate::files::sync(&File::options().write(true).open(p)?)
}

/// Every file under `dir`.
fn tree(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) -> io::Result<()> {
    if depth > MAX_DEPTH {
        return Err(io::Error::other("folders are nested too deeply"));
    }
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        if e.file_type()?.is_dir() {
            tree(&e.path(), depth.saturating_add(1), out)?;
        } else {
            out.push(e.path());
        }
    }
    Ok(())
}

/// The sum of the files at `at`, a file or a folder called `name`: of each one's name and content,
/// added up, so an item moved in part is the sum of its two halves. Nothing there is 0; an error
/// for a link or anything else that is no file.
fn tree_sum(at: &Path, name: &str, depth: usize) -> io::Result<u64> {
    let m = match at.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(0),
        m => m?,
    };
    if m.is_file() {
        let content = fnv(&std::fs::read(at)?);
        return Ok(fnv(format!("{content:016x} {name}").as_bytes()));
    }
    if !m.is_dir() || depth > MAX_DEPTH {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut sum = 0u64;
    for e in std::fs::read_dir(at)? {
        let e = e?;
        let name = format!("{name}/{}", e.file_name().to_string_lossy());
        sum = sum.wrapping_add(tree_sum(&e.path(), &name, depth.saturating_add(1))?);
    }
    Ok(sum)
}

/// `path` from `root`, `/`-separated. An error where the changes cannot be made as one: outside
/// the folder, or through a link.
fn relative(root: &Path, path: &Path) -> Result<String, CommitError> {
    let rel = path
        .strip_prefix(root)
        .ok()
        .and_then(Path::to_str)
        .map(|s| {
            if cfg!(windows) {
                s.replace('\\', "/")
            } else {
                s.to_string()
            }
        })
        .filter(|s| plain(s));
    match rel {
        Some(r) if !linked(root, &r) => Ok(r),
        _ => Err(CommitError::io(
            path,
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "not a plain path of the project's folder (a link, or outside it)",
            ),
        )),
    }
}

/// Whether the changes can be made as one: their paths are plain ones of `root`, none through a
/// link.
pub fn can_commit(root: &Path, changes: &Changes) -> bool {
    changes
        .writes
        .iter()
        .map(|(p, _)| p)
        .chain(&changes.removes)
        .chain(&changes.prune)
        .all(|p| relative(root, p).is_ok())
}

fn plain(rel: &str) -> bool {
    !rel.is_empty()
        && rel.split('/').count() <= MAX_DEPTH
        && rel.split('/').all(|p| {
            matches!(
                Path::new(p).components().collect::<Vec<_>>().as_slice(),
                [Component::Normal(_)]
            ) && !p.chars().any(char::is_control)
                && !(cfg!(windows) && p.contains([':', '\\']))
                && p != STAGING
                && p != HELD
        })
}

/// Whether `rel`, or a folder on the way to it, is a link.
fn linked(root: &Path, rel: &str) -> bool {
    let mut p = root.to_path_buf();
    rel.split('/').any(|part| {
        p.push(part);
        p.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink())
    })
}

fn list_text(ops: &[Op]) -> String {
    let mut t = format!("{HEADER}\n");
    for op in ops {
        let line = match op {
            Op::Write { n, old, sum, rel } => format!("w {n} {} {sum:016x} {rel}\n", u8::from(*old)),
            Op::Remove { n, rel } => format!("r {n} {rel}\n"),
            Op::Move { sum, rel } => format!("m {sum:016x} {rel}\n"),
            Op::Prune { rel } => format!("p {rel}\n"),
        };
        t.push_str(&line);
    }
    let sum = fnv(t.as_bytes());
    t.push_str(&format!("end {sum:016x}\n"));
    t
}

/// The changes of a list; `None` when it is not a whole list of this version.
fn read_list(path: &Path) -> io::Result<Option<Vec<Op>>> {
    let m = path.symlink_metadata()?;
    if !m.is_file() || m.len() > MAX_LIST_BYTES {
        return Ok(None);
    }
    let bytes = std::fs::read(path)?;
    Ok(std::str::from_utf8(&bytes).ok().and_then(parse_list))
}

fn parse_list(text: &str) -> Option<Vec<Op>> {
    let (body, end) = text.strip_suffix('\n')?.rsplit_once('\n')?;
    let body = format!("{body}\n");
    if end != format!("end {:016x}", fnv(body.as_bytes())) {
        return None;
    }
    let mut lines = body.lines();
    if lines.next()? != HEADER {
        return None;
    }
    lines
        .map(|l| {
            let (kind, rest) = l.split_once(' ')?;
            Some(match kind {
                "w" => {
                    let mut f = rest.splitn(4, ' ');
                    Op::Write {
                        n: f.next()?.parse().ok()?,
                        old: f.next()? == "1",
                        sum: u64::from_str_radix(f.next()?, 16).ok()?,
                        rel: f.next()?.to_string(),
                    }
                }
                "r" => {
                    let (n, rel) = rest.split_once(' ')?;
                    Op::Remove {
                        n: n.parse().ok()?,
                        rel: rel.to_string(),
                    }
                }
                "m" => {
                    let (sum, rel) = rest.split_once(' ')?;
                    Op::Move {
                        sum: u64::from_str_radix(sum, 16).ok()?,
                        rel: rel.to_string(),
                    }
                }
                "p" => Op::Prune {
                    rel: rest.to_string(),
                },
                _ => return None,
            })
        })
        .collect()
}

/// `items` through `f`, in order, on several threads when there are many (each file costs a sync).
fn parallel<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    if items.len() < 16 {
        return items.iter().map(f).collect();
    }
    let f = &f;
    let ends = &deadline::here();
    std::thread::scope(|s| {
        let parts: Vec<_> = items
            .chunks(items.len().div_ceil(MAX_WORKERS))
            .map(|part| {
                let run = move || {
                    let _ends = deadline::enter(ends.clone());
                    part.iter().map(f).collect::<Vec<R>>()
                };
                (part, std::thread::Builder::new().spawn_scoped(s, run).ok())
            })
            .collect();
        let mut out = Vec::with_capacity(items.len());
        for (part, handle) in parts {
            match handle.map(std::thread::ScopedJoinHandle::join) {
                Some(Ok(r)) => out.extend(r),
                _ => out.extend(part.iter().map(f)),
            }
        }
        out
    })
}

/// A place where the tests stop or fail a commit.
#[cfg(not(test))]
fn step() -> io::Result<()> {
    crate::pause::here("a step of a save");
    Ok(())
}

#[cfg(test)]
use tests::step;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempdir::TempDir;
    use std::cell::Cell;
    use std::collections::BTreeMap;

    thread_local! {
        /// Steps left before the stop, and whether it is an error (else the process "dies").
        static STOP: Cell<Option<(usize, bool)>> = const { Cell::new(None) };
        /// Steps into the undo before the process dies.
        static AFTER: Cell<Option<usize>> = const { Cell::new(None) };
    }

    pub(super) fn step() -> io::Result<()> {
        match STOP.get() {
            Some((0, false)) => {
                STOP.set(None);
                std::panic::resume_unwind(Box::new("stopped"));
            }
            Some((0, true)) => {
                // the undo that follows can be stopped in its turn
                STOP.set(AFTER.take().map(|n| (n, false)));
                Err(io::ErrorKind::StorageFull.into())
            }
            Some((n, error)) => {
                STOP.set(Some((n - 1, error)));
                Ok(())
            }
            None => Ok(()),
        }
    }

    type Tree = BTreeMap<String, Vec<u8>>;

    fn read(root: &Path) -> Tree {
        let mut files = Vec::new();
        tree(root, 0, &mut files).unwrap();
        files
            .into_iter()
            .map(|p| {
                let rel = p.strip_prefix(root).unwrap().to_str().unwrap().replace('\\', "/");
                (rel, std::fs::read(&p).unwrap())
            })
            .collect()
    }

    fn put(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn any(_: &str) -> bool {
        true
    }

    fn start(root: &Path) {
        put(root, "S.SemanticModel/a.tmdl", "a1");
        put(root, "S.SemanticModel/same.tmdl", "same");
        put(root, "S.Report/pages/p1/page.json", "p1");
    }

    /// Replaces a file, adds one in a new folder, removes one with its folder, moves an item in.
    fn save(root: &Path, items: bool) -> Result<(), CommitError> {
        let c = Commit::begin(root, &any)?;
        let mut names = Vec::new();
        if items {
            let new = c.new_items()?;
            put(&new, "T.Report/x/y.json", "y");
            put(&new, "T.pbip", "{}");
            names = vec!["T.Report".to_string(), "T.pbip".to_string()];
        }
        let mut ch = Changes::new();
        ch.write(root.join("S.SemanticModel/a.tmdl"), b"a2".to_vec());
        ch.write(root.join("S.SemanticModel/same.tmdl"), b"same".to_vec());
        ch.write(root.join("S.Report/pages/p2/page.json"), b"p2".to_vec());
        ch.remove(root.join("S.Report/pages/p1/page.json"));
        ch.prune(root.join("S.Report/pages/p1"));
        c.finish(ch, &names, &mut |_| Ok(()))
    }

    /// Runs `f` with a stop at step `n`; `None`: it ran to its end without reaching it.
    fn stopped<R>(n: usize, error: bool, f: impl FnOnce() -> R) -> (Option<R>, bool) {
        STOP.set(Some((n, error)));
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).ok();
        let reached = STOP.replace(None).is_none();
        (r, reached)
    }

    fn states(items: bool) -> (Tree, Tree) {
        let dir = TempDir::new("env-states");
        start(&dir);
        let old = read(&dir);
        save(&dir, items).unwrap();
        (old, read(&dir))
    }

    #[test]
    fn a_save_stopped_at_any_step_is_the_old_folder_or_the_new_one() {
        for items in [false, true] {
            let (old, new) = states(items);
            assert_ne!(old, new);
            assert!(new.keys().all(|k| !k.contains(STAGING)));
            let (mut olds, mut news) = (0, 0);
            for n in 0.. {
                let dir = TempDir::new("env-stop");
                start(&dir);
                let (_, reached) = stopped(n, false, || save(&dir, items));
                if !reached {
                    break;
                }
                // the recovery is stopped too, at each of its steps, then runs to its end
                for m in 0.. {
                    let (_, again) = stopped(m, false, || recover(&dir, &any));
                    if !again {
                        break;
                    }
                }
                recover(&dir, &any).unwrap();
                let now = read(&dir);
                olds += usize::from(now == old);
                news += usize::from(now == new);
                assert!(now == old || now == new, "stopped at step {n}: {:?}", now.keys());
                assert!(!dir.join(STAGING).exists());
            }
            assert!(olds > 3 && news > 3, "{olds} {news}");
        }
    }

    #[test]
    fn a_save_that_fails_at_any_step_leaves_the_old_folder_and_its_times() {
        let (old, new) = states(true);
        for n in 0.. {
            let dir = TempDir::new("env-fail");
            start(&dir);
            let time = |p: &str| dir.join(p).metadata().unwrap().modified().unwrap();
            let before = time("S.SemanticModel/a.tmdl");
            let (r, reached) = stopped(n, true, || save(&dir, true));
            if !reached {
                break;
            }
            // the last step is the tidying: the save is made
            if r.unwrap().is_ok() {
                assert_eq!(read(&dir), new);
                continue;
            }
            assert_eq!(read(&dir), old, "failed at step {n}");
            assert_eq!(time("S.SemanticModel/a.tmdl"), before);
            assert!(!dir.join("S.Report/pages/p2").exists());
        }
    }

    #[test]
    fn an_undo_that_was_stopped_is_done_by_the_next_recovery() {
        let (old, _) = states(true);
        let mut undone = 0;
        // the failures from the commit on: before it there is nothing to undo
        for fail in 8..24 {
            for stop in 0..8 {
                let dir = TempDir::new("env-undo");
                start(&dir);
                // the save fails at `fail`, and the process dies `stop` steps into the undo
                STOP.set(Some((fail, true)));
                AFTER.set(Some(stop));
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| save(&dir, true)));
                AFTER.set(None);
                STOP.set(None);
                if r.is_err() && dir.join(STAGING).join(UNDO).exists() {
                    assert_eq!(recover(&dir, &any).unwrap(), Some(Recovered::Undone));
                    assert_eq!(read(&dir), old, "{fail} {stop}");
                    undone += 1;
                }
            }
        }
        assert!(undone > 5, "{undone}");
    }

    #[test]
    fn a_file_changed_after_the_interruption_is_kept() {
        let (_, new) = states(false);
        for n in 0.. {
            let dir = TempDir::new("env-changed");
            start(&dir);
            let (_, reached) = stopped(n, false, || save(&dir, false));
            assert!(reached, "no stop left the file to be replaced");
            if !dir.join(STAGING).join(COMMIT).exists() {
                continue;
            }
            put(&dir, "S.SemanticModel/a.tmdl", "theirs");
            let Some(Recovered::KeptAside(kept)) = recover(&dir, &any).unwrap() else {
                panic!("not kept aside");
            };
            assert_eq!(read(&dir)["S.SemanticModel/a.tmdl"], b"theirs");
            assert_eq!(
                std::fs::read(kept.join("new-0")).unwrap(),
                new["S.SemanticModel/a.tmdl"]
            );
            // once: the next opening has nothing to do
            assert_eq!(recover(&dir, &any).unwrap(), None);
            break;
        }
    }

    #[test]
    fn a_list_someone_else_wrote_changes_nothing_outside_what_is_allowed() {
        let ok = |rel: &str| rel.starts_with("S.");
        for rel in [
            "../out",
            "/out",
            ".git/config",
            "S.SemanticModel/../../out",
            #[cfg(unix)]
            "S.link/out",
        ] {
            let dir = TempDir::new("env-hostile");
            let root = dir.join("root");
            start(&root);
            std::fs::create_dir_all(root.join(".git")).unwrap();
            #[cfg(unix)]
            std::os::unix::fs::symlink(dir.path(), root.join("S.link")).unwrap();
            let staging = root.join(STAGING);
            std::fs::create_dir(&staging).unwrap();
            std::fs::write(staging.join("new-0"), "evil").unwrap();
            let op = Op::Write {
                n: 0,
                old: false,
                sum: 0,
                rel: rel.to_string(),
            };
            std::fs::write(staging.join(COMMIT), list_text(&[op])).unwrap();
            assert!(
                matches!(recover(&root, &ok), Ok(Some(Recovered::KeptAside(_)))),
                "{rel}"
            );
            assert!(!dir.join("out").exists() && !root.join(".git/config").exists());
        }
    }

    /// Two containers on one volume share no lock: the second one took the first one's staged files for those of a
    /// stopped save, and removed them.
    #[cfg(unix)]
    #[test]
    fn a_save_in_progress_is_left_to_who_shares_no_lock() {
        let dir = TempDir::new("env-held");
        start(&dir);
        let commit = Commit::begin(&dir, &any).unwrap();
        let root = dir.to_path_buf();
        let other = std::thread::spawn(move || {
            let _held = Held::beside(root.join(HELD)).unwrap();
            recover_held(&root, &any).unwrap()
        });
        std::thread::sleep(Duration::from_millis(100));
        assert!(!other.is_finished());
        let mut ch = Changes::new();
        ch.write(dir.join("S.Report/a.json"), b"new".to_vec());
        commit.finish(ch, &[], &mut |_| Ok(())).unwrap();
        assert_eq!(other.join().unwrap(), None);
        assert_eq!(std::fs::read(dir.join("S.Report/a.json")).unwrap(), b"new");
    }

    /// Saves of one folder by many who share no lock: each is whole, one after the other.
    #[cfg(unix)]
    #[test]
    fn saves_that_share_no_lock_are_made_in_turn() {
        let dir = TempDir::new("env-in-turn");
        for name in ["a", "b"] {
            put(&dir, &format!("S.Report/{name}.json"), "0");
        }
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for _ in 0..25 {
                        // (the lock file of a folder is in the temporary folder: this path has another one)
                        let lock = Lock(None);
                        let commit = Commit::begin_with(&dir, &any, lock).unwrap();
                        let of = |name: &str| dir.join(format!("S.Report/{name}.json"));
                        let was = ["a", "b"].map(|n| std::fs::read_to_string(of(n)).unwrap());
                        assert_eq!(was[0], was[1], "two saves in one");
                        let next = (was[0].parse::<u32>().unwrap() + 1).to_string();
                        let mut ch = Changes::new();
                        for name in ["a", "b"] {
                            ch.write(of(name), next.clone().into_bytes());
                        }
                        commit.finish(ch, &[], &mut |_| Ok(())).unwrap();
                    }
                });
            }
        });
        assert_eq!(
            std::fs::read_to_string(dir.join("S.Report/b.json")).unwrap(),
            "100"
        );
    }

    /// A program that waits for nobody saves a file of the project between the last look at it and its turn.
    #[test]
    fn a_file_changed_while_it_is_replaced_is_kept_and_the_others_put_back() {
        let dir = TempDir::new("env-meanwhile");
        for name in ["a", "b", "c"] {
            put(&dir, &format!("S.Report/{name}.json"), "old");
        }
        let mut ch = Changes::new();
        for name in ["a", "b"] {
            ch.write(dir.join(format!("S.Report/{name}.json")), b"new".to_vec());
        }
        ch.remove(dir.join("S.Report/c.json"));
        for theirs in ["b", "c"] {
            let mut ch2 = Changes::new();
            ch2.writes.clone_from(&ch.writes);
            ch2.removes.clone_from(&ch.removes);
            let commit = Commit::begin(&dir, &any).unwrap();
            let done = commit.finish(ch2, &[], &mut |_| {
                put(&dir, &format!("S.Report/{theirs}.json"), "theirs");
                Ok(())
            });
            assert!(matches!(done, Err(CommitError::Io(..))), "{theirs}: {done:?}");
            for name in ["a", "b", "c"] {
                let want = if name == theirs { "theirs" } else { "old" };
                let now = std::fs::read_to_string(dir.join(format!("S.Report/{name}.json"))).unwrap();
                assert_eq!(now, want, "{theirs}: {name}");
            }
            put(&dir, &format!("S.Report/{theirs}.json"), "old");
            assert!(!dir.join(STAGING).exists());
        }
    }

    #[test]
    fn a_refused_save_changes_nothing() {
        let dir = TempDir::new("env-refused");
        start(&dir);
        let old = read(&dir);
        let c = Commit::begin(&dir, &any).unwrap();
        let mut ch = Changes::new();
        ch.write(dir.join("S.SemanticModel/a.tmdl"), b"a2".to_vec());
        let mut seen = Vec::new();
        let r = c.finish(ch, &[], &mut |p| {
            seen = p.to_vec();
            Err("no".into())
        });
        assert!(matches!(r, Err(CommitError::Refused(w)) if w == "no"));
        assert_eq!(seen[0].content, Some((2, fnv(b"a2"))));
        assert_eq!(read(&dir), old);
    }

    fn commit_list(root: &Path, name: &str, ops: &[Op]) {
        let staging = root.join(STAGING);
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(staging.join(name), list_text(ops)).unwrap();
    }

    /// The list moves an item over one whose folder holds a link, or from a folder that is one.
    #[cfg(unix)]
    #[test]
    fn a_moved_item_never_goes_through_a_link() {
        let item = Op::Move {
            sum: 0,
            rel: "S.Report".to_string(),
        };
        for name in [COMMIT, UNDO] {
            let dir = TempDir::new("env-move-link");
            let (root, home) = (dir.join("root"), dir.join("home"));
            put(&root, "S.Report/a.json", "a");
            put(&home, "mine", "mine");
            std::os::unix::fs::symlink(&home, root.join("S.Report/x")).unwrap();
            put(&root.join(STAGING).join("new"), "S.Report/x/evil", "evil");
            commit_list(&root, name, std::slice::from_ref(&item));
            let _ = recover(&root, &any);
            assert_eq!(read(&home).keys().collect::<Vec<_>>(), ["mine"], "{name}");
        }
        let dir = TempDir::new("env-move-from-link");
        let (root, home) = (dir.join("root"), dir.join("home"));
        put(&home, "S.Report/mine", "mine");
        std::fs::create_dir_all(root.join(STAGING)).unwrap();
        std::os::unix::fs::symlink(&home, root.join(STAGING).join("new")).unwrap();
        commit_list(&root, COMMIT, &[item]);
        let _ = recover(&root, &any);
        assert!(home.join("S.Report/mine").is_file());
    }

    /// The undo could not end, and the user went on working with the files as they were.
    #[test]
    fn an_undo_leaves_what_was_changed_since() {
        for (changed, name) in [("theirs", "kept"), ("a2", "undone")] {
            let dir = TempDir::new("env-undo-changed");
            start(&dir);
            let staging = dir.join(STAGING);
            put(&staging, "old-0", "a1");
            put(&dir, "S.SemanticModel/a.tmdl", changed);
            let op = Op::Write {
                n: 0,
                old: true,
                sum: fnv(b"a2"),
                rel: "S.SemanticModel/a.tmdl".to_string(),
            };
            commit_list(&dir, UNDO, &[op]);
            let done = recover(&dir, &any).unwrap().unwrap();
            let now = std::fs::read(dir.join("S.SemanticModel/a.tmdl")).unwrap();
            if name == "kept" {
                assert_eq!(now, b"theirs");
                let Recovered::KeptAside(to) = done else {
                    panic!("{done:?}");
                };
                assert_eq!(std::fs::read(to.join("old-0")).unwrap(), b"a1");
            } else {
                assert_eq!((now.as_slice(), done), (b"a1".as_slice(), Recovered::Undone));
            }
        }
    }

    /// Something else took the place of what was still to come: the folder opens all the same.
    #[test]
    fn a_place_taken_since_does_not_stop_every_opening() {
        let moved = Op::Move {
            sum: 0,
            rel: "T.pbip".to_string(),
        };
        let written = Op::Write {
            n: 0,
            old: false,
            sum: fnv(b"new"),
            rel: "S.Report/pages/p2/page.json".to_string(),
        };
        for (op, staged, taken) in [
            (moved, "new/T.pbip", "T.pbip"),
            (written, "new-0", "S.Report/pages/p2"),
        ] {
            let dir = TempDir::new("env-taken");
            start(&dir);
            put(&dir.join(STAGING), staged, "new");
            put(&dir, taken, "theirs");
            commit_list(&dir, COMMIT, &[op]);
            let done = recover(&dir, &any);
            assert!(
                matches!(done, Ok(Some(Recovered::KeptAside(_)))),
                "{taken}: {done:?}"
            );
            assert_eq!(std::fs::read(dir.join(taken)).unwrap(), b"theirs");
        }
    }

    /// As on a disk where case or the form of accents does not count: the old name and the new one
    /// are one file.
    #[cfg(unix)]
    #[test]
    fn a_folder_renamed_by_case_keeps_the_files_that_do_not_change() {
        for (old, new) in [
            ("Page", "page"),
            ("stra\u{df}e", "STRASSE"),
            ("\u{e9}t\u{e9}", "e\u{301}te\u{301}"),
        ] {
            let dir = TempDir::new("env-case");
            let file = |folder: &str| dir.join(folder).join("visual.json");
            put(&dir, &format!("{old}/visual.json"), "v");
            // on a Mac the new name is there already: it is the old one's
            if !dir.join(new).exists() {
                std::os::unix::fs::symlink(dir.join(old), dir.join(new)).unwrap();
            }
            let mut ch = Changes::new();
            ch.write(file(new), b"v".to_vec());
            ch.remove(file(old));
            ch.apply_each().unwrap();
            assert_eq!(std::fs::read(file(old)).ok().as_deref(), Some(&b"v"[..]), "{old}");
        }
    }

    /// An undo takes a new item away only when it is the one the save made: not one the user worked
    /// on since, nor another project's that a list names.
    #[test]
    fn an_undo_never_takes_an_item_it_did_not_make() {
        for changed in [false, true] {
            let dir = TempDir::new("env-undo-item");
            put(&dir, "T.Report/x/y.json", "y");
            let sum = tree_sum(&dir.join("T.Report"), "T.Report", 0).unwrap();
            if changed {
                put(&dir, "T.Report/x/y.json", "worked on");
            }
            let op = Op::Move {
                sum,
                rel: "T.Report".to_string(),
            };
            commit_list(&dir, UNDO, &[op]);
            let done = recover(&dir, &any).unwrap();
            assert_eq!(matches!(done, Some(Recovered::KeptAside(_))), changed);
            assert_eq!(dir.join("T.Report/x/y.json").is_file(), changed);
        }
    }

    /// A folder moved file by file is finished from its half.
    #[test]
    fn an_item_moved_in_part_is_finished() {
        let dir = TempDir::new("env-half");
        let new = dir.join(STAGING).join("new");
        put(&new, "T.Report/a.json", "a");
        put(&new, "T.Report/x/y.json", "y");
        let sum = tree_sum(&new.join("T.Report"), "T.Report", 0).unwrap();
        put(&dir, "T.Report/a.json", "a");
        std::fs::remove_file(new.join("T.Report/a.json")).unwrap();
        let op = Op::Move {
            sum,
            rel: "T.Report".to_string(),
        };
        commit_list(&dir, COMMIT, &[op]);
        assert_eq!(recover(&dir, &any).unwrap(), Some(Recovered::Finished));
        assert_eq!(read(&dir).len(), 2);
    }

    /// A synchronised folder brings the list to another machine before the files it speaks of: the
    /// save is not taken for a finished one, and what came is kept.
    #[test]
    fn a_list_without_its_files_is_not_a_finished_save() {
        let rel = "S.SemanticModel/a.tmdl".to_string();
        let write = |old: bool, rel: &str| Op::Write {
            n: 0,
            old,
            sum: fnv(b"a2"),
            rel: rel.to_string(),
        };
        let item = |rel: &str| Op::Move {
            sum: 7,
            rel: rel.to_string(),
        };
        let removed = Op::Remove {
            n: 0,
            rel: "S.SemanticModel/gone.tmdl".to_string(),
        };
        // the list, its change, the file as it is here, and what of the staged files came
        for (list, op, here, came) in [
            (COMMIT, write(true, &rel), "a1", Some(("old-0", "a1"))),
            (COMMIT, write(true, &rel), "a1", None),
            (COMMIT, write(false, "S.Report/new.json"), "a1", None),
            (COMMIT, item("T.Report"), "a1", None),
            (
                COMMIT,
                item("T.Report"),
                "a1",
                Some(("new/T.Report/half.json", "h")),
            ),
            (UNDO, write(true, &rel), "a2", None),
            (UNDO, removed, "a1", None),
        ] {
            let dir = TempDir::new("env-synced");
            start(&dir);
            put(&dir, &rel, here);
            commit_list(&dir, list, std::slice::from_ref(&op));
            if let Some((name, text)) = came {
                put(&dir.join(STAGING), name, text);
            }
            let done = recover(&dir, &any).unwrap();
            assert!(
                matches!(done, Some(Recovered::KeptAside(_))),
                "{list} {op:?}: {done:?}"
            );
            assert_eq!(std::fs::read(dir.join(&rel)).unwrap(), here.as_bytes());
        }
    }
}
