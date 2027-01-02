//! Where the snapshots come from. The shell starts the source of an [`Origin`]
//! ([`crate::shell::Shell::start_source`]): natively a worker thread (a local file in an engine
//! session, `apps/bicraft-desktop/src/local.rs`, or the blocking client of a BIcraft server,
//! `apps/bicraft-desktop/src/remote.rs`); in the browser a *driven* source, answered as futures on
//! the page's event loop (`apps/bicraft-web/src/web.rs`). Every source speaks the same messages,
//! so the window never blocks on a file read, an evaluation or the network, and everything drawn
//! is shared by both shells.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use serde_json::Value;

/// Snapshot images by id (`docs/dev/viewer.md`, "Images").
pub type Assets = HashMap<String, Arc<[u8]>>;

/// One snapshot of the open report, as the viewer receives it.
#[derive(Clone)]
pub struct Loaded {
    pub snap: Arc<Value>,
    pub assets: Arc<Assets>,
    /// Increases with every snapshot of this source (render cache key).
    pub seq: u64,
}

/// A remote server: base URL (`https://bi.example.com`), workspace id and bearer token (an API
/// token or an OIDC access token; empty on a server without authentication).
#[derive(Clone, PartialEq, Eq)]
pub struct Server {
    pub url: String,
    pub workspace: String,
    pub token: String,
}

impl std::fmt::Debug for Server {
    // never prints the token
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server")
            .field("url", &self.url)
            .field("workspace", &self.workspace)
            .field("token", &if self.token.is_empty() { "" } else { "<set>" })
            .finish()
    }
}

/// What to open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// A file or project; `lang` is the session's UI language (`--lang`).
    Local {
        path: PathBuf,
        lang: String,
    },
    /// A new PBIP project `<dir>/<name>.pbip`, created in a fresh session and then open like a
    /// [`Origin::Local`] one: blank (`project.new`), or from a template report (`file.convert` of a
    /// `.pbit` into the project).
    New {
        dir: PathBuf,
        name: String,
        template: Option<PathBuf>,
        lang: String,
    },
    Remote(Server),
    /// A model never saved, recovered from journal `id` (`recovery.apply {id}`) into a new,
    /// empty session of its own (the desktop's recovery folder, docs/dev/recovery.md): a tab with no
    /// file until Save As. `name` is the model's (the tab's label).
    Recovered {
        id: String,
        name: String,
        lang: String,
    },
    /// Report template `id` (`bicraft_templates`; `template.new {id, lang}`) in a new, empty
    /// session of its own: a tab with no file until Save As. `name` is the template's (the tab's
    /// label), `lang` the session's UI language and the template's.
    Template {
        id: String,
        name: String,
        lang: String,
    },
    /// A file of the page's server workspace (the browser's document tabs): a document view of
    /// its own on the server (`POST …/api/session {file}`), with its own session, snapshot,
    /// event stream and commands.
    Workspace {
        ws: String,
        file: String,
    },
}

impl Origin {
    /// Puts a session of the window's own (not a server's) in UI language `tag`; false for a
    /// server's.
    pub fn set_lang(&mut self, tag: &str) -> bool {
        match self {
            Origin::Local { lang, .. }
            | Origin::New { lang, .. }
            | Origin::Recovered { lang, .. }
            | Origin::Template { lang, .. } => {
                *lang = tag.to_string();
                true
            }
            Origin::Remote(_) | Origin::Workspace { .. } => false,
        }
    }

    /// The name shown in the title bar.
    pub fn label(&self) -> String {
        match self {
            Origin::Local { path, .. } => path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            Origin::New { name, .. } => format!("{name}.pbip"),
            Origin::Remote(s) => format!("{} · {}", s.workspace, host_of(&s.url)),
            Origin::Recovered { name, .. } | Origin::Template { name, .. } => name.clone(),
            Origin::Workspace { file, .. } => file.rsplit('/').next().unwrap_or(file).to_string(),
        }
    }
}

/// The host part of a URL, for labels.
pub fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split('/').next().unwrap_or(rest).to_string()
}

/// The command that stops the running DAX queries (raises [`Link::cancel`] as it is sent).
pub const CANCEL: &str = "dax.cancel";

/// The answer of a source that takes no [`Request::Export`] (the desktop writes its exports
/// where its Save dialog says).
pub const NO_VIEW_EXPORT: &str =
    "this window exports to a file, not to a download: use Export data or Export to PDF and pick where";

/// From the window to the worker.
#[derive(Debug)]
pub enum Request {
    /// A `view.interact` action (`docs/dev/viewer.md`, "What a reader does on a page").
    Interact(Value),
    /// Run an engine command (`crates/engine/src/commands.rs`) on the source's session; the
    /// answer is [`Update::Ran`] with the same `tag`, then the next snapshot.
    Command {
        tag: u64,
        id: String,
        params: Value,
    },
    /// A viewer export of the source's view (`{action: "export_data" | "export_pdf", …}`,
    /// docs/dev/server-mode.md, "Exports from the viewer"): the server runs it under the view's own
    /// state and offers the file, which the browser downloads; nothing is written in the
    /// workspace. The answer is [`Update::Ran`] with the same `tag` (the export's result, with
    /// the file's `name`). Only the browser on a server takes it ([`crate::shell::Shell::view_exports`]).
    Export {
        tag: u64,
        action: Value,
    },
    /// List the files of the source's server workspace (`GET /w/<id>/files/`): [`Update::Files`].
    /// Local files have no workspace (the shell's Open dialog browses the disk).
    ListFiles,
    /// An owner's request about the embed tokens of the server workspace (docs/dev/embedding.md,
    /// "The owner's screen"), sent with this view's token; the answer is [`Update::Ran`] with the
    /// same `tag` (the server's JSON). A local file has no embed tokens.
    EmbedTokens {
        tag: u64,
        call: EmbedCall,
    },
    /// Read the source again.
    Reload,
    /// The remote change feed saw a change (internal).
    Changed,
    /// The document is the one the window shows (`true`), or waits in a tab behind it. A browser
    /// gives a page few connections: a source there keeps one open for the document shown only.
    Shown(bool),
    Stop,
}

/// What an owner asks about embed tokens ([`Request::EmbedTokens`]).
#[derive(Debug, Clone, PartialEq)]
pub enum EmbedCall {
    /// The tokens this server process issued.
    List,
    /// A new token; the body of `POST …/view/embed-token`.
    Issue(Value),
    /// Revoke the token with this id.
    Revoke(String),
}

/// From the worker to the window.
#[derive(Debug)]
pub enum Update {
    /// Work in progress (a status-bar message).
    Status(String),
    /// The rows of this table are loading from their source, for the visuals (a status-bar message).
    Loading(String),
    /// So many rows were read for this table so far (a status-bar message).
    Reading(String, u64),
    /// A save or a refresh writes the rows of this table, so many of them; `None`: it puts the file together (a
    /// status-bar message).
    Writing(Option<(String, usize)>),
    /// An export has drawn so many pages of so many (a status-bar message).
    Drawing(usize, usize),
    Snapshot(Loaded),
    /// An error to show; the last snapshot stays.
    Error(String),
    /// The source read its file whole: the last [`Update::Error`] is over.
    Read,
    /// Another program changed the open file: what became of it.
    Outside(crate::other_program::Outside),
    /// The source lost its server and asks again in `wait_ms` milliseconds; the last snapshot
    /// stays.
    Offline {
        wait_ms: u64,
    },
    /// A server answered: the caller's access (`reader`, `editor`).
    Connected {
        access: String,
    },
    /// The answer to an interaction.
    Interacted(Result<Value, String>),
    /// The answer to [`Request::Command`] `tag`.
    Ran {
        tag: u64,
        result: Result<Value, String>,
    },
    /// The answer to [`Request::ListFiles`].
    Files(Result<Vec<WsFile>, String>),
    /// The server's cap on document views per user (the snapshot's `view.limits`): the window
    /// opens at most that many workspace tabs beside its first one, [`crate::shell::MAX_DOCS`]
    /// tabs at most in all.
    Limits {
        views_per_user: usize,
    },
    /// The caller's access to the report has ended (its embed token or its sign-in is refused):
    /// the window stops showing the report and says so ([`crate::reading::ended_view`]) until the
    /// source connects again ([`Update::Connected`]).
    Ended,
    /// The next snapshot is of a new view, in place of one the server lost (a restart, a workspace
    /// that slept): it opens on the page shown now.
    Reopened,
    /// The source could not start (the server refused the view: a cap, its memory, a busy
    /// workspace): the tab closes and the tab strip says why.
    Refused(String),
}

/// A file of a server workspace, as `GET /w/<id>/files/` lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct WsFile {
    /// Workspace-relative, `/`-separated.
    pub path: String,
    pub size: Option<u64>,
    /// RFC 3339, as the server writes it.
    pub modified: String,
}

impl std::fmt::Debug for Loaded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loaded").field("seq", &self.seq).finish()
    }
}

/// The snapshot format this window reads (`version`): a server's newer one still shows, without
/// what the window does not know, and the title row says so.
pub const SNAPSHOT_VERSION: u64 = 1;

/// Wakes the window up (egui's `request_repaint`).
pub type Notify = Arc<dyn Fn() + Send + Sync>;

/// The command a newer one replaces: it stops when nobody waits for its answer.
const REPLACED: &str = "query.preview";

/// The DAX query view's query: its Cancel stops that one, wherever it runs.
const QUERY: &str = "dax.evaluate";

/// Whether one may stop command `id` while it runs: it gets its own cancel flag when sent.
fn stoppable(id: &str) -> bool {
    is_read(id) || crate::stop_ui::LONG.contains(&id)
}

/// Whether what command `id` gives is of use to the window alone: it stops once the window has gone.
fn is_read(id: &str) -> bool {
    [REPLACED, QUERY].contains(&id)
}

/// Flags kept at most (a source that never runs its commands, the oldest dropped).
const MAX_CALL_FLAGS: usize = 64;

/// The cancel flags of the commands sent that may be stopped, by tag (G221): the window raises one to
/// stop that command only ([`Worker::cancel_call`]), a preview a newer one replaces, a refresh; a worker that
/// runs the engine on its thread hands it to the session for that command
/// (`Session::execute_with_cancel`), one that asks a server closes that command's connection, which
/// stops it there (docs/dev/web-deployment.md); both forget it after ([`CallFlags::done`]).
#[derive(Clone, Default)]
pub struct CallFlags(Arc<std::sync::Mutex<Vec<CallFlag>>>);

/// A sent command's tag, its cancel flag, and whether it is for nobody once its window has gone: a save
/// goes on.
type CallFlag = (u64, Arc<AtomicBool>, bool);

impl CallFlags {
    fn with<R>(&self, f: impl FnOnce(&mut Vec<CallFlag>) -> R) -> R {
        let mut g = match self.0.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        f(&mut g)
    }

    fn open(&self, tag: u64, shown: bool) {
        self.with(|v| {
            if v.len() >= MAX_CALL_FLAGS {
                v.remove(0);
            }
            v.push((tag, Arc::new(AtomicBool::new(false)), shown));
        });
    }

    fn raise(&self, tag: u64) {
        self.with(|v| {
            if let Some((_, f, _)) = v.iter().find(|(t, ..)| *t == tag) {
                f.store(true, Ordering::SeqCst);
            }
        });
    }

    /// Command `tag`'s own cancel flag, when it has one.
    pub fn flag(&self, tag: u64) -> Option<Arc<AtomicBool>> {
        self.with(|v| v.iter().find(|(t, ..)| *t == tag).map(|(_, f, _)| Arc::clone(f)))
    }

    /// The commands not answered yet that are for the window alone.
    fn tags(&self) -> Vec<u64> {
        self.with(|v| v.iter().filter(|(.., shown)| *shown).map(|(t, ..)| *t).collect())
    }

    /// Command `tag` has answered: its flag is forgotten.
    pub fn done(&self, tag: u64) {
        self.with(|v| v.retain(|(t, ..)| *t != tag));
    }
}

/// The worker's side of the channels.
pub struct Link {
    pub requests: Receiver<Request>,
    /// For the worker's own helpers (the remote change feed).
    pub requests_tx: Sender<Request>,
    /// Raised by the window, out of turn, when it sends `dax.cancel`: a worker that runs the
    /// engine on its thread hands it to the session (`Session::set_cancel`) so the running query
    /// stops before the command's turn comes, and lowers it after each command.
    pub cancel: Arc<AtomicBool>,
    /// Raised by the window once it has sent a request: a worker that loads what nobody waits for stops there,
    /// and lowers it before it goes on.
    pub asked: Arc<AtomicBool>,
    /// The cancel flags of the commands that may be stopped one by one ([`CallFlags`]).
    pub calls: CallFlags,
    updates: Sender<Update>,
    notify: Notify,
}

impl Link {
    /// Does `also` at each update sent, before the window is woken up: what a shell needs for its window to be
    /// drawn (the browser's holds back the frames nobody waits for).
    pub fn with_notice(mut self, also: impl Fn() + Send + Sync + 'static) -> Self {
        let notify = self.notify;
        self.notify = Arc::new(move || {
            also();
            notify();
        });
        self
    }

    pub fn send(&self, u: Update) {
        let _ = self.updates.send(u);
        (self.notify)();
    }

    /// Sends updates from the worker's other threads: what a file being opened has so far, or the
    /// remote change feed saying when it tries its server again while the worker waits for requests.
    pub fn updates(&self) -> impl Fn(Update) + Send + Sync + use<> {
        let (updates, notify) = (self.updates.clone(), Arc::clone(&self.notify));
        move |u| {
            let _ = updates.send(u);
            notify();
        }
    }
}

/// A data source the shell drives itself instead of a worker thread: the browser shell
/// (`apps/bicraft-web`, docs/dev/interface.md, "Snapshots and commands"), where there are no threads and no blocking
/// sockets. It is
/// handed each request as the window sends it and answers through its [`Link`] (whose `requests`
/// receiver it does not need).
pub trait Driver {
    fn request(&self, r: Request);

    /// The window raised the cancel flag of command `tag` ([`Worker::cancel_call`]): a source that
    /// can stop it does, and answers that it was cancelled.
    fn cancel(&self, _tag: u64) {}
}

/// A started source.
pub enum Running {
    /// A worker thread reading [`Link::requests`] (native shells).
    #[cfg(not(target_arch = "wasm32"))]
    Thread,
    /// A source the shell drives.
    Driven(Box<dyn Driver>),
    /// The source could not start (it said why through its link).
    Failed,
}

/// Starts the source of an origin (the shell's).
pub type StartSource = Box<dyn Fn(Origin, Link) -> Running>;

/// Runs `run` on a worker thread named `bicraft-source`; a panic in it (the engine, the client)
/// becomes an error in the window instead of taking it down.
#[cfg(not(target_arch = "wasm32"))]
pub fn spawn(link: Link, run: impl FnOnce(&Link) + Send + 'static) -> Running {
    let thread = std::thread::Builder::new().name("bicraft-source".into());
    let spawned = bicraft_env::threads::let_go(thread, move || {
        let updates = link.updates.clone();
        let notify = Arc::clone(&link.notify);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&link)));
        if r.is_err() {
            let _ = updates.send(Update::Error("internal error: a fault of BIcraft stopped the reading of this document; save it, close it and open \
                     it again"
                        .into()));
            notify();
        }
    });
    match spawned {
        Ok(()) => Running::Thread,
        Err(_) => Running::Failed,
    }
}

/// A running source.
pub struct Worker {
    tx: Sender<Request>,
    cancel: Arc<AtomicBool>,
    asked: Arc<AtomicBool>,
    calls: CallFlags,
    rx: Receiver<Update>,
    running: Running,
    /// What the source was last told by [`Worker::set_shown`].
    shown: std::cell::Cell<Option<bool>>,
}

impl Worker {
    /// Starts the source of `origin` with the shell's `start`.
    pub fn start(origin: Origin, notify: Notify, start: &StartSource) -> Worker {
        let (tx, requests) = channel();
        let (updates, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let asked = Arc::new(AtomicBool::new(false));
        let calls = CallFlags::default();
        let link = Link {
            requests,
            requests_tx: tx.clone(),
            cancel: Arc::clone(&cancel),
            asked: Arc::clone(&asked),
            calls: calls.clone(),
            updates,
            notify,
        };
        let running = start(origin, link);
        Worker {
            tx,
            cancel,
            asked,
            calls,
            rx,
            running,
            shown: std::cell::Cell::new(None),
        }
    }

    /// Tells the source whether its document is the one shown, when that changes.
    pub fn set_shown(&self, shown: bool) {
        if self.shown.replace(Some(shown)) != Some(shown) {
            self.send(Request::Shown(shown));
        }
    }

    pub fn send(&self, r: Request) {
        let waits = !matches!(r, Request::Shown(_));
        if let Request::Command { id, tag, .. } = &r {
            if id == CANCEL {
                self.cancel.store(true, Ordering::SeqCst);
            }
            if stoppable(id) {
                self.calls.open(*tag, is_read(id));
            }
        }
        if let Request::Export { tag, .. } = &r {
            self.calls.open(*tag, true);
        }
        match &self.running {
            Running::Driven(d) => d.request(r),
            _ => {
                let _ = self.tx.send(r);
                // (after the request: whoever sees the flag finds it)
                if waits {
                    self.asked.store(true, Ordering::SeqCst);
                }
            }
        }
    }

    /// Stops command `tag` ([`stoppable`]) if it is still waiting or running: it answers
    /// that it was cancelled. A source that cannot stop it runs it to its end.
    pub fn cancel_call(&self, tag: u64) {
        self.calls.raise(tag);
        if let Running::Driven(d) = &self.running {
            d.cancel(tag);
        }
    }

    /// The updates received since the last call.
    pub fn poll(&self) -> Vec<Update> {
        self.rx.try_iter().collect()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // nobody waits for them any more
        for tag in self.calls.tags() {
            self.cancel_call(tag);
        }
        if let Running::Driven(d) = &self.running {
            d.request(Request::Stop);
        }
        // a worker thread stuck in a long evaluation or a network call ends on its own (detached)
        let _ = self.tx.send(Request::Stop);
        self.asked.store(true, Ordering::SeqCst);
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    /// A driven source that never answers: the commands it was told to stop.
    struct Asked(Arc<std::sync::Mutex<Vec<u64>>>);

    impl Driver for Asked {
        fn request(&self, _: Request) {}

        fn cancel(&self, tag: u64) {
            self.0.lock().unwrap().push(tag);
        }
    }

    /// The browser's source has no thread to see a flag raised: it is told, for the command
    /// stopped only, and for the previews still running when the tab closes, not for a save.
    #[test]
    fn a_driven_source_is_told_which_command_to_stop() {
        let stopped = Arc::new(std::sync::Mutex::new(Vec::new()));
        let s = Arc::clone(&stopped);
        let start: StartSource = Box::new(move |_, _| Running::Driven(Box::new(Asked(Arc::clone(&s)))));
        let origin = Origin::Workspace {
            ws: "a".into(),
            file: "f".into(),
        };
        let w = Worker::start(origin, Arc::new(|| {}), &start);
        let sent = [
            (1, "query.preview"),
            (2, "query.preview"),
            (3, "model.summary"),
            (4, "file.save"),
            (5, "dax.evaluate"),
        ];
        for (tag, id) in sent {
            w.send(Request::Command {
                tag,
                id: id.into(),
                params: Value::Null,
            });
        }
        w.cancel_call(1);
        assert_eq!(*stopped.lock().unwrap(), vec![1]);
        w.calls.done(1);
        drop(w);
        assert_eq!(*stopped.lock().unwrap(), vec![1, 2, 5]);
    }

    #[test]
    fn labels_and_secrets() {
        let o = Origin::Local {
            path: PathBuf::from("x").join("Sales.pbix"),
            lang: "en".into(),
        };
        assert_eq!(o.label(), "Sales.pbix");
        let s = Server {
            url: "https://bi.example.com/".into(),
            workspace: "sales".into(),
            token: "bct_secret".into(),
        };
        assert_eq!(Origin::Remote(s.clone()).label(), "sales · bi.example.com");
        assert!(!format!("{s:?}").contains("secret"));
        assert_eq!(host_of("http://127.0.0.1:8080/w"), "127.0.0.1:8080");
    }
}
