//! What the open file was on the disk when the session read or wrote it last, so a save does not
//! write over what another program saved since (Power BI Desktop, another BIcraft, a
//! synchronising client).
//!
//! Role: compare path

use std::collections::HashSet;
use std::path::PathBuf;

use bicraft_env::changes::Recovered;
use bicraft_pbip::DaxQueries;
use serde_json::{Value, json};

use crate::recovery::{Identity, identity, identity_and_files, key_path};
use crate::{Session, Source};

/// The file and what it was. For another file than the open one, nothing is known.
#[derive(Debug, Clone)]
pub(crate) struct Seen {
    key: PathBuf,
    identity: Identity,
    /// The DAX queries and the TMDL scripts it held ([`note_tabs`]).
    pub(crate) tabs: [Option<DaxQueries>; 2],
    /// The copies of a conflict in the project ([`conflict_copies`]).
    copies: Vec<String>,
    /// The rows a project keeps beside its model ([`rows_now`]).
    rows: Rows,
}

impl Seen {
    /// What the file was, when it is `source`'s.
    pub(crate) fn identity_of(&self, source: &Source) -> Option<&Identity> {
        (self.key == key_path(source)).then_some(&self.identity)
    }

    /// Whether the two have the same files.
    pub(crate) fn same_files(&self, other: &Seen) -> bool {
        self.identity == other.identity
    }

    /// `source` as it is now; `None` when it cannot be read.
    pub(crate) fn now(source: &Source) -> Option<Seen> {
        let (identity, files) = identity_and_files(source).ok()?;
        Some(Seen {
            key: key_path(source),
            identity,
            tabs: [None, None],
            copies: conflict_copies(&files),
            rows: rows_now(source),
        })
    }
}

/// The size and time of each file of [`row_files`] that is there.
type Rows = Vec<Option<(u64, u64)>>;

/// The files a project's rows are read from: Desktop's cache and BIcraft's.
pub(crate) fn row_files(project: &bicraft_pbip::Project) -> Vec<PathBuf> {
    let dir = project.semantic_model.as_ref().map(|d| d.join(".pbi"));
    let files = ["cache.abf", crate::SNAPSHOT_FILE];
    dir.into_iter().flat_map(|d| files.map(|f| d.join(f))).collect()
}

fn rows_now(source: &Source) -> Rows {
    let Source::Project { project, .. } = source else {
        return Rows::new();
    };
    let of = |p: PathBuf| {
        let m = std::fs::metadata(p).ok()?;
        Some((m.len(), crate::recovery::mtime_ms(&m)))
    };
    row_files(project).into_iter().map(of).collect()
}

/// The session reads the rows as they are now: a command that may have changed them ran, or another
/// program did. Answers whether they are others than those it read last.
pub(crate) fn note_rows(s: &mut Session) -> bool {
    let (Some(source), Some(seen)) = (&s.source, &mut s.disk) else {
        return false;
    };
    let now = rows_now(source);
    let other = seen.rows != now;
    seen.rows = now;
    other
}

/// The session has just written its file.
pub(crate) fn wrote(s: &mut Session) {
    s.disk = s.source.as_ref().and_then(Seen::now);
    note_tabs(s);
}

/// The query and script tabs without unsaved text are those of the file, just read or written.
pub(crate) fn note_tabs(s: &mut Session) {
    let tabs = [&s.dax_queries, &s.tmdl_scripts].map(|t| (!t.dirty).then(|| t.queries.clone()));
    if let Some(seen) = &mut s.disk {
        seen.tabs = tabs;
    }
}

/// How the file on the disk stands to the one the session read.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum State {
    Same,
    /// It is not there any more.
    Gone,
}

/// Refuses to write over a file that changed since the session read or wrote it.
pub(crate) fn check(seen: Option<&Seen>, source: &Source) -> Result<State, String> {
    let Some(before) = seen.and_then(|seen| seen.identity_of(source)) else {
        return Ok(State::Same);
    };
    let shown = crate::commands::source_path(source).display();
    match identity(source) {
        Ok(now) if now == *before => Ok(State::Same),
        Ok(_) => Err(format!(
            "{shown} changed on the disk since it was opened: another program saved or replaced it. \
             Nothing was saved, so its changes are not lost, and your edits are still in this session: \
             bring its changes in beside them (file.take_changes) and save again, save them under another \
             name (file.save_as), or pass \"overwrite\": true to file.save to \
             write over the changed file"
        )),
        Err(_) if matches!(source, Source::Project { .. }) => Err(format!(
            "{shown} is not there any more: the project was moved, renamed or deleted since it was \
             opened. Nothing was saved, and your edits are still in this session: save them with \
             file.save_as"
        )),
        Err(_) => Ok(State::Gone),
    }
}

/// A project's files stay as they are for the lock's lifetime, if every program that saves them waits for its
/// turn. (A file is replaced whole: nothing to hold.)
fn held(source: &Source) -> Option<bicraft_env::files::Lock> {
    use bicraft_env::files::{WAIT, lock_shared};
    match source {
        Source::Project { project, .. } => lock_shared(&project.root, WAIT).ok(),
        _ => None,
    }
}

/// [`check`] outside of a save, never in the middle of another process's. Not for a thread that holds the
/// project.
pub(crate) fn check_between_saves(seen: Option<&Seen>, source: &Source) -> Result<State, String> {
    let _held = held(source);
    check(seen, source)
}

/// Whether the file is another one than the session read or wrote last; `Err`: it is not there.
pub(crate) fn differs(seen: Option<&Seen>, source: &Source) -> Result<bool, String> {
    let Some(before) = seen.and_then(|seen| seen.identity_of(source)) else {
        return Ok(false);
    };
    let _held = held(source);
    match identity(source) {
        Ok(now) => Ok(now != *before),
        Err(_) => Err(format!(
            "{} is not there any more: it was moved, renamed or deleted since it was opened. This session \
             keeps what it had: save it with file.save_as",
            crate::commands::source_path(source).display()
        )),
    }
}

/// Whether another program changed the file since the session read or wrote it.
pub(crate) fn changed(seen: Option<&Seen>, source: &Source) -> bool {
    check(seen, source).is_err()
}

/// The warning of a file written again where it had gone.
pub(crate) fn written_again(source: &Source) -> String {
    format!(
        "{} was not there any more (moved, renamed or deleted by another program): it was written again",
        crate::commands::source_path(source).display()
    )
}

/// The changes of a project's save as the recovery journal notes them.
pub(crate) fn noted(files: &[bicraft_env::changes::Planned]) -> Value {
    files
        .iter()
        .map(|f| match f.content {
            Some((size, sum)) => json!({"path": f.path, "size": size, "sum": sum}),
            None => json!({"path": f.path, "gone": true}),
        })
        .collect()
}

/// What the user is told when a save that was interrupted has been dealt with at the opening: the
/// kind of note (`import_notes.rs` of the UI has its words) and its text.
pub(crate) fn interrupted(done: &Recovered) -> (&'static str, String) {
    match done {
        Recovered::Finished => (
            "save_finished",
            "the last save of this project was interrupted (the program or the machine stopped): it was \
             finished now, and all of it is in the project"
                .into(),
        ),
        Recovered::Undone => (
            "save_undone",
            "the last save of this project failed part-way: the project is back as it was before that save"
                .into(),
        ),
        Recovered::Dropped => (
            "save_dropped",
            "the last save of this project was interrupted before it changed any file: the project is as \
             it was before that save"
                .into(),
        ),
        Recovered::KeptAside(dir) => (
            "save_kept",
            format!(
                "the last save of this project was interrupted, and its files changed since: they were \
                 left as they are, and what the save was writing is kept in the folder {}",
                dir.file_name().unwrap_or_default().to_string_lossy()
            ),
        ),
    }
}

/// Most copies named.
const MAX_COPIES: usize = 10;
/// The TMDL files of one name in every model: beside them, `model-LAPTOP.tmdl` is no table's.
const TMDL_FILES: &[&str] = &[
    "database",
    "model",
    "relationships",
    "expressions",
    "functions",
    "dataSources",
];

/// The files of a project, relative to it, that are named as a synchronised folder names the copy it keeps
/// when two machines changed a file: `page-LAPTOP.json`, `page (1).json`, `page (Ana's conflicted copy).json`
/// beside `page.json`. (A table's copy makes the model unreadable, which names both files.)
fn conflict_copies(files: &[(String, u64, u64)]) -> Vec<String> {
    let names: HashSet<&str> = files.iter().map(|f| f.0.as_str()).collect();
    let copy = |path: &&str| {
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        let Some((stem, ext)) = name.rsplit_once('.') else {
            return false;
        };
        let fixed = match ext.to_ascii_lowercase().as_str() {
            "json" => !dir.split('/').any(|d| d.eq_ignore_ascii_case("StaticResources")),
            "pbir" | "pbism" | "bim" => true,
            "tmdl" => dir.ends_with("/definition") && TMDL_FILES.iter().any(|f| stem.starts_with(f)),
            _ => false,
        };
        let original = |at: usize| {
            let kept = stem.get(..at).unwrap_or_default();
            !kept.is_empty() && names.contains(format!("{dir}/{kept}.{ext}").as_str())
        };
        fixed && (stem.match_indices('-').chain(stem.match_indices(" ("))).any(|(at, _)| original(at))
    };
    let found = files.iter().map(|f| f.0.as_str()).filter(copy);
    found.take(MAX_COPIES).map(str::to_string).collect()
}

/// What the user is told of those copies.
fn copies_kept(copies: &[String]) -> String {
    format!(
        "a synchronised folder kept copies of files changed on two machines, and somebody's work may be in \
         them: {}. Compare each with the file beside it, then remove it",
        copies.join(", ")
    )
}

/// What an opening says of the project's files: a save that was interrupted, copies of a conflict.
pub(crate) fn opened_with(s: &Session, done: Option<&Recovered>) -> Vec<String> {
    let copies = s.disk.as_ref().map(|d| d.copies.as_slice()).unwrap_or_default();
    let done = done.map(|d| interrupted(d).1);
    done.into_iter()
        .chain((!copies.is_empty()).then(|| copies_kept(copies)))
        .collect()
}

/// The same as the window shows it (`Session::import_notes`).
pub(crate) fn shown_note(s: &Session, done: Option<&Recovered>) -> Option<Value> {
    let source = s.source.as_ref()?;
    let mut notes = Vec::new();
    if let Some(done) = done {
        let (kind, text) = interrupted(done);
        let mut note = json!({"kind": kind, "text": text});
        if let (Recovered::KeptAside(dir), Some(o)) = (done, note.as_object_mut()) {
            let folder = dir.file_name().unwrap_or_default().to_string_lossy();
            o.insert("folder".into(), json!(folder));
        }
        notes.push(note);
    }
    let copies = s.disk.as_ref().map(|d| d.copies.as_slice()).unwrap_or_default();
    if !copies.is_empty() {
        notes.push(
            json!({"kind": "conflict_copies", "text": copies_kept(copies), "files": copies.join(", ")}),
        );
    }
    if notes.is_empty() {
        return None;
    }
    Some(json!({
        "file": crate::commands::source_path(source).file_name().unwrap_or_default().to_string_lossy(),
        "format": "pbip",
        "notes": notes,
        "more_notes": 0,
        "unread": [],
        "more_unread": 0,
    }))
}
