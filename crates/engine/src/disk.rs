//! What the open file was on the disk when the session read or wrote it last, so a save does not
//! write over what another program saved since (Power BI Desktop, another BIcraft, a
//! synchronising client).
//!
//! Role: compare path

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use bicraft_env::changes::Recovered;
use bicraft_env::placed::{self, Placed};
use bicraft_pbip::{DaxQueries, Project};
use serde_json::{Value, json};

use crate::recovery::{
    Files, Identity, beside, identity, identity_and_files, identity_of_file, identity_of_files, key_path,
    time_ms,
};
use crate::{Session, Source};

/// The file and what it was. For another file than the open one, nothing is known.
#[derive(Debug, Clone)]
pub(crate) struct Seen {
    key: PathBuf,
    identity: Identity,
    /// The files of a project ([`identity_and_files`]).
    files: Files,
    /// What tells a file from another one of its size and time ([`placed::print`]), by its path: those whose
    /// time says too little ([`fresh`]), and a package, for which it costs nothing.
    prints: BTreeMap<PathBuf, u64>,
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
        let of = |path: &Path| Some((path.to_path_buf(), placed::print(path)?));
        let prints = match source {
            Source::Package { path, .. } => of(path).into_iter().collect(),
            Source::Bim { path } => {
                let time = std::fs::metadata(path).map_or(0, |m| crate::recovery::mtime_ms(&m));
                of(path).filter(|_| fresh(time)).into_iter().collect()
            }
            Source::Project { project, .. } => {
                let young = files.iter().filter(|(_, _, time)| fresh(*time));
                young
                    .filter_map(|(rel, ..)| of(&project.root.join(rel)))
                    .collect()
            }
        };
        Some(Seen {
            key: key_path(source),
            identity,
            tabs: [None, None],
            copies: conflict_copies(&files),
            files,
            prints,
            rows: rows_now(source),
        })
    }

    /// Whether the files of one size and time hold what they held.
    fn holds(&self) -> bool {
        self.prints
            .iter()
            .all(|(path, print)| placed::print(path) == Some(*print))
    }

    /// `files` were written, or removed, by this session: `source` is what it was but for them. What another
    /// program did there since is not looked at, and so is a change to the next save.
    fn place(&mut self, source: &Source, files: &[Placed]) {
        for Placed { path, now } in files {
            let print = now.and_then(|n| n.print);
            let known = now.map(|n| (n.len, time_ms(n.modified)));
            match source {
                Source::Package { path: open, .. } | Source::Bim { path: open } => {
                    let Some((len, time)) = known.filter(|_| same_path(path, open)) else {
                        continue;
                    };
                    let kind = match source {
                        Source::Bim { .. } => "bim",
                        _ => "package",
                    };
                    self.identity = identity_of_file(kind, len, time);
                    self.prints = print.map(|p| (open.clone(), p)).into_iter().collect();
                }
                Source::Project { project, .. } => {
                    let row = row_files(project).iter().position(|r| same_path(r, path));
                    if let Some(row) = row.and_then(|n| self.rows.get_mut(n)) {
                        *row = known;
                    }
                    let Some(rel) = counted(project, path) else {
                        continue;
                    };
                    self.files.retain(|f| f.0 != rel);
                    let at = project.root.join(&rel);
                    self.prints.remove(&at);
                    if let Some((len, time)) = known {
                        self.files.push((rel, len, time));
                        self.prints.extend(print.map(|p| (at, p)));
                    }
                }
            }
        }
        if matches!(source, Source::Project { .. }) {
            self.files.sort();
            self.identity = identity_of_files(&self.files);
            self.copies = conflict_copies(&self.files);
        }
    }
}

/// Whether a file of this time could be written again without its time changing: some disks count in steps of two
/// seconds, and a clock may have been put back since.
fn fresh(time: u64) -> bool {
    const STEP: Duration = Duration::from_secs(3);
    let step = SystemTime::now().checked_sub(STEP);
    time >= time_ms(step)
}

/// Whether both are one path, however each is given.
fn same_path(a: &Path, b: &Path) -> bool {
    a == b || matches!((std::path::absolute(a), std::path::absolute(b)), (Ok(a), Ok(b)) if a == b)
}

/// The path, from the project's folder, of a file that counts among its own (`identity_and_files`).
fn counted(project: &Project, path: &Path) -> Option<String> {
    let absolute = |p: &Path| std::path::absolute(p).ok();
    let path = absolute(path)?;
    let mut items = [&project.semantic_model, &project.report].into_iter().flatten();
    let inside = items.find_map(|item| path.strip_prefix(absolute(item)?).ok())?;
    let link = path.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink());
    if link || inside.iter().any(beside) {
        return None;
    }
    let rel = path.strip_prefix(absolute(&project.root)?).ok()?;
    Some(rel.to_string_lossy().replace('\\', "/"))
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

/// The session has just written these files, those of its source among them. They are noted as it wrote them:
/// what is there by now may be another program's.
pub(crate) fn wrote(s: &mut Session, files: &[Placed]) {
    let Some(source) = &s.source else {
        s.disk = None;
        return;
    };
    let key = key_path(source);
    let before = s.disk.take().filter(|seen| seen.key == key);
    let ours = |f: &Placed| match source {
        Source::Package { path, .. } | Source::Bim { path } => same_path(&f.path, path),
        Source::Project { project, .. } => counted(project, &f.path).is_some(),
    };
    s.disk = match before {
        None if !files.iter().any(ours) => Seen::now(source),
        // (another file than before: all that is in it was just written)
        before => {
            let mut seen = before.unwrap_or_else(|| Seen {
                key,
                identity: identity_of_file("", 0, 0),
                files: Files::new(),
                prints: BTreeMap::new(),
                tabs: [None, None],
                copies: Vec::new(),
                rows: rows_now(source),
            });
            seen.place(source, files);
            Some(seen)
        }
    };
    note_tabs(s);
}

/// The file saved now is another one than before, even under the same name.
pub(crate) fn wrote_new(s: &mut Session, files: &[Placed]) {
    s.disk = None;
    wrote(s, files);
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
    let Some((seen, before)) = seen.and_then(|seen| Some((seen, seen.identity_of(source)?))) else {
        return Ok(State::Same);
    };
    let shown = crate::commands::source_path(source).display();
    match identity(source) {
        Ok(now) if now == *before && seen.holds() => Ok(State::Same),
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
    let Some((seen, before)) = seen.and_then(|seen| Some((seen, seen.identity_of(source)?))) else {
        return Ok(false);
    };
    let _held = held(source);
    match identity(source) {
        Ok(now) => Ok(now != *before || !seen.holds()),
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

/// What the opening of a file in a session of a command's own says of an interrupted save ([`interrupted`]).
pub(crate) fn interrupted_in(opened: &Value) -> impl Iterator<Item = String> {
    let warnings = opened
        .get("warnings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    let of_save = |w: &&str| w.starts_with("the last save of this project");
    warnings
        .filter_map(Value::as_str)
        .filter(of_save)
        .map(str::to_string)
}

/// A command that went to another project than the open one (a comparison, a copy, a drillthrough) and found a save
/// interrupted there says what became of it, among its warnings.
pub(crate) fn tell_finished(result: &mut Result<Value, String>) {
    for (root, done) in bicraft_pbip::finished_meanwhile() {
        let said = format!("{}: {}", root.display(), interrupted(&done).1);
        match result {
            Ok(Value::Object(out)) => {
                let warnings = out.entry("warnings").or_insert_with(|| json!([]));
                if let Some(list) = warnings.as_array_mut() {
                    list.push(json!(said));
                }
            }
            Ok(_) => {}
            Err(why) => why.push_str(&format!(" ({said})")),
        }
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

/// The groups an older BIcraft saved shifted ([`crate::report_repair::drawn_outside`]).
fn shifted_groups(s: &Session) -> Vec<String> {
    let groups = s.report.as_ref().map(crate::report_repair::drawn_outside);
    groups.unwrap_or_default()
}

/// What the user is told of those groups.
fn groups_shifted(groups: &[String]) -> String {
    let shown: Vec<&str> = groups.iter().take(MAX_COPIES).map(String::as_str).collect();
    format!(
        "the visuals of {} group(s) are drawn outside them, as Power BI Desktop draws them, since BIcraft 0.9.0 \
         and before saved their positions wrongly: {}. report.repair puts them back",
        groups.len(),
        shown.join(", ")
    )
}

/// What an opening says of the file: a save that was interrupted, copies of a conflict, groups of an older
/// BIcraft to repair.
pub(crate) fn opened_with(s: &Session, done: Option<&Recovered>) -> Vec<String> {
    let copies = s.disk.as_ref().map(|d| d.copies.as_slice()).unwrap_or_default();
    let done = done.map(|d| interrupted(d).1);
    let groups = shifted_groups(s);
    done.into_iter()
        .chain((!copies.is_empty()).then(|| copies_kept(copies)))
        .chain((!groups.is_empty()).then(|| groups_shifted(&groups)))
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
    let groups = shifted_groups(s);
    if !groups.is_empty() {
        let shown: Vec<&str> = groups.iter().take(MAX_COPIES).map(String::as_str).collect();
        notes.push(
            json!({"kind": "shifted_groups", "text": groups_shifted(&groups), "count": groups.len(),
                          "groups": shown.join(", ")}),
        );
    }
    if notes.is_empty() {
        return None;
    }
    Some(json!({
        "file": crate::commands::source_path(source).file_name().unwrap_or_default().to_string_lossy(),
        "format": match source {
            Source::Package { .. } => "pbix",
            Source::Project { .. } => "pbip",
            Source::Bim { .. } => "bim",
        },
        "notes": notes,
        "more_notes": 0,
        "unread": [],
        "more_unread": 0,
    }))
}
