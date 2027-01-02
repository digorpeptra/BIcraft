//! Structural edits of a PBIX model (gap G1): saving tables, columns and relationships that were
//! added, removed, renamed or given new data, and the `table.import` / `table.set_data`
//! commands that give a table its data.
//!
//! `file.save` on a PBIX goes through [`write_model_with`]: a model without structural differences
//! takes the metadata-only path; otherwise the values of every new table and column are
//! gathered here and written by `bicraft_pbix::structural` (VertiPaq encoding, system tables,
//! storage rows, ABF entries):
//!
//! - import tables (`m` partitions): the query runs in `bicraft-data`'s Power Query evaluator
//!   (literals, Enter data, the common transforms; CSV/JSON/Excel files and folders only under the session's
//!   opt-in `data_root`), with the model's culture and the queries/parameters it references
//!   (`crate::datasrc`); text is stored as Analysis Services stores it (no trailing blanks, one
//!   spelling per equivalent value);
//! - calculated tables: DAX literal tables (`DATATABLE`, `{…}`, `ROW`, `CALENDAR`) through
//!   `bicraft-data`, anything else through the viewer's DAX evaluator; a calculated table
//!   without declared columns gets them from the result;
//! - calculated columns (of new tables, replaced tables or existing tables): the DAX evaluator,
//!   row by row;
//! - a data column added to an existing import table: the table's `m` partitions run again and
//!   the new column's values are matched to the stored rows through the stored columns (the
//!   query must still return the stored rows); otherwise give the table new data with
//!   `table.set_data`;
//! - tables of several `m` partitions: each partition's query runs on its own; each partition
//!   keeps its rows (`bicraft_pbix::structural::PartitionRows`).
//!
//! Whatever cannot be evaluated exactly is refused with the reason; nothing is written then.

use bicraft_model::NameCase;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use bicraft_data::csv::{CsvOptions, read_csv_of};
use bicraft_data::{Chunk, Culture, DataType, TableData, Values};
use bicraft_model::{Column, Partition, SemanticModel, Table};
use bicraft_opc::{FileBytes, Package};
use bicraft_pbix::structural::{
    self, ColumnValues, DataModelEditor, EncodedTable, NewColumnValues, PartitionRows, StructuralData,
    TableValues,
};
use bicraft_scan::pool::Looking as _;
use bicraft_vertipaq::{CellValue, CodedColumn, GrowingColumn, JoinedColumn};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::commands::model;
use crate::desktop_defaults::default_summarize;
use crate::edit::{check_name, new_guid};
use crate::params::{allow, opt_bool, opt_str, str_param};
use crate::preview::StructEval;
use crate::preview::store::{StoredPart, model_table};
use crate::query_diagnostics::{Diagnostics, For};
use crate::read_rows::Reading;
use crate::storage_mode::DIRECT;
use crate::write_memory::{Loading, WriteMemory};

/// Largest CSV file `table.import {csv}` reads: its data becomes an M `#table` literal in the
/// model. Larger files load through `m` (`Csv.Document(File.Contents(…))` under `data_root`),
/// which streams the file (`docs/formats/data-sources.md`, *Fast CSV loading*).
const MAX_CSV_BYTES: u64 = 256 << 20;
/// Most rows of one table written or evaluated by a structural save.
pub(crate) const MAX_ROWS: usize = bicraft_pbix::structural::MAX_ROWS;

/// The M limits of a structural save's loads: [`MAX_ROWS`] rows, and the evaluator's default
/// work per row (its step budget over its row cap) for each of them, so that the step budget
/// does not cap the rows below [`MAX_ROWS`]; the time limit still bounds a runaway query.
pub(crate) fn load_limits() -> bicraft_data::Limits {
    let d = bicraft_data::Limits::default();
    let per_row = d.max_steps / u64::try_from(d.max_rows.max(1)).unwrap_or(u64::MAX);
    bicraft_data::Limits {
        max_rows: MAX_ROWS,
        max_steps: d
            .max_steps
            .max(per_row.saturating_mul(u64::try_from(MAX_ROWS).unwrap_or(u64::MAX))),
        ..d
    }
}

/// Writes `model` into a copy of `package` (see the module documentation). PBIT and thin
/// packages go through `bicraft_pbix::write_model`. The tables' sources run as `ld` says. With what
/// reads changed data and could not be computed again: left as stored, one sentence each.
pub(crate) fn write_model_with(
    package: &Package,
    model: &SemanticModel,
    ld: &Load<'_>,
) -> Result<(Package, Vec<String>), String> {
    let (left, remarks) = (Mutex::new(Vec::new()), Mutex::new(Vec::new()));
    let ld = &Load {
        left: Some(&left),
        remarks: Some(&remarks),
        ..ld.again()
    };
    let part = match package.get(bicraft_pbix::DATA_MODEL) {
        Some(p) if package.get(bicraft_pbix::DATA_MODEL_SCHEMA).is_none() => p,
        _ => {
            let out = bicraft_pbix::write_model(package, model).map_err(|e| e.to_string())?;
            return Ok((out, Vec::new()));
        }
    };
    let bytes = written_part(part, model, ld)?;
    let mut out = package.clone();
    out.put_shared(&part.name, bytes);
    let left = left.into_inner().unwrap_or_else(PoisonError::into_inner);
    let mut said: Vec<String> = left.iter().map(Left::said).collect();
    said.extend(remarks.into_inner().unwrap_or_else(PoisonError::into_inner));
    Ok((out, said))
}

/// The `DataModel` part `part` with `model` written into it.
pub(crate) fn written_part(
    part: &bicraft_opc::Part,
    model: &SemanticModel,
    ld: &Load<'_>,
) -> Result<FileBytes, String> {
    if part.len() > bicraft_opc::MAX_PART_BYTES {
        return Err(bicraft_pbix::Error::DataModelTooLargeToWrite(part.len()).to_string());
    }
    let pool = ld.pool.unwrap_or_else(bicraft_mem::global);
    let stored = StoredPart::of(part);
    let (memory, editor) = WriteMemory::open(pool, part, &stored).map_err(unwritten)?;
    let ld = &Load {
        memory: Some(&memory),
        ..ld.again()
    };
    // a table written again from a script does not show its row-number column, nor its tags
    let whole = structural::settled(editor.base(), model);
    let model = whole.as_ref();
    let count = |table: &str, column: &str, values: structural::Again<'_>| {
        let counted = memory.written_again(table, column, values);
        counted.map_err(unwritten)
    };
    let editor = editor.with_count(&count);
    // a calculated table that only follows a rename is not another one
    let restated = crate::recalc::restated(editor.base(), model, &editor.changes(model));
    let editor = editor.with_restated(restated);
    let edited = editor.changes(model);
    // the import tables that take the rows a project keeps from its last refresh
    let kept = ld.kept.as_ref();
    let mut taken = kept.map_or_else(Vec::new, |k| k.taken(editor.base(), model, &edited, &ld.asked));
    // and those whose rows a parameter changed since
    for t in &ld.asked {
        if !taken.contains(t) {
            taken.push(t.clone());
        }
    }
    let mut moved = edited.clone();
    for t in &taken {
        if !moved.tables_needing_data().any(|n| n == t) {
            moved.replaced_tables.push(t.clone());
        }
    }
    // what the edit and those rows make stale is computed again, as a refresh computes it; what BIcraft cannot
    // evaluate keeps its stored values, and is named
    let stale = crate::recalc::affected(editor.base(), model, &moved);
    let own = |t: &String| {
        [
            &edited.added_columns,
            &edited.removed_columns,
            &edited.redefined_columns,
            &edited.added_hierarchies,
            &edited.removed_hierarchies,
        ]
        .iter()
        .any(|l| l.iter().any(|(x, _)| x == t))
            || edited.renamed_columns.iter().any(|(x, _, _)| x == t)
    };
    let (own_tables, others): (Vec<String>, Vec<String>) = stale.tables.iter().cloned().partition(own);
    let gathered = |tables: &[String]| -> Result<Gathered, String> {
        let changes = editor.changes_refreshing(model, &[&taken, tables].concat());
        let ld = &Load {
            recalc: Recalc {
                tables: others.clone(),
                columns: stale.columns.clone(),
            },
            ..ld.again()
        };
        if changes.is_empty() && ld.recalc.columns.is_empty() {
            return Ok(Gathered {
                model: model.clone(),
                data: StructuralData::default(),
                encoded: Vec::new(),
                partitions: Vec::new(),
                stats: Vec::new(),
                unchanged: Vec::new(),
            });
        }
        gather(&changes, model, &editor, part, ld)
    };
    let mut tables = stale.tables.clone();
    let counted = memory.counted();
    let mut g = match gathered(&tables) {
        Err(why) if !own_tables.is_empty() => {
            // a calculated table whose own columns were edited keeps its rows too, the edits written
            // over them
            tables.clone_from(&others);
            // (the rows of the first try are gone)
            memory.back_to(counted);
            if let Some(left) = ld.left {
                left.lock().unwrap_or_else(PoisonError::into_inner).clear();
            }
            let g = gathered(&tables).map_err(|_| why.clone())?;
            for t in &own_tables {
                ld.leave(t, None, "");
            }
            g
        }
        g => g?,
    };
    tables.retain(|t| !g.unchanged.contains(t));
    let refreshed = [taken, tables].concat();
    let written = std::mem::take(&mut g.data);
    ld.tell(crate::Writing::File);
    let room = memory
        .encoding(&written, &g.encoded, &g.model, &editor, &refreshed)
        .map_err(unwritten)?;
    let bytes = editor
        .with_encoding_room(room)
        .with_encoded(g.encoded)
        .into_refreshed(&g.model, written, &g.partitions, &refreshed, None)
        .map_err(|e| e.to_string())?;
    stored.settled().map_err(unwritten)?;
    if let (Some(remarks), Some(told)) = (ld.remarks, memory.told()) {
        remarks.lock().unwrap_or_else(PoisonError::into_inner).push(told);
    }
    Ok(bytes)
}

fn unwritten(e: String) -> String {
    format!("nothing was written: {e}")
}

fn find_table_mut<'m>(m: &'m mut SemanticModel, name: &str) -> Option<&'m mut Table> {
    let i = m
        .tables
        .iter()
        .position(|t| t.name == name)
        .or_else(|| m.tables.iter().position(|t| t.name.same_name(name)))?;
    m.tables.get_mut(i)
}

/// Values of the data columns of a table, keyed by column name, held as distinct values and row
/// codes (a table of many rows never needs a `CellValue` per cell).
pub(crate) type Cols = Vec<(String, CodedColumn)>;

/// [`Cols`] while their rows are read: those of a column of many values may wait to be numbered together
/// ([`finished`]).
pub(crate) type GrowingCols = Vec<(String, GrowingColumn)>;

/// [`Cols`] while the partitions of their table are put together ([`joined_cols`]).
type JoinedCols = Vec<(String, JoinedColumn)>;

/// Values of the data columns of a table, one `CellValue` per row.
pub(crate) type RawCols = Vec<(String, Vec<CellValue>)>;

/// `cols` as coded columns.
fn coded(cols: RawCols) -> Result<Cols, String> {
    cols.into_iter()
        .map(|(name, values)| Ok((name, coded_column(values)?)))
        .collect()
}

fn coded_column(values: Vec<CellValue>) -> Result<CodedColumn, String> {
    let mut column = CodedColumn::with_capacity(values.len());
    column
        .extend(values.into_iter().looking())
        .map_err(|e| e.to_string())?;
    Ok(column)
}

/// Appends `more` (the next rows, the same columns) to `all` (empty: takes `more`).
fn append_cols(all: &mut JoinedCols, more: Cols) -> Result<(), String> {
    if all.is_empty() {
        *all = more
            .iter()
            .map(|(n, _)| (n.clone(), JoinedColumn::default()))
            .collect();
    }
    for (name, values) in more {
        match all.iter_mut().find(|(n, _)| *n == name) {
            Some((_, v)) => v.append(values, &on_pool).map_err(|e| e.to_string())?,
            None => return Err(format!("column `{name}` not in the first rows")),
        }
    }
    Ok(())
}

/// The columns once every partition was appended.
fn joined_cols(all: JoinedCols) -> Result<Cols, String> {
    all.into_iter()
        .map(|(name, column)| Ok((name, column.finish(&on_pool).map_err(|e| e.to_string())?)))
        .collect()
}

/// A check of each table's loaded data (rows, columns) before the next one loads; called on the
/// loading threads when tables load in parallel ([`Load::parallel`]).
pub(crate) type Admit<'a> = &'a (dyn Fn(&str, usize, &Cols) -> Result<(), String> + Sync);

/// How a structural save (or a PBIX refresh, `refresh_pbix.rs`) runs the tables' sources.
#[derive(Default)]
pub(crate) struct Load<'a> {
    /// The only folder Power Query file sources may read (`None`: no file access).
    pub root: Option<&'a Path>,
    /// Connectors `model.refresh` allows (Databricks); none for a save.
    pub connectors: bicraft_data::connect::Connectors,
    /// The user's privacy levels (`Session::privacy`); none for a save, which reads files only.
    pub privacy: crate::source_settings::UserPrivacy,
    /// The clock of the refresh (ms since 1899-12-30 UTC) the M clock functions read; `None`:
    /// the time of each evaluation.
    pub clock: Option<i64>,
    /// Local time minus UTC, in minutes (`model.refresh`'s `utc_offset_minutes`), for the M
    /// clock functions and calculated tables' and columns' `NOW()`/`UTCNOW()`; `None`: the
    /// process's local clock (`crate::clock`).
    pub offset_minutes: Option<i32>,
    /// Replaced tables whose data columns are read back from the stored `DataModel` instead of
    /// their source (a refresh that recomputes their calculated columns only).
    pub stored: Vec<String>,
    /// Called with each table's loaded data before the next one loads (a refresh reserves its
    /// memory there and can refuse).
    pub admit: Option<Admit<'a>>,
    /// The memory limit of a save's rows and backup; `None`: the process'.
    pub pool: Option<&'static bicraft_mem::Pool>,
    /// Where the rows are counted as they load, and each table's once loaded without `admit`. Each table
    /// is then encoded once its rows are there, and lets go of them, instead of waiting for the others:
    /// `None` for a caller that reads the values.
    pub memory: Option<&'a WriteMemory>,
    /// Where a refresh records what each table's query read (`refresh_cache.rs`); `None`: not
    /// recorded.
    pub traces: Option<&'a std::sync::Mutex<Vec<(String, bicraft_data::stamp::Trace)>>>,
    /// Most import tables whose rows come from their queries loaded at once
    /// (`refresh_parallel.rs`); 0 or 1: one at a time.
    pub parallel: usize,
    /// Where a save with `empty_tables` names the tables whose Power Query source bicraft
    /// cannot run (an unsupported step or an external source, found by running it): they are
    /// written without rows, their query kept; `None`: such a table is refused.
    pub emptied: Option<&'a std::sync::Mutex<Vec<String>>>,
    /// The rows the project keeps from its last refresh: a save writes them, for the tables whose
    /// query did not change since, instead of running the queries again.
    pub kept: Option<std::sync::Arc<crate::kept_rows::Kept>>,
    /// Tables whose rows are loaded again though their definition is the stored one: a parameter their query
    /// reads is another (`newest_rows.rs`).
    pub asked: Vec<String>,
    /// The tables read by the ranges of their refresh policy (`refresh_ranges.rs`).
    pub ranges: Vec<RangeLoad>,
    /// What a save computes again although its definition did not change.
    pub recalc: Recalc,
    /// Where a save says which of [`Load::recalc`] it could not compute and left as stored.
    pub left: Option<&'a Mutex<Vec<Left>>>,
    /// Where a save says what else there is to tell of it.
    pub remarks: Option<&'a Mutex<Vec<String>>>,
    /// Where a refresh records the queries it runs, while query diagnostics run.
    pub diagnostics: Option<&'a Diagnostics>,
    /// Told what is loaded and written, table after table.
    pub told: Option<crate::Teller>,
    /// What ends a refresh's loads before the last table; `None`: every table is tried.
    pub halt: Option<&'a crate::refresh_parallel::Halt>,
    /// The rows imports read ([`crate::read_rows`]) and the privacy levels they were read with: a save takes
    /// those of a table whose query would give them again.
    pub read: Option<(
        &'a crate::read_rows::ReadRows,
        &'a crate::source_settings::UserPrivacy,
    )>,
}

/// The calculated objects of a save whose values another change moves (`crate::recalc`): each keeps
/// its stored values when it cannot be computed, and its storage when they are the same.
#[derive(Debug, Default, Clone)]
pub(crate) struct Recalc {
    pub tables: Vec<String>,
    /// (table, calculated column) of tables that keep their rows.
    pub columns: Vec<(String, String)>,
}

/// A calculated table or column a save leaves with the values it had, though they come from data the
/// save changes: BIcraft cannot compute it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Left {
    pub table: String,
    /// `None`: the table.
    pub column: Option<String>,
    /// The evaluator's reason, when it gave one.
    pub why: String,
}

impl Left {
    fn what(table: &str, column: Option<&str>) -> String {
        match column {
            None => format!("calculated table '{table}'"),
            Some(c) => format!("calculated column '{table}'[{c}]"),
        }
    }

    /// One sentence for the user.
    pub(crate) fn said(&self) -> String {
        let why = match self.why.as_str() {
            "" => String::new(),
            why => format!(" ({why})"),
        };
        format!(
            "{} keeps the values it had, though it reads data this save changes{why}, until Power BI \
             Desktop refreshes the file",
            Self::what(&self.table, self.column.as_deref())
        )
    }
}

/// A table a refresh reads by the ranges of its refresh policy.
#[derive(Debug, Clone)]
pub(crate) struct RangeLoad {
    pub table: String,
    pub job: Box<crate::refresh_ranges::Job>,
    /// When each partition's rows were read (FILETIME ticks); `None`: by this refresh.
    pub refreshed: Vec<Option<i64>>,
}

impl<'a> Load<'a> {
    /// Files under `root`, nothing else.
    pub(crate) fn files(root: Option<&'a Path>) -> Self {
        Self {
            root,
            ..Self::default()
        }
    }

    fn options(
        &self,
        m: &SemanticModel,
        table: &str,
        expr: &str,
        limits: bicraft_data::Limits,
    ) -> bicraft_data::SourceOptions {
        let mut o = crate::datasrc::source_options(Some(m), &self.privacy, table, expr, self.root, limits);
        o.connectors = self.connectors.clone();
        if let Some(clock) = self.clock {
            crate::clock::set_on(&mut o, clock, self.offset_minutes);
        }
        if let Some(traces) = self.traces {
            let mut traces = traces.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let trace = match traces.iter().find(|(n, _)| n == table) {
                Some((_, t)) => t.clone(),
                None => {
                    let t = bicraft_data::stamp::Trace::new();
                    traces.push((table.to_string(), t.clone()));
                    t
                }
            };
            o.trace = Some(trace);
        }
        o.cancel = self.halt.map(crate::refresh_parallel::Halt::cancel);
        o.rows_read = self.told.as_ref().map(|told| told.rows_of(table));
        o
    }

    /// Runs `load`, the query of `partition` of `table`, recorded while query diagnostics run.
    fn recorded(
        &self,
        of: (&str, Option<&str>),
        opts: &bicraft_data::SourceOptions,
        load: impl FnOnce(&bicraft_data::SourceOptions) -> Result<(usize, Cols), LoadError>,
    ) -> Result<(usize, Cols), LoadError> {
        match self.diagnostics {
            Some(d) => d.load(For::Refresh, of, opts, |(rows, _)| *rows, load),
            None => load(opts),
        }
    }

    /// Notes a failed query for [`Load::halt`].
    fn note(&self, e: &LoadError) {
        if let (Some(h), LoadError::Source(e)) = (self.halt, e) {
            h.note(e);
        }
    }

    /// [`crate::refresh_cache::options_text`] of each of `t`'s partitions, as this load runs them.
    pub(crate) fn options_texts(&self, m: &SemanticModel, t: &Table) -> Vec<String> {
        t.partitions
            .iter()
            .map(|p| {
                let expr = p.expression.as_deref().unwrap_or_default();
                let o = self.shallow().options(m, &t.name, expr, load_limits());
                crate::refresh_cache::options_text(expr, &o)
            })
            .collect()
    }

    /// The options of text `expr` of `table`, what it reads not recorded.
    pub(crate) fn untraced(&self, m: &SemanticModel, table: &str, expr: &str) -> bicraft_data::SourceOptions {
        let mut o = self.shallow().options(m, table, expr, load_limits());
        o.cancel = self.halt.map(crate::refresh_parallel::Halt::cancel);
        o
    }

    /// The same load, once more.
    fn again(&self) -> Load<'a> {
        Load {
            stored: self.stored.clone(),
            admit: self.admit,
            memory: self.memory,
            traces: self.traces,
            parallel: self.parallel,
            emptied: self.emptied,
            kept: self.kept.clone(),
            asked: self.asked.clone(),
            ranges: self.ranges.clone(),
            left: self.left,
            remarks: self.remarks,
            read: self.read,
            ..self.shallow()
        }
    }

    fn shallow(&self) -> Load<'a> {
        Load {
            root: self.root,
            connectors: self.connectors.clone(),
            privacy: self.privacy.clone(),
            clock: self.clock,
            offset_minutes: self.offset_minutes,
            stored: Vec::new(),
            admit: None,
            pool: self.pool,
            memory: None,
            traces: None,
            parallel: 0,
            emptied: None,
            kept: None,
            asked: Vec::new(),
            ranges: Vec::new(),
            recalc: Recalc::default(),
            left: None,
            remarks: None,
            halt: None,
            read: None,
            diagnostics: self.diagnostics,
            told: self.told.clone(),
        }
    }

    pub(crate) fn tell(&self, now: crate::Writing<'_>) {
        if let Some(told) = &self.told {
            told.tell(now);
        }
    }

    /// The ranges `table` is read by.
    fn ranges_of(&self, table: &str) -> Option<&RangeLoad> {
        self.ranges.iter().find(|r| r.table.eq_ignore_ascii_case(table))
    }

    /// Says that a calculated table or column was not computed again, and `why`.
    fn leave(&self, table: &str, column: Option<&str>, why: &str) {
        if let Some(left) = self.left {
            left.lock().unwrap_or_else(PoisonError::into_inner).push(Left {
                table: table.to_string(),
                column: column.map(str::to_string),
                why: why.to_string(),
            });
        }
    }

    fn is_stored(&self, table: &str) -> bool {
        self.stored.iter().any(|t| t.eq_ignore_ascii_case(table))
    }

    fn admit(&self, table: &str, rows: usize, cols: &Cols) -> Result<(), String> {
        match (self.admit, self.memory) {
            (Some(f), _) => f(table, rows, cols),
            (None, Some(m)) => m.table(table, rows, cols).map_err(unwritten),
            (None, None) => Ok(()),
        }
    }
}

/// One table [`gather`] gave data: where its rows came from and how long that took.
#[derive(Debug, Clone)]
pub(crate) struct TableStat {
    pub name: String,
    /// `m` (its Power Query partitions), `directQuery` (no rows), `dax` (a calculated table), `stored` (data columns
    /// read back, calculated columns recomputed), `literal` (a calculation group's items).
    pub origin: &'static str,
    pub rows: usize,
    pub columns: usize,
    pub partitions: usize,
    pub millis: u64,
}

/// What [`gather`] returns: the full model (calculated tables get their columns), the values of
/// every new or replaced table and new column, the partition row counts, and per-table stats.
pub(crate) struct Gathered {
    pub model: SemanticModel,
    pub data: StructuralData,
    /// The columns encoded already ([`encoded_now`]), whose values `data` holds only when the write
    /// asks for them again.
    pub encoded: Vec<EncodedTable>,
    pub partitions: Vec<PartitionRows>,
    pub stats: Vec<TableStat>,
    /// The tables of [`Recalc::tables`] left as stored: the same rows, or not computed.
    pub unchanged: Vec<String>,
}

/// Milliseconds since `t`.
pub(crate) fn millis_since(t: std::time::Instant) -> u64 {
    u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// A table being given data.
struct Pending {
    name: String,
    rows: usize,
    /// Its data columns, then its calculated ones.
    columns: usize,
    /// The values held: those of the columns not encoded yet, and those asked for again.
    cols: Cols,
    encoded: Option<Arc<EncodedTable>>,
    replaced: bool,
    /// Rows of each partition of a table of several partitions (empty: one partition).
    partitions: Vec<u64>,
    /// Where its rows came from (`m`, `dax`, `stored`, `literal`).
    origin: &'static str,
    /// Milliseconds its source took.
    millis: u64,
}

/// What is left to evaluate.
enum Work {
    /// A calculated table the literal loaders cannot read.
    Table {
        name: String,
        expression: String,
        replaced: bool,
    },
    /// A calculated column.
    Column {
        table: String,
        column: String,
        expression: String,
    },
}

impl Work {
    /// Its table, and its column when it is one.
    fn object(&self) -> (String, Option<String>) {
        match self {
            Work::Table { name, .. } => (name.clone(), None),
            Work::Column { table, column, .. } => (table.clone(), Some(column.clone())),
        }
    }
}

/// `work`, each after what it reads.
fn in_order(m: &SemanticModel, work: Vec<Work>) -> Vec<Work> {
    if work.len() < 2 {
        return work;
    }
    let objects: Vec<_> = work.iter().map(Work::object).collect();
    let mut work: Vec<Option<Work>> = work.into_iter().map(Some).collect();
    crate::recalc::order(m, &objects)
        .into_iter()
        .filter_map(|i| work.get_mut(i).and_then(Option::take))
        .collect()
}

fn column_work(t: &Table) -> Vec<Work> {
    t.columns
        .iter()
        .filter_map(|c| {
            c.expression.as_ref().map(|e| Work::Column {
                table: t.name.clone(),
                column: c.name.clone(),
                expression: e.clone(),
            })
        })
        .collect()
}

/// The full model (calculated tables get their columns) and the values of every new table and
/// column.
pub(crate) fn gather(
    changes: &bicraft_pbix::structural::Changes,
    model: &SemanticModel,
    editor: &DataModelEditor<'_>,
    data_model: &bicraft_opc::Part,
    ld: &Load<'_>,
) -> Result<Gathered, String> {
    let root = ld.root;
    let mut m = model.clone();
    let mut eval: Option<StructEval> = None;
    let mut tables: Vec<Pending> = Vec::new();
    let mut work: Vec<Work> = Vec::new();
    let mut problems = Vec::new();

    // 1. Literal data of new and replaced tables; other calculated tables are evaluated below.
    //    The import tables whose rows come from their queries load first, several at once when
    //    `ld.parallel` allows it; every table's result is then taken in order, so the data and
    //    the failures are those of a load one table at a time.
    let names: Vec<String> = changes.tables_needing_data().cloned().collect();
    let mut loaded_early = load_in_parallel(&names, &m, editor, ld);
    let mut not_tried: Vec<String> = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let replaced = changes.replaced_tables.contains(name);
        let Some(t) = model_table(&m, name).cloned() else {
            continue;
        };
        let result = match loaded_early.get_mut(i).and_then(Option::take) {
            Some(r) => r,
            None => load_admitted(&t, &mut m, editor, ld),
        };
        match result {
            Ok((Some((rows, mut cols, partitions, origin)), mut columns, encoded, millis)) => {
                if let Some(t) = model_table(&m, name) {
                    if origin == DIRECT {
                        // no rows, no values to compute
                        let calculated = t.columns.iter().filter(|c| c.expression.is_some());
                        cols.extend(calculated.map(|c| (c.name.clone(), CodedColumn::default())));
                        columns = cols.len();
                    } else {
                        work.extend(column_work(t));
                    }
                }
                tables.push(Pending {
                    name: t.name.clone(),
                    rows,
                    columns,
                    cols,
                    encoded,
                    replaced,
                    partitions,
                    origin,
                    millis,
                });
            }
            Ok((None, ..)) => work.push(Work::Table {
                name: t.name.clone(),
                expression: t
                    .partitions
                    .first()
                    .and_then(|p| p.expression.clone())
                    .unwrap_or_default(),
                replaced,
            }),
            Err(Failed::NotTried) => not_tried.push(t.name.clone()),
            Err(Failed::Table(e)) => problems.push(format!("table '{}': {e}", t.name)),
            Err(Failed::Refused(e)) => return Err(e),
        }
    }
    problems.extend(crate::refresh_parallel::not_tried(&not_tried));
    // 2. Columns added to existing tables: calculated ones are evaluated, data columns read
    //    from the table's source queries run again.
    //    A kept column of another definition too; one that only has another form or names what it
    //    reads otherwise keeps its values.
    let base = editor.base();
    let stored_values = |m: &SemanticModel, table: &str, column: &str| -> Result<NewColumnValues, String> {
        let (t, c) = structural::stored_name(base, m, table, column)
            .ok_or_else(|| format!("column '{table}'[{column}] is not stored"))?;
        Ok(NewColumnValues {
            table: table.to_string(),
            column: column.to_string(),
            values: editor.column_coded(&t, &c).map_err(|e| e.to_string())?,
        })
    };
    // (those written again are held until then)
    let rewritten = |m: &SemanticModel, table: &str, column: &str| -> Result<NewColumnValues, String> {
        let v = stored_values(m, table, column)?;
        if let Some(memory) = ld.memory {
            memory.column(table, column, &v.values).map_err(unwritten)?;
        }
        Ok(v)
    };
    let keeping = crate::recalc::keeping_values(base, &m, changes);
    let mut added: Vec<NewColumnValues> = Vec::new();
    let mut redefined: Vec<NewColumnValues> = Vec::new();
    let mut data_columns: Vec<(String, Vec<String>)> = Vec::new();
    for (key, is_new) in changes
        .added_columns
        .iter()
        .map(|k| (k, true))
        .chain(changes.redefined_columns.iter().map(|k| (k, false)))
    {
        let (table, column) = key;
        // (among the rows of a table loaded whole)
        if tables.iter().any(|t| t.name == *table) {
            continue;
        }
        let Some((t, c)) = model_table(&m, table).and_then(|t| {
            let c = t.columns.iter().find(|c| c.name.same_name(column))?;
            Some((t, c))
        }) else {
            continue;
        };
        if crate::storage_mode::is_direct_query(&m, t) {
            let none = NewColumnValues {
                table: table.clone(),
                column: c.name.clone(),
                values: CodedColumn::default(),
            };
            if is_new { &mut added } else { &mut redefined }.push(none);
            continue;
        }
        if !is_new && ld.recalc.columns.contains(key) {
            // computed again below
            continue;
        }
        if !is_new && keeping.contains(key) {
            match rewritten(&m, table, &c.name) {
                Ok(v) => redefined.push(v),
                Err(e) => problems.push(e),
            }
            continue;
        }
        match &c.expression {
            Some(e) => work.push(Work::Column {
                table: table.clone(),
                column: c.name.clone(),
                expression: e.clone(),
            }),
            None => match data_columns
                .iter_mut()
                .find(|(t, _)| t.eq_ignore_ascii_case(table))
            {
                Some((_, cols)) => cols.push(c.name.clone()),
                None => data_columns.push((table.clone(), vec![c.name.clone()])),
            },
        }
    }
    let is_redefined = |table: &str, column: &str| {
        let mut all = changes.redefined_columns.iter().chain(&ld.recalc.columns);
        all.any(|(t, c)| t.eq_ignore_ascii_case(table) && c.eq_ignore_ascii_case(column))
    };
    for (table, columns) in &data_columns {
        match added_data_columns(&m, editor, table, columns, ld) {
            Ok(values) => {
                for v in values {
                    let to = if is_redefined(&v.table, &v.column) {
                        &mut redefined
                    } else {
                        &mut added
                    };
                    to.push(v);
                }
            }
            Err(e) => problems.push(e),
        }
    }
    for (table, column) in &ld.recalc.columns {
        let expression = model_table(&m, table)
            .and_then(|t| t.columns.iter().find(|c| c.name.same_name(column)))
            .and_then(|c| c.expression.clone());
        if let Some(expression) = expression {
            work.push(Work::Column {
                table: table.clone(),
                column: column.clone(),
                expression,
            });
        }
    }
    if !problems.is_empty() {
        return Err(refused(&problems));
    }

    // 3. Evaluate, each after what it reads; one that fails is tried again after the others.
    let mut unchanged: Vec<String> = Vec::new();
    if !work.is_empty() {
        let ev = evaluator(&mut eval, &m, data_model, root);
        ev.set_clock(ld.clock, ld.offset_minutes);
        ev.rename_stored(&changes.renamed_tables, &changes.renamed_columns);
        ev.set_model(m.clone());
        // (what reads a DirectQuery table is not computed over no rows)
        for t in tables.iter().filter(|t| t.origin != DIRECT) {
            ev.provide_coded(&t.name, t.rows, &t.cols, t.encoded.as_ref(), t.replaced)?;
        }
        for w in &work {
            // A replaced calculated table must not read its stored values.
            if let Work::Table {
                name, replaced: true, ..
            } = w
            {
                ev.provide(name, 0, &[], true)?;
            }
        }
        // the columns read from their source or as stored, and those not computed yet: what is
        // stored under their names is not theirs
        for c in added.iter().chain(&redefined) {
            ev.provide_column(&c.table, &c.column, &c.values)?;
        }
        for w in &work {
            if let Work::Column { table, column, .. } = w {
                ev.pending_column(table, column);
            }
        }
        let is_kept = |w: &Work| match w {
            Work::Table { name, .. } => ld.recalc.tables.contains(name),
            Work::Column { table, column, .. } => {
                ld.recalc.columns.iter().any(|(t, c)| t == table && c == column)
            }
        };
        work = in_order(&m, work);
        let mut errors: Vec<String> = Vec::new();
        while !work.is_empty() {
            errors.clear();
            let mut progressed = false;
            let mut next = Vec::new();
            let mut pass = std::mem::take(&mut work).into_iter();
            while let Some(w) = pass.next() {
                match w {
                    Work::Table {
                        name,
                        expression,
                        replaced,
                    } => match (std::time::Instant::now(), ev.table(&expression)) {
                        (t0, Ok(result)) => {
                            progressed = true;
                            let (rows, cols) =
                                calculated_table(&mut m, &name, result.columns, &result.sources)
                                    .and_then(|(rows, cols)| Ok((rows, coded(cols)?)))
                                    .map_err(|e| refused(&[format!("calculated table '{name}': {e}")]))?;
                            let cols = stored_cols(&m, false, cols)?;
                            ld.admit(&name, rows, &cols)?;
                            let columns = cols.len();
                            let (cols, encoded) = encoded_now(&name, &m, &[], cols, editor, ld)?;
                            let encoded = encoded.map(Arc::new);
                            ev.set_model(m.clone());
                            ev.provide_coded(&name, rows, &cols, encoded.as_ref(), replaced)?;
                            if let Some(t) = model_table(&m, &name) {
                                next.extend(column_work(t));
                            }
                            tables.push(Pending {
                                name,
                                rows,
                                columns,
                                cols,
                                encoded,
                                replaced,
                                partitions: Vec::new(),
                                origin: "dax",
                                millis: millis_since(t0),
                            });
                        }
                        (_, Err(e)) => {
                            errors.push(format!("calculated table '{name}' cannot be evaluated: {e}"));
                            next.push(Work::Table {
                                name,
                                expression,
                                replaced,
                            });
                        }
                    },
                    Work::Column {
                        table,
                        column,
                        expression,
                    } => {
                        let data_type = model_table(&m, &table)
                            .and_then(|t| t.columns.iter().find(|c| c.name == column))
                            .map_or(DataType::Unknown, |c| c.data_type);
                        let result = ev
                            .column(&table, &expression)
                            .and_then(|v| stored_coded(&m, false, coerce_coded(v, data_type)?));
                        match result {
                            Ok(values) => {
                                progressed = true;
                                if let Some(m) = ld.memory {
                                    m.column(&table, &column, &values).map_err(unwritten)?;
                                }
                                // (nothing left to evaluate reads the last one)
                                if !next.is_empty() || pass.len() > 0 {
                                    ev.provide_column(&table, &column, &values)?;
                                }
                                match tables.iter_mut().find(|t| t.name.same_name(&table)) {
                                    Some(t) => {
                                        t.columns = t.columns.saturating_add(1);
                                        t.cols.push((column, values));
                                    }
                                    None => {
                                        let to = if is_redefined(&table, &column) {
                                            &mut redefined
                                        } else {
                                            &mut added
                                        };
                                        to.push(NewColumnValues {
                                            table,
                                            column,
                                            values,
                                        });
                                    }
                                }
                            }
                            Err(e) => {
                                errors.push(format!("calculated column '{table}'[{column}]: {e}"));
                                next.push(Work::Column {
                                    table,
                                    column,
                                    expression,
                                });
                            }
                        }
                    }
                }
            }
            work = next;
            if progressed {
                continue;
            }
            // nothing left can be computed: the first of those that may keep their stored values
            // does, and the others read them
            let Some(at) = work.iter().position(is_kept) else {
                break;
            };
            let w = work.remove(at);
            let why = errors.get(at).map_or("", String::as_str);
            let (table, column) = w.object();
            let what = Left::what(&table, column.as_deref());
            // (the error starts with what it is about)
            let why = why.strip_prefix(what.as_str()).unwrap_or(why);
            ld.leave(&table, column.as_deref(), why.trim_start_matches([':', ' ']));
            match w {
                Work::Table { name, .. } => {
                    ev.forget_table(&name);
                    unchanged.push(name);
                }
                Work::Column { table, column, .. } => {
                    ev.forget_column(&table, &column);
                    let key = (table, column);
                    if changes.redefined_columns.contains(&key) {
                        // its expression is written with the values it had
                        redefined.push(rewritten(&m, &key.0, &key.1)?);
                    }
                }
            }
        }
        if !work.is_empty() {
            return Err(refused(&errors));
        }
    }
    // the same values as stored: the storage stays
    tables.retain(|t| {
        let same = ld.recalc.tables.contains(&t.name) && same_table(editor, &m, t);
        if same {
            unchanged.push(t.name.clone());
        }
        !same
    });
    for name in &unchanged {
        if let (Some(was), Some(t)) = (model_table(model, name), find_table_mut(&mut m, name)) {
            *t = was.clone();
        }
    }
    redefined.retain(|c| {
        let defined = changes.redefined_columns.iter();
        let mut defined = defined.filter(|(t, x)| *t == c.table && *x == c.column);
        let recalculated = defined.next().is_none()
            && ld
                .recalc
                .columns
                .iter()
                .any(|(t, x)| *t == c.table && *x == c.column);
        !(recalculated
            && stored_values(&m, &c.table, &c.column).is_ok_and(|v| same_values(&v.values, &c.values)))
    });
    reshaped(&m, changes, editor, &mut redefined, &added, &rewritten)?;
    let partitions: Vec<PartitionRows> = tables
        .iter()
        .filter(|t| !t.partitions.is_empty())
        .map(|t| PartitionRows {
            table: t.name.clone(),
            rows: t.partitions.clone(),
            refreshed: match (&ld.kept, ld.ranges_of(&t.name)) {
                (_, Some(r)) => r.refreshed.clone(),
                (Some(k), None) if t.origin == KEPT => {
                    model_table(&m, &t.name).map(|t| k.read_at(t)).unwrap_or_default()
                }
                _ => Vec::new(),
            },
        })
        .collect();
    let stats: Vec<TableStat> = tables
        .iter()
        .map(|t| TableStat {
            name: t.name.clone(),
            origin: t.origin,
            rows: t.rows,
            columns: t.columns,
            partitions: t.partitions.len().max(1),
            millis: t.millis,
        })
        .collect();
    // (the evaluator reads them no more)
    drop(eval);
    let encoded = tables
        .iter_mut()
        .filter_map(|t| t.encoded.take())
        .map(|e| Arc::into_inner(e).ok_or_else(|| "an encoded table is still read".to_string()))
        .collect::<Result<_, _>>()?;
    let data = StructuralData {
        tables: tables
            .into_iter()
            .map(|t| TableValues {
                name: t.name,
                columns: t
                    .cols
                    .into_iter()
                    .map(|(name, values)| ColumnValues { name, values })
                    .collect(),
            })
            .collect(),
        columns: added,
        replaced_columns: redefined,
    };
    Ok(Gathered {
        model: m,
        data,
        encoded,
        partitions,
        stats,
        unchanged,
    })
}

/// Whether two columns hold the same value on each row.
fn same_values(a: &CodedColumn, b: &CodedColumn) -> bool {
    let alike = |a: &CellValue, b: &CellValue| match (a, b) {
        (CellValue::Real(x), CellValue::Real(y)) => x.to_bits() == y.to_bits(),
        (a, b) => a == b,
    };
    a.len() == b.len() && a.iter().zip(b.iter()).all(|(a, b)| alike(a, b))
}

/// Whether the rows computed for a calculated table are the stored ones.
fn same_table(editor: &DataModelEditor<'_>, m: &SemanticModel, t: &Pending) -> bool {
    t.cols.iter().all(|(name, values)| {
        structural::stored_name(editor.base(), m, &t.name, name)
            .and_then(|(table, column)| editor.column_coded(&table, &column).ok())
            .is_some_and(|stored| same_values(&stored, values))
    })
}

/// Adds to `given` the stored columns the save writes again with the values they have: those sorted
/// by a column of other values, whose order changes with it, and those a new user hierarchy needs the
/// order of. Those a relationship needs in another form are the writer's to find.
fn reshaped(
    m: &SemanticModel,
    changes: &structural::Changes,
    editor: &DataModelEditor<'_>,
    given: &mut Vec<NewColumnValues>,
    added: &[NewColumnValues],
    stored: &dyn Fn(&SemanticModel, &str, &str) -> Result<NewColumnValues, String>,
) -> Result<(), String> {
    let mut wanted: Vec<(String, String)> = Vec::new();
    for c in given.iter() {
        let Some(t) = model_table(m, &c.table) else {
            continue;
        };
        let sorted = t.columns.iter().filter(|x| {
            x.sort_by_column
                .as_deref()
                .is_some_and(|by| by.eq_ignore_ascii_case(&c.column))
        });
        wanted.extend(sorted.map(|x| (t.name.clone(), x.name.clone())));
    }
    let unordered = |table: &str, column: &str| {
        structural::stored_name(editor.base(), m, table, column)
            .is_some_and(|(t, c)| matches!(editor.has_hierarchy(&t, &c), Ok(false)))
    };
    for (table, hierarchy) in &changes.added_hierarchies {
        let levels = model_table(m, table)
            .map(structural::user_hierarchies)
            .unwrap_or_default();
        for (_, c) in levels
            .iter()
            .filter(|h| h.name == *hierarchy)
            .flat_map(|h| &h.levels)
        {
            if unordered(table, c) {
                wanted.push((table.clone(), c.clone()));
            }
        }
    }
    let written_whole = |t: &str| changes.tables_needing_data().any(|x| x.eq_ignore_ascii_case(t));
    for (t, c) in wanted {
        let has = |l: &[NewColumnValues]| {
            l.iter()
                .any(|x| x.table.eq_ignore_ascii_case(&t) && x.column.eq_ignore_ascii_case(&c))
        };
        if !written_whole(&t) && !has(given) && !has(added) {
            given.push(stored(m, &t, &c)?);
        }
    }
    Ok(())
}

/// The stored values of the data columns `columns` of `table`, whose type alone changed, in their new
/// type, for a table whose source cannot run here; `None` when another change needs the source.
fn retyped_columns(
    m: &SemanticModel,
    editor: &DataModelEditor<'_>,
    table: &str,
    columns: &[String],
) -> Option<Result<Vec<NewColumnValues>, String>> {
    let t = model_table(m, table)?;
    let b = structural::stored_table(editor.base(), m, table)?;
    let mut out = Vec::with_capacity(columns.len());
    for name in columns {
        let c = t.columns.iter().find(|c| c.name == *name)?;
        let was = structural::stored_column(b, t, c)?;
        if was.expression.is_some() || was.source_column != c.source_column {
            return None;
        }
        let stored = editor.column_coded(&b.name, &was.name).map_err(|e| e.to_string());
        let values = stored.and_then(|v| retyped(m, was, c, &v));
        out.push(values.map(|values| NewColumnValues {
            table: table.to_string(),
            column: name.clone(),
            values,
        }));
    }
    Some(out.into_iter().collect())
}

/// `values`, stored for column `was`, as `c` takes them.
fn retyped(m: &SemanticModel, was: &Column, c: &Column, values: &CodedColumn) -> Result<CodedColumn, String> {
    let mut failed = None;
    let out = values.map_distinct(|d| {
        let data = TableData::new(vec![bicraft_data::ColumnData {
            name: c.source_column.clone().unwrap_or_else(|| c.name.clone()),
            data_type: was.data_type,
            values: d.to_vec(),
        }]);
        let typed = data.and_then(|data| bicraft_data::conform(data, std::slice::from_ref(c)));
        match typed.map(|t| t.into_columns().into_iter().next()) {
            Ok(Some(c)) => c.values,
            Ok(None) => d.to_vec(),
            Err(e) => {
                failed = Some(match e {
                    bicraft_data::Error::Value { message, .. } => message,
                    e => e.to_string(),
                });
                d.to_vec()
            }
        }
    });
    if let Some(e) = failed {
        return Err(e);
    }
    stored_coded(m, true, out.map_err(|e| e.to_string())?)
}

/// A row of stored or re-evaluated values, compared as the engine identifies values (numbers by
/// value, text per the model culture's stored identity).
#[derive(Hash, PartialEq, Eq)]
enum CellKey {
    Blank,
    Num(u64),
    /// A whole number no double holds: two of them can have the same nearest double.
    Whole(i64),
    Bool(bool),
    Text(bicraft_vertipaq::system::EquivalenceKey),
}

/// `whole`: the column stores whole numbers (one of doubles stores the nearest double).
fn cell_key(v: &CellValue, keys: &bicraft_vertipaq::system::TextStorage, whole: bool) -> CellKey {
    let num = |x: f64| CellKey::Num(if x == 0.0 { 0 } else { x.to_bits() });
    match v {
        CellValue::Null => CellKey::Blank,
        CellValue::Int(i) if whole && (*i as f64) as i128 != i128::from(*i) => CellKey::Whole(*i),
        CellValue::Int(i) => num(*i as f64),
        CellValue::Real(x) | CellValue::DateTime(x) => num(*x),
        CellValue::Decimal(d) => num(*d as f64 / 10_000.0),
        CellValue::Bool(b) => CellKey::Bool(*b),
        CellValue::Text(s) => CellKey::Text(keys.equivalence_key(s)),
    }
}

/// Values of data columns added to an existing import table: its `m` partitions run again
/// (bicraft's Power Query evaluator), then every row the query returns is matched to a stored
/// row through the columns the table already stores, so the new values land on the right rows
/// whatever order the engine stored them in. Refused when the query no longer returns exactly
/// the stored rows; but the ranges of a refresh policy hold rows their source may no longer have: a
/// column whose type alone changed then converts its stored values.
fn added_data_columns(
    m: &SemanticModel,
    editor: &DataModelEditor<'_>,
    table: &str,
    columns: &[String],
    ld: &Load<'_>,
) -> Result<Vec<NewColumnValues>, String> {
    let read = columns_read_again(m, editor, table, columns, ld);
    match read {
        Err(e) if model_table(m, table).is_some_and(crate::refresh_ranges::ranged) => {
            match retyped_columns(m, editor, table, columns) {
                Some(Ok(values)) => Ok(values),
                _ => Err(e),
            }
        }
        read => read,
    }
}

/// [`added_data_columns`] from the source alone, when it can run.
fn columns_read_again(
    m: &SemanticModel,
    editor: &DataModelEditor<'_>,
    table: &str,
    columns: &[String],
    ld: &Load<'_>,
) -> Result<Vec<NewColumnValues>, String> {
    let object = |c: &str| format!("column '{table}'[{c}]");
    let all = columns.iter().map(|c| object(c)).collect::<Vec<_>>().join(", ");
    let advice = "give the table new data with table.set_data (or table.import with replace), or make it a calculated column";
    let t = model_table(m, table).ok_or_else(|| format!("{all}: table not found"))?;
    // The query result, mapped onto the declared data columns (the new ones included).
    let mut scratch = m.clone();
    let ran = match literal_data(t, &mut scratch, ld) {
        Ok(ran) => ran,
        Err(e) => {
            let e = format!("{all}: the table's source query cannot be run again ({e}); {advice}");
            return match retyped_columns(m, editor, table, columns) {
                Some(values) => values.map_err(|why| format!("{e}; its stored values do not convert: {why}")),
                None => Err(e),
            };
        }
    };
    let (rows, cols, _) = ran.ok_or_else(|| format!("{all}: the table is not an import table; {advice}"))?;
    // The stored columns: every data column the table already had, by its stored name.
    let keys = crate::datasrc::relationship_keys(m);
    let mut evaluated_keys: Vec<Vec<CellKey>> = (0..rows).map(|_| Vec::new()).collect();
    let mut stored_keys: Vec<Vec<CellKey>> = Vec::new();
    let mut compared = 0usize;
    for c in t.columns.iter().filter(|c| {
        c.expression.is_none()
            && !c.is_row_number()
            && !columns.iter().any(|n| n.eq_ignore_ascii_case(&c.name))
    }) {
        let Some((_, values)) = cols.iter().find(|(n, _)| n.eq_ignore_ascii_case(&c.name)) else {
            continue;
        };
        let (stored_table, stored_column) = structural::stored_name(editor.base(), m, table, &c.name)
            .ok_or_else(|| format!("{all}: column '{table}'[{}] is not stored", c.name))?;
        let stored = editor
            .column_values(&stored_table, &stored_column)
            .map_err(|e| format!("{all}: {e}"))?;
        if stored.len() != rows {
            return Err(format!(
                "{all}: the table's source query returns {rows} rows, the file stores {}; {advice}",
                stored.len()
            ));
        }
        if stored_keys.is_empty() {
            stored_keys = (0..stored.len()).map(|_| Vec::new()).collect();
        }
        let whole = !stored.iter().any(|v| matches!(v, CellValue::Real(_)));
        for (k, v) in stored_keys.iter_mut().zip(&stored) {
            k.push(cell_key(v, &keys, whole));
        }
        for (k, v) in evaluated_keys.iter_mut().zip(values.iter()) {
            k.push(cell_key(v, &keys, whole));
        }
        compared = compared.saturating_add(1);
    }
    if compared == 0 {
        return Err(format!(
            "{all}: the table stores no data column to match the new rows with; {advice}"
        ));
    }
    // Stored row → query row: in order when they agree, else by matching values.
    let order: Vec<usize> = if stored_keys == evaluated_keys {
        (0..rows).collect()
    } else {
        let mut by_key: std::collections::HashMap<&[CellKey], Vec<usize>> = std::collections::HashMap::new();
        for (i, k) in evaluated_keys.iter().enumerate().rev() {
            by_key.entry(k.as_slice()).or_default().push(i);
        }
        let mut order = Vec::with_capacity(rows);
        for (r, k) in stored_keys.iter().enumerate() {
            let i = by_key.get_mut(k.as_slice()).and_then(Vec::pop).ok_or_else(|| {
                format!(
                    "{all}: the table's source query no longer returns the stored rows (stored row {} is \
                     missing from its result); {advice}",
                    r.saturating_add(1)
                )
            })?;
            order.push(i);
        }
        order
    };
    let mut out = Vec::with_capacity(columns.len());
    for name in columns {
        let (_, values) = cols
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .ok_or_else(|| {
                format!(
                    "{}: the table's source query has no such column; {advice}",
                    object(name)
                )
            })?;
        let values: Vec<CellValue> = order
            .iter()
            .map(|&i| values.get(i).cloned().unwrap_or(CellValue::Null))
            .collect();
        out.push(NewColumnValues {
            table: table.to_string(),
            column: name.clone(),
            values: stored_coded(m, true, coded_column(values)?)?,
        });
    }
    Ok(out)
}

fn refused(problems: &[String]) -> String {
    format!("{REFUSED}{}", problems.join("; "))
}

/// How a save's refusal starts; a refresh says its own instead (`refresh_pbix.rs`).
pub(crate) const REFUSED: &str = "these model changes cannot be saved into the PBIX (nothing was written): ";

fn evaluator<'e>(
    slot: &'e mut Option<StructEval>,
    m: &SemanticModel,
    data_model: &bicraft_opc::Part,
    root: Option<&Path>,
) -> &'e mut StructEval {
    slot.get_or_insert_with(|| {
        let store = crate::preview::open_part(data_model);
        let mut ev = StructEval::over(Some(store), m.clone(), MAX_ROWS);
        ev.set_data_root(root.map(Path::to_path_buf));
        ev
    })
}

/// Text values as the engine stores them (see `crate::datasrc::stored_values`), mapped over each
/// column's distinct values (the same as over its rows: the first spelling seen is kept) and
/// marked so, which the encoder reads instead of doing it again.
fn stored_cols(m: &SemanticModel, imported: bool, cols: Cols) -> Result<Cols, String> {
    cols.into_iter()
        .map(|(name, values)| Ok((name, stored_coded(m, imported, values)?)))
        .collect()
}

/// [`stored_cols`] of one column.
pub(crate) fn stored_coded(
    m: &SemanticModel,
    imported: bool,
    values: CodedColumn,
) -> Result<CodedColumn, String> {
    let texts = |c: &CodedColumn| c.distinct().iter().any(|v| matches!(v, CellValue::Text(_)));
    if values.numbers().is_some() || (values.pool().is_none() && !texts(&values)) {
        return Ok(values);
    }
    values
        .canonicalize(&crate::datasrc::text_storage(m, imported))
        .map_err(|e| e.to_string())
}

/// A table's loaded data: rows, data columns, rows per partition, origin.
type Loaded = (usize, Cols, Vec<u64>, &'static str);

/// Why a table of step 1 of [`gather`] has no data.
enum Failed {
    /// Its source or its rows: listed with the other tables' problems.
    Table(String),
    /// Its rows were refused by [`Load::admit`]: the gather stops with this reason.
    Refused(String),
    /// Its query was not run: an earlier table's failure ends the loads ([`Load::halt`]).
    NotTried,
}

/// A table of step 1 of [`gather`]: its data (`None`: a calculated table left to the DAX
/// evaluator), how many columns it has, those encoded already and the milliseconds its load took,
/// or why it has none.
type Step1 = Result<(Option<Loaded>, usize, Option<Arc<EncodedTable>>, u64), Failed>;

/// The columns of table `name` just loaded, encoded when the load is a write's ([`Load::memory`]): the
/// values still to hold, and the encoded ones. One the write may leave as stored ([`Recalc::tables`]) keeps
/// its values, to be compared with those.
fn encoded_now(
    name: &str,
    m: &SemanticModel,
    partitions: &[u64],
    cols: Cols,
    editor: &DataModelEditor<'_>,
    ld: &Load<'_>,
) -> Result<(Cols, Option<EncodedTable>), String> {
    let (Some(memory), Some(t)) = (ld.memory, model_table(m, name)) else {
        return Ok((cols, None));
    };
    if ld.recalc.tables.contains(&t.name) {
        return Ok((cols, None));
    }
    let refused = |e| if ld.admit.is_some() { e } else { unwritten(e) };
    let work = memory.encoding_table(m, t, &cols).map_err(refused)?;
    let columns = cols
        .into_iter()
        .map(|(name, values)| ColumnValues { name, values });
    let values = TableValues {
        name: t.name.clone(),
        columns: columns.collect(),
    };
    let (encoded, left) = editor.encode_table(m, values, partitions, work.room());
    let left: Cols = left.columns.into_iter().map(|c| (c.name, c.values)).collect();
    work.done(&left, &encoded).map_err(refused)?;
    Ok((left, (!encoded.is_empty()).then_some(encoded)))
}

/// The rows of `t` a session holds ([`crate::fetched`]), given to a write some columns at a time: each of them is let go
/// of once it is encoded, before the next ones are made beside those held. `None`: it holds none, or the write
/// wants them whole.
fn held_by_turns(t: &Table, m: &SemanticModel, editor: &DataModelEditor<'_>, ld: &Load<'_>) -> Option<Step1> {
    let (read, _) = ld.read?;
    let kept = ld.kept.as_ref().is_some_and(|k| k.rows(t).is_some());
    let whole = ld.memory.is_none() || ld.recalc.tables.contains(&t.name);
    let elsewhere = ld.is_stored(&t.name) || ld.ranges_of(&t.name).is_some() || kept;
    if whole || elsewhere || crate::storage_mode::is_direct_query(m, t) {
        return None;
    }
    let held = read.fetched.to_write(m, t)?;
    let t0 = std::time::Instant::now();
    let write = || {
        let (names, bytes): (Vec<&str>, Vec<usize>) = held.columns().unzip();
        let together = sorted_together(t, &names);
        let of = |places: &Vec<usize>| {
            let bytes = places.iter().filter_map(|i| bytes.get(*i));
            bytes.fold(0usize, |n, b| n.saturating_add(*b))
        };
        let sizes: Vec<usize> = together.iter().map(of).collect();
        let mut encoded: Option<EncodedTable> = None;
        let mut left = Cols::new();
        for turn in turns(&sizes, NUMBERED_AT_ONCE) {
            let places = turn.iter().filter_map(|i| together.get(*i)).flatten();
            let cols = places.map(|i| held.column(*i)).collect::<Result<Cols, String>>();
            let cols = cols
                .and_then(|cols| stored_cols(m, true, cols))
                .map_err(Failed::Table)?;
            ld.admit(&t.name, held.rows, &cols).map_err(Failed::Refused)?;
            ld.tell(crate::Writing::Table(&t.name, held.rows));
            let (again, files) =
                encoded_now(&t.name, m, &held.parts, cols, editor, ld).map_err(Failed::Refused)?;
            left.extend(again);
            match (&mut encoded, files) {
                (Some(all), Some(files)) => all.join(files),
                (None, files) => encoded = files,
                (Some(_), None) => {}
            }
        }
        // (the model's order, whichever was written first)
        left.sort_by_key(|(name, _)| names.iter().position(|n| n == name));
        let loaded = (held.rows, left, held.parts.clone(), "m");
        Ok((Some(loaded), names.len(), encoded.map(Arc::new), millis_since(t0)))
    };
    Some(write())
}

/// The places of the columns `names` of `t`, each with those it is sorted by: they are encoded together.
fn sorted_together(t: &Table, names: &[&str]) -> Vec<Vec<usize>> {
    let sorted_by = |name: &str| {
        let c = t.columns.iter().find(|c| c.name.eq_ignore_ascii_case(name))?;
        let by = c.sort_by_column.as_deref()?;
        names.iter().position(|n| n.eq_ignore_ascii_case(by))
    };
    let mut groups: Vec<(usize, Vec<usize>)> = Vec::new();
    for (i, _) in names.iter().enumerate() {
        // (a chain longer than the columns turns in a circle)
        let (mut last, mut steps) = (i, 0);
        while let Some(by) = names.get(last).and_then(|n| sorted_by(n))
            && steps < names.len()
        {
            last = by;
            steps += 1;
        }
        match groups.iter_mut().find(|(of, _)| *of == last) {
            Some((_, places)) => places.push(i),
            None => groups.push((last, vec![i])),
        }
    }
    groups.into_iter().map(|(_, places)| places).collect()
}

/// [`load_table`], then its rows admitted ([`Load::admit`]) and encoded ([`encoded_now`]).
fn load_admitted(t: &Table, m: &mut SemanticModel, editor: &DataModelEditor<'_>, ld: &Load<'_>) -> Step1 {
    if ld.halt.is_some_and(crate::refresh_parallel::Halt::stops) && !ld.is_stored(&t.name) {
        return Err(Failed::NotTried);
    }
    if let Some(written) = held_by_turns(t, m, editor, ld) {
        return written;
    }
    let t0 = std::time::Instant::now();
    ld.tell(crate::Writing::Loading(&t.name));
    let Some((rows, cols, partitions, origin)) = load_table(t, m, editor, ld).map_err(Failed::Table)? else {
        return Ok((None, 0, None, millis_since(t0)));
    };
    ld.admit(&t.name, rows, &cols).map_err(Failed::Refused)?;
    let columns = cols.len();
    ld.tell(crate::Writing::Table(&t.name, rows));
    let (cols, encoded) = encoded_now(&t.name, m, &partitions, cols, editor, ld).map_err(Failed::Refused)?;
    Ok((
        Some((rows, cols, partitions, origin)),
        columns,
        encoded.map(Arc::new),
        millis_since(t0),
    ))
}

/// Step 1 of [`gather`] for the import tables of `names` whose rows come from their queries
/// (every partition `m`, not read back from storage), when [`Load::parallel`] lets two or more
/// load at once: they load on the bounded pool of `refresh_parallel.rs`, each over its own copy
/// of the model (a table of declared columns only reads it), and each is admitted as soon as it
/// has loaded, so the rows held stay within the refresh's memory budget whatever the timing. Under a
/// memory limit another table starts only while half of it is free, and one refused beside others
/// loads again by itself: a table is refused only when it does not fit alone. A panic while loading a table is that table's
/// error. One entry per name: `None` for a table left to the loop of [`gather`].
fn load_in_parallel(
    names: &[String],
    m: &SemanticModel,
    editor: &DataModelEditor<'_>,
    ld: &Load<'_>,
) -> Vec<Option<Step1>> {
    let mut out: Vec<Option<Step1>> = names.iter().map(|_| None).collect();
    if ld.parallel < 2 {
        return out;
    }
    let queries: Vec<(usize, &Table)> = names
        .iter()
        .enumerate()
        .filter_map(|(i, n)| Some((i, model_table(m, n)?)))
        .filter(|(_, t)| {
            !ld.is_stored(&t.name)
                && !t.partitions.is_empty()
                && (ld.ranges_of(&t.name).is_some()
                    || t.partitions
                        .iter()
                        .all(|p| p.source_type.eq_ignore_ascii_case("m")))
        })
        .collect();
    if queries.len() < 2 {
        return out;
    }
    let jobs: Vec<&Table> = queries.iter().map(|(_, t)| *t).collect();
    let within = crate::refresh_parallel::Within {
        room: &|| ld.memory.is_none_or(WriteMemory::has_room),
        refused: &|r: &Result<Step1, String>| match r {
            Ok(Err(Failed::Table(e) | Failed::Refused(e))) => bicraft_mem::Refused::is_said_in(e),
            _ => false,
        },
    };
    let load = |t: &&Table| {
        let mut own = m.clone();
        Ok(load_admitted(t, &mut own, editor, ld))
    };
    let results = crate::refresh_parallel::run_within(ld.parallel, &jobs, load, &within);
    for ((i, _), r) in queries.iter().zip(results) {
        if let Some(slot) = out.get_mut(*i) {
            *slot = Some(r.unwrap_or_else(|e| Err(Failed::Table(e))));
        }
    }
    out
}

/// [`literal_data`] with where the rows came from; a table [`Load::stored`] names reads its
/// data columns back from the stored `DataModel` (each partition keeps its rows).
fn load_table(
    t: &Table,
    m: &mut SemanticModel,
    editor: &DataModelEditor<'_>,
    ld: &Load<'_>,
) -> Result<Option<Loaded>, String> {
    if !ld.is_stored(&t.name) && crate::storage_mode::is_direct_query(m, t) {
        // its rows stay in its source; those an Import table stores are not dropped for it, unless it
        // has another query, whose rows they are not
        let base = editor.base();
        let query = |t: &Table| -> Vec<Option<String>> {
            t.partitions.iter().map(|p| p.expression.clone()).collect()
        };
        if let Some(b) = structural::stored_table(base, m, &t.name)
            && !crate::storage_mode::is_direct_query(base, b)
            && query(b) == query(t)
            && editor.row_count(&b.name).map_err(|e| e.to_string())? > Some(0)
        {
            return Err(
                "an Import table whose rows this PBIX stores cannot become DirectQuery (Power BI Desktop does \
                 not change it either): add the DirectQuery table under another name, or save the model as a \
                 PBIP project"
                    .into(),
            );
        }
        let cols = no_rows(t)?;
        let partitions = if t.partitions.len() > 1 {
            vec![0; t.partitions.len()]
        } else {
            Vec::new()
        };
        return Ok(Some((0, cols, partitions, DIRECT)));
    }
    if ld.is_stored(&t.name) {
        let mut cols: Cols = Vec::new();
        let mut rows = None;
        // (counted until the table is, once it is read)
        let mut reading = ld.memory.map(WriteMemory::reading);
        for c in t
            .columns
            .iter()
            .filter(|c| c.expression.is_none() && !c.is_row_number())
        {
            if let Some(held) = &mut reading {
                held.column(editor, &t.name, &c.name, &cols).map_err(unwritten)?;
            }
            let values = editor
                .column_coded(&t.name, &c.name)
                .map_err(|e| format!("its stored column '{}' cannot be read: {e}", c.name))?;
            if *rows.get_or_insert(values.len()) != values.len() {
                return Err(format!("its stored column '{}' has another row count", c.name));
            }
            cols.push((c.name.clone(), values));
        }
        let rows = match rows {
            Some(n) => n,
            None => editor
                .row_count(&t.name)
                .map_err(|e| e.to_string())?
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(0),
        };
        let partitions = match editor.partition_rows(&t.name).map_err(|e| e.to_string())? {
            Some(p) if p.len() > 1 => p,
            _ => Vec::new(),
        };
        let imported = bicraft_dax::deps::calculated_table_expression(t).is_none();
        return Ok(Some((
            rows,
            stored_cols(m, imported, cols)?,
            partitions,
            "stored",
        )));
    }
    if let Some(r) = ld.ranges_of(&t.name) {
        let (rows, cols, parts) = ranges_data(t, m, Some(editor), ld, &r.job)?;
        return Ok(Some((rows, cols, parts, "m")));
    }
    if let Some((rows, cols, partitions)) = kept_rows(t, m, ld)? {
        return Ok(Some((rows, cols, partitions, KEPT)));
    }
    let origin = match t.partitions.first().map(|p| p.source_type.to_ascii_lowercase()) {
        Some(s) if s == "m" => "m",
        Some(s) if s == "calculationgroup" => "literal",
        _ => "dax",
    };
    Ok(literal_data(t, m, ld)?.map(|(rows, cols, parts)| (rows, cols, parts, origin)))
}

/// The origin of rows [`Load::kept`] held.
const KEPT: &str = "kept";

/// The rows [`Load::kept`] holds for the data columns of `t`, with those of each partition.
fn kept_rows(t: &Table, m: &SemanticModel, ld: &Load<'_>) -> Result<Option<(usize, Cols, Vec<u64>)>, String> {
    let Some(given) = ld.kept.as_ref().and_then(|k| k.rows(t)) else {
        return Ok(None);
    };
    let mut cols = Cols::new();
    let stored = given.stored;
    for (name, held) in given.columns {
        let column = t.columns.iter().find(|c| c.name == *name);
        let values = stored.column(held);
        let (Some(c), Some(h)) = (column, values) else {
            return Err(format!("the rows kept have no column '{name}'"));
        };
        let rows = Arc::unwrap_or_clone(h.rows().map_err(|e| e.to_string())?);
        let rows = match c.data_type == h.data_type && is_storable(h.data_type) {
            true => rows,
            false => coerce_coded(rows, c.data_type)?,
        };
        cols.push((name.clone(), rows));
    }
    let cols = stored_cols(m, true, cols)?;
    Ok(Some((stored.row_count(), cols, given.partitions)))
}

/// The data columns of `t`, without rows.
fn no_rows(t: &Table) -> Result<Cols, String> {
    let data = t
        .columns
        .iter()
        .filter(|c| c.expression.is_none() && !c.is_row_number());
    let cols: Cols = data.map(|c| (c.name.clone(), CodedColumn::default())).collect();
    if cols.is_empty() {
        return Err("the table declares no columns".into());
    }
    Ok(cols)
}

/// Rows and data-column values of a new or replaced table from its source (an M query run by
/// bicraft's Power Query evaluator, files only under `root`, or a DAX literal table), with the
/// rows of each partition of a table of several `m` partitions; `None` for a calculated table
/// the DAX evaluator must compute. A calculated table without declared columns gets them (in
/// `m`) from its data.
fn literal_data(
    t: &Table,
    m: &mut SemanticModel,
    ld: &Load<'_>,
) -> Result<Option<(usize, Cols, Vec<u64>)>, String> {
    let root = ld.root;
    if let Some((read, _)) = ld.read
        && let Some(held) = read.fetched.stored(m, t)
    {
        let held = held?;
        return Ok(Some((held.rows, stored_cols(m, true, held.columns)?, held.parts)));
    }
    if crate::refresh_ranges::ranged(t) {
        let job = crate::refresh_ranges::Job::whole(t)?;
        return ranges_data(t, m, None, ld, &job).map(Some);
    }
    if t.partitions.len() > 1 {
        return partitioned_data(t, m, ld).map(Some);
    }
    let [p] = t.partitions.as_slice() else {
        return Err("a table needs a partition".into());
    };
    let limits = load_limits();
    let source = p.source_type.to_ascii_lowercase();
    if source == "calculationgroup" {
        let (rows, cols) = crate::calc_group::stored_rows(t)?;
        return Ok(Some((rows, stored_cols(m, true, coded(cols)?)?, Vec::new())));
    }
    if source != "m" && source != "calculated" {
        return Err(format!(
            "partition source type `{}` cannot be given data",
            p.source_type
        ));
    }
    let expr = p.expression.as_deref().unwrap_or_default();
    if source == "m" {
        if !t
            .columns
            .iter()
            .any(|c| c.expression.is_none() && !c.is_row_number())
        {
            return Err("the table declares no columns".into());
        }
        // (as they were read, numbered and all, if its files are still those)
        if let Some((read, privacy)) = ld.read
            && let Some(read) = read.take((m, t), privacy, root, MAX_ROWS)
        {
            let rows = read.rows;
            let (columns, _held, pool) = read.into_counted();
            let mut cols = finished(columns, pool)?;
            cols.iter_mut().for_each(|(_, c)| c.shrink_to_fit());
            return Ok(Some((rows, stored_cols(m, true, cols)?, Vec::new())));
        }
        let opts = ld.options(m, &t.name, expr, limits);
        let (rows, cols) = load_m_or_empty((t, None), m, expr, &opts, ld).map_err(|e| match e {
            LoadError::Source(
                e @ (bicraft_data::Error::UnsupportedSource(_) | bicraft_data::Error::ExternalSource(_)),
            ) => format!(
                "its Power Query source cannot be run by bicraft ({}); give it data with table.set_data \
                 or table.import",
                crate::datasrc::describe(&e, root)
            ),
            LoadError::Source(e) => crate::m_error_context::load_failure(&e, expr, &opts, root),
            LoadError::Rows(e) => e,
        })?;
        return Ok(Some((rows, stored_cols(m, true, cols)?, Vec::new())));
    }
    let literal = bicraft_data::dax::load_dax(expr, &limits);
    let result: Vec<(String, Option<DataType>, Vec<CellValue>)> = match literal {
        Ok(data) => data
            .into_columns()
            .into_iter()
            .map(|c| (c.name, Some(c.data_type), c.values))
            .collect(),
        Err(e @ (bicraft_data::Error::UnsupportedSource(_) | bicraft_data::Error::ExternalSource(_)))
            if source == "m" =>
        {
            return Err(format!(
                "its Power Query source cannot be run by bicraft ({}); give it data with table.set_data \
                 or table.import",
                crate::datasrc::describe(&e, root)
            ));
        }
        Err(bicraft_data::Error::UnsupportedSource(_)) => return Ok(None),
        Err(e) => return Err(crate::datasrc::describe(&e, root)),
    };
    if source == "m"
        && !t
            .columns
            .iter()
            .any(|c| c.expression.is_none() && !c.is_row_number())
    {
        return Err("the table declares no columns".into());
    }
    let (rows, cols) = calculated_table(m, &t.name, result, &[])?;
    Ok(Some((rows, stored_cols(m, false, coded(cols)?)?, Vec::new())))
}

/// What a refresh of the tables `loaded` names says of the binary columns `m` declares there: a
/// model does not hold their values, so they are blank.
pub(crate) fn binary_columns_blank<'n>(
    m: &SemanticModel,
    loaded: impl Iterator<Item = &'n str>,
) -> Vec<String> {
    loaded
        .filter_map(|n| model_table(m, n))
        .filter_map(|t| {
            let names: Vec<&str> = t
                .columns
                .iter()
                .filter(|c| c.data_type == DataType::Binary && c.expression.is_none() && !c.is_row_number())
                .map(|c| c.name.as_str())
                .collect();
            (!names.is_empty()).then(|| {
                format!(
                    "table '{}': the binary columns {} are blank, a Power BI model does not hold their \
                     values: remove them, or convert them in the query",
                    t.name,
                    names.join(", ")
                )
            })
        })
        .collect()
}

/// Why [`load_m_coded`] failed: the query, or mapping its rows onto the table's columns.
pub(crate) enum LoadError {
    Source(bicraft_data::Error),
    Rows(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Source(e) => e.fmt(f),
            LoadError::Rows(e) => f.write_str(e),
        }
    }
}

/// [`load_m_coded`]; a source bicraft cannot run (an unsupported step or an external source),
/// when [`Load::emptied`] asks for it, gives `t`'s empty typed table instead and names `t` there.
fn load_m_or_empty(
    (t, partition): (&Table, Option<&str>),
    m: &mut SemanticModel,
    expr: &str,
    opts: &bicraft_data::SourceOptions,
    ld: &Load<'_>,
) -> Result<(usize, Cols), LoadError> {
    let loading = Loading::new(ld.memory.map_or_else(bicraft_mem::global, WriteMemory::pool));
    let loaded = ld
        .recorded((&t.name, partition), opts, |opts| {
            load_m_coded(t, m, expr, opts, loading)
        })
        .inspect_err(|e| ld.note(e));
    let (
        Some(emptied),
        Err(LoadError::Source(
            bicraft_data::Error::UnsupportedSource(_) | bicraft_data::Error::ExternalSource(_),
        )),
    ) = (ld.emptied, &loaded)
    else {
        return loaded;
    };
    let mut names = emptied.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if !names.contains(&t.name) {
        names.push(t.name.clone());
    }
    drop(names);
    let loading = Loading::new(bicraft_mem::global());
    load_m_coded(t, m, &crate::pbix_new::empty_table_query(t), opts, loading)
}

/// The rows of an `m` partition's query mapped onto `t`'s data columns (as
/// [`calculated_table`] maps them), as coded columns: a CSV or Parquet file on a fast path is
/// read region by region (row group by row group) and each chunk's rows coded before the next
/// one is read (`bicraft_data::m::load_m_chunked`), so the table is never held one `CellValue`
/// per cell.
fn load_m_coded(
    t: &Table,
    m: &mut SemanticModel,
    expr: &str,
    opts: &bicraft_data::SourceOptions,
    mut loading: Loading,
) -> Result<(usize, Cols), LoadError> {
    // (the rows stay counted while they are numbered)
    let (rows, all) = load_m_growing(t, m, expr, opts, &mut loading, false)?;
    let mut all = finished(all, loading.pool()).map_err(LoadError::Rows)?;
    for (_, c) in &mut all {
        c.shrink_to_fit();
    }
    Ok((rows, all))
}

/// [`load_m_coded`], the rows as they were read; `later`: of columns a question may never read ([`append_rows`]).
pub(crate) fn load_m_growing(
    t: &Table,
    m: &mut SemanticModel,
    expr: &str,
    opts: &bicraft_data::SourceOptions,
    loading: &mut Loading,
    later: bool,
) -> Result<(usize, GrowingCols), LoadError> {
    let name = t.name.clone();
    let pool = loading.pool();
    let mut chunk_of = |m: &mut SemanticModel, data: Chunk, all: &mut GrowingCols, rows: &mut usize| {
        let read = data.read();
        let (n, cols) = chunk_at(m, &name, data, *rows)?;
        let total = rows.saturating_add(n);
        if total > MAX_ROWS {
            return Err(format!("more than {MAX_ROWS} rows"));
        }
        append_rows(all, cols, later, pool)?;
        *rows = total;
        loading.grown(total, all, read)
    };
    let mut all: GrowingCols = Vec::new();
    let mut rows = 0usize;
    let mut failed: Option<String> = None;
    let refused = || bicraft_data::Error::LimitExceeded("the rows could not be stored".into());
    let outcome = {
        let mut sink = |data: Chunk| -> Result<(), bicraft_data::Error> {
            chunk_of(m, data, &mut all, &mut rows).map_err(|e| {
                failed = Some(e);
                refused()
            })
        };
        bicraft_data::m::load_m_chunks(expr, opts, &mut sink)
    };
    // (rows refused before the query was evaluated whole are void)
    if let (Err(e), Some(why)) = (&outcome, failed)
        && *e == refused()
    {
        return Err(LoadError::Rows(why));
    }
    match outcome.map_err(LoadError::Source)? {
        bicraft_data::m::Chunked::Streamed { columns, .. } => {
            if all.is_empty() {
                // no rows: the columns from the empty table
                chunk_of(m, columns.into(), &mut all, &mut rows).map_err(LoadError::Rows)?;
            }
        }
        bicraft_data::m::Chunked::Whole(data) => {
            // evaluated whole: whatever chunks came first are void
            all.clear();
            rows = 0;
            chunk_of(m, data, &mut all, &mut rows).map_err(LoadError::Rows)?;
        }
    }
    Ok((rows, all))
}

/// The rows of `expr`, the query of a table `t` whose data columns are declared, coded as they are read and mapped onto
/// them. They are counted in `pool` while they load.
pub(crate) fn load_columns(
    t: &Table,
    model: &SemanticModel,
    expr: &str,
    opts: &bicraft_data::SourceOptions,
    pool: &'static bicraft_mem::Pool,
) -> Result<Cols, LoadError> {
    let loading = Loading::new(pool);
    load_m_coded(t, &mut model.clone(), expr, opts, loading).map(|(_, cols)| cols)
}

/// [`calculated_table_at`] of a chunk of an `m` partition's rows onto `name`'s declared data
/// columns (`bicraft_data::conform_chunk`): the same values, types and errors, a packed column
/// kept packed and a coded one converted by its distinct values.
fn chunk_at(
    m: &mut SemanticModel,
    name: &str,
    chunk: Chunk,
    first_row: usize,
) -> Result<(usize, Vec<(String, Values)>), String> {
    if chunk.row_count() > MAX_ROWS {
        return Err(format!("more than {MAX_ROWS} rows"));
    }
    let t = model_table(m, name).ok_or_else(|| format!("table '{name}' is not in the model"))?;
    let data_cols: Vec<Column> = t
        .columns
        .iter()
        .filter(|c| c.expression.is_none() && !c.is_row_number())
        .cloned()
        .collect();
    if data_cols.is_empty() {
        // columns declared from the data: as a calculated table's
        let result = chunk
            .into_table()
            .map_err(|e| e.to_string())?
            .into_columns()
            .into_iter()
            .map(|c| (c.name, Some(c.data_type), c.values))
            .collect();
        let (n, cols) = calculated_table_at(m, name, result, &[], first_row)?;
        return Ok((n, cols.into_iter().map(|(n, v)| (n, Values::Cells(v))).collect()));
    }
    // A chunk's cells fit its column types, so `normalize` leaves them as they are.
    let conformed = bicraft_data::conform_chunk(chunk, &data_cols).map_err(|e| match e {
        bicraft_data::Error::Value { row, column, message } => bicraft_data::Error::Value {
            row: row.saturating_add(first_row),
            column,
            message,
        }
        .to_string(),
        e => e.to_string(),
    })?;
    let rows = conformed.row_count();
    let cols = conformed
        .into_columns()
        .into_iter()
        .map(|c| (c.name, c.values))
        .collect();
    Ok((rows, cols))
}

/// Appends `more` (the next rows of the same columns) to `all` (empty: the columns of `more`),
/// the columns on several threads when the cells are many.
pub(crate) fn append_values(
    all: &mut GrowingCols,
    more: Vec<(String, Values)>,
    pool: &'static bicraft_mem::Pool,
) -> Result<(), String> {
    append_rows(all, more, false, pool)
}

/// [`append_values`]; `later`: of columns that may never be read ([`GrowingColumn::append_later`]).
pub(crate) fn append_rows(
    all: &mut GrowingCols,
    more: Vec<(String, Values)>,
    later: bool,
    pool: &'static bicraft_mem::Pool,
) -> Result<(), String> {
    if all.is_empty() {
        *all = more
            .iter()
            .map(|(n, _)| (n.clone(), GrowingColumn::default()))
            .collect();
    }
    let cells = more.iter().map(|(_, v)| v.len()).fold(0, usize::saturating_add);
    let mut by_column: Vec<Option<Values>> = all.iter().map(|_| None).collect();
    for (name, values) in more {
        let slot = all
            .iter()
            .position(|(n, _)| *n == name)
            .and_then(|i| by_column.get_mut(i))
            .ok_or_else(|| format!("column `{name}` not in the first rows"))?;
        *slot = Some(values);
    }
    let pairs = all
        .iter_mut()
        .zip(by_column)
        .filter_map(|((_, column), values)| values.map(|v| (column, v)));
    if cells < PARALLEL_APPEND {
        for (column, values) in pairs {
            values.grow(column, later, &on_pool).map_err(|e| e.to_string())?;
        }
    } else {
        each_column(
            pairs.collect(),
            |(column, values): (&mut GrowingColumn, Values)| {
                values.grow(column, later, &on_pool).map_err(|e| e.to_string())
            },
        )?;
    }
    let waiting = all.iter().map(|(_, c)| c.waiting_bytes());
    if waiting.fold(0, usize::saturating_add) > most_waiting() {
        let work: Vec<usize> = all.iter().map(|(_, c)| c.numbering_bytes()).collect();
        let mut columns: Vec<Option<&mut GrowingColumn>> = all.iter_mut().map(|(_, c)| Some(c)).collect();
        for turn in turns(&work, at_once(pool)) {
            let _beside = numbering(&turn, &work, pool);
            let some = turn
                .iter()
                .filter_map(|i| columns.get_mut(*i).and_then(Option::take))
                .collect();
            each_column(some, |column: &mut GrowingColumn| {
                column.settle(&on_pool).map_err(|e| e.to_string())
            })?;
        }
    }
    Ok(())
}

/// The bytes of the rows a table keeps waiting, once numbered: while they are, they take half as many again.
fn most_waiting() -> usize {
    let limit = bicraft_mem::global().limit();
    limit.map_or(usize::try_from(4u64 << 30).unwrap_or(usize::MAX), |limit| {
        limit / 4
    })
}

/// The bytes of the rows of columns numbered at once, those of the largest when it has more: a column being numbered is
/// held twice, as it was read and with its codes.
const NUMBERED_AT_ONCE: usize = if cfg!(test) { 1 << 17 } else { 256 << 20 };

/// [`NUMBERED_AT_ONCE`], less when `pool` has less left.
fn at_once(pool: &bicraft_mem::Pool) -> usize {
    NUMBERED_AT_ONCE.min(pool.left())
}

/// Counts in `pool`, while it is held, what numbering the columns at the places `turn` takes beside their rows (`work` of each
/// column): what is kept elsewhere gives way to it. It is counted when it does not fit too, since the rows are there already:
/// nothing else is then admitted.
fn numbering(turn: &[usize], work: &[usize], pool: &'static bicraft_mem::Pool) -> bicraft_mem::Reservation {
    let bytes = turn.iter().filter_map(|i| work.get(*i)).copied();
    let bytes = bytes.fold(0, usize::saturating_add);
    let mut held = pool.empty(bicraft_mem::Class::Io);
    if held.grow(bytes, None, &mut |_| 0).is_err() {
        held.set(bytes);
    }
    held
}

/// The places of columns of these `bytes`, by turns that take no more than `room` together, or than the largest.
fn turns(bytes: &[usize], room: usize) -> Vec<Vec<usize>> {
    let mut places: Vec<usize> = (0..bytes.len()).collect();
    let of = |i: &usize| bytes.get(*i).copied().unwrap_or(0);
    places.sort_by_key(|i| std::cmp::Reverse(of(i)));
    let room = places.first().map_or(room, |i| of(i).max(room));
    let (mut turns, mut held) = (Vec::<Vec<usize>>::new(), 0usize);
    for i in places {
        held = held.saturating_add(of(&i));
        match turns.last_mut() {
            Some(turn) if held <= room => turn.push(i),
            _ => {
                held = of(&i);
                turns.push(vec![i]);
            }
        }
    }
    turns
}

/// The columns once every row was read, those that waited numbered: many at once when they are small, a large one by
/// itself, on every thread. What that takes is counted in `pool`.
pub(crate) fn finished(all: GrowingCols, pool: &'static bicraft_mem::Pool) -> Result<Cols, String> {
    let made: Vec<std::sync::Mutex<CodedColumn>> = all.iter().map(|_| std::sync::Mutex::default()).collect();
    let (names, columns): (Vec<String>, Vec<GrowingColumn>) = all.into_iter().unzip();
    let bytes: Vec<usize> = columns.iter().map(GrowingColumn::heap_bytes).collect();
    let work: Vec<usize> = columns.iter().map(GrowingColumn::numbering_bytes).collect();
    let mut columns: Vec<Option<GrowingColumn>> = columns.into_iter().map(Some).collect();
    for turn in turns(&bytes, at_once(pool)) {
        let _beside = numbering(&turn, &work, pool);
        let mut some = Vec::with_capacity(turn.len());
        for i in turn {
            if let (Some(column), Some(made)) = (columns.get_mut(i).and_then(Option::take), made.get(i)) {
                some.push((column, made));
            }
        }
        each_column(some, |(column, made)| {
            let column = column.finish(&on_pool).map_err(|e| e.to_string())?;
            *made.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = column;
            Ok(())
        })?;
    }
    let made = made
        .into_iter()
        .map(|c| c.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner));
    Ok(names.into_iter().zip(made).collect())
}

pub(crate) fn on_pool(n: usize, task: &(dyn Fn(usize) + Sync)) -> bool {
    bicraft_scan::pool::run(n, task)
}

/// `task` of each column of a table, on the scan pool: a table of hundreds of columns must not start a
/// thread for each, whose freed memory stays with it.
fn each_column<T: Send>(
    columns: Vec<T>,
    task: impl Fn(T) -> Result<(), String> + Sync,
) -> Result<(), String> {
    let failed: std::sync::Mutex<Option<(usize, String)>> = std::sync::Mutex::new(None);
    let done = bicraft_scan::pool::each(columns, |i, column| {
        if let Err(e) = task(column) {
            let mut f = failed.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            // the first column's error, whichever ended first
            if f.as_ref().is_none_or(|(first, _)| i < *first) {
                *f = Some((i, e));
            }
        }
    });
    match failed
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
    {
        Some((_, e)) => Err(e),
        None if done => Ok(()),
        None => Err("a column could not be stored".into()),
    }
}

/// The cells of a chunk (a wide table's chunks have few rows) from which its columns are appended
/// on several threads.
const PARALLEL_APPEND: usize = 1 << 16;

/// [`literal_data`] of a table of several partitions: each `m` partition's query runs on its
/// own; the rows are concatenated in partition order.
fn partitioned_data(
    t: &Table,
    m: &mut SemanticModel,
    ld: &Load<'_>,
) -> Result<(usize, Cols, Vec<u64>), String> {
    let root = ld.root;
    let limits = load_limits();
    if !t
        .columns
        .iter()
        .any(|c| c.expression.is_none() && !c.is_row_number())
    {
        return Err("the table declares no columns".into());
    }
    let mut counts = Vec::with_capacity(t.partitions.len());
    let mut all: JoinedCols = Vec::new();
    let mut total = 0usize;
    for p in &t.partitions {
        if !p.source_type.eq_ignore_ascii_case("m") {
            return Err(format!(
                "partition `{}`: source type `{}` cannot be given data (a table of several partitions is \
                 written from its `m` partitions)",
                p.name, p.source_type
            ));
        }
        // the DirectQuery partition of a hybrid table stores no rows
        if crate::storage_mode::partition_mode(m, p) == DIRECT {
            counts.push(0);
            append_cols(&mut all, no_rows(t)?)?;
            continue;
        }
        let expr = p.expression.as_deref().unwrap_or_default();
        let opts = ld.options(m, &t.name, expr, limits);
        let (rows, cols) = load_m_or_empty((t, Some(&p.name)), m, expr, &opts, ld).map_err(|e| match e {
            LoadError::Source(
                e @ (bicraft_data::Error::UnsupportedSource(_) | bicraft_data::Error::ExternalSource(_)),
            ) => format!(
                "partition `{}`: its Power Query source cannot be run by bicraft ({}); give the table data \
                 with table.set_data or table.import",
                p.name,
                crate::datasrc::describe(&e, root)
            ),
            LoadError::Source(other) => format!(
                "partition `{}`: {}",
                p.name,
                crate::m_error_context::load_failure(&other, expr, &opts, root)
            ),
            LoadError::Rows(e) => format!("partition `{}`: {e}", p.name),
        })?;
        total = total.saturating_add(rows);
        if total > MAX_ROWS {
            return Err(format!("more than {MAX_ROWS} rows"));
        }
        counts.push(rows as u64);
        append_cols(&mut all, cols).map_err(|e| format!("partition `{}`: {e}", p.name))?;
    }
    Ok((total, stored_cols(m, true, joined_cols(all)?)?, counts))
}

/// The rows of a table read by the ranges of its refresh policy: each partition's, those stored
/// already (in `editor`) and those its query gives for the days left.
fn ranges_data(
    t: &Table,
    m: &mut SemanticModel,
    editor: Option<&DataModelEditor<'_>>,
    ld: &Load<'_>,
    job: &crate::refresh_ranges::Job,
) -> Result<(usize, Cols, Vec<u64>), String> {
    use crate::refresh_ranges::Piece;
    let columns: Vec<&Column> = t
        .columns
        .iter()
        .filter(|c| c.expression.is_none() && !c.is_row_number())
        .collect();
    if columns.is_empty() {
        return Err("the table declares no columns".into());
    }
    // the rows stored, and those put together beside them, are counted while both are held
    let loading = || Loading::new(ld.memory.map_or_else(bicraft_mem::global, WriteMemory::pool));
    let (mut stored_held, mut all_held) = (loading(), loading());
    let mut stored: Cols = Vec::new();
    let holds = |p: &Piece| matches!(p, Piece::Held(_, n) if *n > 0);
    if let Some(editor) = editor
        && job.pieces().any(|(_, pieces)| pieces.iter().any(holds))
    {
        for c in &columns {
            let values = editor
                .column_coded(&t.name, &c.name)
                .map_err(|e| format!("its stored column '{}' cannot be read: {e}", c.name))?;
            stored.push((c.name.clone(), values));
            stored_held.holds(&stored)?;
        }
    }
    let base = ld.untraced(m, &t.name, &job.source);
    let mut all: JoinedCols = columns
        .iter()
        .map(|c| (c.name.clone(), JoinedColumn::default()))
        .collect();
    let (mut total, mut counts) = (0usize, Vec::new());
    for (name, pieces) in job.pieces() {
        let mut here = 0usize;
        for piece in pieces {
            let (rows, cols) = match piece {
                Piece::Held(_, 0) => continue,
                Piece::Held(first, n) => {
                    let end = first.saturating_add(*n);
                    let cols = stored
                        .iter()
                        .map(|(c, v)| Some((c.clone(), v.range(*first, end)?)))
                        .collect::<Option<Cols>>()
                        .ok_or_else(|| format!("partition `{name}`: its stored rows cannot be read"))?;
                    (*n, cols)
                }
                Piece::Read(start, end) => {
                    if ld.halt.is_some_and(crate::refresh_parallel::Halt::stops) {
                        return Err(format!("partition `{name}`: not read"));
                    }
                    let mut opts = base.clone();
                    crate::refresh_ranges::bind(&mut opts, *start, *end);
                    load_m_or_empty((t, Some(name)), m, &job.source, &opts, ld).map_err(|e| {
                        let why = match e {
                            LoadError::Source(e) => {
                                crate::m_error_context::load_failure(&e, &job.source, &opts, ld.root)
                            }
                            LoadError::Rows(e) => e,
                        };
                        format!("partition `{name}`: {why}")
                    })?
                }
            };
            here = here.saturating_add(rows);
            total = total.saturating_add(rows);
            if total > MAX_ROWS {
                return Err(format!("more than {MAX_ROWS} rows"));
            }
            append_cols(&mut all, cols).map_err(|e| format!("partition `{name}`: {e}"))?;
            all_held
                .grown(total, &all, None)
                .map_err(|e| format!("partition `{name}`: {e}"))?;
        }
        counts.push(here as u64);
    }
    Ok((total, stored_cols(m, true, joined_cols(all)?)?, counts))
}

/// Maps a table's computed data onto its declared data columns (by source column, then name),
/// or, for a calculated table without declared columns, declares them from the data.
/// `sources`: per result column, the model column it comes from (`Table[Column]`, see
/// the evaluator's `EvalTable`), when the evaluator knows it.
fn calculated_table(
    m: &mut SemanticModel,
    name: &str,
    result: Vec<(String, Option<DataType>, Vec<CellValue>)>,
    sources: &[Option<String>],
) -> Result<(usize, RawCols), String> {
    calculated_table_at(m, name, result, sources, 0)
}

/// [`calculated_table`] of rows that start at row `first_row` of the table (a chunk of a
/// table loaded in parts): errors name the table's row.
fn calculated_table_at(
    m: &mut SemanticModel,
    name: &str,
    result: Vec<(String, Option<DataType>, Vec<CellValue>)>,
    sources: &[Option<String>],
    first_row: usize,
) -> Result<(usize, RawCols), String> {
    let rows = result.first().map_or(0, |c| c.2.len());
    if rows > MAX_ROWS {
        return Err(format!("more than {MAX_ROWS} rows"));
    }
    let t = model_table(m, name).ok_or_else(|| format!("table '{name}' is not in the model"))?;
    let data_cols: Vec<Column> = t
        .columns
        .iter()
        .filter(|c| c.expression.is_none() && !c.is_row_number())
        .cloned()
        .collect();
    if data_cols.is_empty() {
        // Columns from the result, as Desktop infers them.
        let mut columns = Vec::new();
        let mut cols = Vec::new();
        for (i, (cname, dt, values)) in result.into_iter().enumerate() {
            let (values, data_type) = coerce(values, dt.unwrap_or(DataType::Unknown))?;
            // As the engine writes it: the lineage column, else the column's own name.
            let source = sources
                .get(i)
                .cloned()
                .flatten()
                .unwrap_or_else(|| format!("[{cname}]"));
            let mut extra = Map::new();
            extra.insert("type".into(), json!("calculatedTableColumn"));
            extra.insert("isNameInferred".into(), json!(true));
            extra.insert("isDataTypeInferred".into(), json!(true));
            columns.push(Column {
                name: cname.clone(),
                data_type,
                source_column: Some(source),
                lineage_tag: Some(new_guid()),
                summarize_by: Some(default_summarize(data_type).to_string()),
                extra,
                ..Default::default()
            });
            cols.push((cname, values));
        }
        if let Some(target) = find_table_mut(m, name) {
            let calculated: Vec<Column> = target
                .columns
                .drain(..)
                .filter(|c| c.expression.is_some())
                .collect();
            target.columns = columns;
            target.columns.extend(calculated);
        }
        return Ok((rows, cols));
    }
    declared_rows(data_cols, result, sources, first_row)
}

/// The rows of calculated table `t` of `m` evaluated now, as a save stores them: its declared data
/// columns, by name.
pub(crate) fn evaluated_rows(
    m: &SemanticModel,
    t: &Table,
    result: crate::preview::EvalTable,
) -> Result<(usize, RawCols), String> {
    let data_cols: Vec<Column> = t
        .columns
        .iter()
        .filter(|c| c.expression.is_none() && !c.is_row_number())
        .cloned()
        .collect();
    let (rows, cols) = declared_rows(data_cols, result.columns, &result.sources, 0)?;
    let cols = cols
        .into_iter()
        .map(|(n, v)| (n, crate::datasrc::stored_values(m, false, &v)))
        .collect();
    Ok((rows, cols))
}

/// The computed columns `result` as the declared `data_cols` take them.
fn declared_rows(
    mut data_cols: Vec<Column>,
    result: Vec<(String, Option<DataType>, Vec<CellValue>)>,
    sources: &[Option<String>],
    first_row: usize,
) -> Result<(usize, RawCols), String> {
    // A declared column whose `sourceColumn` is a result column's lineage (`Table[Column]`)
    // reads that column, whatever its name (`Table_Column` for an unnamed `SELECTCOLUMNS`).
    for c in &mut data_cols {
        let found = c.source_column.as_deref().and_then(|src| {
            sources
                .iter()
                .position(|s| s.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(src)))
        });
        if let Some((cname, _, _)) = found.and_then(|i| result.get(i)) {
            c.source_column = Some(format!("[{cname}]"));
        }
    }
    let table_data = TableData::new(
        result
            .into_iter()
            .map(|(cname, dt, values)| {
                let data_type = dt.unwrap_or_else(|| infer_type(&values));
                bicraft_data::ColumnData {
                    name: cname,
                    data_type,
                    values: values.into_iter().map(|v| normalize(v, data_type)).collect(),
                }
            })
            .collect(),
    )
    .map_err(|e| e.to_string())?;
    let conformed = bicraft_data::conform(table_data, &data_cols).map_err(|e| match e {
        bicraft_data::Error::Value { row, column, message } => bicraft_data::Error::Value {
            row: row.saturating_add(first_row),
            column,
            message,
        }
        .to_string(),
        e => e.to_string(),
    })?;
    let rows = conformed.row_count();
    let cols = conformed
        .into_columns()
        .into_iter()
        .map(|c| (c.name, c.values))
        .collect();
    Ok((rows, cols))
}

/// The type of evaluated values without lineage: integers, numbers, text, …; blank-only → whole
/// number (as the engine types `ADDCOLUMNS(T, "X", BLANK())`, Desktop 2.158).
fn infer_type(values: &[CellValue]) -> DataType {
    let mut t: Option<DataType> = None;
    for v in values {
        let this = match v {
            CellValue::Null => continue,
            CellValue::Int(_) => DataType::Int64,
            CellValue::Real(x) if x.fract() == 0.0 && x.abs() < 9.0e15 => DataType::Int64,
            CellValue::Real(_) => DataType::Double,
            CellValue::Decimal(_) => DataType::Decimal,
            CellValue::DateTime(_) => DataType::DateTime,
            CellValue::Bool(_) => DataType::Boolean,
            CellValue::Text(_) => DataType::String,
        };
        t = Some(match (t, this) {
            (None, x) => x,
            (Some(a), b) if a == b => a,
            (Some(DataType::Int64 | DataType::Double), DataType::Int64 | DataType::Double) => {
                DataType::Double
            }
            _ => DataType::Variant,
        });
    }
    t.unwrap_or(DataType::Int64)
}

/// A value in the representation of `t` when it converts exactly; unchanged otherwise.
fn normalize(v: CellValue, t: DataType) -> CellValue {
    match (t, v) {
        (DataType::Int64, CellValue::Real(x)) if x.fract() == 0.0 && x.abs() < 9.0e15 => {
            CellValue::Int(x as i64)
        }
        (DataType::Double, CellValue::Int(n)) => CellValue::Real(n as f64),
        (DataType::Double, CellValue::Decimal(n)) => CellValue::Real(n as f64 / 10_000.0),
        (DataType::Decimal, CellValue::Int(n)) => n
            .checked_mul(10_000)
            .map_or(CellValue::Int(n), CellValue::Decimal),
        (DataType::Decimal, CellValue::Real(x)) if (x * 10_000.0).abs() < 9.0e18 => {
            CellValue::Decimal((x * 10_000.0).round() as i64)
        }
        (DataType::DateTime, CellValue::Real(x)) => CellValue::DateTime(x),
        (DataType::Boolean, CellValue::Int(n @ (0 | 1))) => CellValue::Bool(n == 1),
        (_, v) => v,
    }
}

/// Whether a column of type `t` holds `values` as their digits: whole numbers, each of them, in a column of texts
/// (docs/formats/groups.md). Numbers beside texts stay what they are, and do not fit.
fn held_as_digits(values: &[CellValue], t: DataType) -> bool {
    let whole = |v: &CellValue| {
        matches!(v, CellValue::Null | CellValue::Int(_))
            || matches!(normalize(v.clone(), DataType::Int64), CellValue::Int(_))
    };
    t == DataType::String && values.iter().all(whole)
}

fn digits(v: CellValue) -> CellValue {
    match normalize(v, DataType::Int64) {
        CellValue::Int(n) => CellValue::Text(n.to_string()),
        v => v,
    }
}

/// Whether a column of type `t` can be stored with values.
fn is_storable(t: DataType) -> bool {
    !matches!(t, DataType::Variant | DataType::Binary | DataType::Unknown)
}

/// Evaluated values converted to the column type (`Unknown`: inferred). Values that do not
/// convert exactly are an error.
pub(crate) fn coerce(values: Vec<CellValue>, t: DataType) -> Result<(Vec<CellValue>, DataType), String> {
    let values = match held_as_digits(&values, t) {
        true => values.into_iter().map(digits).collect(),
        false => values,
    };
    coerce_as_they_are(values, t)
}

fn coerce_as_they_are(values: Vec<CellValue>, t: DataType) -> Result<(Vec<CellValue>, DataType), String> {
    let t = if t == DataType::Unknown {
        infer_type(&values)
    } else {
        t
    };
    if !is_storable(t) {
        return Err(format!(
            "values of mixed or unsupported types ({}) cannot be stored",
            t.as_tmsl().unwrap_or("unknown")
        ));
    }
    let mut out = Vec::with_capacity(values.len());
    for (i, v) in values.into_iter().enumerate() {
        let v = normalize(v, t);
        let ok = matches!(
            (t, &v),
            (_, CellValue::Null)
                | (DataType::Int64, CellValue::Int(_))
                | (DataType::Double, CellValue::Real(_))
                | (DataType::Decimal, CellValue::Decimal(_))
                | (DataType::DateTime, CellValue::DateTime(_))
                | (DataType::Boolean, CellValue::Bool(_))
                | (DataType::String, CellValue::Text(_))
        );
        if !ok {
            return Err(format!(
                "row {}: {}",
                i.saturating_add(1),
                bicraft_data::misfit(&v, t)
            ));
        }
        out.push(v);
    }
    Ok((out, t))
}

/// [`coerce`] of a coded column: its distinct values are in the order the rows first have them, so
/// the first one that does not fit is the first row's.
fn coerce_coded(values: CodedColumn, t: DataType) -> Result<CodedColumn, String> {
    if is_of(&values, t) {
        return Ok(values);
    }
    coerce_typed(&values, t).map(|(values, _)| values)
}

/// Whether [`coerce_typed`] would give `values` as they are, told without making a list of them: that of a column of
/// numbers nearly all different, copied three times, takes a gigabyte for ten million rows.
fn is_of(values: &CodedColumn, t: DataType) -> bool {
    use bicraft_vertipaq::CellRef;
    // (all are whole: it may be a column of whole numbers)
    let mut fraction = false;
    let own = values.values().all(|v| match (t, v) {
        (_, CellRef::Null)
        | (DataType::Int64, CellRef::Int(_))
        | (DataType::Double, CellRef::Real(_))
        | (DataType::Decimal, CellRef::Decimal(_))
        | (DataType::DateTime, CellRef::DateTime(_))
        | (DataType::Boolean, CellRef::Bool(_)) => true,
        (DataType::Unknown, CellRef::Real(x)) => {
            fraction |= x.fract() != 0.0;
            true
        }
        _ => false,
    });
    own && (t != DataType::Unknown || fraction)
}

/// [`coerce_coded`], with the type of the values.
pub(crate) fn coerce_typed(values: &CodedColumn, t: DataType) -> Result<(CodedColumn, DataType), String> {
    let t = match t {
        DataType::Unknown => infer_type(values.distinct()),
        t => t,
    };
    // (converted beside themselves, then numbered again)
    bicraft_mem::fits_in_fact(values.heap_bytes().saturating_mul(2))
        .map_err(|e| format!("its values do not fit in memory: {e}"))?;
    let mut failed = None;
    let out = values.map_distinct(|d| {
        let as_digits = held_as_digits(d, t);
        let own = |v: &CellValue| match as_digits {
            true => digits(v.clone()),
            false => v.clone(),
        };
        d.iter()
            .enumerate()
            .map(|(code, v)| match coerce_as_they_are(vec![own(v)], t) {
                Ok((one, _)) => one.into_iter().next().unwrap_or(CellValue::Null),
                Err(e) => {
                    let row = u32::try_from(code).ok().and_then(|c| values.first_row(c));
                    failed.get_or_insert((row, e));
                    CellValue::Null
                }
            })
            .collect()
    });
    match failed {
        // (`coerce` was given one row)
        Some((Some(row), e)) => Err(e.replacen("row 1:", &format!("row {}:", row.saturating_add(1)), 1)),
        Some((None, e)) => Err(e),
        None => Ok((out.map_err(|e| e.to_string())?, t)),
    }
}

// ---------------------------------------------------------------------------------------------
// table.import / table.set_data
// ---------------------------------------------------------------------------------------------

fn parse_type(name: &str) -> Result<DataType, String> {
    let t = match name.to_ascii_lowercase().as_str() {
        "text" | "string" => DataType::String,
        "int" | "integer" | "whole" => DataType::Int64,
        "number" => DataType::Double,
        "currency" => DataType::Decimal,
        "date" | "datetime" => DataType::DateTime,
        "bool" | "logical" => DataType::Boolean,
        other => DataType::from_tmsl(other),
    };
    if matches!(t, DataType::Unknown | DataType::Binary | DataType::Variant) {
        return Err(format!(
            "unknown column type `{name}` (expected string, int64, double, decimal, dateTime or boolean)"
        ));
    }
    Ok(t)
}

/// The data of a `table.import` / `table.set_data` call.
struct Imported {
    data: TableData,
    rows: usize,
    partition: Partition,
    remarks: Vec<String>,
    /// Per column of a calculated table, the model column it comes from (`Table[Column]`).
    sources: Vec<Option<String>>,
}

impl Imported {
    fn query(data: TableData, rows: usize, partition: Partition, remarks: Vec<String>) -> Self {
        Self {
            data,
            rows,
            partition,
            remarks,
            sources: Vec::new(),
        }
    }
}

/// The data a `table.import` / `table.set_data` call describes, and the partition that holds it.
/// An `m` query runs in bicraft's Power Query evaluator with the model's culture and shared
/// queries, reading files only under `ld.root`, with `ld`'s connectors and privacy levels.
fn import_source(
    p: &Value,
    table: &str,
    model: &SemanticModel,
    ld: Load<'_>,
    (s, stored): (&Session, Option<&[u8]>),
    csv_file: Option<&Path>,
    reading: &mut Option<Reading>,
) -> Result<Imported, String> {
    let Load {
        root,
        connectors,
        privacy,
        ..
    } = ld;
    let given: Vec<&str> = ["csv", "m", "dax"]
        .into_iter()
        .filter(|k| p.get(*k).is_some_and(|v| !v.is_null()))
        .collect();
    let [kind] = given.as_slice() else {
        return Err("pass exactly one of `csv` (a file path or CSV text), `m` (a Power Query expression) or `dax` (a DAX table expression)".into());
    };
    let limits = load_limits();
    let partition = |source_type: &str, expression: String| Partition {
        name: table.to_string(),
        mode: Some("import".into()),
        source_type: source_type.into(),
        expression: Some(expression),
        ..Default::default()
    };
    match *kind {
        "csv" => {
            let text = str_param(p, "csv")?;
            let bytes = if let Some(file) = csv_file {
                let len = std::fs::metadata(file)
                    .map(|m| m.len())
                    .map_err(|e| format!("{text}: {e}"))?;
                if len > MAX_CSV_BYTES {
                    return Err(format!(
                        "{text}: {len} bytes, over the {MAX_CSV_BYTES}-byte limit of a CSV stored as a #table literal; load it with `m` (Csv.Document(File.Contents(...)) under `data_root`), which streams it"
                    ));
                }
                std::fs::read(file).map_err(|e| format!("{text}: {e}"))?
            } else {
                text.as_bytes().to_vec()
            };
            let mut opts = CsvOptions::with_culture(Culture::from_name(opt_str(p, "culture")?.unwrap_or("")));
            opts.limits = limits;
            opts.code_page = crate::get_data::code_page(p)?;
            if let Some(d) = opt_str(p, "delimiter")? {
                let mut chars = d.chars();
                match (chars.next(), chars.next()) {
                    (Some(c), None) => opts.delimiter = Some(c),
                    _ => return Err("`delimiter` must be one character".into()),
                }
            }
            match p.get("types") {
                None | Some(Value::Null) => {}
                Some(Value::Object(o)) => {
                    for (k, v) in o {
                        let t = v.as_str().ok_or_else(|| format!("types.{k} must be a string"))?;
                        opts.column_types.push((k.clone(), parse_type(t)?));
                    }
                }
                Some(_) => return Err("`types` must be an object {column: type}".into()),
            }
            let told = opt_str(p, "culture")?.is_some_and(|c| !c.trim().is_empty());
            let reader = crate::datasrc::query_culture(model).unwrap_or_default();
            let reader = match told {
                true => opt_str(p, "culture")?.unwrap_or(""),
                false => reader.as_str(),
            };
            let found = read_csv_of(&bytes, &opts, reader, told).map_err(|e| format!("csv: {e}"))?;
            let data = found.data;
            let m = m_literal(&data)?;
            // The literal must load back as the same data.
            let back =
                bicraft_data::m::load_m(&m, &limits).map_err(|e| format!("internal check failed: {e}"))?;
            if back != data {
                return Err(
                    "internal check failed: the generated #table literal does not load back as the CSV"
                        .into(),
                );
            }
            // The literal's column types (`date` for date-only columns) come with it.
            let rows = back.row_count();
            let mut remarks: Vec<String> = found.doubts.iter().map(bicraft_data::Doubt::message).collect();
            remarks.extend(found.code_page.map(|page| {
                format!(
                    "the text is not Unicode: it is read as code page {page}; give `encoding` when its accents \
                     or letters are not right"
                )
            }));
            Ok(Imported::query(back, rows, partition("m", m), remarks))
        }
        "m" => {
            let m = str_param(p, "m")?.to_string();
            let mut opts = crate::datasrc::source_options(Some(model), &privacy, table, &m, root, limits);
            let mut remarks = Vec::new();
            let loaded = if connectors.is_empty() {
                // The rows are counted, and kept for the first question when they may be (the save loads
                // them again): a CSV file on the fast path is read region by region.
                let trace = reading.as_ref().map(|r| r.trace.clone()).unwrap_or_default();
                opts.trace = Some(trace.clone());
                opts.later = true;
                let mut sink = |chunk: Chunk| -> Result<(), bicraft_data::Error> {
                    if let Some(reading) = reading.as_mut() {
                        reading.take(chunk);
                    }
                    Ok(())
                };
                let read = bicraft_data::m::load_m_chunks(&m, &opts, &mut sink);
                remarks.extend(crate::refresh_cache::remarks(table, &trace));
                read.and_then(|r| match r {
                    bicraft_data::m::Chunked::Streamed { columns, rows } => Ok((columns, rows)),
                    bicraft_data::m::Chunked::Whole(data) => {
                        // (evaluated whole: what came before is void)
                        let rows = data.row_count();
                        let columns = data.without_rows()?;
                        if let Some(reading) = reading.as_mut() {
                            reading.again();
                            reading.take(data);
                        }
                        Ok((columns, rows))
                    }
                })
            } else {
                // an allowed connector: the columns only (a row limit of 0, which the connector
                // folds into its query); the rows come with model.refresh
                opts.connectors = connectors;
                let head =
                    format!("let\n    __bicraft_query =\n{m}\nin\n    Table.FirstN(__bicraft_query, 0)");
                bicraft_data::m::load_m_with(&head, &opts).map(|data| {
                    let rows = data.row_count();
                    (data, rows)
                })
            }
            .map_err(|e| format!("m: {}", crate::datasrc::describe(&e, root)))?;
            Ok(Imported::query(loaded.0, loaded.1, partition("m", m), remarks))
        }
        _ => {
            let dax = str_param(p, "dax")?.to_string();
            let (data, sources) = match bicraft_data::dax::load_dax(&dax, &limits) {
                Ok(data) => (data, Vec::new()),
                // Beyond literal tables: the DAX evaluator over the model and its data.
                Err(bicraft_data::Error::UnsupportedSource(_)) => {
                    eval_dax_table(s, stored, model, &dax, root).map_err(|e| format!("dax: {e}"))?
                }
                Err(e) => return Err(format!("dax: {e}")),
            };
            let rows = data.row_count();
            Ok(Imported {
                sources,
                ..Imported::query(data, rows, partition("calculated", dax), Vec::new())
            })
        }
    }
}

/// A calculated table expression evaluated by the DAX evaluator in an empty filter context,
/// over `stored` (the open file's data), the rows a project keeps and the tables bicraft can load (M queries, literal
/// tables); column types come from lineage, else from the values. Beside each column, the model column it
/// comes from (`Table[Column]`), when it has one.
fn eval_dax_table(
    s: &Session,
    stored: Option<&[u8]>,
    model: &SemanticModel,
    dax: &str,
    root: Option<&Path>,
) -> Result<(TableData, Vec<Option<String>>), String> {
    let mut ev = StructEval::new(stored, model.clone(), MAX_ROWS);
    ev.set_data_root(root.map(Path::to_path_buf));
    let _held = crate::newest_rows::provide(s, model, &mut ev)?;
    let result = ev.table(dax)?;
    let mut columns = Vec::with_capacity(result.columns.len());
    for (name, data_type, values) in result.columns {
        let (values, data_type) = coerce(values, data_type.unwrap_or(DataType::Unknown))
            .map_err(|e| format!("column `{name}`: {e}"))?;
        columns.push(bicraft_data::ColumnData {
            name,
            data_type,
            values: crate::datasrc::stored_values(model, false, &values),
        });
    }
    let data = TableData::new(columns).map_err(|e| e.to_string())?;
    Ok((data, result.sources))
}

/// Declares the columns of the calculated table `name` from its expression evaluated now, as a
/// save does (each column's lineage, `Table[Column]`, as its source), so `table.add` gives the
/// table its columns at once. Returns the number of rows; the model is unchanged on an error.
pub(crate) fn declare_calculated(s: &mut Session, name: &str) -> Result<usize, String> {
    let model = model(s)?;
    let expression = model_table(model, name)
        .and_then(|t| t.partitions.first())
        .filter(|p| p.source_type == "calculated")
        .and_then(|p| p.expression.clone())
        .ok_or_else(|| format!("`{name}` is not a calculated table"))?;
    let mut m = model.clone();
    let result = {
        let stored = crate::preview::stored_backup(s);
        let mut ev = StructEval::new(stored.as_deref(), m.clone(), MAX_ROWS);
        ev.set_data_root(s.data_root.clone());
        let _held = crate::newest_rows::provide(s, &m, &mut ev)?;
        ev.table(&expression)?
    };
    let (rows, _) = calculated_table(&mut m, name, result.columns, &result.sources)?;
    s.model = Some(m);
    Ok(rows)
}

/// `table.import`: a new import table with data, or (with `replace`) new data for an existing one.
pub(crate) fn table_import(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "name",
            "csv",
            "m",
            "dax",
            "culture",
            "encoding",
            "delimiter",
            "types",
            "replace",
            "hidden",
            "description",
            "data_root",
            "allow_connectors",
            "load",
            "external_links",
        ],
    )?;
    let replace = opt_bool(p, "replace")?.unwrap_or(false);
    if !opt_bool(p, "load")?.unwrap_or(false) {
        return import(s, p, replace, false);
    }
    if s.server.is_some() {
        return Err("`load`: a server's workspace holds no rows in memory; model.refresh loads them".into());
    }
    // (a command that fails leaves the model as it was: `history.rs`)
    let mut out = import(s, p, replace, false)?;
    crate::fetched::load(s, p, &mut out)?;
    Ok(out)
}

/// `table.set_data`: new data for an existing table.
pub(crate) fn table_set_data(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "name",
            "csv",
            "m",
            "dax",
            "culture",
            "encoding",
            "delimiter",
            "types",
            "data_root",
        ],
    )?;
    import(s, p, true, true)
}

pub(crate) fn import(s: &mut Session, p: &Value, replace: bool, must_exist: bool) -> Result<Value, String> {
    let name = str_param(p, "name")?.to_string();
    check_name("table", &name)?;
    let given_root = crate::datasrc::data_root_param(p)?;
    let root = crate::datasrc::effective_root(&given_root, s.data_root.as_deref());
    let allow_list = crate::refresh::string_list(p, "allow_connectors")?.unwrap_or_default();
    let (connectors, _) = crate::refresh::connectors(s, &allow_list, opt_bool(p, "external_links")?)?;
    let pool = s.preview.memory_pool();
    let mut reading = Some(match s.server {
        None => Reading::new(&s.read_rows, pool),
        Some(_) => Reading::only_to_tell(&s.read_rows, pool),
    });
    let Imported {
        data,
        rows: row_count,
        partition,
        remarks: mut warnings,
        sources,
    } = {
        // The open file's data, for a DAX expression over the model.
        let backup = if p.get("dax").is_some_and(|v| !v.is_null()) {
            crate::preview::stored_backup(s)
        } else {
            None
        };
        // a `csv` naming a file: resolved under the workspace root in server mode
        let csv_file = match p.get("csv").and_then(Value::as_str) {
            Some(text) => crate::sandbox::csv_file(s, text)?,
            None => None,
        };
        import_source(
            p,
            &name,
            model(s)?,
            Load {
                root: root.as_deref(),
                connectors,
                privacy: s.privacy.clone(),
                ..Load::default()
            },
            (s, backup.as_deref()),
            csv_file.as_deref(),
            &mut reading,
        )?
    };
    if data.columns().is_empty() && data.left_out().is_empty() {
        return Err(
            "the source gives a table without columns (an empty sheet or file): there is nothing to load"
                .into(),
        );
    }
    let calculated = partition.source_type == "calculated";
    // as the engine writes it: a calculated table's column that comes from another one names it
    let source = |i: usize, name: &str| {
        let from = sources.get(i).cloned().flatten();
        from.unwrap_or_else(|| format!("[{name}]"))
    };
    let mut m = model(s)?.clone();
    let existing = m.tables.iter().position(|t| t.name.same_name(&name));
    let left_out = data.left_out().to_vec();
    if !left_out.is_empty() {
        warnings.push(format!(
            "columns left out of the load, unread: {} (binary columns, which a Power BI model does \
             not hold: convert them in the query to load their values; OData navigation, complex \
             and collection properties: expand them). This is BIcraft's choice: what Power BI \
             Desktop does with them was not observed",
            data.left_out().join(", ")
        ));
    }
    let replaced = match existing {
        Some(_) if !replace => {
            return Err(format!(
                "a table named `{name}` already exists; pass \"replace\": true (or use table.set_data) to give it new data"
            ));
        }
        None if must_exist => return Err(crate::not_found::table(&m, &name)),
        Some(i) => {
            let t = m.tables.get_mut(i).ok_or("internal error")?;
            let mut columns = Vec::new();
            for (ci, c) in data.columns().iter().enumerate() {
                let old = t.columns.iter().find(|x| {
                    x.expression.is_none() && !x.is_row_number() && x.name.eq_ignore_ascii_case(&c.name)
                });
                let mut col = match old {
                    Some(o) => o.clone(),
                    None => new_column(&c.name, c.data_type, calculated, data.date_kind(ci)),
                };
                if col.data_type != c.data_type {
                    col.data_type = c.data_type;
                    col.summarize_by = Some(default_summarize(c.data_type).to_string());
                }
                col.name.clone_from(&c.name);
                if calculated {
                    col.source_column = Some(source(ci, &c.name));
                    col.extra.insert("type".into(), json!("calculatedTableColumn"));
                } else {
                    col.source_column = Some(c.name.clone());
                    col.extra.remove("type");
                    col.extra.remove("isNameInferred");
                    col.extra.remove("isDataTypeInferred");
                }
                columns.push(col);
            }
            let dropped: Vec<String> = t
                .columns
                .iter()
                .filter(|x| x.expression.is_none() && !x.is_row_number())
                .filter(|x| !columns.iter().any(|c| c.name.same_name(&x.name)))
                .map(|x| x.name.clone())
                .collect();
            if let Some(r) = m.relationships.iter().find(|r| {
                (r.from_table.eq_ignore_ascii_case(&name)
                    && dropped.iter().any(|d| d.eq_ignore_ascii_case(&r.from_column)))
                    || (r.to_table.eq_ignore_ascii_case(&name)
                        && dropped.iter().any(|d| d.eq_ignore_ascii_case(&r.to_column)))
            }) {
                return Err(format!(
                    "the new data has no column used by relationship `{}`; remove the relationship first",
                    r.name
                ));
            }
            if !dropped.is_empty() {
                warnings.push(format!(
                    "columns without new data were removed: {}",
                    dropped.join(", ")
                ));
            }
            let t = m.tables.get_mut(i).ok_or("internal error")?;
            let keep: Vec<Column> = t.columns.drain(..).filter(|c| c.expression.is_some()).collect();
            t.columns = columns;
            t.columns.extend(keep);
            t.partitions = vec![partition];
            true
        }
        None => {
            let mut t = Table {
                name: name.clone(),
                lineage_tag: Some(new_guid()),
                is_hidden: opt_bool(p, "hidden")?.unwrap_or(false),
                description: opt_str(p, "description")?.map(str::to_string),
                partitions: vec![partition],
                ..Default::default()
            };
            for (ci, c) in data.columns().iter().enumerate() {
                let mut col = new_column(&c.name, c.data_type, calculated, data.date_kind(ci));
                if calculated {
                    col.source_column = Some(source(ci, &c.name));
                }
                t.columns.push(col);
            }
            crate::desktop_defaults::new_table(&mut t);
            m.tables.push(t);
            false
        }
    };
    let columns: Vec<Value> = data
        .columns()
        .iter()
        .map(|c| json!({"name": c.name, "data_type": c.data_type.as_tmsl()}))
        .collect();
    // with auto date/time on, the new date columns get their hidden date tables (G106)
    warnings.extend(crate::auto_date::follow(model(s)?, &mut m, s.report.as_ref()));
    crate::twin_names::check(model(s)?, &m)?;
    s.model = Some(m);
    s.model_error = None;
    s.dirty = true;
    if given_root.is_some() {
        s.data_root.clone_from(&root);
    }
    if let Some(read) = reading.filter(|_| !calculated)
        && let Some(m) = &s.model
        && let Some(t) = model_table(m, &name)
    {
        warnings.extend(s.read_rows.keep(read, (m, t), &s.privacy, s.data_root.as_deref()));
    }
    Ok(json!({
        "table": name,
        "rows": row_count,
        "columns": columns,
        "source_type": if calculated { "calculated" } else { "m" },
        "replaced": replaced,
        "warnings": warnings,
        "left_out": left_out,
        "data_root": root.map(|r| r.display().to_string()),
    }))
}

pub(crate) fn new_column(
    name: &str,
    data_type: DataType,
    calculated: bool,
    date_kind: Option<bicraft_data::DateKind>,
) -> Column {
    let mut extra = Map::new();
    if calculated {
        extra.insert("type".into(), json!("calculatedTableColumn"));
        extra.insert("isNameInferred".into(), json!(true));
        extra.insert("isDataTypeInferred".into(), json!(true));
    }
    let mut c = Column {
        name: name.to_string(),
        data_type,
        source_column: Some(if calculated {
            format!("[{name}]")
        } else {
            name.to_string()
        }),
        lineage_tag: Some(new_guid()),
        summarize_by: Some(default_summarize(data_type).to_string()),
        extra,
        ..Default::default()
    };
    crate::desktop_defaults::new_column(&mut c, false, date_kind);
    c
}

// ---------------------------------------------------------------------------------------------
// M #table literal writer
// ---------------------------------------------------------------------------------------------

fn m_name(name: &str) -> String {
    format!("#\"{}\"", m_text_body(name))
}

fn m_text_body(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    push_text_body(&mut out, s);
    out
}

fn push_text_body(out: &mut String, s: &str) {
    if !s.bytes().any(|b| matches!(b, b'"' | b'#')) && !s.chars().any(char::is_control) {
        return out.push_str(s);
    }
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\"\""),
            '#' => out.push_str("#(#)"),
            '\r' => out.push_str("#(cr)"),
            '\n' => out.push_str("#(lf)"),
            '\t' => out.push_str("#(tab)"),
            c if c.is_control() => out.push_str(&format!("#({:04X})", u32::from(c))),
            c => out.push(c),
        }
    }
}

/// OLE Automation day → (year, month, day).
fn civil(days: i64) -> (i64, i64, i64) {
    bicraft_locale::calendar::civil_from_serial(days)
}

/// Appends `v` as a Power Query literal to `out`.
fn push_m_value(out: &mut String, v: &CellValue, date_only: bool) -> Result<(), String> {
    use std::fmt::Write as _;
    // writing into a text does not fail
    let _ = match v {
        CellValue::Null => out.write_str("null"),
        CellValue::Int(n) => write!(out, "{n}"),
        CellValue::Real(x) if x.is_nan() => out.write_str("#nan"),
        CellValue::Real(x) if x.is_infinite() => {
            out.write_str(if *x > 0.0 { "#infinity" } else { "-#infinity" })
        }
        CellValue::Real(x) => write!(out, "{x:?}"),
        CellValue::Decimal(n) => {
            let a = n.unsigned_abs();
            let (sign, whole, frac) = (if *n < 0 { "-" } else { "" }, a / 10_000, a % 10_000);
            if frac == 0 {
                write!(out, "{sign}{whole}")
            } else {
                write!(
                    out,
                    "{sign}{whole}.{}",
                    format!("{frac:04}").trim_end_matches('0')
                )
            }
        }
        CellValue::Bool(b) => write!(out, "{b}"),
        CellValue::Text(s) => {
            out.push('"');
            push_text_body(out, s);
            out.write_str("\"")
        }
        CellValue::DateTime(x) => {
            if !x.is_finite() || x.abs() > 3.0e6 {
                return Err(format!("date value {x} is out of range"));
            }
            let day = x.floor();
            let (y, mo, d) = civil(day as i64);
            if date_only {
                write!(out, "#date({y}, {mo}, {d})")
            } else {
                let ms = ((x - day) * 86_400_000.0).round() as i64;
                let (h, mi, sec, milli) = (ms / 3_600_000, (ms / 60_000) % 60, (ms / 1000) % 60, ms % 1000);
                if milli == 0 {
                    write!(out, "#datetime({y}, {mo}, {d}, {h}, {mi}, {sec})")
                } else {
                    write!(out, "#datetime({y}, {mo}, {d}, {h}, {mi}, {sec}.{milli:03})")
                }
            }
        }
    };
    Ok(())
}

/// A Power Query `#table` literal holding `data` (what `bicraft_data::m::load_m` reads back).
pub(crate) fn m_literal(data: &TableData) -> Result<String, String> {
    let mut header = Vec::new();
    let mut date_only = Vec::new();
    for c in data.columns() {
        let only = c.values.iter().all(|v| match v {
            CellValue::DateTime(x) => x.fract() == 0.0,
            _ => true,
        });
        let t = match c.data_type {
            DataType::String => "text",
            DataType::Int64 => "Int64.Type",
            DataType::Double => "number",
            DataType::Decimal => "Currency.Type",
            DataType::DateTime if only => "date",
            DataType::DateTime => "datetime",
            DataType::Boolean => "logical",
            other => {
                return Err(format!(
                    "column `{}`: a column of type {} cannot be imported: remove it, or give it another type",
                    c.name,
                    other.as_tmsl().unwrap_or("unknown")
                ));
            }
        };
        header.push(format!("{} = {t}", m_name(&c.name)));
        date_only.push(c.data_type == DataType::DateTime && only);
    }
    let mut out = format!(
        "let\n    Source = #table(type table [{}], {{\n        ",
        header.join(", ")
    );
    for i in 0..data.row_count() {
        out.push_str(if i == 0 { "{" } else { ",\n        {" });
        for (j, c) in data.columns().iter().enumerate() {
            if j > 0 {
                out.push_str(", ");
            }
            let v = c.values.get(i).unwrap_or(&CellValue::Null);
            push_m_value(&mut out, v, date_only.get(j).copied().unwrap_or(false))?;
        }
        out.push('}');
    }
    out.push_str("\n    })\nin\n    Source");
    Ok(out)
}

#[cfg(test)]
#[path = "pbix_struct_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "pbix_struct_leftover_tests.rs"]
mod leftover_tests;
