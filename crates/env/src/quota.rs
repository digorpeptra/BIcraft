//! The disk a workspace may take: how much its folders hold, and whether a file about to be written
//! still fits. The writers of [`crate::files`] and [`crate::changes`] ask before they put anything
//! in place, on the thread a server runs a command on ([`enter`]); uploads reserve their room
//! ([`Quota::reserve`]).
//!
//! The file a session has open can always be saved: past the quota when the rest of the workspace
//! is within it, and whatever the rest takes when the save adds nothing. So what a workspace holds
//! is bounded by its quota and one open file.
//!
//! Role: cap session (server)

use std::cell::RefCell;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// What a file takes at least: its place on the disk, and what counting it costs.
pub const BLOCK: u64 = 4096;
/// Entries counted at most: a workspace of more is full.
const MAX_ENTRIES: usize = 200_000;
/// The percentage of the quota from which callers are told.
const NEAR_PERCENT: u64 = 80;
/// How old a count may be where the exact one does not matter.
const RECENT: Duration = Duration::from_secs(5);

/// What a file of `len` bytes counts for.
pub fn size(len: u64) -> u64 {
    len.max(1).checked_next_multiple_of(BLOCK).unwrap_or(u64::MAX)
}

/// How full a workspace is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Usage {
    pub used: u64,
    pub quota: u64,
}

impl Usage {
    /// What to tell from 80 % of the quota on.
    pub fn warning(&self) -> Option<String> {
        if self.used >= self.quota {
            Some(format!(
                "this workspace's storage is full ({}): only the open file can still be saved; delete files \
                 it no longer needs",
                self.text()
            ))
        } else if self.used / NEAR_PERCENT >= self.quota / 100 {
            Some(format!(
                "this workspace's storage is nearly full ({})",
                self.text()
            ))
        } else {
            None
        }
    }

    fn text(&self) -> String {
        if self.used == u64::MAX {
            return format!("more than {MAX_ENTRIES} files and folders");
        }
        format!("{} of {}", size_text(self.used), size_text(self.quota))
    }
}

/// `12.3 MB`, in powers of 1024.
pub(crate) fn size_text(bytes: u64) -> String {
    let (unit, name) = [(1u64 << 30, "GB"), (1 << 20, "MB")]
        .into_iter()
        .find(|(u, _)| bytes >= *u)
        .unwrap_or((1 << 10, "KB"));
    let tenths = u128::from(bytes) * 10 / u128::from(unit);
    match tenths % 10 {
        0 => format!("{} {name}", tenths / 10),
        t => format!("{}.{t} {name}", tenths / 10),
    }
}

/// What does not fit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Full {
    pub usage: Usage,
    pub needed: u64,
}

impl std::fmt::Display for Full {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "this workspace's storage is full: it holds {}, and this needs {} more; delete files it no longer \
             needs, or ask who runs the server for more (bicraft-cli serve --workspace-quota)",
            self.usage.text(),
            size_text(self.needed)
        )
    }
}

impl std::error::Error for Full {}

impl From<Full> for io::Error {
    fn from(e: Full) -> io::Error {
        io::Error::new(io::ErrorKind::QuotaExceeded, e)
    }
}

/// Whether `e` says that a workspace's quota is reached (not that the disk's own is).
pub fn is_full(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|e| e.is::<Full>())
}

/// The quota of one workspace.
#[derive(Debug)]
pub struct Quota {
    folders: Vec<PathBuf>,
    /// A folder whose content is counted by reservations.
    uploads: Option<PathBuf>,
    limit: u64,
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    reserved: u64,
    /// Files being replaced by an upload, whose size it was given.
    replacing: Vec<PathBuf>,
    counted: Option<(Instant, u64)>,
}

impl PartialEq for Quota {
    fn eq(&self, other: &Self) -> bool {
        self.folders == other.folders && self.limit == other.limit
    }
}

impl Eq for Quota {}

/// The bytes `folders` hold, and those of them under `own`; nothing under `skip` counts, both given
/// by their real names ([`forms`]). Links count for themselves.
fn count(folders: &[PathBuf], skip: &[&Path], own: &[PathBuf]) -> (u64, u64) {
    let (mut all, mut mine, mut entries) = (0u64, 0u64, 0usize);
    // by their real names, one form `skip` and `own` have too
    let mut stack: Vec<(PathBuf, bool)> = folders
        .iter()
        .map(|f| (real(f).unwrap_or_else(|| f.clone()), false))
        .collect();
    while let Some((dir, owned)) = stack.pop() {
        let Ok(list) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in list.flatten() {
            entries = entries.saturating_add(1);
            if entries > MAX_ENTRIES {
                return (u64::MAX, mine);
            }
            let path = e.path();
            // (what is there for the time of a save is no more the workspace's than its staged files)
            if skip.contains(&path.as_path()) || e.file_name() == crate::changes::HELD {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            let owned = owned || own.contains(&path);
            let bytes = if m.is_file() { size(m.len()) } else { BLOCK };
            all = all.saturating_add(bytes);
            if owned {
                mine = mine.saturating_add(bytes);
            }
            if m.is_dir() {
                stack.push((path, owned));
            }
        }
    }
    (all, mine)
}

/// `p`, the links of what exists of it resolved (on Windows, its long form too).
fn real(p: &Path) -> Option<PathBuf> {
    p.ancestors().find_map(|a| {
        let rest = p.strip_prefix(a).ok()?;
        Some(std::fs::canonicalize(a).ok()?.join(rest))
    })
}

/// `p` as it is written, itself resolved ([`real`]), and in its folder resolved: it may be a link.
fn forms(p: &Path) -> Vec<PathBuf> {
    let placed = p.parent().and_then(real).zip(p.file_name());
    let placed = placed.map(|(dir, name)| dir.join(name));
    [Some(p.to_path_buf()), real(p), placed]
        .into_iter()
        .flatten()
        .collect()
}

impl Quota {
    /// `limit` bytes for what `folders` hold together; what is in `uploads` counts by its
    /// reservations only.
    pub fn new(folders: Vec<PathBuf>, uploads: Option<PathBuf>, limit: u64) -> Quota {
        Quota {
            folders,
            uploads,
            limit,
            state: Mutex::default(),
        }
    }

    pub fn limit(&self) -> u64 {
        self.limit
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn usage(&self, used: u64) -> Usage {
        Usage {
            used,
            quota: self.limit,
        }
    }

    fn count(&self, skip: Option<&Path>, own: &[PathBuf]) -> (u64, u64) {
        let skip: Vec<PathBuf> = skip
            .into_iter()
            .chain(self.uploads.as_deref())
            .flat_map(forms)
            .collect();
        let skip: Vec<&Path> = skip.iter().map(PathBuf::as_path).collect();
        count(&self.folders, &skip, own)
    }

    /// What the workspace holds, counted a few seconds ago at most.
    pub fn used(&self) -> Usage {
        let mut s = self.lock();
        let used = match s.counted {
            Some((at, used)) if at.elapsed() < RECENT => used,
            _ => {
                let used = self.count(None, &[]).0;
                s.counted = Some((Instant::now(), used));
                used
            }
        };
        self.usage(used.saturating_add(s.reserved))
    }

    /// Counts again at the next [`Quota::used`]: something was removed or put in place.
    pub fn changed(&self) {
        self.lock().counted = None;
    }

    /// Room for an upload of `bytes`, held until the reservation is dropped. `replaces`: the file
    /// it takes the place of, whose size is given to one upload at a time.
    pub fn reserve(self: &Arc<Self>, bytes: u64, replaces: Option<&Path>) -> Result<Reserved, Full> {
        let mut s = self.lock();
        let held = self.count(None, &[]).0;
        let target = replaces.filter(|t| !s.replacing.iter().any(|r| r == t));
        let given = target
            .and_then(|t| t.symlink_metadata().ok())
            .filter(std::fs::Metadata::is_file)
            .map_or(0, |m| size(m.len()));
        let bytes = size(bytes);
        let held = held.saturating_sub(given);
        // a smaller file in the place of a larger one leaves room, however full the workspace is
        if bytes > given {
            self.fits(held.saturating_add(s.reserved), bytes)?;
        }
        s.reserved = s.reserved.saturating_add(bytes);
        s.replacing.extend(target.map(Path::to_path_buf));
        Ok(Reserved {
            quota: Arc::clone(self),
            bytes,
            replaces: target.map(Path::to_path_buf),
            held,
        })
    }

    fn fits(&self, used: u64, more: u64) -> Result<(), Full> {
        if more > 0 && used.saturating_add(more) > self.limit {
            return Err(Full {
                usage: self.usage(used),
                needed: more,
            });
        }
        Ok(())
    }

    /// Whether `path` is in one of the folders, its links resolved.
    fn holds(&self, path: &Path) -> bool {
        let at = real(path);
        self.folders
            .iter()
            .any(|f| path.starts_with(f) || at.as_ref().zip(real(f)).is_some_and(|(p, f)| p.starts_with(f)))
    }
}

/// Room held for an upload ([`Quota::reserve`]).
#[derive(Debug)]
pub struct Reserved {
    quota: Arc<Quota>,
    bytes: u64,
    replaces: Option<PathBuf>,
    /// What was on the disk when the room was taken.
    held: u64,
}

impl Reserved {
    /// `bytes` more, for what an archive turns out to hold.
    pub fn grow(&mut self, bytes: u64) -> Result<(), Full> {
        let mut s = self.quota.lock();
        self.quota.fits(self.held.saturating_add(s.reserved), bytes)?;
        s.reserved = s.reserved.saturating_add(bytes);
        self.bytes = self.bytes.saturating_add(bytes);
        Ok(())
    }
}

impl Drop for Reserved {
    fn drop(&mut self) {
        let mut s = self.quota.lock();
        s.reserved = s.reserved.saturating_sub(self.bytes);
        s.replacing.retain(|p| Some(p) != self.replaces.as_ref());
        s.counted = None;
    }
}

// ---------------------------------------------------------------------------------------------
// The writers

#[derive(Debug, Clone)]
struct Scope {
    quota: Arc<Quota>,
    /// The open file: what a save of it replaces.
    own: Vec<PathBuf>,
    /// What the workspace held after the last write.
    after: Option<Usage>,
}

thread_local! {
    static SCOPE: RefCell<Option<Scope>> = const { RefCell::new(None) };
}

/// Puts back the quota it replaced when dropped.
#[derive(Debug)]
pub struct Guard(Option<Scope>);

impl Drop for Guard {
    fn drop(&mut self) {
        let mut last = self.0.take();
        SCOPE.with(|s| {
            let mut s = s.borrow_mut();
            // what a command run by another one wrote, the other wrote
            if let (Some(outer), Some(inner)) = (last.as_mut(), s.as_ref()) {
                outer.after = inner.after.or(outer.after);
            }
            *s = last;
        });
    }
}

/// The files this thread writes count against `quota` for the guard's lifetime; `own` are the
/// files and folders of the open file.
pub fn enter(quota: Option<Arc<Quota>>, own: Vec<PathBuf>) -> Guard {
    let scope = quota.map(|quota| Scope {
        quota,
        own,
        after: None,
    });
    Guard(SCOPE.with(|s| s.replace(scope)))
}

/// What the workspace holds after the last file this thread wrote under its quota, once.
pub fn take_written() -> Option<Usage> {
    SCOPE.with(|s| s.borrow_mut().as_mut().and_then(|s| s.after.take()))
}

/// Leave to put files in place. Until it is dropped, their room is held against the workspace's
/// other writers, and this thread's writes are not judged again.
#[derive(Debug)]
pub(crate) struct Permit(Option<(Scope, u64)>);

impl Drop for Permit {
    fn drop(&mut self) {
        if let Some((scope, held)) = self.0.take() {
            {
                let mut s = scope.quota.lock();
                s.reserved = s.reserved.saturating_sub(held);
                s.counted = None;
            }
            SCOPE.with(|s| *s.borrow_mut() = Some(scope));
        }
    }
}

/// Whether `new` bytes may be put at `targets` where `gone` bytes were. `skip`: where they are
/// staged, which does not count.
pub(crate) fn permit(targets: &[&Path], new: u64, gone: u64, skip: &Path) -> io::Result<Permit> {
    let Some(mut scope) = SCOPE.with(|s| s.borrow_mut().take()) else {
        return Ok(Permit(None));
    };
    let judged = judge(&scope, targets, new, gone, skip);
    let mut held = 0;
    if let Ok(Some((after, more))) = &judged {
        scope.after = Some(*after);
        held = *more;
    }
    // from here on the scope is put back by the permit, the error's too
    let permit = Permit(Some((scope, held)));
    judged.map(|_| permit)
}

/// What the workspace will hold and what is added to it, or why it may not be.
fn judge(
    scope: &Scope,
    targets: &[&Path],
    new: u64,
    gone: u64,
    skip: &Path,
) -> io::Result<Option<(Usage, u64)>> {
    let quota = &scope.quota;
    if !targets.iter().any(|t| quota.holds(t)) {
        return Ok(None);
    }
    let mut state = quota.lock();
    // the open file's name may not be written as the folder's: all its forms are looked for
    let names: Vec<PathBuf> = scope.own.iter().flat_map(|p| forms(p)).collect();
    let (all, own) = quota.count(Some(skip), &names);
    let used = all.saturating_add(state.reserved);
    let more = new.saturating_sub(gone);
    let saves = targets.iter().any(|t| scope.own.iter().any(|o| t.starts_with(o)));
    if !saves || used.saturating_sub(own) > quota.limit {
        quota.fits(used, more)?;
    }
    state.reserved = state.reserved.saturating_add(more);
    let after = quota.usage(used.saturating_add(new).saturating_sub(gone));
    Ok(Some((after, more)))
}

/// Whether a few bytes may be added to the file at `path`, by a recent count.
pub fn room_for_a_line(path: &Path) -> io::Result<()> {
    let Some(quota) = SCOPE.with(|s| s.borrow().as_ref().map(|s| Arc::clone(&s.quota))) else {
        return Ok(());
    };
    let usage = quota.used();
    if usage.used >= usage.quota && quota.holds(path) {
        return Err(Full { usage, needed: BLOCK }.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changes::{Changes, Commit};
    use crate::files::replace;
    use crate::tempdir::TempDir;

    fn quota(dir: &Path, blocks: u64) -> Arc<Quota> {
        let uploads = dir.join(".uploads");
        Arc::new(Quota::new(vec![dir.to_path_buf()], Some(uploads), blocks * BLOCK))
    }

    fn blocks(n: u64) -> Vec<u8> {
        vec![b'x'; usize::try_from(n * BLOCK).unwrap()]
    }

    #[test]
    fn what_does_not_fit_is_refused_whole() {
        let dir = TempDir::new("quota-files");
        let q = quota(&dir, 4);
        let _in = enter(Some(q), Vec::new());
        replace(&dir.join("a"), &blocks(3)).unwrap();
        let e = replace(&dir.join("b"), &blocks(2)).unwrap_err();
        assert!(is_full(&e), "{e}");
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
        assert_eq!(left.len(), 1, "{left:?}");
        // another place is not the workspace's
        let other = TempDir::new("quota-other");
        replace(&other.join("b"), &blocks(9)).unwrap();
        // a replacement takes the room of what it replaces, a smaller one any room
        replace(&dir.join("a"), &blocks(4)).unwrap();
        assert!(replace(&dir.join("a"), &blocks(5)).is_err());
        replace(&dir.join("a"), &blocks(1)).unwrap();
        // files of nothing are not nothing
        for i in 0..3 {
            replace(&dir.join(format!("empty-{i}")), b"").unwrap();
        }
        assert!(replace(&dir.join("empty"), b"").is_err());
        assert!(crate::files::create_dirs(&dir.join("d/e")).is_err());
        assert!(!dir.join("d").exists());
    }

    #[test]
    fn a_folder_changes_whole_or_not_at_all() {
        let dir = TempDir::new("quota-changes");
        let _in = enter(Some(quota(&dir, 4)), Vec::new());
        let files = |n: u64| {
            let mut c = Changes::new();
            for i in 0..n {
                c.write(dir.join(format!("f{i}")), blocks(1));
            }
            c
        };
        let commit = |c| {
            Commit::begin(&dir, &|_| true)
                .unwrap()
                .finish(c, &[], &mut |_| Ok(()))
        };
        assert!(commit(files(5)).is_err());
        assert!(files(5).apply_each().is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        commit(files(4)).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 4);
    }

    #[test]
    fn the_open_file_is_saved_past_the_quota_and_only_it() {
        let dir = TempDir::new("quota-own");
        let q = quota(&dir, 4);
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::write(&a, blocks(1)).unwrap();
        std::fs::write(&b, blocks(3)).unwrap();
        {
            let _in = enter(Some(Arc::clone(&q)), vec![a.clone()]);
            replace(&a, &blocks(9)).unwrap();
            replace(&a, &blocks(10)).unwrap();
            assert!(replace(&dir.join("c"), b"").is_err());
            assert!(take_written().is_some_and(|u| u.warning().is_some()));
        }
        // the next file does not grow on top of it; what adds nothing is saved
        let _in = enter(Some(q), vec![b.clone()]);
        assert!(replace(&b, &blocks(4)).is_err());
        replace(&b, &blocks(3)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn the_open_file_is_known_by_another_name_of_its_folder() {
        // the workspace too may be given by a link, as a Mac's `/var` is one to `/private/var`
        for given in ["folder", "workspace"] {
            let dir = TempDir::new("quota-names");
            let (folder, link) = (dir.join("folder"), dir.join("link"));
            std::fs::create_dir(&folder).unwrap();
            for name in ["link", "workspace"] {
                std::os::unix::fs::symlink(&folder, dir.join(name)).unwrap();
            }
            let _in = enter(Some(quota(&dir.join(given), 4)), vec![link.join("a")]);
            replace(&folder.join("b"), &blocks(3)).unwrap();
            // past the quota, then again while it is past it, and larger
            for n in [2, 3] {
                replace(&link.join("a"), &blocks(n)).unwrap();
            }
            assert!(replace(&folder.join("b"), &blocks(4)).is_err());
        }
    }

    #[test]
    fn uploads_hold_their_room() {
        let dir = TempDir::new("quota-uploads");
        let q = quota(&dir, 4);
        std::fs::write(dir.join("a"), blocks(3)).unwrap();
        // the size of the file it replaces is given to one upload, not to each
        let first = q.reserve(3 * BLOCK, Some(&dir.join("a"))).unwrap();
        assert!(q.reserve(3 * BLOCK, Some(&dir.join("a"))).is_err());
        assert!(q.reserve(2 * BLOCK, None).is_err());
        drop(first);
        std::fs::write(dir.join("a"), blocks(9)).unwrap();
        assert!(q.reserve(8 * BLOCK, Some(&dir.join("a"))).is_ok());
        assert!(q.reserve(0, None).is_err());
        std::fs::write(dir.join("a"), blocks(3)).unwrap();
        let mut one = q.reserve(0, None).unwrap();
        assert!(one.grow(BLOCK).is_err());
        assert!(q.reserve(0, None).is_err());
        drop(one);
        assert!(q.reserve(0, None).is_ok());
    }

    #[test]
    fn nothing_is_put_in_place_once_the_time_is_over() {
        let dir = TempDir::new("deadline-files");
        let f = dir.join("a");
        replace(&f, b"old").unwrap();
        let _over = crate::deadline::set(Some(Instant::now()));
        assert_eq!(replace(&f, b"new").unwrap_err().kind(), io::ErrorKind::TimedOut);
        let mut c = Changes::new();
        c.write(f.clone(), b"new".to_vec());
        assert!(
            Commit::begin(&dir, &|_| true)
                .unwrap()
                .finish(c, &[], &mut |_| Ok(()))
                .is_err()
        );
        assert_eq!(std::fs::read(&f).unwrap(), b"old");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }
}
