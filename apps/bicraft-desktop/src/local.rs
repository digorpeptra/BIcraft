//! A local file or project: an engine session on the worker thread, as `bicraft-cli view` runs it
//! (`apps/bicraft-cli/src/view_cmd.rs`): the page shown is published as soon as its visuals have
//! their data, then the other pages, the files are watched ([`bicraft_engine::watch`]), and what another
//! program changes in them comes in beside the unsaved edits (`file.take_changes`, [`outside`]),
//! clicks run as `view.interact` on the session (reader state only), and the window's buttons run
//! engine commands on it ([`Request::Command`]: pages, Save, Save As, Export). A command that
//! moves the session to another file (Save As, a new project) moves the watcher with it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

use bicraft_engine::watch::{POLL, Watcher, data_pending, visuals_waiting};
use bicraft_engine::{RecoveryConfig, Session, SnapshotLimits, Source, UiLanguage, Writing};
use bicraft_env::timings;
use serde_json::json;

use bicraft_ui::app::with_path;
use bicraft_ui::other_program::Outside;
use bicraft_ui::source::{Link, Loaded, Request, Update};

/// The longest a snapshot computes the shown page's visuals before it is sent with those that are
/// ready, in milliseconds (a visual once started is finished).
const SLICE_MS: u64 = 100;

/// How long nobody asks for anything before what the report shows is kept for its next opening.
const IDLE: Duration = Duration::from_secs(2);

/// How often the unsaved edits that other windows held are looked at.
const LOOK: Duration = Duration::from_secs(1);

/// The sessions open in this process.
static OPEN: AtomicUsize = AtomicUsize::new(0);

/// A session in [`OPEN`].
struct Counted;

impl Counted {
    fn new() -> Self {
        OPEN.fetch_add(1, Ordering::SeqCst);
        Counted
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        OPEN.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The window is closed: waits, `most` at the longest, for the sessions to keep what their reports showed.
pub fn finish(most: Duration) {
    let start = Instant::now();
    while OPEN.load(Ordering::SeqCst) > 0 && start.elapsed() < most {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// What a snapshot brings to the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// The shown page's data, of a file just opened: what its checks find comes with the rest.
    Opened,
    /// The shown page's data.
    Shown,
    /// Every page's.
    Rest,
}

/// What is left to publish: the next part, and the visuals still waiting for their data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Left {
    pub part: Part,
    pub waiting: usize,
}

/// Sends the session's snapshot and images, with the data of `part` that is ready or takes one
/// slice; returns what is left.
pub fn publish(session: &Session, part: Part, seq: &mut u64, link: &Link) -> Option<Left> {
    published(session, part, seq, link, false)
}

/// [`publish`]; `behind`: nothing is sent once the session was stopped.
fn published(session: &Session, part: Part, seq: &mut u64, link: &Link, behind: bool) -> Option<Left> {
    let limits = match part {
        Part::Opened | Part::Shown => SnapshotLimits {
            shown_page_only: true,
            data_budget_ms: SLICE_MS,
            validate: part == Part::Shown,
            last_state: true,
            ..SnapshotLimits::default()
        },
        Part::Rest => SnapshotLimits {
            last_state: true,
            ..SnapshotLimits::default()
        },
    };
    let snap = session.snapshot_with(&limits);
    if behind && session.is_cancelled() {
        // the window asked for something meanwhile: that goes first
        return Some(Left {
            part,
            waiting: usize::MAX,
        });
    }
    let (shown, waiting) = visuals_waiting(&snap);
    let part = if shown > 0 { part } else { Part::Rest };
    let left = data_pending(&snap).then_some(Left { part, waiting });
    send(session, snap, seq, link);
    // once published: the aggregation jobs the snapshot's visuals asked for
    session.background_work();
    left
}

/// [`publish`] of what nobody waits for: it stops when the window asks for something, and what is computed so
/// far is not computed again.
pub fn publish_behind(session: &mut Session, part: Part, seq: &mut u64, link: &Link) -> Option<Left> {
    session.set_cancel(Some(Arc::clone(&link.asked)));
    let left = published(session, part, seq, link, true);
    session.set_cancel(Some(Arc::clone(&link.cancel)));
    left
}

/// A file just opened: its pages without their visuals' data nor what its checks find (a snapshot
/// that runs no query; results already cached are kept, and what an earlier session kept stands in for the
/// others), so the window draws the report while the next ones run the shown page's queries, instead of a
/// blank page until they are all done.
pub fn publish_opened(session: &Session, seq: &mut u64, link: &Link) -> Option<Left> {
    let layout = SnapshotLimits {
        data_budget_ms: 0,
        validate: false,
        last_state: true,
        ..SnapshotLimits::default()
    };
    let snap = session.snapshot_with(&layout);
    let (_, waiting) = visuals_waiting(&snap);
    let left = data_pending(&snap).then_some(Left {
        part: Part::Opened,
        waiting,
    });
    send(session, snap, seq, link);
    left
}

/// Sends `snap` with the session's images.
fn send(session: &Session, snap: serde_json::Value, seq: &mut u64, link: &Link) {
    let assets = session
        .snapshot_assets()
        .into_iter()
        .map(|a| (a.id, a.bytes))
        .collect();
    *seq = seq.saturating_add(1);
    if timings::on() {
        timings::mark(&format!("snapshot {seq} ready"));
    }
    link.send(Update::Snapshot(Loaded {
        snap: Arc::new(snap),
        assets: Arc::new(assets),
        seq: *seq,
    }));
}

/// Opens `path` in `session`; errors go to the window (the file may be half-written: the next
/// change re-reads it). A file without a report (a `.bim`) is no error: its snapshot has no
/// `report` and the Report tab says so; a report that cannot be read is one.
fn open(session: &mut Session, path: &Path, link: &Link) {
    link.send(Update::Status(format!("{}…", path.display())));
    let shown = path.display().to_string();
    timings::mark("file.open starts");
    let mut params = json!({"path": path});
    // read again: the data goes on coming from where the user said
    let given = [
        ("data_root", &session.data_root),
        ("cache_abf", &session.cache_abf),
    ];
    if let Some(o) = params.as_object_mut()
        && session_path(session).as_deref() == Some(path)
    {
        let there = |p: &&PathBuf| p.exists();
        let kept = given
            .iter()
            .filter_map(|(k, p)| Some((*k, p.as_ref().filter(there)?)));
        o.extend(kept.map(|(k, p)| (k.to_string(), json!(p))));
    }
    let opened = session.execute("file.open", &params);
    timings::mark("file.open done");
    match opened {
        Ok(_) => link.send(match &session.report_error {
            Some(why) => Update::Error(with_path(&shown, why)),
            None => Update::Read,
        }),
        Err(e) => link.send(Update::Error(with_path(&shown, &e))),
    }
}

/// When the file another program changed is read again after it did not read, a client still writing it or
/// holding it: sooner first, [`Retry::MOST`] times at most.
#[derive(Default)]
struct Retry {
    at: Option<Instant>,
    done: u32,
}

impl Retry {
    const FIRST: Duration = Duration::from_millis(500);
    const MOST: u32 = 7;

    fn due(&self) -> bool {
        self.at.is_some_and(|at| Instant::now() >= at)
    }

    /// The file did not read: once more later.
    fn failed(&mut self) {
        let wait = Self::FIRST.saturating_mul(1 << self.done.min(Self::MOST));
        self.at = (self.done < Self::MOST)
            .then(|| Instant::now().checked_add(wait))
            .flatten();
        self.done = self.done.saturating_add(1);
    }
}

/// Another program changed the files of `path`: what changed comes into the session, and the window is
/// told; a file imported into a model of its own is read again as long as that model was not edited
/// (`untouched`). Answers what to tell once the session is shown, `None` when nothing changed.
fn outside(
    session: &mut Session,
    path: &Path,
    untouched: bool,
    retry: &mut Retry,
    link: &Link,
) -> Option<Option<Update>> {
    if !session.follows_its_file() {
        *retry = Retry::default();
        return untouched.then(|| {
            open(session, path, link);
            None
        });
    }
    match session.execute("file.take_changes", &json!({})) {
        Ok(v) => {
            *retry = Retry::default();
            link.send(Update::Read);
            let edits = session.dirty || session.report_dirty;
            (v.get("changed") == Some(&json!(true))).then(|| Some(Update::Outside(Outside::In { edits })))
        }
        Err(e) if bicraft_engine::is_clash(&e) => {
            *retry = Retry::default();
            link.send(Update::Read);
            link.send(Update::Outside(Outside::Clash(e)));
            None
        }
        Err(e) => {
            // said once: the tries after it say the same
            if retry.done == 0 {
                link.send(Update::Error(e));
            }
            retry.failed();
            None
        }
    }
}

/// The file the session has open.
fn session_path(session: &Session) -> Option<PathBuf> {
    session.source.as_ref().map(|s| match s {
        Source::Package { path, .. } | Source::Project { path, .. } | Source::Bim { path } => path.clone(),
    })
}

/// Creates the project `<dir>/<name>.pbip` in `session` and returns the path it has open: blank
/// (`project.new`), or converted from a template report (`file.convert`, then `file.open`).
pub fn create(
    session: &mut Session,
    dir: &Path,
    name: &str,
    template: Option<&Path>,
    lang: &str,
) -> Result<PathBuf, String> {
    let target = dir.join(format!("{name}.pbip"));
    match template {
        None => {
            let c = bicraft_ui::actions::project_new(&dir.to_string_lossy(), name, lang);
            session.execute(c.id, &c.params)?;
        }
        Some(t) => {
            session.execute(
                "file.convert",
                &json!({"from": t, "to": target, "format": "pbip-tmdl"}),
            )?;
            session.execute("file.open", &json!({"path": target}))?;
        }
    }
    Ok(session_path(session).unwrap_or(target))
}

/// Runs a local file or project.
pub fn run(path: &Path, lang: &str, journal: Option<RecoveryConfig>, link: &Link) {
    serve(path.to_path_buf(), Start::Open, lang, journal, link);
}

/// Runs a model never saved, recovered from journal `id` of `journal`'s folder into a new,
/// empty session (`recovery.apply {id}`; docs/dev/recovery.md): no file until Save As.
pub fn run_recovered(id: &str, lang: &str, journal: Option<RecoveryConfig>, link: &Link) {
    serve(
        PathBuf::new(),
        Start::Recover(id.to_string()),
        lang,
        journal,
        link,
    );
}

/// Runs report template `id` (`template.new`, in language `lang`) in a new, empty session: no
/// file until Save As.
pub fn run_template(id: &str, lang: &str, journal: Option<RecoveryConfig>, link: &Link) {
    serve(
        PathBuf::new(),
        Start::Template(id.to_string()),
        lang,
        journal,
        link,
    );
}

/// Runs a new project `<dir>/<name>.pbip` (blank, or from `template`).
pub fn run_new(
    dir: &Path,
    name: &str,
    template: Option<&Path>,
    lang: &str,
    journal: Option<RecoveryConfig>,
    link: &Link,
) {
    serve(
        dir.join(format!("{name}.pbip")),
        Start::New((
            dir.to_path_buf(),
            name.to_string(),
            template.map(Path::to_path_buf),
        )),
        lang,
        journal,
        link,
    );
}

/// A project to create: folder, name, template.
type NewProject = (PathBuf, String, Option<PathBuf>);

/// How a source's session starts.
enum Start {
    /// Opens the path.
    Open,
    /// Creates the project.
    New(NewProject),
    /// Recovers the never-saved model of this journal id.
    Recover(String),
    /// Creates a report from this built-in template.
    Template(String),
}

/// `recovery.apply {id}` in an empty session; what did not come back goes to the window.
fn recover(session: &mut Session, id: &str, link: &Link) {
    match session.execute("recovery.apply", &json!({"id": id})) {
        Ok(v) if v.get("complete").and_then(serde_json::Value::as_bool) != Some(true) => {
            let n = |k: &str| v.get(k).and_then(serde_json::Value::as_u64).unwrap_or(0);
            let why = v
                .pointer("/failed/error")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            link.send(Update::Error(format!(
                "recovery.apply: {} / {} edits recovered: {why}",
                n("applied"),
                n("total")
            )));
        }
        Ok(_) => {}
        Err(e) => link.send(Update::Error(format!("recovery.apply: {e}"))),
    }
}

fn serve(mut path: PathBuf, start: Start, lang: &str, journal: Option<RecoveryConfig>, link: &Link) {
    let _open = Counted::new();
    let mut session = Session::new();
    session.ui_language = UiLanguage::parse(lang).unwrap_or_default();
    session.set_last_state();
    // a test's own folder, not the user's: a slow load kept there would answer the next test
    #[cfg(test)]
    if let Some(dir) = path.parent().filter(|d| d.is_absolute()) {
        session.set_kept_folder(dir.join("kept"));
    }
    // unsaved edits are journaled in the per-user recovery folder (docs/dev/recovery.md)
    session.set_recovery(journal);
    // the window's Cancel stops a running DAX query before the queue reaches `dax.cancel`
    session.set_cancel(Some(Arc::clone(&link.cancel)));
    // a table whose rows are not in the file: the window says it loads until the next snapshot
    let loading = Arc::new(AtomicBool::new(false));
    let (told, say) = (Arc::clone(&loading), link.updates());
    session.set_loading(move |table| {
        told.store(true, Ordering::SeqCst);
        say(Update::Loading(table.to_string()));
    });
    // a save or a refresh: how far it is
    let (told, say) = (Arc::clone(&loading), link.updates());
    session.set_writing(move |now| {
        told.store(true, Ordering::SeqCst);
        say(match now {
            Writing::Loading(table) => Update::Loading(table.to_string()),
            Writing::Read(table, rows) => Update::Reading(table.to_string(), rows),
            Writing::Table(table, rows) => Update::Writing(Some((table.to_string(), rows))),
            Writing::File => Update::Writing(None),
            Writing::Drawing(done, of) => Update::Drawing(done, of),
        });
    });
    let mut watcher = Watcher::new(&path, &session);
    match &start {
        Start::New((dir, name, template)) => {
            link.send(Update::Status(format!("{}…", path.display())));
            match create(&mut session, dir, name, template.as_deref(), lang) {
                Ok(p) => path = p,
                Err(e) => link.send(Update::Error(with_path(&path.display().to_string(), &e))),
            }
        }
        Start::Recover(id) => recover(&mut session, id, link),
        Start::Template(id) => {
            if let Err(e) = session.execute("template.new", &json!({"id": id, "lang": lang})) {
                link.send(Update::Error(format!("template.new: {e}")));
            }
        }
        Start::Open => {
            if !path.exists() {
                link.send(Update::Error(format!(
                    "{}: no such file or folder",
                    path.display()
                )));
            }
            open(&mut session, &path, link);
        }
    }
    session.revision = 0;
    if matches!(start, Start::Open) && session.restore_last_state() {
        timings::mark("last state read");
    }
    let mut seq = 0u64;
    let mut left = publish_opened(&session, &mut seq, link);
    link.send(Update::Status(String::new()));
    match start {
        Start::Open => watcher.reloaded(&path, &session),
        _ => watcher = Watcher::new(&path, &session),
    }
    let mut pause = Duration::ZERO;
    let mut looked = Instant::now();
    let mut retry = Retry::default();
    // the revision the last read of the file left
    let mut read = session.revision;
    // when what the report shows is to be kept: some time after the last request
    let mut keep = Instant::now().checked_add(IDLE);
    loop {
        if loading.swap(false, Ordering::SeqCst) {
            link.send(Update::Status(String::new()));
        }
        // the window's requests go first; with none, what is left to publish does not wait
        // (nor do live values that hold no more)
        let live = session
            .live_holds(bicraft_engine::LiveFor::Window)
            .unwrap_or(Duration::MAX);
        let wait = match (left, keep) {
            (Some(_), _) => pause,
            (None, Some(at)) => watcher
                .wait()
                .min(live)
                .min(at.saturating_duration_since(Instant::now())),
            (None, None) => watcher.wait().min(live),
        };
        link.asked.store(false, Ordering::SeqCst);
        let asked = link.requests.recv_timeout(wait);
        if asked.is_ok() {
            watcher.used();
            keep = Instant::now().checked_add(IDLE);
        }
        match asked {
            Ok(Request::Interact(action)) => {
                let r = session.execute("view.interact", &action);
                link.cancel.store(false, Ordering::SeqCst);
                if r.is_ok() {
                    left = publish(&session, Part::Shown, &mut seq, link);
                }
                link.send(Update::Interacted(r));
            }
            Ok(Request::Command { tag, id, params }) => {
                let before = session.revision;
                // (the query view's Cancel is for a query: a save or a refresh has its own Stop)
                let long = bicraft_ui::stop_ui::LONG.contains(&id.as_str());
                let queries = session.set_cancel(None);
                if !long {
                    session.set_cancel(queries.clone());
                }
                // a preview a newer one replaces stops, and what the status bar's Stop is for (their own
                // flag, `CallFlags`)
                let result = session.execute_with_cancel(&id, &params, link.calls.flag(tag));
                session.set_cancel(queries);
                link.calls.done(tag);
                // a Cancel was for this command (or came after it): the next ones run in full
                link.cancel.store(false, Ordering::SeqCst);
                // the session may have moved to another file (Save As, a new project, Open)
                if let Some(p) = session_path(&session) {
                    path = p;
                }
                // (a read, as `file.inspect`, leaves what other programs changed to be noticed)
                if result.is_ok()
                    && session.revision != before
                    && (id.starts_with("file.") || id.starts_with("project."))
                {
                    watcher = Watcher::new(&path, &session);
                }
                // read-only commands change nothing: no new snapshot, no new render
                if session.revision != before {
                    left = publish(&session, Part::Shown, &mut seq, link);
                }
                link.send(Update::Ran { tag, result });
            }
            Ok(Request::Export { tag, .. }) => link.send(Update::Ran {
                tag,
                result: Err(bicraft_ui::source::NO_VIEW_EXPORT.into()),
            }),
            Ok(Request::ListFiles) => link.send(Update::Files(Err(
                "a local file has no server workspace: use Open".into(),
            ))),
            Ok(Request::EmbedTokens { tag, .. }) => link.send(Update::Ran {
                tag,
                result: Err("embed tokens are a BIcraft server's: connect to one".into()),
            }),
            // a recovered model has no file to read again until it is saved
            Ok(Request::Reload) if path.as_os_str().is_empty() => {
                left = publish(&session, Part::Shown, &mut seq, link);
            }
            Ok(Request::Reload) => {
                watcher.reading();
                retry = Retry::default();
                open(&mut session, &path, link);
                read = session.revision;
                left = publish_opened(&session, &mut seq, link);
                watcher.reloaded(&path, &session);
                link.send(Update::Status(String::new()));
            }
            Ok(Request::Changed | Request::Shown(_)) => {}
            Ok(Request::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                let changed = watcher.poll();
                if changed {
                    retry = Retry::default();
                }
                if changed || retry.due() {
                    let untouched = session.revision == read;
                    if let Some(tell) = outside(&mut session, &path, untouched, &mut retry, link) {
                        left = publish_opened(&session, &mut seq, link);
                        link.send(Update::Status(String::new()));
                        if let Some(tell) = tell {
                            link.send(tell);
                        }
                    }
                    read = if untouched { session.revision } else { read };
                    // (the file is another one: so are the values to keep)
                    keep = Instant::now().checked_add(IDLE);
                    watcher.reloaded(&path, &session);
                } else if looked.elapsed() >= LOOK && {
                    looked = Instant::now();
                    session.recovery_look_again()
                } {
                    // the window that had the file open too is gone: its unsaved edits are offered
                    left = publish(&session, Part::Shown, &mut seq, link);
                } else if left.is_none_or(|_| !pause.is_zero())
                    && session.renew_live(bicraft_engine::LiveFor::Window)
                {
                    // (its sources are asked while the page shows what it had)
                    read = if session.same_edits(read) {
                        session.revision
                    } else {
                        read
                    };
                    left = publish_behind(&mut session, Part::Shown, &mut seq, link);
                    pause = Duration::ZERO;
                } else if let Some(l) = left {
                    let next = publish_behind(&mut session, l.part, &mut seq, link);
                    // a visual that stays without data is asked for again, but not in a tight loop
                    pause = if next == left { POLL } else { Duration::ZERO };
                    left = next;
                } else if keep.is_some_and(|at| Instant::now() >= at) {
                    session.keep_last_state();
                    keep = None;
                }
            }
        }
    }
    if keep.is_some() {
        session.keep_last_state();
    }
}
