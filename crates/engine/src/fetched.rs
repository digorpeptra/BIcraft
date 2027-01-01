//! The rows a session read from a source that answers only when it is asked (a database, the web), held in memory
//! for a model that is in no file, or a table no file holds yet: the first question reads them where they came,
//! no file is written before (gap G854).
//!
//! Role: load table rows (import-mode)
//!
//! `model.refresh` of a model never saved, that of a project's new tables with `hold`, and `table.import` with `load`
//! read them ([`refresh`], [`load`]). Otherwise a project and a PBIX keep theirs in their files (`refresh.rs`,
//! `refresh_pbix.rs`): a project's save writes there the rows held ([`write_down`]).
//!
//! They are not a cache: nothing else has them, so they never give way to something else, and a load that
//! does not fit in the memory limit is refused, with the way through a file. They stand for a table as those of a
//! project do ([`crate::kept_rows`]): as long as its query and the source and type of each column are those they were
//! read for, whatever the names have become. A save writes them as loading the table would
//! ([`WaitingColumn::stored`]), and once a PBIX has them they are let go of.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use bicraft_data::connect::Connectors;
use bicraft_data::store::StoredColumn;
use bicraft_env::deadline;
use bicraft_mem::{Class, Pool, Reservation};
use bicraft_model::{SemanticModel, Table};
use bicraft_vertipaq::{CodedColumn, GrowingColumn};
use serde_json::{Value, json};

use crate::params::{opt_bool, opt_str};
use crate::pbix_struct::{Cols, GrowingCols, LoadError};
use crate::preview::store::{LiteralTable, WaitingColumn};
use crate::query_diagnostics::For;
use crate::refresh_parallel::{Halt, Within};
use crate::server_limits::stoppable;
use crate::write_memory::Loading;
use crate::{Session, Source};

/// The way a table too large for the memory is loaded.
const BY_FILE: &str = "save the report as a .pbix without rows (file.save_as with \"empty_tables\": true), then refresh \
                       it: the rows go to the file";

/// The rows of one table.
struct Rows {
    /// Its name when they were read, and what they depend on ([`crate::kept_rows::entry`]).
    name: String,
    of: Value,
    rows: usize,
    /// Those of each partition.
    parts: Vec<u64>,
    /// When they were read (ISO time).
    read_at: String,
    /// By the names the columns had.
    columns: Vec<(String, Arc<WaitingColumn>)>,
    held: Reservation,
}

/// The rows held, of each table once.
#[derive(Default)]
pub(crate) struct Fetched {
    tables: Mutex<Vec<Rows>>,
    /// Raised when rows come or go: what was made of them is made again.
    version: AtomicU64,
}

impl std::fmt::Debug for Fetched {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (tables, bytes) = self.with(|t| {
            let bytes = t.iter().map(|t| t.held.bytes()).fold(0, usize::saturating_add);
            (t.len(), bytes)
        });
        write!(f, "Fetched({tables} tables, {})", bicraft_mem::size_text(bytes))
    }
}

/// The rows a table was given, for a save ([`Fetched::stored`]).
pub(crate) struct Stored {
    pub rows: usize,
    pub columns: Cols,
    pub parts: Vec<u64>,
}

/// The rows a table was given, where they are: a save makes its own of a few columns at a time ([`ToWrite::column`]).
pub(crate) struct ToWrite {
    pub rows: usize,
    pub parts: Vec<u64>,
    columns: Vec<(String, Arc<WaitingColumn>)>,
}

impl ToWrite {
    /// The name of each column and the bytes held for it, about.
    pub fn columns(&self) -> impl Iterator<Item = (&str, usize)> {
        self.columns.iter().map(|(name, c)| (name.as_str(), c.bytes()))
    }

    /// The column at `place`, as reading it again would give it: it stays held here too.
    pub fn column(&self, place: usize) -> Result<(String, CodedColumn), String> {
        let (name, c) = self.columns.get(place).ok_or("its rows are no longer held")?;
        let mut c = c.stored().map_err(|e| format!("column `{name}`: {e}"))?;
        c.shrink_to_fit();
        Ok((name.clone(), c))
    }
}

impl Fetched {
    fn with<R>(&self, f: impl FnOnce(&mut Vec<Rows>) -> R) -> R {
        f(&mut self.tables.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn is_empty(&self) -> bool {
        self.with(|t| t.is_empty())
    }

    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }

    fn changed(&self) {
        self.version.fetch_add(1, Ordering::AcqRel);
    }

    /// How many rows of the table `t` is read again from are held.
    fn rows(&self, t: &Rows) -> usize {
        let same = |h: &&Rows| h.name == t.name || same_tag(&t.of, &h.of);
        self.with(|held| held.iter().find(same).map_or(0, |h| h.rows))
    }

    /// Holds `tables` instead of the rows of theirs there were.
    fn put(&self, tables: Vec<Rows>) {
        let gone = self.with(|held| {
            let (gone, kept) = std::mem::take(held).into_iter().partition::<Vec<_>, _>(|h| {
                tables.iter().any(|t| t.name == h.name || same_tag(&t.of, &h.of))
            });
            *held = kept;
            held.extend(tables);
            gone
        });
        self.changed();
        drop(gone);
    }

    /// Lets go of the rows of the tables `keep` refuses, by the name they were read under.
    fn retain(&self, keep: impl Fn(&str, &Value) -> bool) {
        let gone: Vec<Rows> = self.with(|held| {
            let (kept, gone) = std::mem::take(held)
                .into_iter()
                .partition(|h| keep(&h.name, &h.of));
            *held = kept;
            gone
        });
        if !gone.is_empty() {
            self.changed();
            drop(gone);
            bicraft_mem::give_back();
        }
    }

    /// What `f` says of the rows held for `t`, and of its data columns by their names in the model and there.
    fn of<R>(
        &self,
        model: &SemanticModel,
        t: &Table,
        f: impl FnOnce(&Rows, Vec<(String, Arc<WaitingColumn>)>) -> R,
    ) -> Option<R> {
        self.with(|held| {
            let named = |h: &&Rows| h.name == t.name && (same(&h.of, t) || t.lineage_tag.is_none());
            let h = held
                .iter()
                .find(named)
                .or_else(|| held.iter().find(|h| same(&h.of, t)))?;
            let (names, _) = crate::kept_rows::columns_of(&h.of, &h.name, model, t)?;
            let columns = names.into_iter().map(|(name, from)| {
                let (_, c) = h.columns.iter().find(|(n, _)| *n == from)?;
                Some((name, Arc::clone(c)))
            });
            Some(f(h, columns.collect::<Option<_>>()?))
        })
    }

    pub fn has(&self, model: &SemanticModel, t: &Table) -> bool {
        self.of(model, t, |_, _| ()).is_some()
    }

    /// When the rows of `t` were read.
    pub fn read_at(&self, model: &SemanticModel, t: &Table) -> Option<String> {
        self.of(model, t, |h, _| h.read_at.clone())
    }

    /// Lets go of every row.
    pub fn forget(&self) {
        self.retain(|_, _| false);
    }

    /// The table a question reads: its rows as they are held here.
    pub fn table(&self, model: &SemanticModel, t: &Table, pool: &'static Pool) -> Option<LiteralTable> {
        self.of(model, t, |h, columns| {
            let columns: HashMap<_, _> = columns.into_iter().map(|(n, c)| (n.to_lowercase(), c)).collect();
            LiteralTable::shared(h.rows, columns, pool)
        })
    }

    /// The rows of `t` for a save, each column made when it is asked for.
    pub fn to_write(&self, model: &SemanticModel, t: &Table) -> Option<ToWrite> {
        self.of(model, t, |h, columns| ToWrite {
            rows: h.rows,
            parts: h.parts.clone(),
            columns,
        })
    }

    /// The rows of `t` for a save, as reading them again would give them.
    pub fn stored(&self, model: &SemanticModel, t: &Table) -> Option<Result<Stored, String>> {
        let held = self.to_write(model, t)?;
        let columns = (0..held.columns.len())
            .map(|i| held.column(i))
            .collect::<Result<Cols, String>>();
        Some(columns.map(|columns| Stored {
            rows: held.rows,
            columns,
            parts: held.parts,
        }))
    }
}

fn tag(of: &Value) -> Option<&str> {
    of.get("tag").and_then(Value::as_str)
}

fn same_tag(a: &Value, b: &Value) -> bool {
    tag(a).is_some() && tag(a) == tag(b)
}

fn same(of: &Value, t: &Table) -> bool {
    t.lineage_tag.is_some() && tag(of) == t.lineage_tag.as_deref()
}

/// After the command `id` succeeded: the rows a file holds now, or whose model is gone, are let go of.
pub(crate) fn follow(s: &Session, id: &str, answer: &Value) {
    let held = &s.read_rows.fetched;
    if held.is_empty() {
        return;
    }
    if id == "model.refresh" {
        // (a file's refresh: it has the rows of the tables it names, newer ones)
        if matches!(s.source, Some(Source::Project { .. })) || !s.dirty {
            let named = answer.get("tables").and_then(Value::as_array);
            let named: Vec<&str> = named
                .into_iter()
                .flatten()
                .filter_map(|t| t.get("table")?.as_str())
                .collect();
            if !answer.get("held").is_some_and(|v| v.as_bool() == Some(true)) {
                held.retain(|name, _| !named.contains(&name));
            }
        }
        return;
    }
    if !["file.", "project."].iter().any(|p| id.starts_with(p)) && id != "model.new" && id != "template.new" {
        return;
    }
    // (a template holds no data: they stay here)
    if !s.dirty
        && let Some(Source::Package { package, .. }) = &s.source
        && (package.get(bicraft_pbix::DATA_MODEL).is_some() || package.has_deferred())
    {
        return held.forget();
    }
    let tables = s.model.as_ref().map(|m| m.tables.as_slice()).unwrap_or_default();
    held.retain(|name, of| tables.iter().any(|t| t.name == name || same(of, t)));
}

/// Whether the rows the refresh `p` reads are held in memory: no file is there to take them, or a project or a PBIX is
/// asked to `hold` those of tables it has none of, from which nothing it keeps was computed.
pub(crate) fn holds(s: &Session, p: &Value) -> Result<bool, String> {
    let hold = opt_bool(p, "hold")?.unwrap_or(false);
    if let (Some(model), Some(Source::Package { .. }), true, None) = (&s.model, &s.source, hold, &s.server) {
        // a PBIX: the tables its `DataModel` has no rows of, until a save writes them there
        let wanted = crate::refresh::string_list(p, "tables")?.unwrap_or_default();
        let new = |n: &String| {
            let mut named = model.tables.iter().filter(|t| t.name.eq_ignore_ascii_case(n));
            named.any(|t| !t.extra.contains_key("refreshPolicy") && left_out(s, t).is_none())
                && !crate::preview::in_file(s, n)
        };
        return Ok(!wanted.is_empty() && crate::partition::pbix_with_data(s) && wanted.iter().all(new));
    }
    let (Some(model), Some(Source::Project { .. }), true, None) = (&s.model, &s.source, hold, &s.server)
    else {
        return Ok(in_no_file(s));
    };
    let wanted = crate::refresh::string_list(p, "tables")?.unwrap_or_default();
    let newest = crate::newest_rows::of(s).unwrap_or_default();
    let new = |n: &String| {
        let lower = n.to_lowercase();
        !newest.kept.contains_key(&lower) && !newest.gives(s, &lower)
    };
    let computed =
        |t: &Table| crate::preview::is_calculated(t) || t.columns.iter().any(|c| c.expression.is_some());
    let kept = !newest.kept.is_empty() || newest.view.is_some();
    // (the keys of the sources are read with a refresh of the file)
    let keys = [crate::editor_settings::IMPORT, crate::editor_settings::REFRESH];
    let keys = keys
        .into_iter()
        .any(|k| crate::editor_settings::get(s, k) == Some(true));
    // (nor are rows of local files, which the refresh reads into the project with the others)
    let by_file = |n: &String| {
        let mut named = model.tables.iter().filter(|t| t.name.eq_ignore_ascii_case(n));
        named.any(|t| t.extra.contains_key("refreshPolicy") || left_out(s, t).is_some())
    };
    Ok(!wanted.is_empty()
        && wanted.iter().all(new)
        && !wanted.iter().any(by_file)
        && !(kept && model.tables.iter().any(computed))
        && !keys)
}

/// Whether the open model is in no file that can hold rows.
pub(crate) fn in_no_file(s: &Session) -> bool {
    s.server.is_none()
        && s.model.is_some()
        && !matches!(s.source, Some(Source::Package { .. } | Source::Project { .. }))
}

/// The rows held for `t`, as a refresh of a project has those it read, with those of each partition. `shelf` takes each
/// column as it is made.
pub(crate) fn stored_columns(
    s: &Session,
    model: &SemanticModel,
    t: &Table,
    shelf: &crate::refresh_rows::Shelf,
) -> Result<(Vec<StoredColumn>, Vec<usize>), String> {
    let gone = || "its rows are no longer held".to_string();
    let held = s.read_rows.fetched.to_write(model, t).ok_or_else(gone)?;
    let mut columns = Vec::with_capacity(held.columns.len());
    for i in 0..held.columns.len() {
        let (name, rows) = stoppable(|| held.column(i))?;
        let of = t.columns.iter().find(|c| c.name == name).ok_or_else(gone)?;
        let rows = crate::pbix_struct::stored_coded(model, true, rows)?;
        let mut one = [StoredColumn::new(name, of.data_type, rows)];
        shelf.take(&mut one).map_err(|e| e.to_string())?;
        columns.extend(one);
    }
    let parts = held
        .parts
        .iter()
        .map(|n| usize::try_from(*n).unwrap_or(usize::MAX));
    let parts: Vec<usize> = parts.collect();
    Ok((columns, if parts.is_empty() { vec![held.rows] } else { parts }))
}

/// Writes the rows held into the open project's own data, where a refresh puts them, and lets go of them. What to tell when
/// it could not: they are held still. Nothing to do for another file. `ends`: what ends the writing, though the save before it is done
/// or the refresh after it still to do.
pub(crate) fn write_down(s: &mut Session, ends: deadline::Ends) -> Vec<String> {
    let _ends = deadline::enter(ends);
    let (Some(Source::Project { .. }), Some(model)) = (&s.source, &s.model) else {
        return Vec::new();
    };
    let held = &s.read_rows.fetched;
    let tables: Vec<String> = match held.is_empty() {
        true => return Vec::new(),
        false => model
            .tables
            .iter()
            .filter(|t| held.has(model, t))
            .map(|t| t.name.clone())
            .collect(),
    };
    if tables.is_empty() {
        return Vec::new();
    }
    match crate::refresh::refresh_project(s, &json!({"tables": tables}), None, true) {
        Ok(out) => {
            s.read_rows.fetched.forget();
            let said = out
                .get("warnings")
                .and_then(Value::as_array)
                .into_iter()
                .flatten();
            let said = said.filter_map(|w| w.as_str().map(str::to_string));
            said.filter(|w| !w.starts_with("the model has unsaved edits"))
                .collect()
        }
        Err(e) => vec![format!(
            "the rows of {} are held in memory and could not be written ({e}): refresh the data to have them in the project",
            crate::kept_rows::named(&tables.iter().map(String::as_str).collect::<Vec<_>>())
        )],
    }
}

/// Whether a model in no file has tables whose rows a refresh reads and holds.
pub(crate) fn reads_a_source(s: &Session) -> bool {
    let tables = s.model.as_ref().map(|m| m.tables.as_slice()).unwrap_or_default();
    in_no_file(s) && tables.iter().any(|t| left_out(s, t).is_none())
}

/// What a load of tables is asked.
struct Asked<'a> {
    at: String,
    connectors: Connectors,
    root: Option<PathBuf>,
    clock: i64,
    offset_minutes: Option<i32>,
    allowed: &'a [String],
}

/// The rows of one table, read and not yet held.
struct Read {
    table: Rows,
    millis: u64,
    columns: usize,
    remarks: Vec<String>,
}

/// Reads the rows of `t`, partition after partition.
fn read(
    s: &Session,
    model: &SemanticModel,
    t: &Table,
    asked: &Asked<'_>,
    halt: &Halt,
) -> Result<Read, String> {
    let begun = Instant::now();
    let pool = s.preview.memory_pool();
    let trace = bicraft_data::stamp::Trace::new();
    let mut parts: Vec<(usize, GrowingCols)> = Vec::with_capacity(t.partitions.len());
    let mut m = model.clone();
    for p in &t.partitions {
        let query = p.expression.as_deref().unwrap_or_default();
        let limits = crate::pbix_struct::load_limits();
        let mut opts = crate::datasrc::source_options(
            Some(model),
            &s.privacy,
            &t.name,
            query,
            asked.root.as_deref(),
            limits,
        );
        opts.connectors = asked.connectors.clone();
        crate::clock::set_on(&mut opts, asked.clock, asked.offset_minutes);
        opts.cancel = Some(halt.cancel());
        opts.trace = Some(trace.clone());
        let mut loading = Loading::to_be_asked(pool);
        let named = (t.partitions.len() > 1).then_some(p.name.as_str());
        let part = s.query_diagnostics.load(
            For::Page,
            (&t.name, named),
            &opts,
            |(rows, _): &(usize, GrowingCols)| *rows,
            |opts| crate::pbix_struct::load_m_growing(t, &mut m, query, opts, &mut loading, true),
        );
        parts.push(part.map_err(|e| match e {
            LoadError::Source(e) => {
                halt.note(&e);
                crate::m_error_context::load_failure(&e, query, &opts, asked.root.as_deref())
            }
            LoadError::Rows(e)
                if bicraft_mem::Refused::is_said_in(&e) || e.contains("BICRAFT_MEMORY_LIMIT") =>
            {
                format!("{e}; {BY_FILE}")
            }
            LoadError::Rows(e) => e,
        })?);
    }
    let counts: Vec<usize> = parts.iter().map(|(n, _)| *n).collect();
    let rows = counts.iter().fold(0usize, |a, n| a.saturating_add(*n));
    if rows > crate::pbix_struct::MAX_ROWS {
        return Err(format!("more than {} rows", crate::pbix_struct::MAX_ROWS));
    }
    let columns = stoppable(|| together(parts, pool))?;
    if let Some((name, _)) = columns.iter().find(|(_, c)| c.len() != rows) {
        return Err(format!("partitions disagree on column '{name}'"));
    }
    let bytes = columns
        .iter()
        .map(|(_, c)| c.heap_bytes())
        .fold(0, usize::saturating_add);
    let mut held = pool.empty(Class::Kept);
    // (a question works in the rest)
    let most = pool.limit().map_or(usize::MAX, |limit| limit / 4 * 3);
    if bytes > most || held.try_grow(bytes).is_err() {
        return Err(format!(
            "its {rows} rows take {} of memory, too much to be held to answer questions under the memory limit \
             (BICRAFT_MEMORY_LIMIT); {BY_FILE}",
            bicraft_mem::size_text(bytes)
        ));
    }
    let storage = crate::datasrc::text_storage(model, true);
    let columns: Vec<_> = columns
        .into_iter()
        .map(|(name, c)| (name, Arc::new(WaitingColumn::only_here(c, storage))))
        .collect();
    Ok(Read {
        columns: columns.len(),
        millis: u64::try_from(begun.elapsed().as_millis()).unwrap_or(u64::MAX),
        remarks: crate::refresh_cache::remarks(&t.name, &trace).collect(),
        table: Rows {
            name: t.name.clone(),
            of: crate::kept_rows::entry(model, t, false, &counts),
            rows,
            read_at: asked.at.clone(),
            parts: match counts.len() {
                0 | 1 => Vec::new(),
                _ => counts.iter().map(|n| *n as u64).collect(),
            },
            columns,
            held,
        },
    })
}

/// The rows of the partitions one after the other: those of one are as they were read.
fn together(
    mut parts: Vec<(usize, GrowingCols)>,
    pool: &'static bicraft_mem::Pool,
) -> Result<GrowingCols, String> {
    if parts.len() == 1 {
        return Ok(parts.pop().map(|(_, columns)| columns).unwrap_or_default());
    }
    let mut all: GrowingCols = Vec::new();
    for (_, columns) in parts {
        let numbered = crate::pbix_struct::finished(columns, pool)?;
        for (name, column) in numbered {
            let at = match all.iter().position(|(n, _)| *n == name) {
                Some(at) => at,
                None => {
                    all.push((name, GrowingColumn::default()));
                    all.len().saturating_sub(1)
                }
            };
            if let Some((_, held)) = all.get_mut(at) {
                held.append_coded_later(column, &crate::pbix_struct::on_pool)
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(all)
}

/// Why `t` has no rows to be read here; `None`: it has.
fn left_out(s: &Session, t: &Table) -> Option<String> {
    let source = |kind: &str| {
        t.partitions
            .iter()
            .all(|p| p.source_type.eq_ignore_ascii_case(kind))
    };
    if t.partitions.is_empty() {
        return Some("no partition".into());
    }
    if source("calculated") {
        return Some("a calculated table: a question that reads it computes it".into());
    }
    if let Some(p) = t
        .partitions
        .iter()
        .find(|p| !p.source_type.eq_ignore_ascii_case("m"))
    {
        return Some(format!(
            "partition source `{}` is not refreshed by bicraft",
            p.source_type
        ));
    }
    let direct = |p: &bicraft_model::Partition| {
        p.mode
            .as_deref()
            .is_some_and(|m| m.eq_ignore_ascii_case("directQuery"))
    };
    if t.partitions.iter().any(direct) {
        return Some("DirectQuery partitions hold no imported rows".into());
    }
    crate::kept_data::runs_by_itself(s, t).then(|| "its files are read when a question needs them".into())
}

/// Reads the rows of `tables` and holds them, all or none.
fn fetch(s: &Session, tables: &[&Table], asked: &Asked<'_>) -> Result<Vec<Read>, String> {
    let model = crate::commands::model(s)?;
    let halt = Halt::of(s);
    let pool = s.preview.memory_pool();
    let within = Within {
        room: &|| pool.limit().is_none_or(|limit| pool.stats().used <= limit / 2),
        refused: &|r: &Result<_, String>| r.as_ref().is_err_and(|e| bicraft_mem::Refused::is_said_in(e)),
    };
    let width = crate::refresh_parallel::width(model);
    let one = |t: &&Table| {
        if halt.stops() {
            return Ok(None);
        }
        s.tell_loading(&t.name);
        s.tell_writing(crate::Writing::Loading(&t.name));
        read(s, model, t, asked, &halt).map(Some)
    };
    let results = crate::refresh_parallel::run_within(width, tables, one, &within);
    if s.is_cancelled() {
        return Err(format!("nothing was refreshed: {}", crate::CANCELLED));
    }
    let (mut done, mut failures, mut not_tried) = (Vec::new(), Vec::new(), Vec::new());
    for (t, r) in tables.iter().zip(results) {
        match r {
            Ok(Some(r)) => done.push(r),
            Ok(None) => not_tried.push(t.name.clone()),
            Err(e) => {
                let hint = match e.contains("external source, not evaluated") && asked.allowed.is_empty() {
                    true => " (pass allow_connectors, e.g. [\"postgresql\"], to let bicraft run it)",
                    false => "",
                };
                failures.push(format!("table '{}': {e}{hint}", t.name));
            }
        }
    }
    failures.extend(crate::refresh_parallel::not_tried(&not_tried));
    if !failures.is_empty() {
        return Err(format!(
            "nothing was refreshed (every import table must load): {}",
            crate::refresh::said_once(&failures)
        ));
    }
    Ok(done)
}

/// Holds what was read, and says it.
fn hold(s: &Session, done: Vec<Read>) -> (Vec<Value>, Vec<String>) {
    let (mut said, mut warnings, mut tables) = (Vec::new(), Vec::new(), Vec::new());
    for r in done {
        said.push(json!({
            "table": r.table.name, "origin": "m", "rows": r.table.rows, "columns": r.columns,
            "partitions": r.table.parts.len().max(1), "ms": r.millis,
        }));
        warnings.extend(r.remarks);
        let before = s.read_rows.fetched.rows(&r.table);
        warnings.extend(crate::refresh_cache::emptied_remark(
            &r.table.name,
            before,
            r.table.rows,
        ));
        tables.push(r.table);
    }
    if let Some(model) = &s.model {
        let names = tables.iter().map(|t| t.name.as_str());
        warnings.extend(crate::pbix_struct::binary_columns_blank(model, names));
    }
    s.read_rows.fetched.put(tables);
    (said, warnings)
}

/// `model.refresh` of a model in no file: reads the rows of its tables over a connector and holds them.
pub(crate) fn refresh(s: &mut Session, p: &Value, offset_minutes: Option<i32>) -> Result<Value, String> {
    for (key, what) in [("partitions", "ranges"), ("apply_refresh_policy", "periods")] {
        let asked = p.get(key).is_some_and(|v| !v.is_null() && *v != json!(false));
        if asked {
            return Err(format!(
                "`{key}`: the {what} of an incremental refresh are kept in a file: save the report first"
            ));
        }
    }
    let started = Instant::now();
    let wanted = crate::refresh::string_list(p, "tables")?;
    let allowed = crate::refresh::string_list(p, "allow_connectors")?.unwrap_or_default();
    let links = opt_bool(p, "external_links")?;
    let given_root = crate::datasrc::data_root_param(p)?;
    let root = crate::datasrc::effective_root(&given_root, s.data_root.as_deref());
    let (connectors, _) = crate::refresh::connectors(s, &allowed, links)?;
    let (clock, refreshed_at) = crate::refresh::now();
    let model = crate::commands::model(s)?;
    for name in wanted.iter().flatten() {
        if !model.tables.iter().any(|t| t.name.eq_ignore_ascii_case(name)) {
            return Err(crate::not_found::table(model, name));
        }
    }
    let (mut tables, mut skipped) = (Vec::new(), Vec::new());
    for t in &model.tables {
        let reason = match &wanted {
            Some(w) if !w.iter().any(|n| n.eq_ignore_ascii_case(&t.name)) => continue,
            None if crate::refresh_scope::excluded(t) => {
                Some(crate::refresh_scope::EXCLUDED_REASON.to_string())
            }
            _ => left_out(s, t),
        };
        match reason {
            Some(reason) => skipped.push(json!({"table": t.name, "reason": reason})),
            None => tables.push(t),
        }
    }
    if tables.is_empty() && wanted.is_none() {
        return Err(
            "model.refresh refreshes a PBIP project or a PBIX file, and the tables that a model in no file reads from a \
             database: this one has none (its files are read when a question needs them)"
                .into(),
        );
    }
    let names = connectors
        .names()
        .into_iter()
        .map(str::to_string)
        .collect::<Vec<_>>();
    let asked = Asked {
        at: refreshed_at.clone(),
        connectors,
        root,
        clock,
        offset_minutes,
        allowed: &allowed,
    };
    let done = fetch(s, &tables, &asked)?;
    let (tables, mut warnings) = hold(s, done);
    if !tables.is_empty() {
        warnings.push("the rows are held in memory, no file has them: save the report to keep them".into());
    }
    Ok(json!({
        "held": true, "refreshed_at": refreshed_at, "tables": tables, "skipped": skipped, "written": false,
        "connectors": names, "elapsed_ms": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        "warnings": warnings,
    }))
}

/// `table.import` with `load`: the rows of the table `name`, just added by `p`, whose answer is `out`.
pub(crate) fn load(s: &mut Session, p: &Value, out: &mut Value) -> Result<(), String> {
    let name = opt_str(p, "name")?.unwrap_or_default();
    let allowed = crate::refresh::string_list(p, "allow_connectors")?.unwrap_or_default();
    let (connectors, _) = crate::refresh::connectors(s, &allowed, opt_bool(p, "external_links")?)?;
    let (clock, at) = crate::refresh::now();
    let model = crate::commands::model(s)?;
    let table = model.tables.iter().find(|t| t.name.eq_ignore_ascii_case(name));
    let t = table.ok_or_else(|| crate::not_found::table(model, name))?;
    // (the rows of a local file were read by the import)
    if left_out(s, t).is_some() {
        return Ok(());
    }
    let asked = Asked {
        at,
        connectors,
        root: s.data_root.clone(),
        clock,
        offset_minutes: None,
        allowed: &allowed,
    };
    let done = fetch(s, &[t], &asked)?;
    let (tables, warnings) = hold(s, done);
    if let (Some(o), Some(said)) = (out.as_object_mut(), tables.first()) {
        o.insert("rows".into(), said.get("rows").cloned().unwrap_or(Value::Null));
        o.insert("held".into(), json!(true));
        if let Some(list) = o.entry("warnings").or_insert_with(|| json!([])).as_array_mut() {
            list.extend(warnings.into_iter().map(Value::String));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "fetched_tests.rs"]
mod tests;
