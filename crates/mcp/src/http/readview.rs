//! Read views: what readers see (docs/dev/auth.md, "What readers read"; docs/dev/web-deployment.md, "What readers read").
//!
//! A workspace has one editor session (its MCP calls, unsaved edits included). Readers must not
//! see those edits, and a reader opening a file must not replace the editor's file (and its undo
//! history). Each reader therefore reads **the saved state** of a file:
//!
//! - **the editor session itself** while it is clean (nothing unsaved, the DAX query and TMDL
//!   script tabs included), has that file open and read it as it is now (no document view saved it
//!   or refreshed its rows since):
//!   no extra memory in the common case. The editor session's lock is held for the whole read,
//!   so an editor's command cannot slip in between the check and the read;
//! - otherwise **one read-only copy per file**, opened from the saved file on disk and shared by
//!   every reader of it ([`HttpConfig::viewer_copies`](super::HttpConfig::viewer_copies) at most,
//!   default 1; past the cap a clear retryable error, never the dirty editor session). A copy is
//!   reloaded when the file changes: every save or upload through the server bumps the
//!   workspace's disk generation, and each acquisition compares the file's fingerprint (paths,
//!   sizes, modification times and, on Unix, inode numbers of the files that make up the model)
//!   with the one it was loaded from. Copies unused for [`COPY_IDLE`] are dropped, and so is a copy
//!   of the file the clean editor session has open. A copy is a session like any other: its memory
//!   counts against the process-wide pool (`BICRAFT_MEMORY_LIMIT`), and each copy has its own
//!   preview cache, so a result computed on the editor's unsaved state can never reach a reader.
//!
//! While `model.refresh` runs on the editor session, readers do not wait for its sources: they read
//! the copy, the last good data, until the refresh is over. Nor does a long question hold an editor's
//! command and all who come after it: once the command has waited for a moment ([`super::rwgate::PATIENCE`]),
//! the readers' questions that run give it the session and begin again on the copy
//! ([`Way::Yielding`]), and those that come read the copy at once.
//!
//! Which file a reader reads: the one its own `file.open` named (private, per identity), else the
//! file the workspace has open (its saved state). The view state of a browser page (slicers,
//! selections, page) is private per page and lives in the viewer ([`super::viewer`]).

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime};

use bicraft_engine::{LiveFor, Session};
use serde_json::Value;

use super::ops::Reopen;
use super::rwgate::{GiveWay, ReadGuard, Refused, SessionLock, WriteGuard};
use super::{Queued, SERVER_FAULT, State, WorkspaceError};

/// A copy unused for this long is dropped.
pub(super) const COPY_IDLE: Duration = Duration::from_secs(600);
/// How long a read waits for the editor session or a copy (a long tool call, a copy loading).
const READ_WAIT: Duration = Duration::from_secs(60);
/// How long live values that hold no more are answered once a long question kept them from being dropped.
const LIVE_HELD: Duration = Duration::from_secs(5);
/// How often a waiting read looks whether a refresh has started meanwhile.
const REFRESH_POLL: Duration = Duration::from_millis(100);
/// Files fingerprinted at most per file or project, and how deep.
const MAX_FINGERPRINT_FILES: usize = 20_000;
const MAX_FINGERPRINT_DEPTH: usize = 16;
/// Readers with a private file at most per workspace (the oldest entry goes beyond).
const MAX_READER_FILES: usize = 1024;
/// Files whose revisions are tracked per workspace at most.
const MAX_FILE_REVISIONS: usize = 4096;

/// What was written to a workspace file through the server's sessions, counted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Revision {
    /// Its saves, and the refreshes of a PBIX: a session that read an older one does not save over it.
    file: u64,
    /// The rows a project keeps beside it, refreshed or removed: a save does not write them.
    rows: u64,
}

/// When the workspace's files were last written, in disk generations.
#[derive(Default)]
struct Written {
    files: HashMap<String, u64>,
    /// The last write of a file that is not known, or not kept here.
    anywhere: u64,
}

impl Written {
    fn add(&mut self, path: Option<String>, generation: u64) {
        match path.filter(|p| self.files.len() < MAX_FILE_REVISIONS || self.files.contains_key(p)) {
            Some(path) => {
                self.files.insert(path, generation);
            }
            None => self.anywhere = generation,
        }
    }
}

/// The file a session has open and the revision it read.
pub(super) type Seen = Mutex<Option<(Reopen, Revision)>>;

/// The key of a file a session reads ([`Reopen::key`]).
type Key = (String, Option<String>, Option<String>);

/// What an editor told the workspace's session of its live sources: the connectors allowed and the credentials, in
/// memory. The copy of the same saved file reads them as the session does, for the readers that the session would
/// have answered; a copy of another file is told nothing.
pub(super) struct Told {
    version: u64,
    key: Key,
    sources: bicraft_engine::SharedSources,
}

impl Told {
    /// Notes in `told` what `session` was told, when it changed.
    pub(super) fn note(told: &Mutex<Option<Arc<Told>>>, session: &Session) {
        let now = session
            .sources_version()
            .and_then(|version| Some((version, Reopen::of(session)?.key())));
        let mut told = told.lock().unwrap_or_else(|e| e.into_inner());
        if told.as_ref().map(|t| (t.version, &t.key)) != now.as_ref().map(|(v, k)| (*v, k)) {
            *told = now.map(|(version, key)| {
                let sources = session.share_sources();
                Arc::new(Told {
                    version,
                    key,
                    sources,
                })
            });
        }
    }

    /// What `workspace`'s session was told, for the file with `key`.
    fn of(workspace: &super::Workspace, key: &Key) -> Option<Arc<Told>> {
        let told = workspace.told.lock().unwrap_or_else(|e| e.into_inner());
        told.as_ref().filter(|t| t.key == *key).cloned()
    }
}

/// One read-only copy of a saved file.
pub(super) struct Copy {
    /// What its session was told of its live sources.
    told: Mutex<Option<Arc<Told>>>,
    /// When a long question last kept its live values from being dropped.
    live_held: Mutex<Option<Instant>>,
    key: Key,
    spec: Reopen,
    /// `None` until loaded (or when the load failed: then `failed` says why).
    session: SessionLock<Option<Session>>,
    failed: Mutex<Option<String>>,
    /// The file's fingerprint and the workspace's disk generation when it was loaded.
    fingerprint: u64,
    generation: u64,
    /// Milliseconds since the server started, at the last use.
    last_used: AtomicU64,
    /// BIcraft's reserved memory taken by the load (the pool's growth while loading).
    pub(super) bytes: AtomicU64,
}

/// The read views of one workspace (they outlive an idle close of its editor session).
pub(super) struct Views {
    /// Bumped when what a viewer shows may have changed (an editor's command, a save, an upload);
    /// viewers' event streams wait on it.
    seq: Mutex<u64>,
    changed: Condvar,
    /// Wakes the thread that serves the event streams.
    bell: Arc<super::streams::Bell>,
    /// Bumped by every write to the workspace's files through the server (saves, uploads,
    /// deletions): copies loaded before are stale.
    disk_generation: AtomicU64,
    /// The disk generation of each file's last write ([`Views::disk_changed`]).
    written: Mutex<Written>,
    copies: Mutex<Vec<Arc<Copy>>>,
    /// The file each reader opened (`file.open` of a reader), by identity key.
    readers: Mutex<HashMap<String, (Reopen, u64)>>,
    /// The browser pages of this workspace ([`super::viewer`]).
    pub(super) viewers: Mutex<HashMap<String, super::viewer::Viewer>>,
    /// The sessions of the document views taken out of `viewers` with edits nobody saved, until they are gone.
    pub(super) leaving: super::leaving::Leaving,
    /// The event streams each signed-in reader holds open.
    pub(super) streams: Mutex<HashMap<String, usize>>,
    /// The assets (report images) of the sessions viewers read, by source.
    pub(super) assets: Mutex<HashMap<String, super::viewer::AssetMap>>,
    /// The views' last snapshots, serialized, answered again while nothing they show changed.
    pub(super) kept: Mutex<super::viewer::KeptSnapshots>,
    /// The model as those snapshots describe it, for the pages that see the same.
    pub(super) models: Mutex<super::viewer::KeptModels>,
    /// The files viewers' exports made, offered to the view that asked ([`super::viewer`]).
    pub(super) downloads: Mutex<Vec<super::viewer::Offered>>,
    /// The pages viewers asked for in high contrast lately, served to the view that asked
    /// ([`super::viewer`]).
    pub(super) drawn: Mutex<Vec<super::viewer::Drawing>>,
    /// The revision of each workspace file, by workspace-relative path: bumped by every save
    /// through a session of this server, so a session that read an older revision cannot save
    /// over it (`file_conflict`, docs/dev/mcp.md, "Document views") and is not what readers see.
    files: Mutex<HashMap<String, Revision>>,
    /// The reports looked at for the lists readers ask for ([`super::reports`]).
    pub(super) looks: super::reports::Looks,
    /// The UI control channel's relay to this workspace's app pages (`--viewer-control`,
    /// [`super::viewer`]), made on first use.
    pub(super) control: std::sync::OnceLock<bicraft_view::control::Relay>,
}

impl Views {
    pub(super) fn new(bell: Arc<super::streams::Bell>) -> Self {
        Self {
            bell,
            control: std::sync::OnceLock::new(),
            seq: Mutex::new(0),
            changed: Condvar::new(),
            disk_generation: AtomicU64::new(0),
            written: Mutex::new(Written::default()),
            copies: Mutex::new(Vec::new()),
            readers: Mutex::new(HashMap::new()),
            viewers: Mutex::new(HashMap::new()),
            leaving: super::leaving::Leaving::default(),
            streams: Mutex::new(HashMap::new()),
            assets: Mutex::new(HashMap::new()),
            kept: Mutex::new(super::viewer::KeptSnapshots::default()),
            models: Mutex::new(super::viewer::KeptModels::default()),
            downloads: Mutex::new(Vec::new()),
            drawn: Mutex::new(Vec::new()),
            files: Mutex::new(HashMap::new()),
            looks: super::reports::Looks::default(),
        }
    }

    /// What viewers show may have changed: their event streams send a new event.
    pub(super) fn bump(&self) {
        let mut s = self.seq.lock().unwrap_or_else(|e| e.into_inner());
        *s = s.wrapping_add(1);
        self.changed.notify_all();
        drop(s);
        self.bell.ring();
    }

    /// The workspace's files changed through the server, in the file `path` (`None`: it is not known
    /// which): copies are stale, viewers refresh.
    pub(super) fn disk_changed(&self, path: Option<String>) {
        {
            let mut written = self.written.lock().unwrap_or_else(|e| e.into_inner());
            let generation = self
                .disk_generation
                .fetch_add(1, Ordering::SeqCst)
                .wrapping_add(1);
            written.add(path, generation);
        }
        self.bump();
    }

    /// Whether the workspace file `path` may have been written since disk generation `since`.
    pub(super) fn written_since(&self, path: &str, since: u64) -> bool {
        let written = self.written.lock().unwrap_or_else(|e| e.into_inner());
        written.anywhere > since || written.files.get(path).is_some_and(|at| *at > since)
    }

    /// The disk generation (bumped by [`Views::disk_changed`]).
    pub(super) fn disk_generation(&self) -> u64 {
        self.disk_generation.load(Ordering::SeqCst)
    }

    /// The revision of workspace file `path` (0 until a session of this server saves it).
    fn file_rev(&self, path: &str) -> Revision {
        let map = self.files.lock().unwrap_or_else(|e| e.into_inner());
        map.get(path).copied().unwrap_or_default()
    }

    /// Counts a write of workspace file `path` (`count` says of what); returns its revision now.
    fn wrote(&self, path: &str, count: impl FnOnce(&mut Revision)) -> Revision {
        let mut map = self.files.lock().unwrap_or_else(|e| e.into_inner());
        // bounded: past the cap a new file is not tracked (a missed conflict, never a false one)
        if map.len() >= MAX_FILE_REVISIONS && !map.contains_key(path) {
            return Revision::default();
        }
        let r = map.entry(path.to_string()).or_default();
        count(r);
        *r
    }

    /// Records the file `session` has open as read now (`refresh`: just opened or reopened; else
    /// only when it is another file than the one recorded).
    pub(super) fn note(&self, seen: &Seen, session: &Session, refresh: bool) {
        let open = Reopen::of(session);
        let mut seen = seen.lock().unwrap_or_else(|e| e.into_inner());
        *seen = open.map(|o| {
            let known = seen.as_ref().filter(|(q, _)| !refresh && q.path() == o.path());
            let rev = known.map_or_else(|| self.file_rev(o.path()), |(_, rev)| *rev);
            (o, rev)
        });
    }

    /// `session` saved its file: a new revision of it, which `session` has read.
    pub(super) fn saved(&self, seen: &Seen, session: &Session) {
        let Some(open) = Reopen::of(session) else {
            *seen.lock().unwrap_or_else(|e| e.into_inner()) = None;
            return;
        };
        let mut rev = self.wrote(open.path(), |r| r.file = r.file.saturating_add(1));
        let mut seen = seen.lock().unwrap_or_else(|e| e.into_inner());
        // (it wrote none of the rows another session refreshed)
        if let Some((_, read)) = seen.as_ref().filter(|(q, _)| q.path() == open.path()) {
            rev.rows = read.rows;
        }
        *seen = Some((open, rev));
    }

    /// `session` refreshed or removed the rows its project keeps: those it has read.
    pub(super) fn rows_changed(&self, seen: &Seen, session: &Session) {
        let Some(p) = Reopen::of(session).map(|r| r.path().to_string()) else {
            return;
        };
        let rev = self.wrote(&p, |r| r.rows = r.rows.saturating_add(1));
        let mut seen = seen.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, read)) = seen.as_mut().filter(|(q, _)| q.path() == p) {
            read.rows = rev.rows;
        }
    }

    /// Whether another session wrote the file `session` has open since it read it.
    fn behind(&self, seen: &Seen, session: &Session) -> bool {
        let Some(open) = Reopen::of(session) else {
            return false;
        };
        let seen = seen.lock().unwrap_or_else(|e| e.into_inner());
        seen.as_ref()
            .is_some_and(|(p, read)| p.path() == open.path() && *read != self.file_rev(p.path()))
    }

    /// A save by `session` over its file would overwrite a revision it never read (another
    /// session saved the file since): the refusal, nothing is written.
    pub(super) fn conflict(&self, seen: &Seen, session: &Session) -> Option<crate::tools::ToolResult> {
        let p = Reopen::of(session)?.path().to_string();
        let (q, read) = seen.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
        let (current, read) = (self.file_rev(&p).file, read.file);
        (q.path() == p && read != current).then(|| {
            crate::tools::ToolResult::error_with(serde_json::json!({
                "error": format!(
                    "file conflict: {p} was saved by another session (file revision {current}) since \
                     this one read it (revision {read}); nothing was saved: bring its changes in beside \
                     the unsaved edits (file.take_changes) and save again, save it under another name, or reopen it (its unsaved edits here are lost)"
                ),
                "code": crate::tools::FILE_CONFLICT,
                "file": p,
                "file_revision": current,
                "read_revision": read,
            }))
        })
    }

    pub(super) fn seq(&self) -> u64 {
        *self.seq.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Waits until [`Views::seq`] differs from `seen`, at most `wait`; returns the current value.
    pub(super) fn wait_change(&self, seen: u64, wait: Duration) -> u64 {
        let guard = self.seq.lock().unwrap_or_else(|e| e.into_inner());
        if *guard != seen {
            return *guard;
        }
        match self.changed.wait_timeout(guard, wait) {
            Ok((g, _)) => *g,
            Err(p) => *p.into_inner().0,
        }
    }

    /// Wakes every waiting event stream (the server stops or drains).
    pub(super) fn wake(&self) {
        let g = self.seq.lock().unwrap_or_else(|e| e.into_inner());
        self.changed.notify_all();
        drop(g);
        self.bell.ring();
    }

    /// The file reader `who` opened, if any.
    pub(super) fn reader_file(&self, who: &str) -> Option<Reopen> {
        let map = self.readers.lock().unwrap_or_else(|e| e.into_inner());
        map.get(who).map(|(r, _)| r.clone())
    }

    /// Remembers the file reader `who` opened.
    pub(super) fn set_reader_file(&self, who: &str, spec: Reopen, now_ms: u64) {
        let mut map = self.readers.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() >= MAX_READER_FILES
            && !map.contains_key(who)
            && let Some(oldest) = map.iter().min_by_key(|(_, (_, t))| *t).map(|(k, _)| k.clone())
        {
            map.remove(&oldest);
        }
        map.insert(who.to_string(), (spec, now_ms));
    }

    /// Copies open now, and the memory their loads took.
    pub(super) fn copy_stats(&self) -> (usize, u64) {
        let copies = self.copies.lock().unwrap_or_else(|e| e.into_inner());
        let bytes = copies
            .iter()
            .map(|c| c.bytes.load(Ordering::Relaxed))
            .fold(0u64, u64::saturating_add);
        (copies.len(), bytes)
    }

    /// Drops the copies unused for [`COPY_IDLE`] (and not in use).
    pub(super) fn drop_idle_copies(&self, now_ms: u64) -> usize {
        let idle_ms = u64::try_from(COPY_IDLE.as_millis()).unwrap_or(u64::MAX);
        let dropped: Vec<Arc<Copy>> = {
            let mut copies = self.copies.lock().unwrap_or_else(|e| e.into_inner());
            let (old, keep): (Vec<_>, Vec<_>) = copies.drain(..).partition(|c| {
                now_ms.saturating_sub(c.last_used.load(Ordering::SeqCst)) >= idle_ms && unused(c)
            });
            *copies = keep;
            old
        };
        let n = dropped.len();
        drop(dropped);
        n
    }

    /// Drops the copies that read `targets` (files about to be replaced or removed), so their
    /// file handles close first. `Err` when one of them is in use.
    pub(super) fn drop_copies_touching(&self, ws: &Path, targets: &[PathBuf]) -> Result<(), ()> {
        let dropped: Vec<Arc<Copy>> = {
            let mut copies = self.copies.lock().unwrap_or_else(|e| e.into_inner());
            let touching = |c: &Arc<Copy>| targets.iter().any(|t| c.spec.touches(ws, t));
            if copies.iter().any(|c| touching(c) && !unused(c)) {
                return Err(());
            }
            let (gone, keep): (Vec<_>, Vec<_>) = copies.drain(..).partition(touching);
            *copies = keep;
            gone
        };
        drop(dropped);
        Ok(())
    }

    /// Drops the copies that were told of live sources, once the session that told them is closed.
    pub(super) fn drop_live_copies(&self) {
        let gone: Vec<Arc<Copy>> = {
            let mut copies = self.copies.lock().unwrap_or_else(|e| e.into_inner());
            let (gone, keep): (Vec<_>, Vec<_>) = copies.drain(..).partition(|c| c.is_told());
            *copies = keep;
            gone
        };
        // (one that is read now goes when the read is over)
        drop(gone);
    }

    /// [`State::renew_live`] of the copies of saved files that ask their sources live. Whether one did.
    pub(super) fn renew_live_copies(&self, view: Option<&bicraft_engine::Interactions>) -> bool {
        let copies: Vec<Arc<Copy>> = {
            let copies = self.copies.lock().unwrap_or_else(|e| e.into_inner());
            copies.iter().filter(|c| c.is_told()).cloned().collect()
        };
        // (each of them, not up to the first)
        let renewed = copies
            .iter()
            .filter(|c| renew(&c.session, &c.live_held, view, Option::as_ref, Option::as_mut));
        renewed.count() > 0
    }

    /// Drops the copy with `key` when nobody uses it (the clean editor session serves that file).
    fn drop_copy(&self, key: &Key) {
        let gone: Vec<Arc<Copy>> = {
            let mut copies = self.copies.lock().unwrap_or_else(|e| e.into_inner());
            let (gone, keep): (Vec<_>, Vec<_>) = copies.drain(..).partition(|c| &c.key == key && unused(c));
            *copies = keep;
            gone
        };
        drop(gone);
    }
}

impl Copy {
    fn is_told(&self) -> bool {
        self.told.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    fn told_as(&self, told: Option<&Arc<Told>>) -> bool {
        let own = self.told.lock().unwrap_or_else(|e| e.into_inner());
        match (own.as_ref(), told) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        }
    }
}

/// Drops the values the session in `lock` queried live that hold no more, as [`State::renew_live`] says.
fn renew<T>(
    lock: &SessionLock<T>,
    held: &Mutex<Option<Instant>>,
    view: Option<&bicraft_engine::Interactions>,
    of: impl Fn(&T) -> Option<&Session>,
    of_mut: impl Fn(&mut T) -> Option<&mut Session>,
) -> bool {
    let held = || held.lock().unwrap_or_else(|e| e.into_inner());
    if held().is_some_and(|t| t.elapsed() < LIVE_HELD) {
        return false;
    }
    let who = view.map_or(LiveFor::Question, LiveFor::View);
    let due = lock
        .read_within(Some(super::rwgate::PATIENCE), None)
        .is_ok_and(|s| of(&s).is_some_and(|s| s.live_holds(who) == Some(Duration::ZERO)));
    if !due {
        return false;
    }
    match lock.write_within(Some(super::rwgate::PATIENCE)) {
        // (another request may have done it meanwhile)
        Some(mut s) => of_mut(&mut s).is_some_and(|s| s.renew_live(who)),
        None => {
            *held() = Some(Instant::now());
            false
        }
    }
}

/// Nobody holds the copy (its session lock is free and only the list refers to it).
fn unused(c: &Arc<Copy>) -> bool {
    Arc::strong_count(c) == 1 && c.session.is_free()
}

/// Which file a read is about.
#[derive(Clone)]
pub(super) enum Target {
    /// The file the workspace has open (its saved state).
    Follow,
    /// A file a reader opened.
    File(Reopen),
}

/// How a read takes the session it reads.
#[derive(Clone, Copy)]
pub(super) enum Way<'a> {
    /// Beside the others.
    Shared,
    /// Beside the others, and it can begin again: the flag is raised when a command waits for it. It is
    /// then to stop, and be asked again [`Way::Aside`].
    Yielding(&'a GiveWay),
    /// On the copy of the saved file, whatever the editor session does.
    Aside,
    /// Alone (a read with an explicit `cache_abf`).
    Alone,
}

/// Which session served a read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Served {
    /// The editor session (clean, or the caller is an editor).
    Editor,
    /// A read-only copy of the saved file.
    Copy,
    /// Nothing saved to read (an empty session).
    Empty,
}

impl Served {
    pub(super) fn name(&self) -> &'static str {
        match self {
            Served::Editor => "editor",
            Served::Copy => "copy",
            Served::Empty => "empty",
        }
    }
}

/// Why a read could not run.
pub(super) enum ViewError {
    /// Retryable: the editor session or a copy is busy, or every copy is in use (503).
    Busy(&'static str),
    /// The reader closed its connection: nobody waits for an answer.
    Gone,
    /// The workspace cannot be opened, or the saved file cannot be loaded.
    Failed(String),
}

impl State {
    /// The read views of workspace `id` (created on first use; the caller has checked the
    /// workspace exists and the caller may read it).
    pub(super) fn views(&self, id: &str) -> Arc<Views> {
        let mut map = self.views.lock().unwrap_or_else(|e| e.into_inner());
        Arc::clone(
            map.entry(id.to_string())
                .or_insert_with(|| Arc::new(Views::new(Arc::clone(&self.streams.bell)))),
        )
    }

    /// The views of `id` when they exist (nobody read it yet: `None`).
    pub(super) fn views_if_any(&self, id: &str) -> Option<Arc<Views>> {
        self.views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .map(Arc::clone)
    }

    /// Runs `f` on the editor session of `id` (opened on first use, its pending reopen applied),
    /// holding a queue place and the session's read side: viewer reads share the session with
    /// the read-only tool calls, and an editing call waits for them (`rwgate.rs`).
    pub(super) fn with_editor<R>(
        &self,
        id: &str,
        dir: &Path,
        f: impl FnOnce(&Session) -> R,
    ) -> Result<R, ViewError> {
        let workspace = self.checkout(id, dir).map_err(workspace_error)?;
        let _queued = Queued(&workspace.pending);
        self.reopen_first(id, &workspace)?;
        // (while the session is refreshed, its editors see what it was before)
        let since = Instant::now();
        let mut read_from = Arc::clone(&workspace);
        let refreshed = || self.refresh_has_begun(&workspace);
        let session = loop {
            if let Some(before) = self.meanwhile(&workspace, dir) {
                read_from = before;
            }
            let itself = Arc::ptr_eq(&read_from, &workspace);
            let left = READ_WAIT.saturating_sub(since.elapsed());
            let stop = || itself && refreshed();
            let waiting = Some(&self.metrics.readers_waiting);
            match read_from.session.read_unless(Some(left), waiting, &stop, None) {
                // (an upload that had it meanwhile left the new file to open)
                Ok(session) if itself && workspace.to_reopen() => {
                    drop(session);
                    self.reopen_first(id, &workspace)?;
                }
                Ok(session) => break session,
                Err(Refused::Stopped) if !left.is_zero() => {}
                Err(why) => return Err(refused(why, "the workspace is busy with a tool call; try again")),
            }
        };
        let _reading = self.metrics.reading();
        workspace.last_used.store(self.now_ms(), Ordering::SeqCst);
        let r = f(&session);
        workspace.last_used.store(self.now_ms(), Ordering::SeqCst);
        Ok(r)
    }

    /// Runs `f` on a document view's own session `doc` (its pending reopen applied first),
    /// holding a place in its queue and its read side, as [`State::with_editor`] does for the
    /// workspace's session.
    pub(super) fn with_doc<R>(
        &self,
        id: &str,
        doc: &super::Workspace,
        f: impl FnOnce(&Session) -> R,
    ) -> Result<R, ViewError> {
        doc.pending.fetch_add(1, Ordering::SeqCst);
        let _queued = Queued(&doc.pending);
        let session = loop {
            self.reopen_first(id, doc)?;
            let session = doc
                .session
                .read_within(Some(READ_WAIT), Some(&self.metrics.readers_waiting))
                .map_err(|why| refused(why, "this view is busy with a command; try again"))?;
            // (an upload that had it meanwhile left the new file to open)
            if !doc.to_reopen() {
                break session;
            }
        };
        let _reading = self.metrics.reading();
        doc.last_used.store(self.now_ms(), Ordering::SeqCst);
        let r = f(&session);
        doc.last_used.store(self.now_ms(), Ordering::SeqCst);
        Ok(r)
    }

    /// Drops the values `workspace`'s session queried live that hold no more, under `view` or for a question
    /// (`Session::live_holds`): what is asked next reads its sources. Whether it did. It is alone for that moment, and does not
    /// wait for it behind a long question: what was read before is then answered, with its time.
    pub(super) fn renew_live(
        &self,
        workspace: &super::Workspace,
        view: Option<&bicraft_engine::Interactions>,
    ) -> bool {
        workspace.live.load(Ordering::SeqCst)
            && renew(
                &workspace.session,
                &workspace.live_held,
                view,
                |s| Some(s),
                |s| Some(s),
            )
    }

    /// [`State::renew_live`] of the session workspace `id` has open, if it has one, and of the copies of its saved
    /// files, for a reader's question.
    pub(super) fn renew_live_of(&self, id: &str) {
        if self.views_if_any(id).is_some_and(|v| v.renew_live_copies(None)) {
            self.views(id).bump();
        }
        let Some(workspace) = self.checkout_open(id) else {
            return;
        };
        let _queued = Queued(&workspace.pending);
        if self.renew_live(&workspace, None) {
            self.views(id).bump();
        }
    }

    /// Applies a pending reopen under the session's write side (before a read takes the read
    /// side): what a tool call does first.
    pub(super) fn reopen_first(&self, id: &str, workspace: &super::Workspace) -> Result<(), ViewError> {
        if workspace.to_reopen() {
            let mut session = workspace
                .session
                .write_within(Some(READ_WAIT))
                .ok_or(ViewError::Busy(
                    "the workspace is busy with a tool call; try again",
                ))?;
            self.apply_reopen(id, workspace, &mut session);
            drop(session);
            self.views(id).bump();
        }
        Ok(())
    }

    /// Runs `f` on the session that shows `target`'s saved state to a reader (see the module
    /// docs), and says which one it was. `f` gets the session shared (its read side: other reads
    /// run beside it), or alone when `way` says so.
    pub(super) fn with_read_view<R>(
        &self,
        id: &str,
        dir: &Path,
        target: &Target,
        way: Way<'_>,
        f: impl FnOnce(ViewSession<'_>, &Served) -> R,
    ) -> Result<(R, Served), ViewError> {
        let exclusive = matches!(way, Way::Alone);
        let views = self.views(id);
        let now = self.now_ms();
        views.drop_idle_copies(now);
        // 1. the editor session, when it is clean and has the wanted file open: read under its
        //    read side (an editor's command waits until the read is over)
        let mut f = Some(f);
        let (wanted, told): (Option<Reopen>, _) = {
            let workspace = self.checkout(id, dir).map_err(workspace_error)?;
            let _queued = Queued(&workspace.pending);
            let entered = loop {
                self.reopen_first(id, &workspace)?;
                let entered = hold(&workspace, way, &self.metrics.readers_waiting)?;
                // (an upload that had it meanwhile left the new file to open)
                if !workspace.to_reopen() || !matches!(entered, Entered::Session(_)) {
                    break entered;
                }
            };
            let mut guard = match entered {
                Entered::Session(g) => g,
                Entered::Taken(open) => {
                    let spec = match target {
                        Target::Follow => open,
                        Target::File(spec) => spec.clone(),
                    };
                    let f = f.take().ok_or(ViewError::Failed(SERVER_FAULT.into()))?;
                    let told = Told::of(&workspace, &spec.key());
                    return self.with_copy(id, dir, &views, (spec, told), exclusive, f);
                }
            };
            let session = guard.get();
            let open = Reopen::of(session);
            // (an editor's query and script tabs are unsaved text too)
            let clean = !session.holds_unsaved();
            let wanted = match target {
                Target::Follow => open.clone(),
                Target::File(spec) => Some(spec.clone()),
            };
            let same = match (&wanted, &open) {
                (Some(w), Some(o)) => w.key() == o.key(),
                (None, None) => session.source.is_none(),
                _ => false,
            };
            if clean && same && !views.behind(&workspace.file_seen, session) {
                if let Some(o) = &open {
                    views.drop_copy(&o.key());
                }
                workspace.last_used.store(self.now_ms(), Ordering::SeqCst);
                let served = Served::Editor;
                let _reading = (!exclusive).then(|| self.metrics.reading());
                let r = f.take().map(|f| f(guard.view(), &served));
                return r
                    .map(|r| (r, served))
                    .ok_or(ViewError::Failed(SERVER_FAULT.into()));
            }
            let told = wanted.as_ref().and_then(|w| Told::of(&workspace, &w.key()));
            (wanted, told)
        };
        let Some(f) = f.take() else {
            return Err(ViewError::Failed(SERVER_FAULT.into()));
        };
        // 2. nothing saved to read: an empty session (a model.new never saved, nothing open)
        let Some(spec) = wanted else {
            let mut empty = self.session(dir).map_err(ViewError::Failed)?;
            empty.set_secured_gauge(self.metrics.secured_gauge(id));
            let served = Served::Empty;
            let r = f(ViewSession::Alone(&mut empty), &served);
            return Ok((r, served));
        };
        // 3. the shared read-only copy of the saved file
        self.with_copy(id, dir, &views, (spec, told), exclusive, f)
    }

    /// Runs `f` on the shared read-only copy of `spec`'s saved file, loaded once under its write
    /// side, which reads its live tables as the workspace's session was `told`.
    fn with_copy<R>(
        &self,
        id: &str,
        dir: &Path,
        views: &Views,
        (spec, told): (Reopen, Option<Arc<Told>>),
        exclusive: bool,
        f: impl FnOnce(ViewSession<'_>, &Served) -> R,
    ) -> Result<(R, Served), ViewError> {
        let copy = self.copy_for(id, dir, views, spec)?;
        const LOADING: &str = "the saved file is still loading; try again";
        let loading = || ViewError::Busy(LOADING);
        let loaded = copy
            .session
            .read_within(Some(READ_WAIT), Some(&self.metrics.readers_waiting))
            .map_err(|why| refused(why, LOADING))?
            .is_some();
        if !loaded {
            let mut guard = copy.session.write_within(Some(READ_WAIT)).ok_or_else(loading)?;
            if guard.is_none() {
                let failed = copy.failed.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if let Some(why) = failed {
                    return Err(ViewError::Failed(why));
                }
                self.load_copy(id, dir, views, &copy, &mut guard)?;
            }
        }
        if !copy.told_as(told.as_ref()) {
            let mut guard = copy.session.write_within(Some(READ_WAIT)).ok_or_else(loading)?;
            // (another reader may have done it meanwhile)
            if !copy.told_as(told.as_ref())
                && let Some(session) = guard.as_mut()
            {
                session.take_sources(told.as_ref().map(|t| &t.sources));
                *copy.told.lock().unwrap_or_else(|e| e.into_inner()) = told;
            }
        }
        let mut guard = if exclusive {
            HeldCopy::Write(copy.session.write_within(Some(READ_WAIT)).ok_or_else(loading)?)
        } else {
            let read = copy
                .session
                .read_within(Some(READ_WAIT), Some(&self.metrics.readers_waiting));
            HeldCopy::Read(read.map_err(|why| refused(why, LOADING))?)
        };
        copy.last_used.store(self.now_ms(), Ordering::SeqCst);
        let served = Served::Copy;
        let _reading = (!exclusive).then(|| self.metrics.reading());
        let unloaded = || ViewError::Failed("the saved file could not be loaded".into());
        let r = match &mut guard {
            HeldCopy::Read(g) => f(ViewSession::Shared(g.as_ref().ok_or_else(unloaded)?), &served),
            HeldCopy::Write(g) => f(ViewSession::Alone(g.as_mut().ok_or_else(unloaded)?), &served),
        };
        copy.last_used.store(self.now_ms(), Ordering::SeqCst);
        Ok((r, served))
    }

    /// Says in the log which of the model roles the grants on workspace `id` name cannot be applied
    /// to the file `session` has just opened: their readers will see nothing.
    pub(super) fn check_roles(&self, id: &str, session: &Session) {
        let Some(auth) = &self.config.auth else {
            return;
        };
        for roles in auth.role_lists(id) {
            if let Some(why) = session.roles_unusable(roles) {
                self.roles_refused(id, roles, &why);
            }
        }
    }

    /// Logs that the readers of workspace `id` held to `roles` see nothing, and why.
    pub(super) fn roles_refused(&self, id: &str, roles: &[String], why: &str) {
        let names = roles.join("`, `");
        self.log(
            "warn",
            "model_roles",
            &format!("workspace {id}: readers held to model role `{names}` are shown nothing: {why}"),
        );
    }

    /// The pending reopen of an idle-closed (or upload-closed) workspace, applied to its fresh
    /// session (what a tool call does first). `None`: there was none; else whether it is open.
    pub(super) fn apply_reopen(
        &self,
        id: &str,
        workspace: &super::Workspace,
        session: &mut Session,
    ) -> Option<bool> {
        let reopen = workspace
            .reopen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()?;
        let why = reopen.apply(session).err();
        let ok = why.is_none();
        *workspace.not_reopened.lock().unwrap_or_else(|e| e.into_inner()) = why;
        let counter = if ok {
            self.check_roles(id, session);
            &self.metrics.reopens
        } else {
            self.log(
                "warn",
                "reopen",
                &format!("workspace {id}: its file could not be reopened after an idle close"),
            );
            &self.metrics.reopen_failures
        };
        counter.fetch_add(1, Ordering::Relaxed);
        // the reopened file is read as it is on disk now
        self.views(id).note(&workspace.file_seen, session, true);
        Some(ok)
    }

    /// The copy of `spec`'s saved file: the current one when it is fresh, else a new (empty)
    /// entry to load. Busy when every copy slot holds another file in use.
    fn copy_for(&self, id: &str, dir: &Path, views: &Views, spec: Reopen) -> Result<Arc<Copy>, ViewError> {
        let key = spec.key();
        let fingerprint = fingerprint(dir, &spec);
        let generation = views.disk_generation.load(Ordering::SeqCst);
        let now = self.now_ms();
        let stale: Vec<Arc<Copy>>;
        let copy = {
            let mut copies = views.copies.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(c) = copies
                .iter()
                .find(|c| c.key == key && c.fingerprint == fingerprint && c.generation == generation)
            {
                c.last_used.store(now, Ordering::SeqCst);
                return Ok(Arc::clone(c));
            }
            // an older load of the same file: out of the list (a read in progress finishes on it)
            let (old, keep): (Vec<_>, Vec<_>) = copies.drain(..).partition(|c| c.key == key);
            *copies = keep;
            stale = old;
            let cap = self.config.viewer_copies.max(1);
            if copies.len() >= cap {
                // the least recently used copy nobody holds makes room
                let victim = copies
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| unused(c))
                    .min_by_key(|(_, c)| c.last_used.load(Ordering::SeqCst))
                    .map(|(i, _)| i);
                match victim {
                    Some(i) => {
                        let gone = copies.remove(i);
                        drop(gone);
                    }
                    None => {
                        self.metrics.copy_busy.fetch_add(1, Ordering::Relaxed);
                        self.log(
                            "warn",
                            "copy_busy",
                            &format!(
                                "workspace {id}: every saved-file copy is in use (--viewer-copies {cap}); \
                                 a reader was asked to retry"
                            ),
                        );
                        return Err(ViewError::Busy(
                            "every read-only copy of a saved file is in use; try again shortly",
                        ));
                    }
                }
            }
            let c = Arc::new(Copy {
                told: Mutex::new(None),
                live_held: Mutex::new(None),
                key,
                spec,
                session: SessionLock::new(
                    None,
                    self.config.max_concurrent_reads,
                    self.config.max_waiting_reads,
                ),
                failed: Mutex::new(None),
                fingerprint,
                generation,
                last_used: AtomicU64::new(now),
                bytes: AtomicU64::new(0),
            });
            copies.push(Arc::clone(&c));
            c
        };
        drop(stale);
        Ok(copy)
    }

    /// Loads `copy` (its session lock is held by the caller): a server-mode session that opens
    /// the saved file. A failure removes the copy and is reported to every waiting reader.
    fn load_copy(
        &self,
        id: &str,
        dir: &Path,
        views: &Views,
        copy: &Arc<Copy>,
        guard: &mut WriteGuard<'_, Option<Session>>,
    ) -> Result<(), ViewError> {
        let started = Instant::now();
        let before = bicraft_mem::stats().used;
        let opened = self
            .session(dir)
            .inspect(|s| s.set_secured_gauge(self.metrics.secured_gauge(id)))
            .and_then(|mut s| copy.spec.clone().apply_result(&mut s).map(|_| s));
        let took = started.elapsed();
        match opened {
            Ok(session) => {
                let grew = bicraft_mem::stats().used.saturating_sub(before);
                self.check_roles(id, &session);
                copy.bytes
                    .store(u64::try_from(grew).unwrap_or(u64::MAX), Ordering::Relaxed);
                **guard = Some(session);
                self.metrics.copy_loads.fetch_add(1, Ordering::Relaxed);
                self.log(
                    "info",
                    "copy_load",
                    &format!(
                        "workspace {id}: loaded a read-only copy of a saved file for readers in {} ms \
                         ({} reserved)",
                        took.as_millis(),
                        bicraft_mem::size_text(grew)
                    ),
                );
                Ok(())
            }
            Err(e) => {
                self.metrics.copy_load_failures.fetch_add(1, Ordering::Relaxed);
                *copy.failed.lock().unwrap_or_else(|p| p.into_inner()) = Some(e.clone());
                {
                    let mut copies = views.copies.lock().unwrap_or_else(|p| p.into_inner());
                    copies.retain(|c| !Arc::ptr_eq(c, copy));
                }
                self.log(
                    "warn",
                    "copy_load",
                    &format!("workspace {id}: a read-only copy of a saved file could not be loaded"),
                );
                Err(ViewError::Failed(format!("the saved file cannot be read: {e}")))
            }
        }
    }
}

/// What a read of the editor session got.
enum Entered<'a> {
    Session(Held<'a>),
    /// A command has it or wants it, over this file, and the read had better not wait.
    Taken(Reopen),
}

/// The editor session of `workspace` for a read, within [`READ_WAIT`]; at once the file it has open
/// while a refresh runs, or while a command waits behind a long read, those that start during the wait
/// included. A read keeps its place in line all along, counted in `waiting`.
fn hold<'a>(
    workspace: &'a super::Workspace,
    way: Way<'_>,
    waiting: &AtomicUsize,
) -> Result<Entered<'a>, ViewError> {
    const BUSY: &str = "the workspace is busy with a tool call; try again";
    let since = Instant::now();
    let gives_way = match way {
        Way::Yielding(flag) => Some(flag),
        _ => None,
    };
    let taken = || {
        let refreshed = workspace.refreshing.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(refresh) = refreshed.as_ref() {
            return Some(refresh.open.clone());
        }
        drop(refreshed);
        // (nobody opens a file that is about to be replaced: they wait for the new one)
        if workspace.replacing.load(Ordering::SeqCst) > 0 {
            return None;
        }
        if !matches!(way, Way::Aside) && !workspace.session.held_back() {
            return None;
        }
        // (`None`: nothing saved to read instead)
        let seen = workspace.file_seen.lock().unwrap_or_else(|e| e.into_inner());
        seen.as_ref().map(|(open, _)| open.clone())
    };
    loop {
        if let Some(open) = taken() {
            return Ok(Entered::Taken(open));
        }
        let left = READ_WAIT.saturating_sub(since.elapsed());
        if matches!(way, Way::Alone) {
            let wait = left.min(REFRESH_POLL);
            if let Some(g) = workspace.session.write_within(Some(wait)) {
                return Ok(Entered::Session(Held::Write(g)));
            }
        } else {
            let stop = || taken().is_some();
            let gives_way = gives_way.cloned();
            match workspace
                .session
                .read_unless(Some(left), Some(waiting), &stop, gives_way)
            {
                Ok(g) => return Ok(Entered::Session(Held::Read(g))),
                // the command may be over already: looked at again
                Err(Refused::Stopped) => {}
                Err(why) => return Err(refused(why, BUSY)),
            }
        }
        if since.elapsed() >= READ_WAIT {
            return Err(ViewError::Busy(BUSY));
        }
    }
}

/// Why a read did not get its session; `late`: what the reader is told when the wait was over.
fn refused(why: Refused, late: &'static str) -> ViewError {
    match why {
        Refused::Late | Refused::Stopped => ViewError::Busy(late),
        Refused::Full => ViewError::Busy(FULL),
        Refused::Gone => ViewError::Gone,
    }
}

/// The answer to a read that finds the line full.
const FULL: &str = "too many readers are waiting for this report; try again in a moment";

fn workspace_error(e: WorkspaceError) -> ViewError {
    match e {
        WorkspaceError::TooMany => ViewError::Busy("too many open workspaces; try again later"),
        WorkspaceError::Session(why) => ViewError::Failed(format!("the workspace cannot be opened: {why}")),
    }
}

/// A fingerprint of the files `spec` reads: path, size, modification time (and inode on Unix)
/// of the file, of a project's item folders' files, and of the stored-data file. A file
/// replaced by rename (saves, uploads) changes it even with an equal size and time.
pub(super) fn fingerprint(dir: &Path, spec: &Reopen) -> u64 {
    let (path, _, cache_abf) = spec.key();
    let mut roots = vec![dir.join(&path)];
    let main = dir.join(&path);
    if let (Some(parent), Some(stem)) = (main.parent(), main.file_stem().and_then(|s| s.to_str()))
        && main
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("pbip"))
    {
        roots.push(parent.join(format!("{stem}.SemanticModel")));
        roots.push(parent.join(format!("{stem}.Report")));
    }
    if let Some(c) = cache_abf {
        roots.push(dir.join(c));
    }
    let mut files = Vec::new();
    for r in &roots {
        collect(r, 0, &mut files);
    }
    files.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    files.hash(&mut h);
    h.finish()
}

fn collect(path: &Path, depth: usize, out: &mut Vec<(PathBuf, u64, u128, u64)>) {
    if out.len() >= MAX_FINGERPRINT_FILES {
        return;
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        out.push((path.to_path_buf(), u64::MAX, 0, 0));
        return;
    };
    if meta.is_dir() {
        if depth >= MAX_FINGERPRINT_DEPTH {
            return;
        }
        let Ok(entries) = std::fs::read_dir(path) else {
            return;
        };
        let mut children: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        children.sort();
        for child in children {
            // Desktop's local cache and VCS metadata do not make up the model
            // (nor does a file being written, before it takes its name: a refresh's data)
            let skip = child.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                n.eq_ignore_ascii_case(".git") || n.ends_with(bicraft_env::files::TMP_SUFFIX)
            });
            if !skip {
                collect(&child, depth.saturating_add(1), out);
            }
            if out.len() >= MAX_FINGERPRINT_FILES {
                return;
            }
        }
        return;
    }
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    out.push((path.to_path_buf(), meta.len(), modified, inode(&meta)));
}

#[cfg(unix)]
fn inode(meta: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.ino()
}

#[cfg(not(unix))]
fn inode(_meta: &std::fs::Metadata) -> u64 {
    0
}

/// The identity key of a reader's private state: the mode, the issuer and the subject (never a
/// credential).
pub(super) fn identity_key(identity: &bicraft_auth::Identity) -> String {
    match &identity.source {
        bicraft_auth::Source::Oidc { issuer } => format!("oidc\u{1}{issuer}\u{1}{}", identity.subject),
        bicraft_auth::Source::Proxy => format!("proxy\u{1}{}", identity.subject),
        bicraft_auth::Source::Token => format!("token\u{1}{}", identity.subject),
    }
}

/// The `file.open` parameters of a reader's call, when it opens a file: `Ok(None)` for a call
/// that opens nothing, `Err` for a batch that opens a file among other steps (a reader's open is
/// private and runs as a call of its own).
pub(super) fn open_params(name: &str, args: &Value) -> Result<Option<Value>, String> {
    let is_open = |id: &str| id == "file.open";
    match name {
        "run_command" => {
            let id = args.get("command").and_then(Value::as_str).unwrap_or_default();
            Ok(is_open(id).then(|| {
                args.get("params")
                    .cloned()
                    .unwrap_or_else(|| Value::Object(Default::default()))
            }))
        }
        "batch" => {
            let steps = args.get("commands").and_then(Value::as_array);
            let opens = steps
                .into_iter()
                .flatten()
                .any(|c| c.get("command").and_then(Value::as_str).is_some_and(is_open));
            if opens {
                Err(
                    "a reader's `file.open` runs as a call of its own (not in a batch): it opens the \
                     file privately for this reader, without changing the workspace's session"
                        .into(),
                )
            } else {
                Ok(None)
            }
        }
        tool => Ok(crate::tools::tool_command(tool)
            .filter(|c| is_open(c))
            .map(|_| args.clone())),
    }
}

/// Copies open in every workspace, and the memory their loads took (`/metrics`).
pub(super) fn copy_totals(state: &State) -> (usize, u64) {
    let views: Vec<Arc<Views>> = state
        .views
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .map(Arc::clone)
        .collect();
    views
        .iter()
        .map(|v| v.copy_stats())
        .fold((0, 0), |(n, b), (vn, vb)| {
            (n.saturating_add(vn), b.saturating_add(vb))
        })
}

/// The session a read view hands to its caller.
pub(super) enum ViewSession<'a> {
    /// Shared with other reads (its read side).
    Shared(&'a Session),
    /// Alone (its write side, or a private session).
    Alone(&'a mut Session),
}

impl ViewSession<'_> {
    pub(super) fn get(&self) -> &Session {
        match self {
            ViewSession::Shared(s) => s,
            ViewSession::Alone(s) => s,
        }
    }
}

/// The editor session as a read view holds it.
enum Held<'a> {
    Read(ReadGuard<'a, Session>),
    Write(WriteGuard<'a, Session>),
}

impl Held<'_> {
    fn get(&self) -> &Session {
        match self {
            Held::Read(g) => g,
            Held::Write(g) => g,
        }
    }

    fn view(&mut self) -> ViewSession<'_> {
        match self {
            Held::Read(g) => ViewSession::Shared(g),
            Held::Write(g) => ViewSession::Alone(g),
        }
    }
}

/// A copy's session as a read holds it.
enum HeldCopy<'a> {
    Read(ReadGuard<'a, Option<Session>>),
    Write(WriteGuard<'a, Option<Session>>),
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A refresh that writes its data file beside a readers' copy changes nothing the copy was read
    /// from, until the file takes its name.
    #[test]
    fn a_file_half_written_does_not_change_the_saved_state() {
        let dir = crate::tempdir::TempDir::new("fingerprint-half");
        let pbi = dir.path().join("Shop.SemanticModel").join(".pbi");
        std::fs::create_dir_all(&pbi).unwrap();
        std::fs::write(dir.path().join("Shop.pbip"), "{}").unwrap();
        let cfg = bicraft_engine::ServerConfig::new(dir.path()).unwrap();
        let spec = Reopen::from_open_params(&cfg, &serde_json::json!({"path": "Shop.pbip"})).unwrap();
        let before = fingerprint(dir.path(), &spec);
        let half = bicraft_env::files::Replacement::begin(&pbi.join("bicraft-data.bin")).unwrap();
        assert!(half.temp_path().exists());
        assert_eq!(fingerprint(dir.path(), &spec), before);
        half.commit(None).unwrap();
        assert_ne!(fingerprint(dir.path(), &spec), before);
    }
}
