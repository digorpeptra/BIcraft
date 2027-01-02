//! Which rows are the newest of each table of the open project, in one place (gaps G638, G706): what its
//! visuals, DAX queries, exports and copies read, and what a refresh of some tables keeps of the others.
//!
//! Role: find table row (import-mode)
//!
//! A project has up to two files of rows, Desktop's `.pbi/cache.abf` and those of BIcraft's last refresh
//! (`.pbi/bicraft-data.bin`), each as old as itself, and a model that may have changed since either. For
//! each import table, the first of these that has it:
//!
//! 1. the newer file, when its rows are those the table's present query gives: the same text, over the same
//!    parameters and shared queries, whatever the table and its columns are called now;
//! 2. the older file, on the same condition;
//! 3. its query, when it can run here: a table given other rows, an edited step;
//! 4. `cache.abf`, though its rows are older than the model, and that is said wherever they are shown
//!    ([`older`]) until a refresh. Not when the last refresh read the table since: its rows are known to be
//!    others, the table has none until it is refreshed.
//!
//! Calculated tables and columns keep the values of the file they are in while nothing they come from is
//! another or read elsewhere ([`crate::recalc`]); else they are computed when they are read.
//!
//! An explicit `cache_abf` is the data asked for, whatever its age: the last refresh's are then not read.
//! A PBIX has one set of rows, and [`crate::preview::View`] alone says which of them the model still stands for.
//!
//! The rule reads the head of the refresh's file and the metadata of the backup, no row of either.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

use bicraft_data::store::{Head, StoredColumn, StoredTable, checked, read_head};
use bicraft_model::{Partition, SemanticModel, Table, rows_kept};
use bicraft_pbix::structural;
use serde_json::{Map, Value, json};

use crate::preview::{Given, View};
use crate::{Session, Source, kept_rows, refresh};

/// The snapshot note with what each calculated table (`""`) and column was computed from
/// ([`crate::recalc::prints`]): `{table: {column: 16 hex digits}}`.
pub(crate) const COMPUTED_NOTE: &str = "computed";

/// A file and its state: another size or time is another file.
type FileId = (PathBuf, u64, Option<SystemTime>);

fn file_id(p: &Path) -> Option<FileId> {
    let m = std::fs::metadata(p).ok()?;
    Some((p.to_path_buf(), m.len(), m.modified().ok()))
}

/// The rows of a table in the file of the last refresh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeptTable {
    /// Its name there.
    pub stored: String,
    /// Its columns to read there, by their names in the model and there. A calculated column that is not one
    /// is computed. Empty: all of them (a calculated table whose model lists none).
    pub columns: Vec<(String, String)>,
    /// They were read by the ranges of its refresh policy.
    pub ranges: bool,
}

/// See the module documentation.
#[derive(Debug, Default)]
pub(crate) struct Newest {
    /// The tables whose rows are those of the last refresh, by lower-cased name.
    pub kept: HashMap<String, KeptTable>,
    /// How the session's names read `cache.abf`, where that differs from its own.
    pub view: Option<View>,
    /// Lower-cased tables shown with rows of another definition: their query was tried and did not run.
    tried: Mutex<BTreeSet<String>>,
    /// Those `cache.abf` gives although the last refresh read them, by another definition.
    before_refresh: BTreeSet<String>,
}

/// What the session keeps of the rule.
#[derive(Default)]
pub(crate) struct Cache(Mutex<Kept>);

#[derive(Default)]
struct Kept {
    /// The model a backup was written for.
    held: Option<(FileId, Option<Arc<SemanticModel>>)>,
    newest: Option<(Key, Arc<Newest>)>,
    /// A file of the last refresh whose rows do not read.
    unread: Option<FileId>,
}

/// What [`Newest`] depends on: the session's revision, the two files, whether the backup is an explicit one, and
/// whether the refresh's file was left aside.
type Key = (u64, Option<FileId>, Option<FileId>, bool, bool);

impl std::fmt::Debug for Cache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Cache(..)")
    }
}

impl Cache {
    fn lock(&self) -> MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The rule for the open project; `None`: no project with a model is open.
pub(crate) fn of(s: &Session) -> Option<Arc<Newest>> {
    let Some(Source::Project { project, .. }) = &s.source else {
        return None;
    };
    let model = s.model.as_ref()?;
    let explicit = s.cache_abf.is_some();
    let backup = crate::cache_abf::path(s).ok().flatten().and_then(|p| file_id(&p));
    let own = refresh::readable_snapshot_path(project)
        .filter(|_| !explicit)
        .and_then(|p| file_id(&p));
    let left = own.is_some() && s.newest.lock().unread == own;
    let key = (s.revision, backup.clone(), own.clone(), explicit, left);
    if let Some((k, n)) = &s.newest.lock().newest
        && *k == key
    {
        return Some(Arc::clone(n));
    }
    let held = backup.clone().and_then(|f| held(s, f));
    let newer = refresh::active_snapshot(s).is_some();
    // (a newer backup that does not read is an error for whoever reads it, not a reason to show older rows)
    let own = own.filter(|_| !left && (newer || held.is_some() || backup.is_none()));
    let n = Arc::new(Newest::new(
        model,
        held.as_deref(),
        own.as_ref().map(|f| f.0.as_path()),
        newer,
    ));
    s.newest.lock().newest = Some((key, Arc::clone(&n)));
    Some(n)
}

/// The rows of the last refresh's file do not read: it is left aside until it changes.
pub(crate) fn unread(s: &Session) {
    if let Some(Source::Project { project, .. }) = &s.source {
        s.newest.lock().unread = refresh::readable_snapshot_path(project).and_then(|p| file_id(&p));
    }
}

/// The model the backup `file` was written for (`None`: it does not say).
fn held(s: &Session, file: FileId) -> Option<Arc<SemanticModel>> {
    if let Some((f, m)) = &s.newest.lock().held
        && *f == file
    {
        return m.clone();
    }
    // (outside the lock: it may read a large file)
    let none = |_: &bicraft_abf::FileEntry| false;
    let limits = bicraft_pbix::DataModelLimits::default();
    let model = bicraft_pbix::storage::read_file(&file.0, &none, &limits)
        .and_then(|f| bicraft_pbix::model_from_sqlitedb(&f.sqlitedb, None))
        .ok()
        .map(Arc::new);
    s.newest.lock().held = Some((file, model.clone()));
    model
}

/// What the head of a refresh's file says of its tables.
struct Heads {
    entries: Map<String, Value>,
    /// Each table's fingerprint, as hex digits.
    prints: Map<String, Value>,
    /// [`COMPUTED_NOTE`]; `None`: a file of before it.
    computed: Option<Map<String, Value>>,
}

impl Heads {
    fn read(path: &Path) -> Option<Heads> {
        let Head { notes, .. } = read_head(std::fs::File::open(path).ok()?)?;
        let note = |name: &str| -> Option<Map<String, Value>> {
            let (_, v) = notes.iter().find(|(k, _)| k == name)?;
            serde_json::from_str(v).ok()
        };
        let prints = note(crate::kept_data::TABLES_NOTE).or_else(|| {
            // a file of before the note, or of too many tables for one: they are read
            let own = refresh::read_told(path).ok()?;
            let print = |t: &bicraft_data::store::StoredTable| json!(format!("{:016x}", t.fingerprint));
            Some(
                own.snapshot
                    .tables
                    .iter()
                    .map(|t| (t.name.clone(), print(t)))
                    .collect(),
            )
        })?;
        Some(Heads {
            entries: kept_rows::entries(&notes),
            prints,
            computed: note(COMPUTED_NOTE),
        })
    }

    /// Whether the last refresh read `t`, under its name or another.
    fn read_table(&self, t: &Table) -> bool {
        self.prints.contains_key(&t.name) || kept_rows::entry_of(&self.entries, t).is_some()
    }

    /// The tables of `model` the file has the rows of. `computed`: the values of calculated tables and
    /// columns too, where nothing they come from changed.
    fn tables(&self, model: &SemanticModel, computed: bool) -> HashMap<String, KeptTable> {
        let now = match &self.computed {
            Some(_) if computed => prints(model),
            _ => Map::new(),
        };
        // whether the whole definition is the one of the refresh, read by ranges or not
        let whole = |t: &Table| {
            let print = self.prints.get(&t.name).and_then(Value::as_str)?;
            [false, true]
                .into_iter()
                .find(|ranges| print == format!("{:016x}", refresh::stored_fingerprint(model, t, *ranges)))
        };
        let same = |t: &Table, column: &str| match &self.computed {
            Some(was) => {
                let of = |m: &Map<String, Value>| m.get(&t.name).and_then(|x| x.get(column)).cloned();
                of(was).is_some_and(|w| of(&now) == Some(w))
            }
            None => whole(t).is_some(),
        };
        let mut out = HashMap::new();
        for t in &model.tables {
            if crate::storage_mode::is_direct_query(model, t) {
                continue;
            }
            let own = |c: &bicraft_model::Column| (c.name.clone(), c.name.clone());
            let mut table = if crate::preview::is_calculated(t) {
                if !computed || !self.prints.contains_key(&t.name) || !same(t, "") {
                    continue;
                }
                KeptTable {
                    stored: t.name.clone(),
                    columns: kept_rows::data_columns(t).map(own).collect(),
                    ranges: false,
                }
            } else {
                let found = match kept_rows::entry_of(&self.entries, t) {
                    Some((stored, e)) => {
                        kept_rows::columns_of(e, stored, model, t).map(|(columns, ranges)| KeptTable {
                            stored: stored.clone(),
                            columns,
                            ranges,
                        })
                    }
                    None => whole(t).map(|ranges| KeptTable {
                        stored: t.name.clone(),
                        columns: kept_rows::data_columns(t).map(own).collect(),
                        ranges,
                    }),
                };
                let Some(table) = found.filter(|f| self.prints.contains_key(&f.stored)) else {
                    continue;
                };
                table
            };
            if computed && table.stored == t.name {
                let calculated = t.columns.iter().filter(|c| c.expression.is_some());
                table
                    .columns
                    .extend(calculated.filter(|c| same(t, &c.name)).map(own));
            }
            out.insert(t.name.to_lowercase(), table);
        }
        out
    }
}

/// [`crate::recalc::prints`] as [`COMPUTED_NOTE`] has them.
fn prints(model: &SemanticModel) -> Map<String, Value> {
    let query = |t: &Table| kept_rows::query_print(model, t, crate::refresh_ranges::ranged(t));
    let all = crate::recalc::prints(model, &query);
    let mut out = Map::new();
    for t in &model.tables {
        let of = |c: Option<&str>| all.get(&(t.name.to_lowercase(), c.map(str::to_lowercase)));
        let mut one = Map::new();
        if let Some(p) = of(None) {
            one.insert(String::new(), json!(format!("{p:016x}")));
        }
        for c in t.columns.iter().filter(|c| c.expression.is_some()) {
            if let Some(p) = of(Some(&c.name)) {
                one.insert(c.name.clone(), json!(format!("{p:016x}")));
            }
        }
        if !one.is_empty() {
            out.insert(t.name.clone(), Value::Object(one));
        }
    }
    out
}

/// [`COMPUTED_NOTE`] for a refresh over `model`.
pub(crate) fn computed_note(model: &SemanticModel) -> (String, String) {
    (COMPUTED_NOTE.into(), Value::Object(prints(model)).to_string())
}

impl Newest {
    /// The rule for `model`: `held` is the one the backup was written for, `own` the file of the last
    /// refresh, `newer` than the backup or not.
    fn new(model: &SemanticModel, held: Option<&SemanticModel>, own: Option<&Path>, newer: bool) -> Newest {
        let mut out = Newest::default();
        if newer || held.is_none() {
            let heads = own.and_then(Heads::read);
            out.kept = heads.as_ref().map(|h| h.tables(model, true)).unwrap_or_default();
            if let Some(held) = held {
                let now = aligned(model, held);
                let read = |t: &&Table| {
                    !out.kept.contains_key(&t.name.to_lowercase())
                        && heads.as_ref().is_some_and(|h| h.read_table(t))
                };
                let since: Vec<String> = now.tables.iter().filter(read).map(|t| t.name.clone()).collect();
                let view = out.backup(held, &now, since.clone());
                let left = |t: &String| !view.defined.contains(t);
                let calculated = |n: &String| {
                    let t = now.tables.iter().find(|t| t.name == *n);
                    t.is_some_and(crate::preview::is_calculated)
                };
                out.before_refresh = since
                    .iter()
                    .filter(|n| !calculated(n))
                    .map(|n| n.to_lowercase())
                    .filter(left)
                    .collect();
                out.view = Some(view).filter(|v| *v != View::default());
            }
            return out;
        }
        let Some(held) = held else { return out };
        let now = aligned(model, held);
        let mut view = out.backup(held, &now, Vec::new());
        // what the backup does not hold may be in the older file
        if (!view.defined.is_empty() || !view.incomplete.is_empty())
            && let Some(heads) = own.and_then(Heads::read)
        {
            let mut kept = heads.tables(model, false);
            kept.retain(|t, _| view.defined.contains(t) || view.incomplete.contains(t));
            if !kept.is_empty() {
                out.kept = kept;
                view = out.backup(held, &now, Vec::new());
            }
        }
        out.view = Some(view).filter(|v| *v != View::default());
        out
    }

    /// How `now` reads the backup of `held`, but for the tables kept elsewhere.
    fn backup(&self, held: &SemanticModel, now: &SemanticModel, read_since: Vec<String>) -> View {
        let kept = |t: &&Table| self.kept.contains_key(&t.name.to_lowercase());
        let given = Given {
            elsewhere: now.tables.iter().filter(kept).map(|t| t.name.clone()).collect(),
            asked_otherwise: asked_otherwise(held, now),
            keep_older: true,
            read_since,
        };
        View::over(held, now, &given)
    }

    /// Whether `table` (lower-cased) is read from `cache.abf`, with the rows its definition gives.
    pub(crate) fn gives(&self, s: &Session, table: &str) -> bool {
        let backup = crate::cache_abf::path(s).ok().flatten().and_then(|p| file_id(&p));
        let Some(held) = backup.and_then(|f| held(s, f)) else {
            return false;
        };
        let view = self.view.as_ref();
        let otherwise = view.is_some_and(|v| v.defined.contains(table) || v.incomplete.contains(table));
        let stored = view.and_then(|v| v.tables.iter().find(|(_, new)| new == table));
        let stored = stored.map_or(table, |(old, _)| old);
        !otherwise
            && !self.kept.contains_key(table)
            && held.tables.iter().any(|t| t.name.to_lowercase() == stored)
    }

    /// The query of `table` was tried and does not run here: its former rows are shown.
    pub(crate) fn shows_older(&self, table: &str) {
        let mut tried = self.tried.lock().unwrap_or_else(PoisonError::into_inner);
        tried.insert(table.to_lowercase());
    }

    /// How many tables [`Newest::shows_older`] was told of.
    pub(crate) fn tried(&self) -> usize {
        self.tried.lock().unwrap_or_else(PoisonError::into_inner).len()
    }
}

/// A table of the last refresh under the names of the model now.
pub(crate) struct Taken {
    /// Its name in the file of that refresh.
    pub from: String,
    pub table: StoredTable,
}

/// The tables `kept` ([`Newest::kept`]) of `own`, under the names of `model`, with the calculated columns whose
/// values still are theirs.
pub(crate) fn taken(
    kept: &HashMap<String, KeptTable>,
    own: &refresh::OwnData,
    model: &SemanticModel,
) -> Result<Vec<Taken>, String> {
    let mut out = Vec::new();
    for t in &model.tables {
        let Some(k) = kept.get(&t.name.to_lowercase()) else {
            continue;
        };
        let Some(st) = own.snapshot.table(&k.stored) else {
            continue;
        };
        let find = |held: &String| st.column(held);
        let data = |name: &String| kept_rows::data_columns(t).any(|c| c.name == *name);
        // (a calculated column BIcraft could not compute is not there)
        if k.columns
            .iter()
            .any(|(name, held)| data(name) && find(held).is_none())
        {
            continue;
        }
        let named = k.columns.iter().filter_map(|(name, held)| {
            let mut c = find(held)?.clone();
            c.name.clone_from(name);
            Some(c)
        });
        let columns: Vec<StoredColumn> = match k.columns.is_empty() {
            true => st.columns.clone(),
            false => named.collect(),
        };
        let columns = checked(columns).map_err(|e| format!("table '{}': {e}", t.name))?;
        out.push(Taken {
            from: k.stored.clone(),
            table: StoredTable {
                name: t.name.clone(),
                fingerprint: refresh::stored_fingerprint(model, t, k.ranges),
                origin: st.origin.clone(),
                columns,
            },
        });
    }
    Ok(out)
}

/// Gives `ev`, which computes a calculated table that is not in the model yet, the rows that the last refresh kept of
/// the open project's tables: those the rest of the session shows. What it returns holds them.
pub(crate) fn provide(
    s: &Session,
    model: &SemanticModel,
    ev: &mut crate::preview::StructEval,
) -> Result<Option<crate::refresh_rows::Shelf>, String> {
    let (Some(newest), Some(Source::Project { project, .. })) = (of(s), &s.source) else {
        return Ok(None);
    };
    let Some(path) = refresh::readable_snapshot_path(project).filter(|_| !newest.kept.is_empty()) else {
        return Ok(None);
    };
    let shelf = crate::refresh_rows::Shelf::new();
    let stored: Vec<&str> = newest.kept.values().map(|k| k.stored.as_str()).collect();
    let own = refresh::read_told(&path)?.with_rows(&stored, &shelf)?;
    for t in taken(&newest.kept, &own, model)? {
        ev.provide_kept(&t.table.name, &t.table.columns);
    }
    Ok(Some(shelf))
}

/// `model` as `held` spells what is the same in both: the ends of lines and the spaces around an expression,
/// which a project's files do not keep, and the partitions a refresh policy gave a table.
pub(crate) fn aligned(model: &SemanticModel, held: &SemanticModel) -> SemanticModel {
    let mut out = crate::convert::align_with_cache(model, held);
    let of: Vec<Option<&Table>> = out
        .tables
        .iter()
        .map(|t| structural::stored_table(held, &out, &t.name))
        .collect();
    for (t, h) in out.tables.iter_mut().zip(of) {
        let Some(h) = h else { continue };
        let query = crate::refresh_policy::query_of;
        let ranged = crate::refresh_ranges::ranged;
        if (t.partitions.len() == h.partitions.len()
            && t.partitions
                .iter()
                .zip(&h.partitions)
                .all(|(a, b)| same_query(a, b)))
            || ((ranged(t) || ranged(h))
                && query(t).is_some()
                && same_text(query(t).as_deref(), query(h).as_deref()))
        {
            t.partitions.clone_from(&h.partitions);
        }
        for c in t.columns.iter_mut().filter(|c| c.expression.is_some()) {
            if let Some(o) = h.columns.iter().find(|o| o.name == c.name)
                && same_text(o.expression.as_deref(), c.expression.as_deref())
            {
                c.expression.clone_from(&o.expression);
            }
        }
    }
    out
}

fn same_text(a: Option<&str>, b: Option<&str>) -> bool {
    let lines = |e: &str| e.replace("\r\n", "\n").trim().to_string();
    a == b || a.map(lines) == b.map(lines)
}

fn same_query(a: &Partition, b: &Partition) -> bool {
    let mode = |p: &Partition| {
        let m = p.mode.as_deref().unwrap_or("import").to_ascii_lowercase();
        if m == "default" { "import".to_string() } else { m }
    };
    a.source_type.eq_ignore_ascii_case(&b.source_type)
        && mode(a) == mode(b)
        && same_text(a.expression.as_deref(), b.expression.as_deref())
}

/// The import tables of `now` whose query has the text it had in `held`, over a parameter or a shared query
/// that has another.
pub(crate) fn asked_otherwise(held: &SemanticModel, now: &SemanticModel) -> Vec<String> {
    let texts = |m: &SemanticModel| -> HashMap<String, String> {
        let shared = m.expressions.iter().map(|e| (&e.name, &e.expression));
        let tables = m.tables.iter().filter_map(|t| match t.partitions.as_slice() {
            [p] if p.source_type.eq_ignore_ascii_case("m") => Some((&t.name, p.expression.as_ref()?)),
            _ => None,
        });
        tables
            .chain(shared)
            .map(|(n, e)| (n.clone(), e.clone()))
            .collect()
    };
    if texts(held) == texts(now) && held.tables.iter().all(|t| mark_of(t).is_none()) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for t in now.tables.iter().filter(|t| !crate::preview::is_calculated(t)) {
        if let Some(h) = structural::stored_table(held, now, &t.name)
            && structural::same_rows(h, t)
            && rows_print(held, h) != reads_print(now, t)
        {
            out.push(t.name.clone());
        }
    }
    out
}

/// The annotation of a table of a PBIX whose rows were read by other parameters or shared queries than the file
/// has: the print of those, and when the rows were read. A later refresh by another program has another time.
///
/// Of the model itself, of a refreshed PBIX: which definition the rows of each import table were read by,
/// `{table: [the print of its query and of what it reads, when they were read]}`. Written by a refresh only, so
/// that a file saved after a parameter changed still says its rows are older.
pub(crate) const READ_BY: &str = "BIcraft_RowsReadBy";

/// The print and the time that `t` is marked with.
fn mark_of(t: &Table) -> Option<(&str, i64)> {
    let mark = t.annotations.iter().find(|a| a.name == READ_BY)?;
    let (print, at) = mark.value.split_once('@')?;
    Some((print, at.parse().ok()?))
}

/// A print of the parameters and the shared queries that the query of `t` reads.
fn reads_print(m: &SemanticModel, t: &Table) -> String {
    let queries = t.partitions.iter().filter_map(|p| p.expression.as_deref());
    let mut all: Vec<(String, String)> = queries
        .flat_map(|q| crate::datasrc::shared_for(m, &t.name, q))
        .map(|(n, e)| (n, e.replace("\r\n", "\n").trim().to_string()))
        .collect();
    if crate::refresh_ranges::ranged(t) {
        all.retain(|(n, _)| n != "RangeStart" && n != "RangeEnd");
    }
    all.sort();
    all.dedup();
    let parts: Vec<&str> = all.iter().flat_map(|(n, e)| [n.as_str(), e.as_str()]).collect();
    format!("{:016x}", bicraft_data::store::fingerprint(&parts))
}

/// The print of what the rows stored for `t` of `held` were read by.
fn rows_print(held: &SemanticModel, t: &Table) -> String {
    mark_of(t).map_or_else(|| reads_print(held, t), |(print, _)| print.to_string())
}

/// `model` as a PBIX that keeps the rows of `held` holds it: the tables whose rows were read by other parameters
/// or shared queries marked so, and no other. `at`: when the rows of a table were read.
pub(crate) fn marked(
    held: &SemanticModel,
    model: &SemanticModel,
    at: &dyn Fn(&str) -> Option<i64>,
) -> SemanticModel {
    let older = asked_otherwise(held, model);
    let mut out = model.clone();
    for t in &mut out.tables {
        let mark = older.contains(&t.name).then(|| {
            let h = structural::stored_table(held, model, &t.name)?;
            let time = match mark_of(h) {
                Some((_, time)) => time,
                None => at(&h.name).unwrap_or(0),
            };
            Some(format!("{}@{time}", rows_print(held, h)))
        });
        t.annotations.retain(|a| a.name != READ_BY);
        t.annotations
            .extend(mark.flatten().map(|value| bicraft_model::Annotation {
                name: READ_BY.into(),
                value,
            }));
        // the rows of queries that read another place now
        if let Some(h) = structural::stored_table(held, model, &t.name)
            && structural::same_rows(h, t)
        {
            rows_kept::keep_rows(h, t, at(&h.name));
        }
    }
    out
}

/// [`marked`] for a save of the open PBIX.
pub(crate) fn marked_for_file(s: &Session, model: &SemanticModel) -> SemanticModel {
    let saved = crate::history::saved_model(s);
    let Some(held) = saved.as_ref().map(|h| h.get()).or(s.model.as_ref()) else {
        return model.clone();
    };
    let info = crate::refresh_info::load(s);
    marked(held, model, &|t| info.as_ref()?.table(t)?.last_refresh())
}

/// The rows of the tables `read` were just read by what `model` has.
pub(crate) fn unmark(model: &mut SemanticModel, read: &dyn Fn(&str) -> bool) {
    for t in model.tables.iter_mut().filter(|t| read(&t.name)) {
        t.annotations
            .retain(|a| a.name != READ_BY && a.name != rows_kept::ROWS_KEPT);
    }
}

/// The import tables of `now` that keep the rows their queries read from another place
/// ([`rows_kept::keep_rows`]), stored in a file of the model `held`.
fn kept_from_elsewhere(s: &Session, held: &SemanticModel, now: &SemanticModel) -> Vec<String> {
    let noted = |m: &SemanticModel| {
        let mut all = m.tables.iter().flat_map(|t| &t.annotations);
        all.any(|a| a.name == rows_kept::ROWS_KEPT)
    };
    if !noted(held) && !noted(now) {
        return Vec::new();
    }
    let info = crate::refresh_info::load(s);
    let other = |t: &&Table| {
        structural::stored_table(held, now, &t.name).is_some_and(|h| {
            let read = info.as_ref().and_then(|i| i.table(&h.name)?.last_refresh());
            structural::same_rows(h, t) && rows_kept::reads_elsewhere(h, t, read)
        })
    };
    let tables = now.tables.iter().filter(other);
    tables.map(|t| t.name.clone()).collect()
}

/// A table shown with rows older than the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Older {
    pub table: String,
    /// Its query, a parameter it reads or its columns are others now; else its rows are of before the last
    /// refresh, which read it by another definition.
    pub changed: bool,
}

/// The model annotation of a refreshed PBIX that says which definition the rows of each import table were
/// read by: `{table: [the print of its query and of what it reads, when they were read]}`. Written by a
/// refresh only, so that a file saved after a parameter changed still says its rows are older.
/// ([`READ_BY`] is on a table, and written by a save: it also serves a file that another program refreshed.)
const NOTED_BY: &str = "BIcraft_RowsReadBy";

fn read_by_note(model: &SemanticModel) -> Map<String, Value> {
    match noted(model).and_then(|x| serde_json::from_str(x).ok()) {
        Some(Value::Object(o)) => o,
        _ => Map::new(),
    }
}

/// What [`NOTED_BY`] says in `model`.
pub(crate) fn noted(model: &SemanticModel) -> Option<&str> {
    let found = model.annotations.iter().find(|a| a.name == NOTED_BY);
    found.map(|a| a.value.as_str())
}

/// Puts `note` in `model` as its [`NOTED_BY`]; `false`: it has it already.
pub(crate) fn give_note(model: &mut SemanticModel, note: &str) -> bool {
    if noted(model) == Some(note) {
        return false;
    }
    model.annotations.retain(|a| a.name != NOTED_BY);
    model.annotations.push(bicraft_model::Annotation {
        name: NOTED_BY.into(),
        value: note.into(),
    });
    true
}

/// The table `old` of `model` is now `new`: what [`NOTED_BY`] says of its rows is said of it under that name.
pub(crate) fn note_renamed(model: &mut SemanticModel, old: &str, new: &str) {
    let mut note = read_by_note(model);
    if let Some(of) = note.remove(old) {
        note.insert(new.to_string(), of);
        give_note(model, &Value::Object(note).to_string());
    }
}

/// Notes in `model` that the rows of the import tables `refreshed` were read `at` (ISO time) by the
/// definitions they have there; the entries of the other tables stay.
pub(crate) fn note_read(model: &mut SemanticModel, refreshed: &[String], at: &str) {
    let mut note = read_by_note(model);
    note.retain(|name, _| model.tables.iter().any(|t| t.name == *name));
    for t in model.tables.iter().filter(|t| !crate::preview::is_calculated(t)) {
        if refreshed.iter().any(|n| n.eq_ignore_ascii_case(&t.name)) {
            let print = kept_rows::query_print(model, t, crate::refresh_ranges::ranged(t));
            note.insert(t.name.clone(), json!([print, at]));
        }
    }
    if note.is_empty() {
        model.annotations.retain(|a| a.name != NOTED_BY);
    } else {
        give_note(model, &Value::Object(note).to_string());
    }
}

/// The import tables whose rows were read by another definition than the one they have now, as [`NOTED_BY`]
/// tells. One that another program refreshed since (its rows have another time) is not known.
fn read_otherwise(s: &Session, model: &SemanticModel) -> Vec<String> {
    let note = read_by_note(model);
    if note.is_empty() {
        return Vec::new();
    }
    let Some(times) = crate::refresh_info::load(s).map(|i| i.times()) else {
        return Vec::new();
    };
    // (the file has a table renamed since its save under its former name)
    let saved = crate::history::saved_model(s);
    let held = saved.as_ref().map(|h| h.get());
    let other = |t: &&Table| {
        let of = |i: usize| note.get(&t.name)?.get(i)?.as_str();
        let stored = held.and_then(|h| structural::stored_table(h, model, &t.name));
        let stored = stored.map_or(&t.name, |h| &h.name).to_lowercase();
        of(1).is_some_and(|at| times.get(&stored).is_some_and(|x| x == at))
            && of(0).is_some_and(|p| p != kept_rows::query_print(model, t, crate::refresh_ranges::ranged(t)))
    };
    let tables = model.tables.iter().filter(other);
    tables.map(|t| t.name.clone()).collect()
}

/// The tables of the open file whose rows shown are older than its model, until a refresh.
pub(crate) fn older(s: &Session) -> Vec<Older> {
    let Some(model) = &s.model else {
        return Vec::new();
    };
    let one = |changed: bool| {
        move |t: &Table| Older {
            table: t.name.clone(),
            changed,
        }
    };
    let Some(n) = of(s) else {
        // a PBIX: its rows stay those of the parameters it was refreshed with
        if !matches!(s.source, Some(Source::Package { .. })) {
            return Vec::new();
        }
        let saved = crate::history::saved_model(s);
        let held = saved.as_ref().map_or(model, |h| h.get());
        let mut names = asked_otherwise(held, model);
        if !names.is_empty() {
            // (a mark that another program's refresh left behind)
            let info = crate::refresh_info::load(s);
            names.retain(|n| {
                let h = structural::stored_table(held, model, n);
                h.and_then(|h| Some((mark_of(h)?.1, info.as_ref()?.table(&h.name)?.last_refresh()?)))
                    .is_none_or(|(marked, now)| marked == 0 || now <= marked)
            });
        }
        names.extend(read_otherwise(s, model));
        names.extend(kept_from_elsewhere(s, held, model));
        return model
            .tables
            .iter()
            .filter(|t| names.contains(&t.name))
            .map(one(true))
            .collect();
    };
    let tried = n.tried.lock().unwrap_or_else(PoisonError::into_inner);
    let changed = |t: &&Table| {
        let lower = t.name.to_lowercase();
        let incomplete = n.view.as_ref().is_some_and(|v| v.incomplete.contains(&lower));
        incomplete && (tried.contains(&lower) || !crate::kept_data::runs_by_itself(s, t))
    };
    let mut out: Vec<Older> = model.tables.iter().filter(changed).map(one(true)).collect();
    // a project made from a PBIX whose rows came from another place
    let backup = crate::cache_abf::path(s).ok().flatten().and_then(|p| file_id(&p));
    let mut elsewhere = backup
        .and_then(|f| held(s, f))
        .map_or_else(Vec::new, |h| kept_from_elsewhere(s, &h, model));
    elsewhere.retain(|t| !n.kept.contains_key(&t.to_lowercase()) && !out.iter().any(|o| o.table == *t));
    out.extend(elsewhere.into_iter().map(|table| Older { table, changed: true }));
    for t in model
        .tables
        .iter()
        .filter(|t| n.before_refresh.contains(&t.name.to_lowercase()))
    {
        if !out.iter().any(|o| o.table == t.name) {
            out.push(one(false)(t));
        }
    }
    out
}

/// [`older`] in words, one sentence for each reason.
pub(crate) fn said(older: &[Older]) -> Vec<String> {
    let of = |changed: bool| -> Vec<&str> {
        let of = older.iter().filter(|o| o.changed == changed);
        of.map(|o| o.table.as_str()).collect()
    };
    let mut out = Vec::new();
    let (changed, before) = (of(true), of(false));
    if !changed.is_empty() {
        out.push(format!(
            "the rows of {} are older than the model: a query, a parameter or a column changed since they were \
             read, refresh the data",
            kept_rows::named(&changed)
        ));
    }
    if !before.is_empty() {
        out.push(format!(
            "the rows of {} are those of .pbi/cache.abf, older than the last refresh's, which are no longer those \
             of the table as it is defined: refresh the data",
            kept_rows::named(&before)
        ));
    }
    out
}

/// [`said`], as whoever asks may hear it: a reader held to a server's model roles learns no table.
pub(crate) fn told(s: &Session) -> Vec<String> {
    told_of(&older(s))
}

fn told_of(older: &[Older]) -> Vec<String> {
    if !older.is_empty() && crate::call_scope::served_now().is_some() {
        return vec!["some rows are older than the model: refresh the data".into()];
    }
    said(older)
}

/// The older tables something that names what `named` holds (names, DAX or JSON) may read: those it names, or
/// a measure it reaches does, and those a calculated table or column it names is computed from.
fn read_by(s: &Session, named: &dyn Fn() -> String) -> Vec<Older> {
    let older = older(s);
    let Some(model) = s.model.as_ref().filter(|_| !older.is_empty()) else {
        return Vec::new();
    };
    // with the expressions of the measures it names, and of those they name
    let mut named = named().to_lowercase();
    let mut left: Vec<(String, String)> = model
        .tables
        .iter()
        .flat_map(|t| &t.measures)
        .map(|m| (m.name.to_lowercase(), m.expression.to_lowercase()))
        .collect();
    loop {
        let names = |m: &(String, String)| {
            named.contains(&format!("[{}]", m.0)) || named.contains(&format!("\"{}\"", m.0))
        };
        let (reached, others): (Vec<_>, Vec<_>) = left.into_iter().partition(names);
        if reached.is_empty() {
            break;
        }
        left = others;
        for (_, e) in reached {
            named.push('\n');
            named.push_str(&e);
        }
    }
    // as a word of its own: a table may be called `a`
    let texts = |name: &str| {
        let name = name.to_lowercase();
        let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        named.match_indices(&name).any(|(at, _)| {
            let before = named.get(..at).and_then(|t| t.chars().next_back());
            let after = named
                .get(at.saturating_add(name.len())..)
                .and_then(|t| t.chars().next());
            !word(before) && !word(after)
        })
    };
    let one = |o: &Older| {
        let from = crate::recalc::readers(model, std::slice::from_ref(&o.table));
        texts(&o.table)
            || from.tables.iter().any(|t| texts(t))
            || from.columns.iter().any(|(t, c)| texts(t) && texts(c))
    };
    older.into_iter().filter(one).collect()
}

/// Names in the answer `v` the tables with older rows it may be made of (`older_rows`).
pub(crate) fn name(s: &Session, v: &mut Value, named: &dyn Fn() -> String) -> Vec<String> {
    let older = read_by(s, named);
    if let (false, Some(o)) = (older.is_empty(), v.as_object_mut()) {
        let served = crate::call_scope::served_now().is_some();
        let tables = older.iter().map(|o| json!(o.table));
        let tables: Vec<Value> = if served { Vec::new() } else { tables.collect() };
        o.insert("older_rows".into(), Value::Array(tables));
    }
    told_of(&older)
}

/// [`name`], and says it among the answer's `warnings`.
pub(crate) fn say(s: &Session, v: &mut Value, named: &dyn Fn() -> String) {
    let told = name(s, v, named);
    if told.is_empty() {
        return;
    }
    if let Some(o) = v.as_object_mut() {
        let list = o.entry("warnings").or_insert_with(|| json!([]));
        if let Some(list) = list.as_array_mut() {
            list.extend(told.into_iter().map(Value::String));
        }
    }
}

#[cfg(test)]
#[path = "newest_rows_tests.rs"]
mod tests;
