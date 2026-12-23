//! A local file or project: an engine session on the worker thread, as `bicraft-cli view` runs it
//! (`apps/bicraft-cli/src/view_cmd.rs`): the page shown is published as soon as its visuals have
//! their data, then the other pages, the files are watched ([`bicraft_engine::watch`]) and re-read when they change,
//! clicks run as `view.interact` on the session (reader state only), and the window's buttons run
//! engine commands on it ([`Request::Command`]: pages, Save, Save As, Export). A command that
//! moves the session to another file (Save As, a new project) moves the watcher with it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

use bicraft_engine::watch::{POLL, Watcher, data_pending, visuals_waiting};
use bicraft_engine::{RecoveryConfig, Session, SnapshotLimits, Source, UiLanguage};
use bicraft_env::timings;
use serde_json::json;

use bicraft_ui::app::with_path;
use bicraft_ui::source::{Link, Loaded, Request, Update};

/// The longest a snapshot computes the shown page's visuals before it is sent with those that are
/// ready, in milliseconds (a visual once started is finished).
const SLICE_MS: u64 = 100;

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
    let limits = match part {
        Part::Opened | Part::Shown => SnapshotLimits {
            shown_page_only: true,
            data_budget_ms: SLICE_MS,
            validate: part == Part::Shown,
            ..SnapshotLimits::default()
        },
        Part::Rest => SnapshotLimits::default(),
    };
    let snap = session.snapshot_with(&limits);
    let (shown, waiting) = visuals_waiting(&snap);
    let part = if shown > 0 { part } else { Part::Rest };
    let left = data_pending(&snap).then_some(Left { part, waiting });
    send(session, snap, seq, link);
    // once published: the aggregation jobs the snapshot's visuals asked for
    session.background_work();
    left
}

/// A file just opened: its pages without their visuals' data nor what its checks find (a snapshot
/// that runs no query; results already cached are kept), so the window draws the report while the
/// next one runs the shown page's queries, instead of a blank page until they are all done.
pub fn publish_opened(session: &Session, seq: &mut u64, link: &Link) -> Option<Left> {
    let layout = SnapshotLimits {
        data_budget_ms: 0,
        validate: false,
        ..SnapshotLimits::default()
    };
    let snap = session.snapshot_with(&layout);
    let pending = data_pending(&snap);
    send(session, snap, seq, link);
    pending
        .then(|| publish(session, Part::Opened, seq, link))
        .flatten()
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
    let opened = session.execute("file.open", &json!({"path": path}));
    timings::mark("file.open done");
    match opened {
        Ok(_) => {
            if let Some(why) = &session.report_error {
                link.send(Update::Error(with_path(&shown, why)));
            }
        }
        Err(e) => link.send(Update::Error(with_path(&shown, &e))),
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
) -> Result<PathBuf, String> {
    let target = dir.join(format!("{name}.pbip"));
    match template {
        None => {
            session.execute("project.new", &json!({"dir": dir, "name": name}))?;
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
/// empty session (`recovery.apply {id}`; docs/recovery.md): no file until Save As.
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
    let mut session = Session::new();
    session.ui_language = UiLanguage::parse(lang).unwrap_or_default();
    // unsaved edits are journaled in the per-user recovery folder (docs/recovery.md)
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
    match &start {
        Start::New((dir, name, template)) => {
            link.send(Update::Status(format!("{}…", path.display())));
            match create(&mut session, dir, name, template.as_deref()) {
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
    let mut seq = 0u64;
    let mut left = publish_opened(&session, &mut seq, link);
    link.send(Update::Status(String::new()));
    let mut watcher = Watcher::new(&path, &session);
    let mut pause = Duration::ZERO;
    loop {
        if loading.swap(false, Ordering::SeqCst) {
            link.send(Update::Status(String::new()));
        }
        // the window's requests go first; with none, what is left to publish does not wait
        let wait = if left.is_some() { pause } else { POLL };
        match link.requests.recv_timeout(wait) {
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
                // a preview a newer one replaces stops (its own flag, `CallFlags`)
                let result = session.execute_with_cancel(&id, &params, link.calls.flag(tag));
                link.calls.done(tag);
                // a Cancel was for this command (or came after it): the next ones run in full
                link.cancel.store(false, Ordering::SeqCst);
                // the session may have moved to another file (Save As, a new project, Open)
                if let Some(p) = session_path(&session) {
                    path = p;
                }
                if result.is_ok() && (id.starts_with("file.") || id.starts_with("project.")) {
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
                open(&mut session, &path, link);
                left = publish_opened(&session, &mut seq, link);
                watcher.reloaded(&path, &session);
                link.send(Update::Status(String::new()));
            }
            Ok(Request::Changed) => {}
            Ok(Request::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {
                if watcher.poll() {
                    open(&mut session, &path, link);
                    left = publish_opened(&session, &mut seq, link);
                    watcher.reloaded(&path, &session);
                    link.send(Update::Status(String::new()));
                } else if let Some(l) = left {
                    let next = publish(&session, l.part, &mut seq, link);
                    // a visual that stays without data is asked for again, but not in a tight loop
                    pause = if next == left { POLL } else { Duration::ZERO };
                    left = next;
                }
            }
        }
    }
}
