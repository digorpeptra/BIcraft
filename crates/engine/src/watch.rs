//! Watching an opened file or project for changes made by other tools (`bicraft-cli view`, the
//! desktop app's live reload): which paths to watch, a fingerprint of their files, and whether a
//! snapshot still waits for data. Polling with `std::fs` only (no notification API), so it
//! behaves the same on Windows, Linux and network shares.

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crate::{Session, Source};

/// How often front ends check the files.
pub const POLL: Duration = Duration::from_millis(150);
/// How long the files must stay unchanged before they are re-read (editors and Desktop write
/// projects file by file).
pub const SETTLE: Duration = Duration::from_millis(300);
/// The same for a project that is still being written: its files were seen in several states, or others came
/// just before. A slow checkout or a cloud client leaves pauses between two files.
const SLOW_SETTLE: Duration = Duration::from_millis(1500);
/// How long after a change was taken in the next one is the rest of it.
const SAME_WRITE: Duration = Duration::from_secs(5);
/// The same while Git writes the folder (`index.lock`); a lock left by a Git that was stopped only delays.
const GIT_SETTLE: Duration = Duration::from_secs(10);
/// How often they are checked once nothing was asked of the session nor changed for [`QUIET`], and
/// at the least however long a check takes.
pub const QUIET_POLL: Duration = Duration::from_secs(1);
const QUIET: Duration = Duration::from_secs(60);
/// A check is followed by a wait this many times as long as it took: a project of thousands of
/// files, or one on a slow share, does not keep a processor busy.
const REST: u32 = 50;
/// Most files fingerprinted in a folder, and how deep it looks.
const MAX_WATCHED_FILES: usize = 20_000;
const MAX_WATCH_DEPTH: usize = 16;
/// Extensions of the files that make up a model or a report.
const WATCHED_EXTENSIONS: &[&str] = &["tmdl", "bim", "json", "pbir", "pbism", "pbip", "pbix", "pbit"];
/// Folders never descended into: Desktop's local cache and VCS metadata.
const SKIPPED_DIRS: &[&str] = &[".pbi", ".git", "node_modules"];
/// Folders of a report whose files are its own, whatever their extension (images, themes, visuals).
const RESOURCE_DIRS: &[&str] = &["StaticResources", "CustomVisuals"];

/// What to watch for `path`: the project's item folders once it is open, otherwise the path
/// itself (plus `<stem>.SemanticModel` / `<stem>.Report` next to a `.pbip` file).
pub fn watch_roots(path: &Path, session: &Session) -> Vec<PathBuf> {
    let mut roots = vec![path.to_path_buf()];
    // the rows, which a refresh by another program changes (`.pbi` is not looked into otherwise)
    if let Some(Source::Project { project, .. }) = &session.source {
        roots.extend(crate::disk::row_files(project));
    }
    if path.is_dir() {
        return roots;
    }
    if let Some(Source::Project { project, .. }) = &session.source {
        roots.extend(project.semantic_model.iter().cloned());
        roots.extend(project.report.iter().cloned());
    } else if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("pbip"))
        && let (Some(parent), Some(stem)) = (path.parent(), path.file_stem().and_then(|s| s.to_str()))
    {
        roots.push(parent.join(format!("{stem}.SemanticModel")));
        roots.push(parent.join(format!("{stem}.Report")));
    }
    roots
}

/// A hash of the paths, sizes and modification times of the watched files.
pub fn fingerprint(roots: &[PathBuf]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let mut files = Vec::new();
    for root in roots {
        collect(root, 0, &mut files);
    }
    files.sort();
    files.hash(&mut hasher);
    hasher.finish()
}

fn collect(path: &Path, depth: usize, out: &mut Vec<(PathBuf, u64, u128)>) {
    if out.len() >= MAX_WATCHED_FILES {
        return;
    }
    let Ok(meta) = std::fs::metadata(path) else {
        // Missing (e.g. deleted mid-save) counts as a state of its own.
        out.push((path.to_path_buf(), u64::MAX, 0));
        return;
    };
    if meta.is_dir() {
        if depth >= MAX_WATCH_DEPTH {
            return;
        }
        let Ok(entries) = std::fs::read_dir(path) else {
            return;
        };
        for entry in entries.flatten() {
            let child = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
            if is_dir {
                if !SKIPPED_DIRS.iter().any(|s| name.eq_ignore_ascii_case(s)) {
                    collect(&child, depth + 1, out);
                }
            } else if watched(&child) || (in_resources(path) && !name.starts_with('.')) {
                collect(&child, depth + 1, out);
            }
            if out.len() >= MAX_WATCHED_FILES {
                return;
            }
        }
    } else {
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        out.push((path.to_path_buf(), meta.len(), modified));
    }
}

/// Whether `dir` is a folder of a report's resources, or one inside it.
fn in_resources(dir: &Path) -> bool {
    dir.iter()
        .rev()
        .take(MAX_WATCH_DEPTH)
        .any(|n| RESOURCE_DIRS.iter().any(|r| n.eq_ignore_ascii_case(r)))
}

/// Model and report files, plus `.platform` item files.
fn watched(path: &Path) -> bool {
    path.file_name().and_then(|n| n.to_str()) == Some(".platform")
        || path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| WATCHED_EXTENSIONS.iter().any(|w| e.eq_ignore_ascii_case(w)))
}

/// Whether a snapshot left something to a later one: a visual has no `data` yet for its fields, or
/// no value for a text bound to a measure (left over by the snapshot's time budget, or on a page
/// not shown), or the model and the report are not checked yet. Front ends take another snapshot
/// until nothing is left.
pub fn data_pending(snap: &serde_json::Value) -> bool {
    let pages = snap.pointer("/report/pages").and_then(|p| p.as_array());
    pages.into_iter().flatten().any(|p| waiting(p) > 0) || unchecked(snap)
}

/// Whether the snapshot leaves the validations to a later one (`SnapshotLimits::validate`).
pub fn unchecked(snap: &serde_json::Value) -> bool {
    let pending = snap.pointer("/validation/pending");
    pending.and_then(serde_json::Value::as_bool) == Some(true)
}

/// Whether a visual of the snapshot lacks values for want of memory or time: others let go of theirs, and what was
/// prepared stays, so the snapshot is not one to keep.
pub fn short_for_now(snap: &serde_json::Value) -> bool {
    let pages = snap.pointer("/report/pages").and_then(|p| p.as_array());
    let visuals = pages
        .into_iter()
        .flatten()
        .filter_map(|p| p.get("visuals")?.as_array());
    visuals.flatten().any(|v| {
        v.get("data")
            .is_some_and(|d| crate::preview::short_for_now(d).is_some())
    })
}

/// The visuals still without their data, on the page shown and in all the pages.
pub fn visuals_waiting(snap: &serde_json::Value) -> (usize, usize) {
    let shown = snap.pointer("/report/active_page");
    let pages = snap.pointer("/report/pages").and_then(|p| p.as_array());
    let pages = pages.map(Vec::as_slice).unwrap_or_default();
    let all = pages.iter().map(waiting).fold(0, usize::saturating_add);
    let page = pages.iter().find(|p| p.get("name") == shown).or(pages.first());
    (page.map_or(0, waiting), all)
}

/// The visuals of `page` with bound fields and no `data`, or bound values not computed.
fn waiting(page: &serde_json::Value) -> usize {
    let visuals = page.get("visuals").and_then(|v| v.as_array());
    let waits = |v: &&serde_json::Value| {
        let bound = v
            .get("fields")
            .and_then(|f| f.as_array())
            .is_some_and(|f| !f.is_empty());
        (bound && v.get("data").is_none_or(serde_json::Value::is_null))
            || v.get("bound_pending").is_some()
            // (what an earlier session kept stands in for them)
            || v.pointer("/data/kept").is_some()
            || v.get("bound_kept").is_some()
    };
    visuals.into_iter().flatten().filter(waits).count()
}

/// The lock Git holds while it changes the files around `path`: `.git/index.lock` of the closest repository, or of
/// the worktree a `.git` file names.
fn git_lock(path: &Path) -> Option<PathBuf> {
    let path = std::path::absolute(path).ok()?;
    let git = path
        .ancestors()
        .map(|dir| dir.join(".git"))
        .find(|git| git.exists())?;
    if git.is_dir() {
        return Some(git.join("index.lock"));
    }
    const MOST: u64 = 4096;
    let small = std::fs::metadata(&git).is_ok_and(|m| m.len() <= MOST);
    let text = small.then(|| std::fs::read_to_string(&git).ok()).flatten()?;
    let dir = text.strip_prefix("gitdir:")?.trim();
    Some(git.parent()?.join(dir).join("index.lock"))
}

/// A change not taken in yet.
#[derive(Debug)]
struct Pending {
    /// The files as last seen.
    seen: u64,
    since: Instant,
    /// Whether they were seen in another state since the change began.
    moving: bool,
}

/// Waits for the watched files to change and settle: call [`Watcher::poll`] every
/// [`Watcher::wait`];
/// it answers `true` once a change has stayed the same for [`SETTLE`], longer for a project that is written
/// slowly or by Git. What it compares with is the
/// state of the files before they were read, so a change made while they are read is one too.
#[derive(Debug)]
pub struct Watcher {
    roots: Vec<PathBuf>,
    loaded: u64,
    pending: Option<Pending>,
    /// Several files make what is watched.
    project: bool,
    /// See [`git_lock`].
    git: Option<PathBuf>,
    /// When a change was last taken in.
    taken: Option<Instant>,
    /// When the session was last used or its files changed ([`Watcher::used`]).
    used: Instant,
    /// How long the last check took.
    took: Duration,
}

impl Watcher {
    /// Watches `path` as `session` has it open; before the first read, `session` is an empty one and
    /// [`Watcher::reloaded`] follows the read.
    pub fn new(path: &Path, session: &Session) -> Watcher {
        let roots = watch_roots(path, session);
        let loaded = fingerprint(&roots);
        Watcher {
            project: roots.len() > 1 || path.is_dir(),
            git: git_lock(path),
            roots,
            loaded,
            pending: None,
            taken: None,
            used: Instant::now(),
            took: Duration::ZERO,
        }
    }

    /// How long to wait before the next [`Watcher::poll`]: [`POLL`] while the session is used,
    /// up to [`QUIET_POLL`] while nobody touches it, so that a window left open for days leaves
    /// the processor alone.
    pub fn wait(&self) -> Duration {
        if self.pending.is_some() {
            return POLL;
        }
        if self.used.elapsed() >= QUIET {
            return QUIET_POLL;
        }
        self.took.saturating_mul(REST).clamp(POLL, QUIET_POLL)
    }

    /// Something was asked of the session.
    pub fn used(&mut self) {
        self.used = Instant::now();
    }

    /// `true` when the files changed and settled since the last load: the caller re-reads them,
    /// then calls [`Watcher::reloaded`].
    pub fn poll(&mut self) -> bool {
        let start = Instant::now();
        let now = fingerprint(&self.roots);
        self.took = start.elapsed();
        if now == self.loaded {
            self.pending = None;
            return false;
        }
        self.used = start;
        match &self.pending {
            Some(p) if p.seen == now => {
                let settled = p.since.elapsed() >= self.settle(p.moving);
                if settled {
                    self.loaded = now;
                    self.pending = None;
                    self.taken = Some(Instant::now());
                }
                settled
            }
            other => {
                self.pending = Some(Pending {
                    seen: now,
                    since: Instant::now(),
                    moving: other.is_some(),
                });
                false
            }
        }
    }

    /// How long the files are to stay as they are before they are read. `moving`: they were seen in several states.
    fn settle(&self, moving: bool) -> Duration {
        if !self.project {
            return SETTLE;
        }
        if self.git.as_deref().is_some_and(Path::exists) {
            return GIT_SETTLE;
        }
        let goes_on = self.taken.is_some_and(|t| t.elapsed() < SAME_WRITE);
        if moving || goes_on { SLOW_SETTLE } else { SETTLE }
    }

    /// Before a read [`Watcher::poll`] did not ask for: the files as they are now are those read.
    pub fn reading(&mut self) {
        self.loaded = fingerprint(&self.roots);
        self.pending = None;
    }

    /// After a read: watch what `session` has open now.
    pub fn reloaded(&mut self, path: &Path, session: &Session) {
        if watch_roots(path, session) != self.roots {
            let taken = self.taken;
            *self = Watcher::new(path, session);
            self.taken = taken;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp(name: &str) -> crate::tempdir::TempDir {
        crate::tempdir::TempDir::new(&format!("watch-{name}"))
    }

    #[test]
    fn fingerprint_follows_model_and_report_files_only() {
        let d = temp("fingerprint");
        std::fs::create_dir_all(d.join("M.SemanticModel/definition")).unwrap();
        std::fs::create_dir_all(d.join("M.SemanticModel/.pbi")).unwrap();
        std::fs::write(d.join("M.SemanticModel/definition/model.tmdl"), "model Model\n").unwrap();
        let roots = vec![d.to_path_buf()];
        let a = fingerprint(&roots);
        assert_eq!(a, fingerprint(&roots));
        // Ignored: Desktop's cache and unrelated files.
        std::fs::write(d.join("M.SemanticModel/.pbi/cache.abf"), "x").unwrap();
        std::fs::write(d.join("notes.txt"), "x").unwrap();
        assert_eq!(a, fingerprint(&roots));
        // Followed: a new table file, then a changed size.
        std::fs::write(d.join("M.SemanticModel/definition/t.tmdl"), "table T\n").unwrap();
        let b = fingerprint(&roots);
        assert_ne!(a, b);
        std::fs::write(d.join("M.SemanticModel/definition/t.tmdl"), "table Tx\n").unwrap();
        let c = fingerprint(&roots);
        assert_ne!(b, c);
        // and an image of the report, which has no extension of a report's file
        let images = d.join("M.Report/StaticResources/RegisteredResources");
        std::fs::create_dir_all(&images).unwrap();
        std::fs::write(images.join("logo.png"), "x").unwrap();
        assert_ne!(c, fingerprint(&roots));
    }

    #[test]
    fn pbip_files_watch_their_item_folders() {
        let roots = watch_roots(Path::new("x/Sales.pbip"), &Session::new());
        assert_eq!(
            roots,
            vec![
                PathBuf::from("x/Sales.pbip"),
                PathBuf::from("x").join("Sales.SemanticModel"),
                PathBuf::from("x").join("Sales.Report"),
            ]
        );
    }

    #[test]
    fn a_change_is_reported_once_it_settles() {
        let d = temp("settle");
        let f = d.join("m.bim");
        std::fs::write(&f, "{}").unwrap();
        let s = Session::new();
        let mut w = Watcher::new(&f, &s);
        assert!(!w.poll());
        std::fs::write(&f, "{  }").unwrap();
        assert!(!w.poll(), "the first sight of a change waits for it to settle");
        waited(&mut w, SETTLE);
        assert!(w.poll());
        w.reloaded(&f, &s);
        assert!(!w.poll());
    }

    /// As if the files had stayed as they are for `long` more.
    fn waited(w: &mut Watcher, long: Duration) {
        if let Some(p) = &mut w.pending {
            p.since = p.since.checked_sub(long).unwrap_or(p.since);
        }
    }

    /// A project that comes file by file, with pauses, is taken in once it is whole (G684).
    #[test]
    fn a_project_written_slowly_comes_in_whole() {
        let d = temp("slowly");
        let model = d.join("M.SemanticModel/definition");
        std::fs::create_dir_all(&model).unwrap();
        std::fs::write(d.join("M.pbip"), "{}").unwrap();
        let mut w = Watcher::new(&d.join("M.pbip"), &Session::new());
        let write = |n: usize| std::fs::write(model.join(format!("t{n}.tmdl")), "table T\n").unwrap();
        write(0);
        assert!(!w.poll());
        write(1);
        assert!(!w.poll());
        waited(&mut w, SETTLE);
        assert!(!w.poll(), "two states were seen: another may come");
        waited(&mut w, SLOW_SETTLE);
        assert!(w.poll());
        // the rest after a pause longer than that one
        write(2);
        assert!(!w.poll());
        waited(&mut w, SETTLE);
        assert!(!w.poll(), "the same write goes on");
        waited(&mut w, SLOW_SETTLE);
        assert!(w.poll());
        // one change, later, is taken in at once
        w.taken = None;
        write(3);
        assert!(!w.poll());
        waited(&mut w, SETTLE);
        assert!(w.poll());
    }

    /// Nothing of a checkout is taken in while Git holds its lock, in a repository or in one of its worktrees; a
    /// lock that stays does not stop it for ever.
    #[test]
    fn a_checkout_is_waited_for() {
        let d = temp("checkout");
        let (repo, tree) = (d.join("repo"), d.join("tree"));
        let own = repo.join(".git/worktrees/tree");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join(".git"), "gitdir: ../repo/.git/worktrees/tree\n").unwrap();
        for (root, lock) in [
            (&repo, repo.join(".git/index.lock")),
            (&tree, own.join("index.lock")),
        ] {
            std::fs::create_dir_all(root.join("M.SemanticModel")).unwrap();
            std::fs::write(root.join("M.pbip"), "{}").unwrap();
            let mut w = Watcher::new(&root.join("M.pbip"), &Session::new());
            let changed = |w: &mut Watcher, text: &str| {
                std::fs::write(root.join("M.SemanticModel/model.bim"), text).unwrap();
                assert!(!w.poll());
                waited(w, SLOW_SETTLE);
            };
            std::fs::write(&lock, "").unwrap();
            changed(&mut w, "{}");
            assert!(!w.poll(), "{}", root.display());
            std::fs::remove_file(&lock).unwrap();
            assert!(w.poll());
            std::fs::write(&lock, "").unwrap();
            changed(&mut w, "{  }");
            waited(&mut w, GIT_SETTLE);
            assert!(w.poll(), "a lock nobody takes away");
        }
    }

    #[test]
    fn files_nobody_touches_are_checked_less_often() {
        let d = temp("quiet");
        let f = d.join("m.bim");
        std::fs::write(&f, "{}").unwrap();
        let mut w = Watcher::new(&f, &Session::new());
        assert!(!w.poll());
        w.took = Duration::ZERO;
        let busy = w.wait();
        // a slow share: the wait follows what a check costs
        w.took = Duration::from_millis(10);
        assert!(w.wait() > busy);
        w.took = Duration::ZERO;
        let Some(before) = Instant::now().checked_sub(QUIET) else {
            return;
        };
        w.used = before;
        assert!(w.wait() > busy);
        // used again, or changed on the disk: at once
        w.used();
        assert_eq!(w.wait(), busy);
        w.used = before;
        std::fs::write(&f, "{  }").unwrap();
        assert!(!w.poll());
        assert_eq!(w.wait(), busy);
    }

    #[test]
    fn a_change_made_while_the_files_are_read_is_one_more() {
        let d = temp("while-read");
        let f = d.join("m.bim");
        std::fs::write(&f, "{}").unwrap();
        let s = Session::new();
        let settled = |w: &mut Watcher| {
            let end = Instant::now() + Duration::from_secs(20);
            while !w.poll() {
                assert!(Instant::now() < end, "the change was never reported");
                std::thread::sleep(POLL);
            }
        };
        let mut w = Watcher::new(&f, &s);
        // (another size: Windows' clock may give two writes in a row the same time)
        std::fs::write(&f, "{ }").unwrap();
        settled(&mut w);
        std::fs::write(&f, "{   }").unwrap();
        w.reloaded(&f, &s);
        settled(&mut w);
        w.reloaded(&f, &s);
        // and while a read asked for is made
        w.reading();
        std::fs::write(&f, "{     }").unwrap();
        w.reloaded(&f, &s);
        settled(&mut w);
    }

    #[test]
    fn visuals_without_data_are_pending() {
        // a bound visual left `data: null` by the snapshot budget is still pending; field-less
        // visuals and computed ones are not; hostile shapes are not pending
        let snap = |data: serde_json::Value, fields: serde_json::Value| json!({"report": {"pages": [{"visuals": [{"fields": fields, "data": data}]}]}});
        let f = json!([{"name": "Total"}]);
        assert!(data_pending(&snap(json!(null), f.clone())));
        assert!(!data_pending(&snap(json!({"status": "ok"}), f.clone())));
        assert!(!data_pending(&snap(json!({"status": "unsupported"}), f)));
        assert!(!data_pending(&snap(json!(null), json!([]))));
        assert!(!data_pending(&json!({"report": {"pages": "x"}})));
        assert!(!data_pending(&json!(null)));
    }
}
