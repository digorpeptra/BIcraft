//! Undo/redo history and atomic batches (M1.6).
//!
//! **Snapshots, shared.** A history step keeps the session as it was before the step: the model,
//! the report, their read errors (`model_error`, `report_error`), the edited model diagram
//! (`diagram_layout`, shared text), the editor settings (`editor_settings`, likewise) and whether the
//! user confirmed the file's option to ignore the privacy levels. Each part is an
//! `Arc` snapshot with an id; consecutive steps that leave a part alone share the same `Arc`, so
//! a report-only edit costs no model copy and vice versa. Around every mutating command the live
//! part is compared with the last snapshot (`PartialEq`, no allocation) and kept only when it
//! changed: the changed tables, measures, pages, bookmarks and resources, the others shared
//! with the step before ([`crate::history_parts`]). The newest snapshot (`current`) mirrors the
//! live session, which is one extra copy of the model and the report while history is enabled.
//! Read-only commands cost nothing.
//!
//! **Bounds.** At most [`HistoryLimits::max_steps`] undo steps (default 100) and
//! [`HistoryLimits::max_bytes`] (default 256 MiB) of snapshots, whichever comes first; the
//! oldest steps go first. Under a memory limit they take a quarter of it at most, and are counted in it
//! (`docs/dev/memory-and-files.md`). Sizes are estimates (twice the serialized JSON, plus the bytes of
//! report resources), what several snapshots share counted once.
//!
//! **Several editors.** On a server the editors of a workspace share one session, so a step also says
//! who made it ([`crate::author`]). Undo and redo take back and make again the caller's own last
//! step; where someone else edited since, the step's change alone is merged out of (or into) the
//! session as it is now (`history_merge.rs`), and refused, with what stands in the way, when the
//! other's edits touched the same thing or would be broken. `anyone: true` moves the last step
//! whoever made it. A new edit drops its author's redo steps only.
//!
//! **The rows of a PBIX** are in its package, not in a step. A step knows which rows it is over
//! ([`Rows`]): when a save drops some, the `DataModel` part it replaces is kept while a step needs it,
//! and undo and redo put it back into the open package. A part left in the file (2 MB or more) is kept
//! with the file the save replaces ([`outliving`]), one in memory goes to a temporary file when the steps
//! take more than they may; on the disk, the oldest go past [`MAX_ON_DISK`]. Where the rows could not be
//! kept, or are in the package a project was saved from, undo says which tables it gives back without them. Where a step's change is merged into what
//! others did since, the session is over the kept rows that hold the most of its tables.
//!
//! **The partitions of a refresh policy** go with those rows: a refresh by ranges (`refresh_ranges.rs`)
//! gives a table others, and every step's model and the unsaved edits take them ([`refreshed`]). With the
//! old ones, the next save would load the table from its definition: without its archive, or not at all.
//!
//! **What is not undone** ([`NOT_UNDONE`]). The files written by `file.save`,
//! `file.save_as` and `project.new`, which are no steps either; undo restores the session only. The
//! dirty flags are recomputed after an undo/redo against what was last saved or opened: each
//! snapshot id is compared with the id of the state that was clean, so undoing past a save makes
//! the session dirty again and redoing back to the saved state makes it clean. `file.open` and
//! `model.new` clear the history.
//!
//! **Atomic batches.** [`Session::batch_atomic`] runs commands as one transaction: if one fails,
//! the model, report, read errors, dirty flags, history and (when a step of the batch opened
//! another file or started a new model) the open file are put back as they were before the batch.
//! Files written by save steps stay written. A committed batch is one undo step, so its own steps
//! take no snapshot: the live session is compared and copied once, when the batch commits (and
//! after a step that opens or saves, which moves the state the dirty flags are compared with).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use bicraft_model::{Partition, SemanticModel};
use bicraft_report::Report;
use serde::Serialize;
use serde_json::{Value, json};

use crate::call_scope::author_now;
use crate::history_merge;
use crate::history_parts::{KeptModel, Part};
use crate::params::{allow, opt_bool};
use crate::{Session, Source, find_command, is_mutating, now_ms};

/// Default cap on undo steps.
pub const DEFAULT_MAX_STEPS: usize = 100;
/// Default cap on the estimated memory of all snapshots.
pub const DEFAULT_MAX_BYTES: usize = 256 * 1024 * 1024;
/// What the history may hold whatever the memory limit.
const LEAST_BYTES: usize = 16 << 20;
/// What it holds from which it is counted in that limit.
const COUNTED_FROM: usize = 1 << 20;
/// The most bytes of replaced data that Undo keeps on the disk, the last ones apart.
const MAX_ON_DISK: u64 = 32 << 30;
/// Command ids kept per batch step (the label still counts them all).
const MAX_STEP_COMMANDS: usize = 64;
/// Largest `steps` an undo/redo accepts.
const MAX_STEPS_PARAM: u64 = 1_000_000;

/// The history commands: they manage the history themselves, so they are not steps.
const HISTORY_COMMANDS: &[&str] = &["edit.undo", "edit.redo", "edit.history", "file.take_changes"];
/// Commands that replace the session's file or model: they clear the history.
const CLEARS: &[&str] = &["file.open", "model.new"];
/// Commands that write files (never undone).
const WRITES: &[&str] = &["file.save", "file.save_as", "project.new"];

/// The commands that change something Undo does not bring back, with the sentence that says so
/// wherever they are offered (`CommandInfo::not_undone`: `list_commands`, the app's tooltips and
/// forms). Every other command that changes the session is an undo step.
pub(crate) const NOT_UNDONE: &[(&str, &[&str])] = &[
    (
        "Undo does not bring back the document it replaces",
        &["file.open", "model.new", "template.new"],
    ),
    ("Undo does not take back the file it writes", WRITES),
    (
        "Undo takes back your own edits, not what the other program changed",
        &["file.take_changes"],
    ),
    (
        "Undo does not bring back the rows it replaces",
        &["model.refresh"],
    ),
    (
        "Undo does not bring back the rows it removes",
        &["model.forget_data"],
    ),
    (
        "Undo does not bring back the recovery file it removes",
        &["recovery.discard"],
    ),
    (
        "Undo takes back the edits it runs again, not this command",
        &["recovery.apply"],
    ),
    (
        "It sets the tabs' text: Undo does not take it back",
        &["dax.set_queries", "tmdl.set_scripts"],
    ),
    (
        "It sets this session, not the file: Undo does not take it back",
        &[
            "file.set_cache_abf",
            "source.credentials",
            "source.sign_in",
            "source.sign_out",
            "source.proxy",
            "view.kept",
            "source.privacy",
            "view.set_language",
            "view.set_culture",
            "view.set_as_of",
            "view.set_direct_query",
            "dax.clear_cache",
            "dax.aggregations",
            "dax.memory",
        ],
    ),
];

/// Why Undo does not take back command `id`; `None` when it does, or when `id` changes nothing.
pub(crate) fn not_undone(id: &str) -> Option<&'static str> {
    NOT_UNDONE
        .iter()
        .find(|(_, ids)| ids.contains(&id))
        .map(|(why, _)| *why)
}

/// Caps of the undo history. `max_steps: 0` disables it (and its snapshot cost); atomic batches
/// still roll back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct HistoryLimits {
    pub max_steps: usize,
    pub max_bytes: usize,
}

impl Default for HistoryLimits {
    fn default() -> Self {
        Self {
            max_steps: DEFAULT_MAX_STEPS,
            max_bytes: DEFAULT_MAX_BYTES,
        }
    }
}

/// One part of the session (model or report), shared between snapshots.
#[derive(Debug)]
struct Snap<T: Part> {
    value: Option<Arc<T::Kept>>,
    /// Changes whenever the content does (unique within the session's history).
    id: u64,
}

impl<T: Part> Snap<T> {
    /// The part as the session holds it.
    fn whole(&self) -> Option<T> {
        self.value.as_deref().map(T::whole)
    }

    fn weigh(&self, seen: &mut HashSet<usize>) -> usize {
        self.value.as_deref().map_or(0, |v| T::weigh(v, seen))
    }

    fn same(&self, live: Option<&T>) -> bool {
        match (self.value.as_deref(), live) {
            (None, None) => true,
            (Some(a), Some(b)) => T::same(a, b),
            _ => false,
        }
    }
}

impl<T: Part> Clone for Snap<T> {
    fn clone(&self) -> Self {
        Self {
            value: self.value.clone(),
            id: self.id,
        }
    }
}

#[derive(Debug, Clone)]
struct State {
    model: Snap<SemanticModel>,
    report: Snap<Report>,
    model_error: Option<String>,
    report_error: Option<String>,
    /// The edited model diagram (`Session::diagram_layout`), shared between steps.
    diagram: Option<Arc<str>>,
    /// The editor settings (`Session::editor_settings`), shared between steps.
    editor: Option<Arc<str>>,
    /// Whether the user had confirmed the file's option to ignore the privacy levels
    /// (`source.firewall`). The session's, never the file's: alone it is not a step.
    ignore_confirmed: bool,
    /// Which stored rows the state is over ([`Rows::now`]).
    rows: u64,
}

impl State {
    fn same(&self, other: &State) -> bool {
        self.model.id == other.model.id
            && self.report.id == other.report.id
            && self.model_error == other.model_error
            && self.report_error == other.report_error
            && self.diagram == other.diagram
            && self.editor == other.editor
    }
}

/// The hash of a server's user key ([`crate::author`]); `None`: a session of one person.
type Author = Option<Arc<str>>;

#[derive(Debug, Clone)]
struct Entry {
    /// Unique within the session, kept when the entry moves between undo and redo
    /// (`recovery.rs` tells the steps made before its journal started from the others).
    seq: u64,
    label: String,
    commands: Vec<String>,
    at_ms: u64,
    /// Who made the step, where several people edit the session ([`crate::author`]).
    author: Author,
    /// The session's revision when the step was made, undone or made again last.
    revision: u64,
    /// The session before and after the step.
    before: State,
    after: State,
}

impl Entry {
    fn describe(&self) -> Value {
        json!({"label": self.label, "commands": self.commands, "at_ms": self.at_ms})
    }
}

/// An atomic batch in progress.
#[derive(Debug)]
struct Tx {
    /// The session before the batch.
    rollback: State,
    dirty: bool,
    report_dirty: bool,
    saved: Saved,
    undo: VecDeque<Entry>,
    redo: Vec<Entry>,
    /// Who made those steps, and the edits not saved yet ([`History::first`], `shared`, `unsaved`).
    first: Option<Author>,
    shared: bool,
    unsaved: BTreeSet<Author>,
    /// The state the batch's undo step goes back to: the state before the batch, or right after
    /// its last `file.open` / `model.new`.
    undo_base: State,
    /// The open file before the batch, once a step replaced it (`file.open`, `model.new`).
    old_source: Option<(Option<Source>, Rows)>,
    wrote_files: bool,
    /// Mutating commands that succeeded (after the last clear).
    commands: Vec<String>,
    command_count: usize,
    revision: u64,
    /// What to call the step, when it is not told by its commands.
    label: Option<String>,
    /// How far the macro recordings were ([`crate::macro_record`]).
    recorded: crate::macro_record::Mark,
}

/// The session's undo/redo history.
#[derive(Debug)]
pub(crate) struct History {
    limits: HistoryLimits,
    /// Oldest first.
    undo: VecDeque<Entry>,
    /// Next to redo last.
    redo: Vec<Entry>,
    /// The session as of the last synchronization.
    current: Option<State>,
    next_id: u64,
    /// The last [`Entry::seq`] handed out.
    entry_seq: u64,
    saved: Saved,
    rows: Rows,
    /// Who made the edits that are not saved yet.
    unsaved: BTreeSet<Author>,
    /// Who made the first step, and whether someone else made one since: a step's state is then not
    /// the whole session's any more.
    first: Option<Author>,
    shared: bool,
    tx: Option<Box<Tx>>,
    /// The models the last refresh gave new partitions, by the id of the model they stand for: the
    /// state [`before`] saw takes its own in [`after`].
    repartitioned: HashMap<u64, Snap<SemanticModel>>,
    /// The command that runs goes on with the paste before it ([`join_paste`]).
    joins: bool,
    /// The numbers the PBIX gave the objects its saves removed: an undo puts them back in their places.
    former: Arc<bicraft_pbix::FormerIds>,
    /// What the snapshots take of the memory limit, once the session has one ([`before`]).
    held: bicraft_mem::Reservation,
}

/// The state last opened or saved, which the unsaved-changes flags compare with.
#[derive(Debug, Clone, Default)]
struct Saved {
    /// Ids of its model and report (`None`: no clean state known).
    model: Option<u64>,
    report: Option<u64>,
    /// Its edited diagram (meaningful while `model` is known).
    diagram: Option<Arc<str>>,
    /// Its editor settings (likewise).
    editor: Option<Arc<str>>,
    /// The state itself, each part as last opened or saved: what another program's changes to the file
    /// are told from ([`take_in`]).
    state: Option<State>,
}

/// The rows an open PBIX stores, and those of its earlier saves that undo steps are over: a save that
/// drops rows (a table removed, given new data, a column's type changed) leaves the undone state
/// without them, and a source that cannot run here does not give them again.
#[derive(Debug, Clone, Default)]
struct Rows {
    /// The id of the rows in the open package.
    now: u64,
    /// The id of those in the file, as last opened or saved.
    file: u64,
    /// The model the open package holds, while it is known.
    model: Option<Arc<KeptModel>>,
    /// Those of earlier saves, by id.
    kept: BTreeMap<u64, Arc<Kept>>,
    /// The open package's file.
    package: Option<std::path::PathBuf>,
    /// The package the session left for the project or the model.bim it was saved as: its rows are there.
    left: Option<std::path::PathBuf>,
}

impl Rows {
    /// Whether a file that holds `model` still stores every row of the open package.
    fn keeps(&self, model: &SemanticModel) -> bool {
        let old = self.model.as_deref().map(KeptModel::get);
        old.is_some_and(|old| crate::preview::keeps_rows(old, model))
    }
}

/// The `DataModel` part a save replaced, and the model it holds.
#[derive(Debug, Clone)]
struct Kept {
    part: bicraft_opc::Part,
    model: Option<Arc<KeptModel>>,
}

impl History {
    /// Whether `edit.undo` has a step of the caller's to undo (the `enabled` check of
    /// `command_ui.rs`).
    pub(crate) fn can_undo(&self) -> bool {
        self.next(true, &Whose::caller()).is_some()
    }

    /// Whether `edit.redo` has a step of the caller's to redo.
    pub(crate) fn can_redo(&self) -> bool {
        self.next(false, &Whose::caller()).is_some()
    }

    /// The place, among the undo (`undo`) or the redo steps, of the next one of `whose` to move.
    fn next(&self, undo: bool, whose: &Whose) -> Option<usize> {
        if undo {
            self.undo.iter().rposition(|e| whose.has(e))
        } else {
            self.redo.iter().rposition(|e| whose.has(e))
        }
    }
}

/// Whose steps an undo or a redo moves.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Whose {
    Anyone,
    Of(Author),
}

impl Whose {
    fn caller() -> Whose {
        Whose::Of(author_now())
    }

    fn param(p: &Value) -> Result<Whose, String> {
        Ok(if opt_bool(p, "anyone")?.unwrap_or(false) {
            Whose::Anyone
        } else {
            Whose::caller()
        })
    }

    fn has(&self, e: &Entry) -> bool {
        match self {
            Whose::Anyone => true,
            Whose::Of(a) => *a == e.author,
        }
    }
}

impl Default for History {
    fn default() -> Self {
        Self {
            limits: HistoryLimits::default(),
            undo: VecDeque::new(),
            redo: Vec::new(),
            current: None,
            next_id: 1,
            entry_seq: 0,
            saved: Saved::default(),
            rows: Rows::default(),
            unsaved: BTreeSet::new(),
            first: None,
            shared: false,
            tx: None,
            repartitioned: HashMap::new(),
            joins: false,
            former: Arc::default(),
            held: bicraft_mem::Reservation::default(),
        }
    }
}

impl History {
    fn push(&mut self, entry: Entry) {
        let mut entry = entry;
        self.entry_seq = self.entry_seq.saturating_add(1);
        entry.seq = self.entry_seq;
        self.shared |= *self.first.get_or_insert_with(|| entry.author.clone()) != entry.author;
        self.redo.retain(|e| e.author != entry.author);
        self.undo.push_back(entry);
        self.trim();
    }

    /// Makes one step of the last one and the paste before it ([`join_paste`]).
    fn join(&mut self) {
        let Some(last) = self.undo.pop_back() else { return };
        match self.undo.back_mut() {
            Some(paste)
                if paste.commands.first().is_some_and(|c| c == "visual.paste")
                    && paste.author == last.author
                    && paste.after.same(&last.before) =>
            {
                paste.commands.extend(last.commands);
                paste.after = last.after;
                paste.at_ms = last.at_ms;
                paste.revision = last.revision;
            }
            _ => self.undo.push_back(last),
        }
    }

    /// The bytes of it counted in the memory limit.
    pub(crate) fn counted(&self) -> usize {
        self.held.bytes()
    }

    /// Estimated bytes held by snapshots (what several share counted once).
    fn bytes(&self) -> usize {
        let (mut ids, mut pieces) = (HashSet::new(), HashSet::new());
        let mut total = 0usize;
        let states = self
            .undo
            .iter()
            .chain(self.redo.iter())
            .flat_map(|e| [&e.before, &e.after])
            .chain(self.current.iter());
        for st in states {
            if ids.insert(st.model.id) {
                total = total.saturating_add(st.model.weigh(&mut pieces));
            }
            if ids.insert(st.report.id) {
                total = total.saturating_add(st.report.weigh(&mut pieces));
            }
        }
        let kept = self.rows.kept.values().map(|k| k.part.data.len());
        kept.fold(total, usize::saturating_add)
    }

    /// Whether a step is over the rows `id`.
    fn over(&self, id: u64) -> bool {
        let tx = self.tx.iter().flat_map(|t| {
            let steps = t.undo.iter().chain(&t.redo);
            let steps = steps.flat_map(|e| [&e.before, &e.after]);
            steps.chain([&t.rollback, &t.undo_base])
        });
        let steps = self.undo.iter().chain(&self.redo);
        let steps = steps.flat_map(|e| [&e.before, &e.after]);
        steps.chain(tx).any(|st| st.rows == id)
    }

    fn trim(&mut self) {
        while self.undo.len() > self.limits.max_steps {
            self.undo.pop_front();
        }
        if self.redo.len() > self.limits.max_steps {
            let excess = self.redo.len().saturating_sub(self.limits.max_steps);
            self.redo = self.redo.split_off(excess);
        }
        let mut kept = std::mem::take(&mut self.rows.kept);
        kept.retain(|id, _| self.over(*id));
        self.rows.kept = kept;
        let on_disk = |k: &Kept| k.part.deferred.as_ref().map_or(0, |d| d.compressed_size);
        while self.rows.kept.len() > 1
            && self.rows.kept.values().map(|k| on_disk(k)).sum::<u64>() > MAX_ON_DISK
        {
            self.rows.kept.pop_first();
        }
        let share = self.held.limit().map_or(usize::MAX, |l| (l / 4).max(LEAST_BYTES));
        let most = self.limits.max_bytes.min(share);
        let mut bytes = self.bytes();
        while bytes > most {
            let dropped = self.let_go();
            bytes = self.bytes();
            if !dropped {
                break;
            }
        }
        // (the steps of an everyday model are of what is not counted)
        self.held.set(if bytes < COUNTED_FROM { 0 } else { bytes });
    }

    /// Lets go of what Undo needs least; `false`: nothing is left to let go of.
    fn let_go(&mut self) -> bool {
        if self.set_rows_aside() {
            return true;
        }
        // rows are the largest and the least needed: a step without them keeps its edits
        if self.rows.kept.pop_first().is_some() || self.undo.pop_front().is_some() {
            return true;
        }
        if self.redo.is_empty() {
            return false;
        }
        self.redo.remove(0);
        true
    }

    /// Puts the most of the rows kept in memory in a temporary file; `false`: nothing left the memory.
    fn set_rows_aside(&mut self) -> bool {
        let dir = crate::preview::memory::spill_dir();
        let largest = self.rows.kept.values_mut().max_by_key(|k| k.part.data.len());
        // (held by an atomic batch too: copied, they would take more)
        let Some(kept) = largest.and_then(Arc::get_mut) else {
            return false;
        };
        !bicraft_env::aside::is_in_memory(&dir)
            && kept.part.set_aside(&bicraft_env::aside::SetAside::new(dir, 0))
    }

    fn clear(&mut self) {
        self.former = Arc::default();
        self.first = None;
        self.shared = false;
        self.undo.clear();
        self.redo.clear();
        self.rows.kept.clear();
        self.rows.file = self.rows.now;
        self.held.set(0);
    }
}

/// Starts the history afresh, as `model.new` does (`template.new`: the template's steps are a
/// new document, not edits to undo one by one). Inside a running batch, the batch decides.
pub(crate) fn forget(s: &mut Session) {
    if s.history.tx.is_none() {
        s.history.clear();
    }
}

#[cfg(test)]
thread_local! {
    /// How many times the live model and report were compared with the last snapshot.
    static SYNCED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The snapshot of `live`: `old` when unchanged, else a new id over a copy of what changed.
fn sync_part<T: Part>(next_id: &mut u64, old: Option<&Snap<T>>, live: Option<&T>) -> Snap<T> {
    if let Some(old) = old
        && old.same(live)
    {
        return old.clone();
    }
    let id = *next_id;
    *next_id = next_id.saturating_add(1);
    let before = old.and_then(|o| o.value.as_deref());
    Snap {
        value: live.map(|v| Arc::new(T::keep(before, v))),
        id,
    }
}

/// Brings `current` up to date with the live session and returns it. Also records which state
/// is clean: a clean flag marks the current snapshot as the saved one.
fn sync(s: &mut Session) -> State {
    #[cfg(test)]
    SYNCED.with(|n| n.set(n.get() + 1));
    let h = &mut s.history;
    let old = h.current.take();
    let model = sync_part(&mut h.next_id, old.as_ref().map(|o| &o.model), s.model.as_ref());
    let report = sync_part(&mut h.next_id, old.as_ref().map(|o| &o.report), s.report.as_ref());
    // the diagram's text is shared with the last snapshot while unchanged
    let diagram = match (
        old.as_ref().and_then(|o| o.diagram.clone()),
        s.diagram_layout.as_deref(),
    ) {
        (Some(a), Some(b)) if &*a == b => Some(a),
        (_, live) => live.map(Arc::from),
    };
    let editor = match (
        old.as_ref().and_then(|o| o.editor.clone()),
        s.editor_settings.as_deref(),
    ) {
        (Some(a), Some(b)) if &*a == b => Some(a),
        (_, live) => live.map(Arc::from),
    };
    match &s.source {
        Some(Source::Package { path, .. }) => {
            if h.rows.package.as_ref() != Some(path) {
                h.rows.package = Some(path.clone());
            }
        }
        _ => {
            h.rows.kept.clear();
            if let Some(path) = h.rows.package.take() {
                // (the steps made before are over its rows, not over those of the file saved)
                h.rows.left = Some(path);
                h.rows.now = h.next_id;
                h.next_id = h.next_id.saturating_add(1);
            }
            h.rows.file = h.rows.now;
        }
    }
    let state = State {
        model,
        report,
        model_error: s.model_error.clone(),
        report_error: s.report_error.clone(),
        diagram,
        editor,
        ignore_confirmed: s.privacy.ignore_confirmed,
        rows: h.rows.now,
    };
    if !s.dirty {
        h.saved.model = Some(state.model.id);
        h.rows.model = state.model.value.clone();
        h.saved.diagram = state.diagram.clone();
        h.saved.editor = state.editor.clone();
    } else if h.saved.model == Some(state.model.id)
        && h.saved.diagram == state.diagram
        && h.saved.editor == state.editor
    {
        h.saved.model = None;
    }
    if !s.report_dirty {
        h.saved.report = Some(state.report.id);
    } else if h.saved.report == Some(state.report.id) {
        h.saved.report = None;
    }
    match &mut h.saved.state {
        Some(saved) => {
            if !s.dirty {
                saved.model = state.model.clone();
                saved.model_error = state.model_error.clone();
                saved.diagram = state.diagram.clone();
                saved.editor = state.editor.clone();
            }
            if !s.report_dirty {
                saved.report = state.report.clone();
                saved.report_error = state.report_error.clone();
            }
        }
        None if !s.dirty && !s.report_dirty => h.saved.state = Some(state.clone()),
        None => {}
    }
    if !s.dirty && !s.report_dirty {
        h.unsaved.clear();
    }
    h.current = Some(state.clone());
    state
}

/// Puts `st` back into the live session.
fn restore(s: &mut Session, st: &State) {
    s.model = st.model.whole();
    s.report = st.report.whole();
    s.model_error = st.model_error.clone();
    s.report_error = st.report_error.clone();
    s.diagram_layout = st.diagram.as_deref().map(str::to_string);
    s.editor_settings = st.editor.as_deref().map(str::to_string);
    s.privacy.ignore_confirmed = st.ignore_confirmed;
    swap_rows(s, st.rows);
    s.history.current = Some(State {
        rows: s.history.rows.now,
        ..st.clone()
    });
}

/// Puts the rows `id` into the open package, when they are kept, and keeps those it had. Without them
/// the state is read over the rows there are, as unsaved edits are (`preview_stored.rs`).
fn swap_rows(s: &mut Session, id: u64) {
    let rows = &mut s.history.rows;
    let Some(Source::Package { package, .. }) = &mut s.source else {
        return;
    };
    let Some(part) = data_model(package) else { return };
    if rows.now == id {
        return;
    }
    let Some(kept) = rows.kept.remove(&id) else { return };
    let kept = Arc::try_unwrap(kept).unwrap_or_else(|k| (*k).clone());
    let other = Kept {
        part: std::mem::replace(part, kept.part),
        model: std::mem::replace(&mut rows.model, kept.model),
    };
    rows.kept.insert(rows.now, Arc::new(other));
    rows.now = id;
}

fn data_model(package: &mut bicraft_opc::Package) -> Option<&mut bicraft_opc::Part> {
    let name = bicraft_pbix::DATA_MODEL;
    package
        .parts
        .iter_mut()
        .find(|p| p.name.eq_ignore_ascii_case(name))
}

/// The rows Undo needs that are in the file a save is about to replace, where they stay ([`outliving`]).
#[derive(Debug, Default)]
pub(crate) struct Outliving {
    /// Those kept already, by id; `None`: the disk did not take them, and they go with the file.
    kept: Vec<(u64, Option<bicraft_opc::Part>)>,
    /// Those of the open package, when the save drops some of them.
    now: Option<bicraft_opc::Part>,
}

/// What becomes of the rows that undo steps are over once the file is replaced by one that holds `model` (`None`: the
/// model it holds already). To be asked just before, with the new file written: a disk with no room for both is the
/// save's first.
pub(crate) fn outliving(s: &Session, model: Option<&SemanticModel>) -> Outliving {
    let h = &s.history;
    let dir = crate::preview::memory::spill_dir();
    let stays = |part: &bicraft_opc::Part| {
        let at = part.deferred.as_ref()?.outliving(&dir).ok()?;
        Some(bicraft_opc::Part {
            deferred: Some(at),
            ..part.clone()
        })
    };
    let in_a_file = h.rows.kept.iter().filter(|(_, k)| k.part.is_deferred());
    let kept = in_a_file.map(|(id, k)| (*id, stays(&k.part))).collect();
    let now = match &s.source {
        Some(Source::Package { package, .. })
            if h.over(h.rows.now) && model.is_some_and(|m| !h.rows.keeps(m)) =>
        {
            package.get(bicraft_pbix::DATA_MODEL).and_then(stays)
        }
        _ => None,
    };
    Outliving { kept, now }
}

/// The file was replaced: the rows kept that were in it are where [`outliving`] says. Those of the open package, for
/// [`replacing`].
pub(crate) fn outlived(s: &mut Session, rows: Outliving) -> Option<bicraft_opc::Part> {
    let all = &mut s.history.rows.kept;
    for (id, part) in rows.kept {
        let Some(old) = all.remove(&id) else { continue };
        if let Some(part) = part {
            let model = old.model.clone();
            all.insert(id, Arc::new(Kept { part, model }));
        }
    }
    rows.now
}

/// Tells the history that a save is about to make a package holding `model` the open one: when that
/// one lacks rows of the package it replaces, those are kept for the steps made over them (`left`: where they stay, when
/// they were in the file it replaced).
pub(crate) fn replacing(s: &mut Session, model: &SemanticModel, left: Option<bicraft_opc::Part>) {
    let h = &mut s.history;
    if !h.rows.keeps(model) {
        let old = match &mut s.source {
            Some(Source::Package { package, .. }) if h.over(h.rows.now) => data_model(package),
            _ => None,
        };
        let goes = |p: &bicraft_opc::Part| p.deferred.as_ref().is_some_and(|d| d.source.named().is_some());
        let old = old.filter(|p| !goes(p)).map(|part| {
            let empty = bicraft_opc::Part::new(part.name.clone(), Vec::new(), part.stored);
            std::mem::replace(part, empty)
        });
        if let Some(part) = left.or(old) {
            let kept = Kept {
                part,
                model: h.rows.model.take(),
            };
            h.rows.kept.insert(h.rows.now, Arc::new(kept));
        }
        h.rows.now = h.next_id;
        h.next_id = h.next_id.saturating_add(1);
        h.trim();
    }
    h.rows.file = h.rows.now;
}

/// Runs `write`, which writes the model of `s` into the open package, with the numbers its earlier saves
/// took from what they removed.
pub(crate) fn numbered<T>(s: &Session, write: impl FnOnce() -> T) -> T {
    bicraft_pbix::with_former_ids(&s.history.former, write)
}

/// Runs `refresh`, which loads new rows into the file, over the file's own rows: an undone state may
/// have put others into the open package.
pub(crate) fn over_the_file<T>(s: &mut Session, refresh: impl FnOnce(&mut Session) -> T) -> T {
    let now = s.history.rows.now;
    swap_rows(s, s.history.rows.file);
    let out = refresh(s);
    swap_rows(s, now);
    out
}

/// Tells the history that the open package has new rows, loaded from their sources: it held `old` and
/// holds `model`. Undo does not bring back the rows of before, nor the partitions they were in, nor what the
/// file says they were read by ([`crate::newest_rows::note_read`]).
pub(crate) fn refreshed(s: &mut Session, old: &SemanticModel, model: Option<&SemanticModel>) {
    let h = &mut s.history;
    h.rows.kept.clear();
    let before = h.rows.model.take();
    h.rows.model = model.map(|m| Arc::new(SemanticModel::keep(before.as_deref(), m)));
    h.repartitioned.clear();
    let ranges = model.map_or_else(Vec::new, |m| NewRanges::between(old, m));
    let note = model.and_then(crate::newest_rows::noted);
    let note = note.filter(|n| crate::newest_rows::noted(old) != Some(*n));
    if ranges.is_empty() && note.is_none() {
        return;
    }
    let give = |m: &mut SemanticModel| {
        let noted = note.is_some_and(|n| crate::newest_rows::give_note(m, n));
        give_ranges(m, &ranges) || noted
    };
    if let Some(m) = &mut s.model {
        give(m);
    }
    let h = &mut s.history;
    let (next_id, done) = (&mut h.next_id, &mut h.repartitioned);
    let tx = h.tx.iter_mut().flat_map(|t| {
        let steps = t.undo.iter_mut().chain(&mut t.redo);
        let steps = steps.flat_map(|e| [&mut e.before, &mut e.after]);
        let steps = steps.chain([&mut t.rollback, &mut t.undo_base]);
        steps.chain(&mut t.saved.state)
    });
    let steps = h.undo.iter_mut().chain(&mut h.redo);
    let steps = steps.flat_map(|e| [&mut e.before, &mut e.after]);
    let steps = steps.chain(tx).chain(&mut h.current);
    for st in steps.chain(&mut h.saved.state) {
        if let Some(known) = done.get(&st.model.id) {
            st.model = known.clone();
            continue;
        }
        let Some(mut m) = st.model.whole() else {
            continue;
        };
        if !give(&mut m) {
            continue;
        }
        let new = Snap {
            value: Some(Arc::new(SemanticModel::keep(st.model.value.as_deref(), &m))),
            id: *next_id,
        };
        *next_id = next_id.saturating_add(1);
        done.insert(st.model.id, new.clone());
        st.model = new;
    }
    let saved = [Some(&mut h.saved), h.tx.as_mut().map(|t| &mut t.saved)];
    for id in saved.into_iter().flatten().filter_map(|s| s.model.as_mut()) {
        if let Some(new) = done.get(id) {
            *id = new.id;
        }
    }
}

/// The partitions a refresh gave a table with a refresh policy.
struct NewRanges {
    table: String,
    tag: Option<String>,
    old: Vec<Partition>,
    new: Vec<Partition>,
    /// The query, which the policy holds once no partition does.
    source: Option<String>,
}

impl NewRanges {
    fn between(old: &SemanticModel, new: &SemanticModel) -> Vec<Self> {
        let tables = new.tables.iter().filter(|t| crate::refresh_ranges::ranged(t));
        tables
            .filter_map(|t| {
                let was = old.tables.iter().find(|o| o.name == t.name)?;
                (was.partitions != t.partitions).then(|| Self {
                    table: t.name.clone(),
                    tag: t.lineage_tag.clone(),
                    old: was.partitions.clone(),
                    new: t.partitions.clone(),
                    source: crate::refresh_policy::query_of(t),
                })
            })
            .collect()
    }
}

/// Gives the tables of `m` the partitions of `ranges`, where they have those of before the refresh and a
/// policy (another query, or a table without its policy, is loaded from its definition); `false`: none.
fn give_ranges(m: &mut SemanticModel, ranges: &[NewRanges]) -> bool {
    let mut given = false;
    for r in ranges {
        let tagged = m
            .tables
            .iter()
            .position(|t| r.tag.is_some() && t.lineage_tag == r.tag);
        let at = tagged.or_else(|| m.tables.iter().position(|t| t.name == r.table));
        let Some(t) = at.and_then(|i| m.tables.get_mut(i)) else {
            continue;
        };
        if t.partitions != r.old || !t.extra.contains_key("refreshPolicy") {
            continue;
        }
        // (ranges of an earlier refresh have their query in the policy, which may have changed since)
        if !crate::refresh_ranges::ranged(t)
            && let Some(q) = &r.source
        {
            crate::refresh_policy::keep_query(t, q);
        }
        t.partitions.clone_from(&r.new);
        given = true;
    }
    given
}

/// Dirty flags of `st` against the saved ids.
fn recompute_flags(s: &mut Session, st: &State) {
    // a diagram edit (`diagram.move`) makes the model dirty without changing it
    let saved = &s.history.saved;
    s.dirty = saved.model != Some(st.model.id)
        || saved.diagram != st.diagram
        || saved.editor != st.editor
        // the rows of the file were not kept: the open package has others
        || s.history.rows.now != s.history.rows.file;
    s.report_dirty = saved.report != Some(st.report.id);
}

fn label_of(id: &str) -> String {
    find_command(id).map_or_else(|| id.to_string(), |c| c.label.to_string())
}

/// What [`before`] saw, for [`after`].
pub(crate) struct Before {
    /// `None` for a step of an atomic batch: when it fails, the whole batch is put back.
    state: Option<State>,
    dirty: bool,
    report_dirty: bool,
}

/// Called by [`Session::execute`] before a command runs. `None`: the command is not a step.
/// `batched`: an atomic batch runs it as one of its own steps, and rolls back if it fails.
pub(crate) fn before(s: &mut Session, id: &str, batched: bool) -> Option<Before> {
    if HISTORY_COMMANDS.contains(&id) || !is_mutating(id) || find_command(id).is_none() {
        return None;
    }
    if s.history.limits.max_steps == 0 && s.history.tx.is_none() {
        // History disabled: no snapshot cost.
        return None;
    }
    let pool = s.preview.memory_pool();
    if !s.history.held.is_in(pool) {
        s.history.held = pool.empty(bicraft_mem::Class::Kept);
    }
    let batched = batched && s.history.tx.is_some();
    let state = (!batched).then(|| sync(s));
    if CLEARS.contains(&id)
        && let Some(tx) = s.history.tx.as_mut()
        && tx.old_source.is_none()
    {
        // Moved, not cloned (a package can be gigabytes): the command replaces it anyway, and
        // a rollback puts it back.
        let fresh = Rows {
            now: s.history.next_id,
            file: s.history.next_id,
            ..Rows::default()
        };
        s.history.next_id = s.history.next_id.saturating_add(1);
        tx.old_source = Some((s.source.take(), std::mem::replace(&mut s.history.rows, fresh)));
    }
    Some(Before {
        state,
        dirty: s.dirty,
        report_dirty: s.report_dirty,
    })
}

/// Called by [`Session::execute`] after a command ran: records the step, or, when the command
/// failed but changed the model or report anyway (a panic midway), puts them back.
pub(crate) fn after(s: &mut Session, id: &str, before: Option<Before>, ok: bool) {
    let Some(mut b) = before else { return };
    let new = std::mem::take(&mut s.history.repartitioned);
    let joins = std::mem::take(&mut s.history.joins);
    if let Some(state) = &mut b.state
        && let Some(m) = new.get(&state.model.id)
    {
        state.model = m.clone();
    }
    if !ok {
        if let Some(state) = &b.state {
            let live = {
                // Compare without recording the failed command's flags as clean.
                let (dirty, report_dirty) = (s.dirty, s.report_dirty);
                s.dirty = b.dirty;
                s.report_dirty = b.report_dirty;
                let live = sync(s);
                s.dirty = dirty;
                s.report_dirty = report_dirty;
                live
            };
            if !live.same(state) {
                restore(s, state);
            }
        }
        s.dirty = b.dirty;
        s.report_dirty = b.report_dirty;
        return;
    }
    // a batch's step is seen when the batch commits, unless it moved the clean state
    let state = if b.state.is_some()
        || CLEARS.contains(&id)
        || WRITES.contains(&id)
        || (b.dirty && !s.dirty)
        || (b.report_dirty && !s.report_dirty)
    {
        Some(sync(s))
    } else {
        None
    };
    let h = &mut s.history;
    if let Some(tx) = h.tx.as_mut() {
        tx.wrote_files |= WRITES.contains(&id);
        if let Some(state) = state.as_ref().filter(|_| CLEARS.contains(&id)) {
            tx.undo_base = state.clone();
            tx.commands.clear();
            tx.command_count = 0;
        } else {
            tx.command_count = tx.command_count.saturating_add(1);
            if tx.commands.len() < MAX_STEP_COMMANDS {
                tx.commands.push(id.to_string());
            }
        }
    }
    if CLEARS.contains(&id) {
        if s.dirty {
            // the model is not the one of the file opened
            h.rows.model = None;
        }
        h.clear();
        h.unsaved.clear();
        note_unsaved(s);
        return;
    }
    let (Some(state), Some(old), None) = (state, b.state, &h.tx) else {
        return;
    };
    // a save may change what the session holds (a PBIX read back, a BIcraft visual nothing uses
    // left out): the state goes on from there, and Undo takes back the edit before it
    if WRITES.contains(&id) {
        h.went_on(&old, &state);
        return;
    }
    if state.same(&old) {
        // (a measure given the formula it has: nothing more to save than before)
        s.dirty = b.dirty;
        s.report_dirty = b.report_dirty;
        return;
    }
    h.push(Entry {
        seq: 0,
        label: label_of(id),
        commands: vec![id.to_string()],
        at_ms: now_ms(),
        author: author_now(),
        revision: s.revision,
        before: old,
        after: state,
    });
    if joins {
        h.join();
    }
    note_unsaved(s);
}

/// What the caller wrote from what it had read at revision `read` (`edit`: the state it was given, and the one it made),
/// others having edited the session since: their changes stay, the caller's is made beside them. `Err`: both changed the
/// same thing. `None`: nobody else changed anything since.
fn beside_others(h: &mut History, read: u64, was: &State, made: &State) -> Option<Result<State, String>> {
    let me = author_now();
    let mut since: Vec<(u64, State, State)> = Vec::new();
    let undone = h.redo.iter().map(|e| (e, true));
    for (e, undone) in h.undo.iter().map(|e| (e, false)).chain(undone) {
        if e.author != me && e.revision >= read {
            let (from, to) = match undone {
                false => (e.before.clone(), e.after.clone()),
                true => (e.after.clone(), e.before.clone()),
            };
            since.push((e.revision, from, to));
        }
    }
    since.sort_by_key(|(at, _, _)| *at);
    let first = since.first()?.1.clone();
    // the session without what the others did since: what the caller had read, and what it did itself after that
    let mut read = was.clone();
    for (_, from, to) in since.iter().rev() {
        read = match h.merged(to, from, &read) {
            Ok(state) => state,
            Err(_) => {
                read = first;
                break;
            }
        };
    }
    Some(h.merged(&read, made, was))
}

/// Settles an edit just made, which the caller wrote from what it had read at revision `read`, with what others did since
/// ([`beside_others`]); the session is still to be put back when it cannot be. Whether it is another than the edit alone.
pub(crate) fn settle(s: &mut Session, read: u64, before: &Written) -> Result<bool, String> {
    let made = sync(s);
    if made.same(&before.0) {
        return Ok(false);
    }
    match beside_others(&mut s.history, read, &before.0, &made) {
        None => Ok(false),
        Some(Ok(state)) if state.same(&made) => Ok(false),
        Some(Ok(state)) => {
            restore(s, &state);
            recompute_flags(s, &state);
            Ok(true)
        }
        Some(Err(why)) => Err(format!("nothing was changed, read it again: {why}")),
    }
}

/// The session before an edit that [`settle`] looks at.
pub(crate) struct Written(State);

/// [`Written`], now; `None` inside a batch, which is settled whole.
pub(crate) fn written_from(s: &mut Session) -> Option<Written> {
    s.history.tx.is_none().then(|| Written(sync(s)))
}

/// The parameter any command takes: the revision whose content its caller wrote the new one from ([`settle`]).
pub(crate) const READ_REVISION: &str = "read_revision";

/// [`READ_REVISION`] of a command's parameters.
pub(crate) fn read_revision(params: &Value) -> Option<u64> {
    params.get(READ_REVISION)?.as_u64()
}

/// Asks that the step of the command that runs be one with the paste before it, when that is the
/// caller's last step: the fields chosen for a visual just pasted are undone with it.
pub(crate) fn join_paste(s: &mut Session) {
    s.history.joins = s.history.tx.is_none();
}

/// The caller changed the session: its edits are not saved, unless what it did left nothing to.
fn note_unsaved(s: &mut Session) {
    if s.dirty || s.report_dirty {
        s.history.unsaved.insert(author_now());
    } else {
        s.history.unsaved.clear();
    }
}

/// Refuses a command that would replace the open file while someone else than the caller has edits
/// in it that are not saved: they would be gone without a word.
pub(crate) fn keeps_others(s: &Session, id: &str) -> Result<(), String> {
    if !(CLEARS.contains(&id) || id == "template.new") {
        return Ok(());
    }
    let me = author_now();
    if (s.dirty || s.report_dirty) && s.history.unsaved.iter().any(|a| *a != me) {
        return Err(
            "another editor has unsaved changes in the open file: save them first \
                    (file.save, or file.save_as under another name)"
                .into(),
        );
    }
    Ok(())
}

fn steps_param(p: &Value) -> Result<usize, String> {
    match p.get("steps") {
        None | Some(Value::Null) => Ok(1),
        Some(v) => match v.as_u64() {
            Some(n) if (1..=MAX_STEPS_PARAM).contains(&n) => Ok(usize::try_from(n).unwrap_or(1)),
            _ => Err(format!(
                "parameter `steps` must be an integer from 1 to {MAX_STEPS_PARAM}"
            )),
        },
    }
}

fn move_steps(s: &mut Session, p: &Value, undo: bool) -> Result<Value, String> {
    allow(p, &["steps", "anyone"])?;
    let steps = steps_param(p)?;
    let whose = Whose::param(p)?;
    let verb = if undo { "undo" } else { "redo" };
    if s.history.tx.is_some() {
        return Err(format!("edit.{verb} cannot run inside an atomic batch"));
    }
    let mut cur = sync(s);
    let h = &mut s.history;
    if h.next(undo, &whose).is_none() {
        let others = if undo {
            !h.undo.is_empty()
        } else {
            !h.redo.is_empty()
        };
        return Err(if others {
            match undo {
                true => "nothing of yours to undo: the steps left are another editor's",
                false => "nothing of yours to redo: the steps left are another editor's",
            }
        } else {
            match undo {
                true => "nothing to undo",
                false => "nothing to redo",
            }
        }
        .to_string());
    }
    let mut moved = Vec::new();
    // the lists as they were, put back when a step cannot move: all of `steps`, or nothing
    let mut kept = None;
    for _ in 0..steps {
        let Some(at) = h.next(undo, &whose) else { break };
        let e = if undo { h.undo.get(at) } else { h.redo.get(at) };
        let Some(mut e) = e.cloned() else { break };
        let (from, to) = if undo {
            (&e.after, &e.before)
        } else {
            (&e.before, &e.after)
        };
        // what the step goes back to when it moves the other way
        let mut left = cur.clone();
        cur = if !h.shared || from.same(&cur) {
            to.clone()
        } else {
            match h.merged(from, to, &cur) {
                Ok(state) => {
                    left = State {
                        rows: cur.rows,
                        ..from.clone()
                    };
                    state
                }
                Err(why) => {
                    if let Some((u, r)) = kept {
                        (h.undo, h.redo) = (u, r);
                    }
                    return Err(match undo {
                        true => format!("cannot undo `{}`: {why}", e.label),
                        false => format!("cannot redo `{}`: {why}", e.label),
                    });
                }
            }
        };
        if kept.is_none() && steps > 1 {
            kept = Some((h.undo.clone(), h.redo.clone()));
        }
        moved.push(e.describe());
        e.revision = s.revision;
        if undo {
            e.after = left;
            h.undo.remove(at);
            h.redo.push(e);
        } else {
            e.before = left;
            h.redo.remove(at);
            h.undo.push_back(e);
        }
    }
    let roles = |s: &Session| -> Vec<String> {
        let all = s.model.iter().flat_map(|m| &m.roles);
        all.map(|r| r.name.clone()).collect()
    };
    let before = roles(s);
    restore(s, &cur);
    let now = roles(s);
    s.interactions.follow_role_names(&before, &now);
    recompute_flags(s, &cur);
    note_unsaved(s);
    let key = if undo { "undone" } else { "redone" };
    let without = without_rows(s, cur.rows);
    let mut out = json!({
        key: moved,
        "can_undo": s.history.next(true, &whose).is_some(),
        "can_redo": s.history.next(false, &whose).is_some(),
        "dirty": s.dirty,
        "report_dirty": s.report_dirty,
    });
    if let (Some(why), Some(o)) = (without, out.as_object_mut()) {
        o.insert("warnings".into(), json!([why]));
    }
    Ok(out)
}

/// What to say of the tables that came back over other rows than `rows`, those they had, which are kept no more.
fn without_rows(s: &Session, rows: u64) -> Option<String> {
    let held = &s.history.rows;
    if rows == held.now {
        return None;
    }
    let model = s.model.as_ref()?;
    let mut tables = crate::preview::loaded_not_held(held.model.as_deref()?.get(), model);
    let Some(Source::Package { path, .. }) = &s.source else {
        // (a refresh of the project may have loaded them since)
        if let Some(newest) = crate::newest_rows::of(s) {
            let has = |t: &str| newest.kept.contains_key(t) || newest.gives(s, t);
            tables.retain(|t| !has(&t.to_lowercase()));
        }
        let left = held.left.as_ref().filter(|_| !tables.is_empty())?;
        let (tables, left) = (tables.join(", "), left.file_name()?.to_string_lossy());
        return Some(format!(
            "Back without their rows, which are in the file this one was saved from: {tables}. A refresh loads them \
             from their source; {left} is that file"
        ));
    };
    if tables.is_empty() {
        return None;
    }
    let backup = crate::save::backup_path(path).ok().filter(|b| b.is_file());
    // (its name alone: a server's readers are told no folder)
    let backup = backup
        .as_ref()
        .and_then(|b| b.file_name())
        .map(|n| n.to_string_lossy());
    let tables = tables.join(", ");
    Some(match backup {
        Some(b) => format!(
            "Back without their rows, which a save or a refresh replaced and nothing kept: {tables}. A refresh loads \
             them from their source; {b} is the file of before the last save"
        ),
        None => format!(
            "Back without their rows, which a save or a refresh replaced and nothing kept: {tables}. A refresh loads \
             them from their source"
        ),
    })
}

/// Who made the changes [`take_in`] brings: nobody the session knows, so that everyone's Undo leaves them.
const OTHER_PROGRAM: &str = "another program";

/// Makes the file as `fresh` has just read it the one `s` has open: what changed in it since it was last
/// read or saved here comes into the session, one step of nobody's, and the unsaved edits stay. Answers
/// whether anything changed; `Err`, with nothing done, says what stands in the way. `mine_of`: whose version of what
/// both changed is kept.
pub(crate) fn take_in(
    s: &mut Session,
    fresh: &mut Session,
    mine_of: history_merge::Mine<'_>,
) -> Result<bool, String> {
    if s.history.tx.is_some() {
        return Err("it cannot be done inside an atomic batch".into());
    }
    let tabs = crate::dax_queries::merged(s, fresh, mine_of)?;
    let mine = sync(s);
    let unsaved = s.dirty || s.report_dirty;
    let base = match &s.history.saved.state {
        _ if !unsaved => mine.clone(),
        Some(saved) => saved.clone(),
        None => return Err("what the file held before is not known (the undo history is off)".into()),
    };
    let same_rows = crate::take_changes::same_package(s.source.as_ref(), fresh.source.as_ref());
    let h = &mut s.history;
    let mut theirs = State {
        model: sync_part(&mut h.next_id, Some(&base.model), fresh.model.as_ref()),
        report: sync_part(&mut h.next_id, Some(&base.report), fresh.report.as_ref()),
        model_error: fresh.model_error.clone(),
        report_error: fresh.report_error.clone(),
        diagram: fresh.diagram_layout.as_deref().map(Arc::from),
        editor: fresh.editor_settings.as_deref().map(Arc::from),
        ignore_confirmed: base.ignore_confirmed,
        rows: base.rows,
    };
    let changed = !theirs.same(&base) || !same_rows || tabs.changed;
    let mut merged = if unsaved {
        let m = h.merged_choosing(&base, &theirs, &mine, mine_of);
        let mut m = m.map_err(history_merge::as_file)?;
        // both made the same change: it is saved already
        if m.model.id != theirs.model.id && theirs.model.same(m.model.whole().as_ref()) {
            m.model = theirs.model.clone();
        }
        if m.report.id != theirs.report.id && theirs.report.same(m.report.whole().as_ref()) {
            m.report = theirs.report.clone();
        }
        m
    } else {
        theirs.clone()
    };
    // nothing below fails
    if !same_rows {
        if let Some(m) = &fresh.model {
            replacing(s, m, None);
        }
        s.refresh_reuse = None;
    }
    s.source = fresh.source.take();
    s.disk = fresh.disk.take();
    crate::dax_queries::put(s, tabs);
    let h = &mut s.history;
    h.rows.model = theirs.model.value.clone();
    theirs.rows = h.rows.now;
    merged.rows = h.rows.now;
    h.saved = Saved {
        model: Some(theirs.model.id),
        report: Some(theirs.report.id),
        diagram: theirs.diagram.clone(),
        editor: theirs.editor.clone(),
        state: Some(theirs.clone()),
    };
    let roles = |s: &Session| -> Vec<String> {
        let all = s.model.iter().flat_map(|m| &m.roles);
        all.map(|r| r.name.clone()).collect()
    };
    let before = roles(s);
    restore(s, &merged);
    let now = roles(s);
    s.interactions.follow_role_names(&before, &now);
    recompute_flags(s, &merged);
    if theirs.model.id != base.model.id {
        // the option to ignore the privacy levels is the file's, which is another one now
        crate::source_settings::forget_confirmation(s);
    }
    if !s.dirty && !s.report_dirty {
        s.history.unsaved.clear();
    }
    if !merged.same(&mine) {
        s.history.push(Entry {
            seq: 0,
            label: label_of("file.take_changes"),
            commands: vec!["file.take_changes".into()],
            at_ms: now_ms(),
            author: Some(OTHER_PROGRAM.into()),
            revision: s.revision,
            before: mine,
            after: merged,
        });
    }
    Ok(changed)
}

impl History {
    /// `cur` with the change from `from` to `to` made to it, and nothing else: `Err` says what
    /// stands in the way.
    fn merged(&mut self, from: &State, to: &State, cur: &State) -> Result<State, String> {
        self.merged_choosing(from, to, cur, &history_merge::unchosen)
    }

    /// [`History::merged`], where `mine` says whose version of what both changed is kept.
    fn merged_choosing(
        &mut self,
        from: &State,
        to: &State,
        cur: &State,
        mine: history_merge::Mine<'_>,
    ) -> Result<State, String> {
        let model = match pick(&from.model, &to.model, &cur.model) {
            Some(same) => same,
            None => {
                let v = history_merge::model(
                    &shared(&from.model),
                    &shared(&to.model),
                    &shared(&cur.model),
                    mine,
                )?;
                self.snap(v.as_deref(), &cur.model, |st| &st.model)
            }
        };
        let report = match pick(&from.report, &to.report, &cur.report) {
            Some(same) => same,
            None => {
                let v = history_merge::report(
                    &shared(&from.report),
                    &shared(&to.report),
                    &shared(&cur.report),
                    mine,
                )?;
                self.snap(v.as_deref(), &cur.report, |st| &st.report)
            }
        };
        let text = |what, f: fn(&State) -> &Option<Arc<str>>| {
            history_merge::text(what, f(from), f(to), f(cur), mine)
        };
        let error = |from: &Option<String>, to: &Option<String>, cur: &Option<String>| {
            if from == cur { to.clone() } else { cur.clone() }
        };
        let rows = self.rows_for(&model, cur.rows);
        let state = State {
            model,
            report,
            model_error: error(&from.model_error, &to.model_error, &cur.model_error),
            report_error: error(&from.report_error, &to.report_error, &cur.report_error),
            diagram: text("the model diagram", |st| &st.diagram)?,
            editor: text("the editor settings", |st| &st.editor)?,
            ignore_confirmed: if from.ignore_confirmed == cur.ignore_confirmed {
                to.ignore_confirmed
            } else {
                cur.ignore_confirmed
            },
            rows,
        };
        history_merge::check(
            (&shared(&from.model), &shared(&from.report)),
            (&shared(&cur.model), &shared(&cur.report)),
            (&shared(&to.model), &shared(&to.report)),
            (&shared(&state.model), &shared(&state.report)),
        )?;
        Ok(state)
    }

    /// The rows a merged model is read over, of those there are: the file's for the model it holds,
    /// else the ones (`cur`, the session's, first) that hold the most of its tables.
    fn rows_for(&self, model: &Snap<SemanticModel>, cur: u64) -> u64 {
        let rows = &self.rows;
        if self.saved.model == Some(model.id) {
            return rows.file;
        }
        let Some(model) = model.value.as_deref().map(|p| p.get()) else {
            return cur;
        };
        let held = |id: u64| {
            if id == rows.now {
                rows.model.as_deref().map(KeptModel::get)
            } else {
                rows.kept
                    .get(&id)
                    .and_then(|k| k.model.as_deref().map(KeptModel::get))
            }
        };
        [cur, rows.now]
            .into_iter()
            .chain(rows.kept.keys().rev().copied())
            .filter_map(|id| Some((id, crate::preview::not_held(held(id)?, model))))
            .min_by_key(|(_, missing)| *missing)
            .map_or(cur, |(id, _)| id)
    }

    /// A save made `state` of the session, which was `old`: the steps next to it go on from there.
    fn went_on(&mut self, old: &State, state: &State) {
        if let Some(e) = self.undo.back_mut().filter(|e| e.after.same(old)) {
            e.after = state.clone();
        }
        if let Some(e) = self.redo.last_mut().filter(|e| e.before.same(old)) {
            e.before = state.clone();
        }
    }

    /// A merged part as a snapshot: one of the history's own when it says the same, so that a
    /// session whose steps are all undone is the one it was (and clean again).
    fn snap<T: Part>(&mut self, value: Option<&T>, cur: &Snap<T>, part: fn(&State) -> &Snap<T>) -> Snap<T> {
        let known = self
            .undo
            .iter()
            .chain(self.redo.iter())
            .flat_map(|e| [&e.before, &e.after])
            // (the file as another program left it is no step's)
            .chain(&self.saved.state)
            .map(part)
            .find(|s| s.same(value));
        match known {
            Some(known) => known.clone(),
            None => sync_part(&mut self.next_id, Some(cur), value),
        }
    }
}

/// A part whole, for a merge.
fn shared<T: Part>(snap: &Snap<T>) -> Option<Arc<T>> {
    snap.whole().map(Arc::new)
}

/// The model and the report the open file held when it was last read or saved here: what the unsaved edits were
/// made on. `None`: not known.
pub(crate) fn as_saved(s: &Session) -> Option<(Option<SemanticModel>, Option<Report>)> {
    let state = s.history.saved.state.as_ref()?;
    Some((state.model.whole(), state.report.whole()))
}

/// The part of the session a step's change gives without a merge: one side left it alone.
fn pick<T: Part>(from: &Snap<T>, to: &Snap<T>, cur: &Snap<T>) -> Option<Snap<T>> {
    if from.id == to.id || to.id == cur.id {
        Some(cur.clone())
    } else if from.id == cur.id {
        Some(to.clone())
    } else {
        None
    }
}

/// `edit.undo {steps?, anyone?}`.
pub(crate) fn edit_undo(s: &mut Session, p: &Value) -> Result<Value, String> {
    move_steps(s, p, true)
}

/// `edit.redo {steps?, anyone?}`.
pub(crate) fn edit_redo(s: &mut Session, p: &Value) -> Result<Value, String> {
    move_steps(s, p, false)
}

/// `edit.history {anyone?}`.
pub(crate) fn edit_history(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["anyone"])?;
    let whose = Whose::param(p)?;
    let h = &s.history;
    let mine = Whose::caller();
    let list = |e: &Entry| {
        whose.has(e).then(|| {
            let mut v = e.describe();
            if whose == Whose::Anyone {
                v["yours"] = json!(mine.has(e));
            }
            v
        })
    };
    Ok(json!({
        "undo": h.undo.iter().rev().filter_map(list).collect::<Vec<_>>(),
        "redo": h.redo.iter().rev().filter_map(list).collect::<Vec<_>>(),
        "can_undo": h.next(true, &whose).is_some(),
        "can_redo": h.next(false, &whose).is_some(),
        "bytes": h.bytes(),
        "limits": h.limits,
    }))
}

/// The model as the open file has it, while the session's has unsaved edits (`None`: it has none, or
/// what the file has is not known, as when the history is disabled).
pub(crate) fn saved_model(s: &Session) -> Option<Arc<KeptModel>> {
    s.history.rows.model.clone().filter(|_| s.dirty)
}

/// What tells one state of the report from another; `None`: the history is off.
pub(crate) fn report_state(s: &Session) -> Option<u64> {
    s.history.current.as_ref().map(|c| c.report.id)
}

/// The last history entry number handed out: entries up to it predate a journal started now.
pub(crate) fn entry_floor(s: &Session) -> u64 {
    s.history.entry_seq
}

/// Whether `edit.undo` (`undo`) or `edit.redo` with `params` would move an entry numbered up to
/// `floor` (one made before the journal started, which a replay from the journal's base cannot
/// reach).
pub(crate) fn crosses_floor(s: &Session, undo: bool, params: &Value, floor: u64) -> bool {
    let h = &s.history;
    // wrong parameters: the command fails, nothing moves
    let (Ok(steps), Ok(whose)) = (steps_param(params), Whose::param(params)) else {
        return false;
    };
    let old = |e: &Entry| e.seq <= floor;
    if undo {
        h.undo.iter().rev().filter(|e| whose.has(e)).take(steps).any(old)
    } else {
        h.redo.iter().rev().filter(|e| whose.has(e)).take(steps).any(old)
    }
}

impl Session {
    /// Changes the history caps and trims the history to them.
    pub fn set_history_limits(&mut self, limits: HistoryLimits) {
        self.history.limits = limits;
        self.history.trim();
    }

    pub fn history_limits(&self) -> HistoryLimits {
        self.history.limits
    }

    /// Runs commands in order as one transaction. On the first error, the session goes back to
    /// its state before the batch (see the module docs for what that covers) and the error says
    /// which step failed; the results of the steps before it are returned. A committed batch is
    /// one undo step. Inside a batch already running atomically, this is [`Session::batch`].
    pub fn batch_atomic(
        &mut self,
        steps: &[(String, Value)],
    ) -> Result<Vec<Value>, (usize, String, Vec<Value>)> {
        if self.history.tx.is_some() {
            return self.batch(steps);
        }
        let _within = self.within_limits(steps.iter().map(|(id, _)| id.as_str()));
        let read = steps.iter().filter_map(|(_, p)| read_revision(p)).min();
        let written = read.and_then(|_| written_from(self));
        begin(self);
        crate::recovery::tx_begin(self);
        let mut out = Vec::with_capacity(steps.len());
        for (i, (id, params)) in steps.iter().enumerate() {
            match self.execute_step(id, params) {
                Ok(v) => out.push(v),
                Err(e) => {
                    rollback(self);
                    crate::recovery::tx_rollback(self);
                    return Err((i, e, out));
                }
            }
        }
        if let (Some(read), Some(written)) = (read, written) {
            match settle(self, read, &written) {
                Ok(merged) => crate::recovery::tx_merged(self, merged),
                Err(e) => {
                    rollback(self);
                    crate::recovery::tx_rollback(self);
                    return Err((steps.len().saturating_sub(1), e, Vec::new()));
                }
            }
        }
        commit(self);
        crate::recovery::tx_commit(self);
        Ok(out)
    }

    /// [`Session::batch_atomic`] where `fix` completes each step's params from the results of
    /// the steps before it (`template.new`: the visuals earlier steps added) just before it runs.
    pub(crate) fn batch_atomic_with(
        &mut self,
        steps: Vec<(String, Value)>,
        fix: impl FnMut(&mut Value, &[Value]) -> Result<(), String>,
    ) -> Result<Vec<Value>, (usize, String, Vec<Value>)> {
        self.batch_atomic_by(steps, fix, |s, _, id, params| s.execute_step(id, params))
    }

    /// [`Session::batch_atomic_with`], each step (its place, its command, its params) run by `run`.
    pub(crate) fn batch_atomic_by(
        &mut self,
        steps: Vec<(String, Value)>,
        mut fix: impl FnMut(&mut Value, &[Value]) -> Result<(), String>,
        mut run: impl FnMut(&mut Session, usize, &str, &Value) -> Result<Value, String>,
    ) -> Result<Vec<Value>, (usize, String, Vec<Value>)> {
        let _within = self.within_limits(steps.iter().map(|(id, _)| id.as_str()));
        let nested = self.history.tx.is_some();
        if !nested {
            begin(self);
            crate::recovery::tx_begin(self);
        }
        let mut out = Vec::with_capacity(steps.len());
        for (i, (id, mut params)) in steps.into_iter().enumerate() {
            let ran = match fix(&mut params, &out) {
                // (nothing is left of the steps before it: the batch is rolled back)
                Ok(()) if self.is_cancelled() => Err(crate::CANCELLED.to_string()),
                // (inside another batch too: when a step fails, that batch puts everything back)
                Ok(()) => run(self, i, &id, &params),
                Err(e) => Err(e),
            };
            match ran {
                Ok(v) => out.push(v),
                Err(e) => {
                    if !nested {
                        rollback(self);
                        crate::recovery::tx_rollback(self);
                    }
                    return Err((i, e, out));
                }
            }
        }
        if !nested {
            commit(self);
            crate::recovery::tx_commit(self);
        }
        Ok(out)
    }

    /// Runs `f` as one undo step called `label`: when it fails, the session goes back to its state
    /// before. `f` runs its commands with the function it is given. Inside a batch already running
    /// atomically, the batch is the step, and its caller puts the session back.
    pub(crate) fn as_one_step<T>(
        &mut self,
        label: &str,
        f: impl FnOnce(&mut Session, Exec) -> Result<T, String>,
    ) -> Result<T, String> {
        if self.history.tx.is_some() {
            return f(self, Session::execute);
        }
        begin(self);
        crate::recovery::tx_begin(self);
        if let Some(tx) = self.history.tx.as_mut() {
            tx.label = Some(label.to_string());
        }
        // (a fault in `f` must not leave the batch open)
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self, Session::execute_step)))
            .unwrap_or_else(|_| Err(crate::refusal::fault("", "")));
        if done.is_ok() {
            commit(self);
            crate::recovery::tx_commit(self);
        } else {
            rollback(self);
            crate::recovery::tx_rollback(self);
        }
        done
    }
}

/// The unsaved edits of a session over the file it has open, for another session of that file ([`Session::beside`]).
pub struct Edits {
    model: Option<SemanticModel>,
    report: Option<Report>,
    model_error: Option<String>,
    report_error: Option<String>,
    diagram: Option<String>,
    editor: Option<String>,
    dirty: bool,
    report_dirty: bool,
    revision: u64,
    /// The DAX query and the TMDL script tabs.
    tabs: [crate::dax_queries::State; 2],
}

impl Session {
    /// Whether the file and [`Session::unsaved_edits`] make this session again: it reads no row that is in neither, and asks no
    /// source.
    pub fn can_be_beside(&self) -> bool {
        self.source.is_some()
            && self.read_rows.fetched.is_empty()
            && !self.queries_live()
            && self.history.rows.now == self.history.rows.file
            && !in_batch(self)
    }

    /// The unsaved edits, when [`Session::can_be_beside`].
    pub fn unsaved_edits(&self) -> Option<Edits> {
        self.can_be_beside().then(|| Edits {
            model: self.model.clone(),
            report: self.report.clone(),
            model_error: self.model_error.clone(),
            report_error: self.report_error.clone(),
            diagram: self.diagram_layout.clone(),
            editor: self.editor_settings.clone(),
            dirty: self.dirty,
            report_dirty: self.report_dirty,
            revision: self.revision,
            tabs: [self.dax_queries.clone(), self.tmdl_scripts.clone()],
        })
    }

    /// This session, which has just opened the file, with `edits` made to it: it answers as the one they come from, which
    /// goes on by itself. It is for questions: nothing is saved nor undone in it.
    pub fn beside(mut self, edits: Edits) -> Self {
        self.model = edits.model;
        self.report = edits.report;
        self.model_error = edits.model_error;
        self.report_error = edits.report_error;
        self.diagram_layout = edits.diagram;
        self.editor_settings = edits.editor;
        self.dirty = edits.dirty;
        self.report_dirty = edits.report_dirty;
        [self.dax_queries, self.tmdl_scripts] = edits.tabs;
        // (the revision says what it shows; one of the opening itself is no other session's)
        self.revision = edits.revision;
        self.preview.revised();
        self
    }
}

/// How a step's commands are run ([`Session::execute`] or its batched form).
pub(crate) type Exec = fn(&mut Session, &str, &Value) -> Result<Value, String>;

/// The undo and the redo steps by their numbers, which only grow ([`Entry::seq`]).
pub(crate) fn step_numbers(s: &Session) -> (Vec<u64>, Vec<u64>) {
    let of = |e: &Entry| e.seq;
    (
        s.history.undo.iter().map(of).collect(),
        s.history.redo.iter().map(of).collect(),
    )
}

/// Whether a batch is running.
pub(crate) fn in_batch(s: &Session) -> bool {
    s.history.tx.is_some()
}

fn begin(s: &mut Session) {
    let state = sync(s);
    let h = &mut s.history;
    h.tx = Some(Box::new(Tx {
        rollback: state.clone(),
        dirty: s.dirty,
        report_dirty: s.report_dirty,
        saved: h.saved.clone(),
        undo: h.undo.clone(),
        redo: h.redo.clone(),
        first: h.first.clone(),
        shared: h.shared,
        unsaved: h.unsaved.clone(),
        undo_base: state,
        old_source: None,
        wrote_files: false,
        commands: Vec::new(),
        command_count: 0,
        revision: s.revision,
        label: None,
        recorded: s.recordings.mark(),
    }));
}

fn rollback(s: &mut Session) {
    let _ends = crate::server_limits::unhurried();
    let Some(tx) = s.history.tx.take() else {
        return;
    };
    let tx = *tx;
    s.recordings.back_to(&tx.recorded);
    let source_restored = tx.old_source.is_some();
    if let Some((source, rows)) = tx.old_source {
        s.source = source;
        s.history.rows = rows;
    }
    restore(s, &tx.rollback);
    s.history.undo = tx.undo;
    s.history.redo = tx.redo;
    s.history.first = tx.first;
    s.history.shared = tx.shared;
    s.history.unsaved = tx.unsaved;
    if tx.wrote_files {
        // A save wrote some state of the batch: compare against it (or, when the batch also
        // switched files, assume the restored state differs from the disk).
        if source_restored {
            s.history.saved.model = None;
            s.history.saved.report = None;
        }
        recompute_flags(s, &tx.rollback);
    } else {
        s.history.saved = tx.saved;
        s.dirty = tx.dirty;
        s.report_dirty = tx.report_dirty;
    }
    if s.revision != tx.revision {
        s.revision = s.revision.saturating_add(1);
        s.preview.revised();
    }
}

/// Ends the batch, one undo step of what it changed.
fn commit(s: &mut Session) {
    let _ends = crate::server_limits::unhurried();
    keep_step(s);
    crate::macro_record::settle(s);
}

fn keep_step(s: &mut Session) {
    let Some(tx) = s.history.tx.take() else {
        return;
    };
    let tx = *tx;
    let state = sync(s);
    // a batch that only saved is no step, as a save is none (see `after`)
    let only_saves =
        tx.command_count == tx.commands.len() && tx.commands.iter().all(|c| WRITES.contains(&c.as_str()));
    if only_saves {
        s.history.went_on(&tx.undo_base, &state);
        return;
    }
    if state.same(&tx.undo_base) {
        return;
    }
    let label = match tx.commands.as_slice() {
        _ if tx.label.is_some() => tx.label.unwrap_or_default(),
        [one] if tx.command_count == 1 => label_of(one),
        _ => format!("Batch of {} commands", tx.command_count),
    };
    s.history.push(Entry {
        seq: 0,
        label,
        commands: tx.commands,
        at_ms: now_ms(),
        author: author_now(),
        revision: s.revision,
        before: tx.undo_base,
        after: state,
    });
    note_unsaved(s);
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{SYNCED, Session};
    use crate::history_parts::{COPIED, MEASURED};
    use crate::whole_reads_tests::{stock, units};

    /// The rows a save drops leave the memory for the disk when the steps take more than they may; where they cannot be
    /// kept, undo says which tables are back without them, and not those whose rows are in their own text.
    #[test]
    fn rows_that_do_not_fit_go_to_the_disk_or_are_said_gone() {
        let spill = &crate::preview::memory::TEST_SPILL_DIR;
        for there in [true, false] {
            let dir = crate::tempdir::TempDir::new("history-aside");
            let (mut s, _, sum) = stock(&dir, 80_000);
            assert_eq!(units(&mut s).unwrap(), json!(sum));
            let folder = if there {
                dir.to_path_buf()
            } else {
                dir.join("none")
            };
            if there && bicraft_env::aside::is_in_memory(&folder) {
                continue;
            }
            spill.with(|d| *d.borrow_mut() = Some(folder));
            for name in ["Stock", "Typed"] {
                s.execute("table.remove", &json!({"name": name})).unwrap();
            }
            s.execute("file.save", &json!({})).unwrap();
            let kept = s.history.bytes();
            assert!(kept > 256 << 10, "in memory: {kept}");
            s.set_history_limits(crate::HistoryLimits {
                max_bytes: 200 << 10,
                ..Default::default()
            });
            assert!(s.history.bytes() < 200 << 10);
            let undone = s.execute("edit.undo", &json!({"steps": 2})).unwrap();
            spill.with(|d| *d.borrow_mut() = None);
            if there {
                assert!(undone["warnings"].is_null(), "{undone}");
                assert_eq!(units(&mut s).unwrap(), json!(sum));
                continue;
            }
            let said = undone["warnings"][0].as_str().unwrap();
            assert!(
                said.contains(": Stock.") && said.contains("shop.pbix.bak"),
                "{said}"
            );
            assert!(units(&mut s).is_err());
        }
    }

    /// What Undo holds is counted in the memory limit, no more than a part of it, and given back with the document.
    #[test]
    fn the_steps_are_counted_in_the_memory_limit() {
        let pool: &'static bicraft_mem::Pool = Box::leak(Box::default());
        pool.set_limit(Some(80 << 20));
        let mut s = Session::new();
        s.preview.set_memory_pool(pool);
        s.execute("model.new", &json!({"name": "M"})).unwrap();
        let note = "x".repeat(3 << 20);
        let used = |s: &Session| (pool.stats().used, s.history.bytes());
        s.execute("table.add", &json!({"name": "T"})).unwrap();
        for i in 0..8 {
            let p = json!({"name": "T", "description": format!("{i}{note}")});
            s.execute("table.set", &p).unwrap();
            let (counted, held) = used(&s);
            assert!(counted >= held && held > 3 << 20, "{counted} of {held}");
            assert!(held <= 20 << 20, "a quarter: {held}");
        }
        s.execute("edit.undo", &json!({})).unwrap();
        s.execute("model.new", &json!({"name": "M"})).unwrap();
        assert!(used(&s).0 < 1 << 20, "{:?}", used(&s));
    }

    /// The steps inside a batch are not measured: measuring writes the whole model, so a batch
    /// (a template's hundreds of steps) took a time growing with the square of its length.
    #[test]
    fn a_long_batch_is_measured_no_more_often_than_a_short_one() {
        let measured = |steps: usize| {
            let mut s = Session::new();
            s.execute("model.new", &json!({"name": "M"})).unwrap();
            let batch: Vec<_> = (0..steps)
                .map(|i| ("table.add".to_string(), json!({"name": format!("T{i}")})))
                .collect();
            let before = MEASURED.with(std::cell::Cell::get);
            s.batch_atomic(&batch).unwrap();
            let bytes = s.execute("edit.history", &json!({})).unwrap()["bytes"].as_u64();
            assert!(bytes > Some(0), "the history still knows its size");
            MEASURED.with(std::cell::Cell::get) - before
        };
        // (once each table)
        assert_eq!(measured(40) - measured(2), 38);
    }

    /// An edit of a measure copies that measure, whatever the model holds, and an undo gives back the same model.
    #[test]
    fn an_edit_of_a_measure_copies_that_measure_only() {
        let copied = |tables: usize, measures: usize| {
            let mut s = Session::new();
            let mut run = |id: &str, p| s.execute(id, &p).unwrap();
            run("model.new", json!({"name": "M"}));
            let mut batch = Vec::new();
            for t in 0..tables {
                batch.push(("table.add".to_string(), json!({"name": format!("T{t}")})));
                for m in 0..measures {
                    let p = json!({"table": format!("T{t}"), "name": format!("M{t} {m}"), "expression": "1"});
                    batch.push(("measure.add".to_string(), p));
                }
            }
            s.batch_atomic(&batch).unwrap();
            let held = |s: &mut Session| {
                s.execute("edit.history", &json!({})).unwrap()["bytes"]
                    .as_u64()
                    .unwrap()
            };
            let before = held(&mut s);
            for i in 0..5 {
                let p = json!({"table": "T1", "name": "M1 1", "expression": format!("{i} + 1")});
                s.execute("measure.set", &p).unwrap();
            }
            let steps = held(&mut s) - before;
            assert!(steps < 5 * 1_000, "five steps weigh {steps} bytes over {before}");
            let mut run = |id: &str, p| {
                let before = COPIED.with(std::cell::Cell::get);
                s.execute(id, &p).unwrap();
                (
                    s.model.clone().unwrap(),
                    COPIED.with(std::cell::Cell::get) - before,
                )
            };
            let was = run("edit.history", json!({})).0;
            let (_, set) = run(
                "measure.set",
                json!({"table": "T1", "name": "M1 0", "expression": "2"}),
            );
            let (_, renamed) = run("table.rename", json!({"name": "T1", "new_name": "First"}));
            let (_, moved) = run("table.add", json!({"name": "Last"}));
            assert_eq!(
                run("edit.undo", json!({"steps": 3})),
                (was, 0),
                "nothing is copied to undo"
            );
            (set, renamed, moved)
        };
        assert_eq!(copied(2, 2), (1, 1, 1));
        assert_eq!(copied(9, 20), (1, 1, 1));
    }

    /// An edit of a page keeps a copy of that page, however many pages, bookmarks and images the
    /// report holds: each step copied the whole report, so the history of a large one held ten.
    #[test]
    fn an_edit_of_a_page_copies_that_page_only() {
        let copied = |pages: usize| {
            let names: Vec<String> = (0..pages).map(|p| format!("P{p}")).collect();
            let mut s = Session::new();
            let mut run = |id: &str, p| s.execute(id, &p).unwrap();
            run("model.new", json!({"name": "M"}));
            run("report.new", json!({"pages": names}));
            for n in &names {
                run("bookmark.capture", json!({"display_name": n}));
            }
            let before = COPIED.with(std::cell::Cell::get);
            let card = json!({"page": "P1", "visual_type": "card", "x": 0, "y": 0, "width": 9, "height": 9});
            run("visual.add", card);
            let n = COPIED.with(std::cell::Cell::get) - before;
            // the page moved to the front, and back: the pages are found by name
            run("page.move", json!({"page": "P2", "index": 0}));
            let moved = COPIED.with(std::cell::Cell::get) - before - n;
            assert!(moved <= 1, "{moved} pieces copied to move a page");
            for _ in 0..2 {
                run("edit.undo", json!({}));
            }
            let r = s.report.as_ref().unwrap();
            assert_eq!(
                r.pages.iter().map(|p| &p.display_name).collect::<Vec<_>>(),
                names.iter().collect::<Vec<_>>()
            );
            assert_eq!(r.bookmarks.len(), pages);
            assert!(r.pages.iter().all(|p| p.visuals.is_empty()));
            s.execute("edit.redo", &json!({})).unwrap();
            assert_eq!(s.report.as_ref().unwrap().pages[1].visuals.len(), 1);
            n
        };
        assert_eq!(copied(24), copied(4));
    }

    /// Nor are they compared and copied one by one (a third of the time of `template.new`), yet
    /// the batch undoes, redoes and fails as one.
    #[test]
    fn a_long_batch_is_copied_no_more_often_than_a_short_one() {
        let add = |i: usize| ("table.add".to_string(), json!({"name": format!("T{i}")}));
        let tables = |s: &Session| s.model.as_ref().unwrap().tables.len();
        let synced = |steps: usize| {
            let mut s = Session::new();
            s.execute("model.new", &json!({"name": "M"})).unwrap();
            let batch: Vec<_> = (0..steps).map(add).collect();
            let before = SYNCED.with(std::cell::Cell::get);
            s.batch_atomic(&batch).unwrap();
            let n = SYNCED.with(std::cell::Cell::get) - before;

            assert_eq!(tables(&s), steps);
            let twice = [add(steps), add(0)];
            assert!(s.batch_atomic(&twice).is_err(), "T0 is there already");
            assert_eq!(tables(&s), steps, "the step before the failure is put back");
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(tables(&s), 0);
            s.execute("edit.redo", &json!({})).unwrap();
            assert_eq!(tables(&s), steps);
            n
        };
        assert_eq!(synced(40), synced(2));
    }

    /// Nor inside another batch, as an agent's `batch` or `bicraft-cli run` makes a report from a
    /// template: a failure in it puts back what was before the whole.
    #[test]
    fn a_batch_inside_a_batch_is_copied_no_more_often_for_being_long() {
        let add = |i: usize| ("table.add".to_string(), json!({"name": format!("T{i}")}));
        let tables = |s: &Session| s.model.as_ref().unwrap().tables.len();
        let synced = |steps: usize| {
            let mut s = Session::new();
            s.execute("model.new", &json!({"name": "M"})).unwrap();
            let before = SYNCED.with(std::cell::Cell::get);
            let whole = s.as_one_step("Whole", |s, _| {
                s.batch_atomic_with((0..steps).map(add).collect(), |_, _| Ok(()))
                    .map_err(|(_, e, _)| e)
            });
            assert_eq!(whole.unwrap().len(), steps);
            let n = SYNCED.with(std::cell::Cell::get) - before;
            assert_eq!(tables(&s), steps);
            let failed = s.as_one_step("Fails", |s, _| {
                s.batch_atomic_with(vec![add(steps), add(0)], |_, _| Ok(()))
                    .map_err(|(_, e, _)| e)
            });
            assert!(failed.is_err(), "T0 is there already");
            assert_eq!(tables(&s), steps, "all of the outer batch is put back");
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(tables(&s), 0, "one undo step");
            n
        };
        assert_eq!(synced(40), synced(2));
    }
}
