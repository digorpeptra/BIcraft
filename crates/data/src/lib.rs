//! L2: typed table data.
//!
//! Produces row-aligned, typed column values ([`TableData`]) from sources that
//! bicraft can read without Power BI Desktop, so a PBIX can be compiled with
//! data:
//!
//! - CSV text ([`csv::read_csv`]), with culture-aware type inference;
//! - Power Query (M) expressions, evaluated by a small sandboxed interpreter
//!   ([`m::load_m`], [`m::load_m_with`]): `#table` literals, Desktop's "Enter
//!   data" tables, the common `Table.*`/`List.*`/`Text.*` transforms and, under
//!   an explicit allow-list of folders only, local CSV/JSON/Excel files and
//!   folder listings;
//! - DAX literal tables: `DATATABLE`, table constructors, `ROW`, `CALENDAR`
//!   over literal dates ([`dax::load_dax`]).
//!
//! [`load_partition`] dispatches on a model partition's source type and maps
//! the result onto the table's declared columns ([`conform`]). An external
//! connector (a database, the web, a script) is [`Error::ExternalSource`]: it is
//! never run. Anything else bicraft cannot evaluate here (unsupported functions,
//! DAX beyond literals, which the engine evaluates) is
//! [`Error::UnsupportedSource`]. The rules are documented in
//! `docs/formats/data-sources.md`.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

pub mod arrow;
mod chunk;
pub mod codepage;
pub mod connect;
mod crypt;
pub mod csv;
mod csvscan;
pub mod dax;
mod gunzip;
pub mod html;
mod linedup;
pub mod m;
pub mod pdf;
pub mod pool;
pub mod privacy;
pub mod reach;
pub mod remote_sql;
pub mod replay;
pub mod retry;
pub mod sql_params;
pub mod sql_text;
pub mod stamp;
pub mod store;
mod textforms;
pub mod told;
mod value;
pub mod wire;
mod zone;

pub use bicraft_model::DataType;
pub use bicraft_vertipaq::CellValue;
pub use chunk::{Chunk, ChunkColumn, Indexed, Values, conform_chunk};
pub use textforms::{Doubt, DoubtKind};
pub use value::{Culture, DateOrder, misfit};
pub use zone::{LocalZone, OffsetFn};

use std::collections::{HashMap, HashSet};

use bicraft_model::{Column, Partition};
use value::Coercion;

/// Errors from the loaders. Row numbers are 1-based data rows (the header is not counted).
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The source is not something bicraft can load without an engine.
    #[error("unsupported source: {0}")]
    UnsupportedSource(String),
    /// The query reads an external source (a database, a web service, a script runtime):
    /// bicraft never connects to one, so the query is not evaluated. The query text itself
    /// is not changed.
    #[error("external source, not evaluated: {0}")]
    ExternalSource(String),
    /// Malformed source text (`format` is `csv`, `M` or `DAX`).
    #[error("{format} syntax error at line {line}, column {column}: {message}")]
    Syntax {
        format: &'static str,
        line: usize,
        column: usize,
        message: String,
    },
    /// A value that does not fit its column.
    #[error("row {row}, column `{column}`: {message}")]
    Value {
        row: usize,
        column: String,
        message: String,
    },
    /// A row with the wrong number of values.
    #[error("row {row} has {found} values, expected {expected}")]
    RowLength {
        row: usize,
        expected: usize,
        found: usize,
    },
    /// A model column whose source column is not in the data.
    #[error(
        "column `{column}` (source `{source_column}`) not found in the source data: it was renamed or removed \
         there, so correct the query or its source column, or remove it from the table"
    )]
    MissingColumn { column: String, source_column: String },
    /// A [`TableData`] invariant is violated.
    #[error("invalid table: {0}")]
    InvalidTable(String),
    /// A size cap from [`Limits`] was hit.
    #[error("limit exceeded: {0}")]
    LimitExceeded(String),
    /// A connector the caller allowed failed in a way `try` cannot catch: missing or rejected
    /// credentials, the network, the service ([`connect::ConnectErrorKind`]). The message never
    /// carries a credential.
    #[error("the source could not be read: {0}")]
    Connector(String),
    /// The M expression raised an error (`reason` is the M error reason, e.g.
    /// `Expression.Error` or `DataFormat.Error`).
    #[error("M evaluation error: {reason}: {message}")]
    Evaluation { reason: String, message: String },
}

/// How the error of a query over a file or a folder that is not there begins; its path follows.
pub const NO_SUCH_FILE: &str = "Could not find '";

/// Caps applied to hostile input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Maximum source size in bytes (CSV text, M or DAX expression).
    pub max_bytes: usize,
    /// Maximum data rows.
    pub max_rows: usize,
    /// Maximum columns.
    pub max_columns: usize,
    /// Maximum size of one text cell, in bytes.
    pub max_cell_bytes: usize,
    /// Maximum nesting depth of M/DAX expressions (parsing).
    pub max_depth: usize,
    /// Maximum nesting of M evaluation (function calls, step references, recursion).
    pub max_eval_depth: usize,
    /// Maximum units of M evaluation work (expression steps, rows and items touched).
    pub max_steps: u64,
    /// Maximum wall-clock time of one M evaluation, in milliseconds (0 = no limit).
    pub max_millis: u64,
    /// Maximum size of a CSV file the fast CSV path streams (`Csv.Document(File.Contents(…))`
    /// in the shapes of `docs/formats/data-sources.md`, *Fast CSV loading*). Other file reads
    /// keep [`Limits::max_bytes`].
    pub max_file_bytes: u64,
    /// Memory budget of one CSV load by the fast paths, in bytes: the table's cells and texts
    /// and the read buffers, estimated before loading and counted while loading. A load over
    /// it is refused ([`Error::LimitExceeded`]). The bytes are also reserved against the
    /// process-wide memory limit (`BICRAFT_MEMORY_LIMIT`, `bicraft-mem`) while loading.
    pub max_load_bytes: usize,
    /// Bytes a step of a query that needs every row of its table (a sort, a pivot, a merge) holds in memory; past
    /// them the rows wait in a temporary file (docs/formats/data-sources.md, *Rows set aside on the disk*).
    pub held_bytes: usize,
}

/// [`Limits::held_bytes`]: a sixteenth of the process' memory limit, and a sixth of what it has over 3 GiB: a step
/// makes up to four times what it holds, beside the rows given to the load, and the disk is slower.
fn held_bytes(memory: Option<usize>) -> usize {
    const SMALL: usize = 3 << 30;
    memory.map_or(2 << 30, |m| {
        let share = (m / 16).max(m.saturating_sub(SMALL) / 6);
        share.clamp(16 << 20, SMALL)
    })
}

/// [`Limits::max_bytes`] with memory to spare.
const WHOLE_FILE: usize = 256 << 20;

/// The largest file read whole: 256 MiB, and a twelfth of the process' memory limit, since the steps
/// that follow hold a table of up to a dozen times its text.
fn whole_file_bytes(memory: Option<usize>) -> usize {
    WHOLE_FILE.min(memory.map_or(usize::MAX, |m| m / 12))
}

/// Where a cap of `max` bytes on a file read whole comes from, for its message, when the memory limit
/// lowered it.
pub(crate) fn why_whole(max: usize) -> &'static str {
    if max < WHOLE_FILE && max == whole_file_bytes(bicraft_mem::limit()) {
        " (a twelfth of the memory limit, BICRAFT_MEMORY_LIMIT: its steps hold it whole)"
    } else {
        ""
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_bytes: whole_file_bytes(bicraft_mem::limit()),
            max_rows: 10_000_000,
            max_columns: 4096,
            max_cell_bytes: 1 << 20,
            max_depth: 64,
            max_eval_depth: 2000,
            max_steps: 500_000_000,
            max_millis: 120_000,
            max_file_bytes: 64 << 30,
            max_load_bytes: usize::try_from(16u64 << 30).unwrap_or(usize::MAX),
            held_bytes: held_bytes(bicraft_mem::limit()),
        }
    }
}

impl Limits {
    pub(crate) fn check_bytes(&self, n: usize, what: &str) -> Result<(), Error> {
        if n > self.max_bytes {
            return Err(Error::LimitExceeded(format!(
                "{what} is {n} bytes (max {})",
                self.max_bytes
            )));
        }
        Ok(())
    }

    pub(crate) fn check_rows(&self, n: usize) -> Result<(), Error> {
        if n > self.max_rows {
            return Err(Error::LimitExceeded(format!("more than {} rows", self.max_rows)));
        }
        Ok(())
    }

    pub(crate) fn check_columns(&self, n: usize) -> Result<(), Error> {
        if n > self.max_columns {
            return Err(Error::LimitExceeded(format!(
                "{n} columns (max {})",
                self.max_columns
            )));
        }
        Ok(())
    }
}

/// Who is told how many rows a query has read of its sources ([`SourceOptions::rows_read`]): of all its files and
/// tables together, so more than it gives when its steps keep some. Told from the threads that evaluate, at most every
/// [`RowsRead::EVERY`].
#[derive(Clone)]
pub struct RowsRead(std::sync::Arc<Telling>);

struct Telling {
    rows: std::sync::atomic::AtomicU64,
    last: std::sync::Mutex<std::time::Instant>,
    told: Box<dyn Fn(u64) + Send + Sync>,
}

impl RowsRead {
    pub const EVERY: std::time::Duration = std::time::Duration::from_millis(if cfg!(test) { 0 } else { 250 });

    pub fn new(told: impl Fn(u64) + Send + Sync + 'static) -> Self {
        Self(std::sync::Arc::new(Telling {
            rows: std::sync::atomic::AtomicU64::new(0),
            last: std::sync::Mutex::new(std::time::Instant::now()),
            told: Box::new(told),
        }))
    }

    /// `rows` more were read.
    pub fn add(&self, rows: usize) {
        let rows = rows as u64;
        let before = self.0.rows.fetch_add(rows, std::sync::atomic::Ordering::Relaxed);
        // (a thread that finds another telling goes on)
        let Ok(mut last) = self.0.last.try_lock() else {
            return;
        };
        if last.elapsed() >= Self::EVERY {
            *last = std::time::Instant::now();
            (self.0.told)(before.saturating_add(rows));
        }
    }

    /// The rows read are void: the query starts again.
    pub fn restart(&self) {
        self.0.rows.store(0, std::sync::atomic::Ordering::Relaxed);
    }
}

impl std::fmt::Debug for RowsRead {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RowsRead")
    }
}

/// (Two are the same when they tell the same.)
impl PartialEq for RowsRead {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Options for evaluating M sources ([`load_partition_opts`], [`m::load_m_with`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SourceOptions {
    pub limits: Limits,
    /// The allow-list of directories `File.Contents`, `Folder.Files` and
    /// `Folder.Contents` may read (recursively). Empty (the default) disables
    /// file access: any of them is [`Error::UnsupportedSource`]. Paths are
    /// resolved (`..`, symbolic links) before the check and must lie under one
    /// of the roots; a relative path is joined to the first root. Folder
    /// listings never follow a link out of the roots.
    pub file_roots: Vec<std::path::PathBuf>,
    /// Culture for text ↔ number/date conversions without an explicit culture
    /// (the model's `culture`, e.g. `fr-FR`). `None` is `en-US`.
    pub culture: Option<String>,
    /// Named M expressions the partition may reference: other queries and
    /// parameters (`name`, M text), as in a model's shared expressions.
    pub shared: Vec<(String, String)>,
    /// Fail on cells that hold an M error (`Error::Value`) instead of loading
    /// them as blanks. Desktop loads them as blanks (and reports the count),
    /// whether or not the model sets `returnErrorValuesAsNull`.
    pub strict_errors: bool,
    /// The connectors the evaluation may run ([`connect`]). Empty (the default): every
    /// connector function is [`Error::ExternalSource`] and nothing reaches the network.
    pub connectors: connect::Connectors,
    /// What `DateTimeZone.UtcNow()` and `DateTimeZone.FixedUtcNow()` return, in milliseconds
    /// since 1899-12-30T00:00 UTC (a refresh sets it to its start time). `None` (the default):
    /// clock functions are [`Error::UnsupportedSource`]. Local-time clock functions stay
    /// unsupported (they need the machine's time zone).
    pub clock_utc_ms: Option<i64>,
    /// Local time minus UTC, in minutes, for `DateTime.LocalNow()`, `DateTimeZone.LocalNow()` and
    /// their `Fixed` forms, with `clock_utc_ms`. `None` (the default): they are
    /// [`Error::UnsupportedSource`]. bicraft passes 0: its local clock is UTC, as in the Power BI
    /// service.
    pub clock_local_offset_minutes: Option<i32>,
    /// The time zone `clock_local_offset_minutes` is the present offset of: what converts an
    /// instant that is not now to local time, and gives a local date its offset, summer time
    /// included. `None` (the default): the present offset, at every date.
    pub local_zone: Option<LocalZone>,
    /// The caller stores the result's text as a model does (trailing blanks removed, values
    /// equal up to case one value) and applies its own filters again: a grouping key or a
    /// filter may then fold on a column the source compares exactly up to trailing spaces
    /// ([`connect::RemoteColumn::padded_text`]), though the source treats `"a"` and `"a "` as
    /// one value where M does not. Off (the default) for every query but DirectQuery
    /// evaluation's.
    pub stored_text: bool,
    /// The columns of the result the caller holds as a currency (in ten-thousandths, 64 bits): those that are decimals at
    /// their source, and that no step types, are read as one, so that an amount past 900 billion (2^53
    /// ten-thousandths) keeps the digits a double has no room for. None by default.
    pub currencies: Vec<String>,
    /// The caller filters the rows again, and a source may send it more than its text conditions keep:
    /// `List.Contains({…}, Text.TrimEnd([c], " "), Comparer.OrdinalIgnoreCase)` then folds, every text
    /// beyond ASCII coming with it ([`connect::Pred::AnyCase`]). Off (the default) but for the rows a role keeps
    /// over DirectQuery.
    pub wider_text: bool,
    /// The data privacy firewall ([`privacy`]): off by default (levels ignored).
    pub privacy: privacy::Privacy,
    /// Where the evaluation records the local files and folders it read and whether it read
    /// anything without a stamp ([`stamp`]); `None` (the default): nothing is recorded.
    pub trace: Option<stamp::Trace>,
    /// Where the query's step tables are read from and kept for later evaluations
    /// ([`m::StepReuse`]); `None` (the default): every step is evaluated, nothing is kept.
    pub reuse: Option<m::StepReuse>,
    /// What stops the evaluation where it checks its time budget ([`m::Cancel`]): it then fails
    /// with [`m::CANCELLED`]. `None` (the default): it runs to its end or its time budget.
    pub cancel: Option<m::Cancel>,
    /// Told how many rows were read of the query's sources so far, as they are ([`RowsRead`]); `None` (the default):
    /// nobody is.
    pub rows_read: Option<RowsRead>,
    /// Where the evaluation records the requests it sends to its sources
    /// ([`m::folding::RequestLog`]); `None` (the default): they are not kept.
    pub requests: Option<m::folding::RequestLog>,
    /// Every step evaluated row by row by the evaluator, none by blocks of columns
    /// (docs/formats/data-sources.md, *Steps by blocks*): the same tables, slower. For the tests
    /// and benchmarks that compare the two; no command sets it.
    pub by_rows: bool,
    /// The columns may never be read: a chunked load gives them in as few bytes as their values need
    /// ([`Values::Kept`]) where the thread that read them can. Off (the default) for what reads every column.
    pub later: bool,
    /// The caller shows the values: the table says which moments had an offset, and which were times
    /// of the day in a column of no type ([`TableData::moment`]). Off (the default): a load drops both, as
    /// Desktop does.
    pub moments: bool,
}

/// One typed column.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnData {
    pub name: String,
    pub data_type: DataType,
    /// One value per row; `CellValue::Null` is blank.
    pub values: Vec<CellValue>,
}

/// Typed, row-aligned column data for one table.
///
/// Invariants (checked by [`TableData::new`]): every column has the same
/// number of values, names are non-empty and unique (case-insensitively, as
/// in Power BI), and each value fits its column type (`Int64` → `Int`,
/// `Double` → `Real`, `Decimal` → `Decimal`, `DateTime` → `DateTime`,
/// `Boolean` → `Bool`, `String` → `Text`, `Binary` → blanks only,
/// `Unknown`/`Variant` → anything; `Null` fits everywhere).
#[derive(Debug, Clone, Default)]
pub struct TableData {
    columns: Vec<ColumnData>,
    rows: usize,
    /// The M type each `DateTime` column was declared with, and each `Double` column loaded as
    /// a duration or a percentage (M loads only; empty otherwise).
    /// Not part of equality: it describes the source, not the data.
    date_kinds: Vec<Option<DateKind>>,
    /// The columns of the query that an M load left out, unread: a connector's structured
    /// values (OData navigation, complex and collection properties, G69) and binary columns
    /// (G68). Not part of equality either.
    left_out: Vec<String>,
    /// The error values each column of an M load held, loaded as blanks; empty: none. Not part
    /// of equality either.
    errors: Vec<usize>,
    /// What [`TableData::moment`] says, when asked. Not part of equality either.
    moments: Option<Box<Moments>>,
}

/// What [`TableData::moment`] says, by column then row; an empty column: nothing.
#[derive(Debug, Clone)]
struct Moments(Vec<Vec<Option<Moment>>>);

/// What a moment was in the query, when its number in the table does not say it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    /// A `datetimezone`, this many minutes from UTC.
    Offset(i32),
    /// A `time`.
    Time,
}

/// Adds the error values `more` of each column to those counted.
pub(crate) fn tally(counts: &mut Vec<usize>, more: &[usize]) {
    if counts.len() < more.len() {
        counts.resize(more.len(), 0);
    }
    for (n, m) in counts.iter_mut().zip(more) {
        *n = n.saturating_add(*m);
    }
}

impl PartialEq for TableData {
    fn eq(&self, other: &Self) -> bool {
        self.columns == other.columns && self.rows == other.rows
    }
}

/// The M type a column was declared with (`type date`, `time`, `datetime`, `datetimezone`,
/// `duration`): Power BI Desktop keeps the date/time ones as the column's
/// `UnderlyingDateTimeDataType` annotation and picks the default format string from it; a
/// duration loads as a decimal number of days and keeps its M type here, as a percentage does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateKind {
    Date,
    Time,
    DateTime,
    DateTimeZone,
    Duration,
    /// `Percentage.Type`: a decimal number, shown as a percentage.
    Percentage,
}

impl DateKind {
    /// The name `query.preview` gives this M type.
    pub fn name(self) -> &'static str {
        match self {
            DateKind::Date => "date",
            DateKind::Time => "time",
            DateKind::DateTime => "datetime",
            DateKind::DateTimeZone => "datetimezone",
            DateKind::Duration => "duration",
            DateKind::Percentage => "percentage",
        }
    }
}

impl TableData {
    /// Validates and builds a table.
    pub fn new(columns: Vec<ColumnData>) -> Result<Self, Error> {
        let rows = columns.first().map_or(0, |c| c.values.len());
        let mut seen: HashSet<String> = HashSet::with_capacity(columns.len());
        for c in &columns {
            if c.name.is_empty() {
                return Err(Error::InvalidTable("a column has an empty name".into()));
            }
            if !seen.insert(c.name.to_lowercase()) {
                return Err(Error::InvalidTable(format!("duplicate column name `{}`", c.name)));
            }
            if c.values.len() != rows {
                return Err(Error::InvalidTable(format!(
                    "column `{}` has {} values, expected {rows}",
                    c.name,
                    c.values.len()
                )));
            }
            if let Some((i, v)) = c
                .values
                .iter()
                .enumerate()
                .find(|(_, v)| !value::fits(v, c.data_type))
            {
                return Err(Error::Value {
                    row: i + 1,
                    column: c.name.clone(),
                    message: value::misfit(v, c.data_type),
                });
            }
        }
        Ok(Self {
            columns,
            rows,
            date_kinds: Vec::new(),
            left_out: Vec::new(),
            errors: Vec::new(),
            moments: None,
        })
    }

    /// The M type column `i` was declared with, for `DateTime` columns and durations of an M load.
    pub fn date_kind(&self, i: usize) -> Option<DateKind> {
        self.date_kinds.get(i).copied().flatten()
    }

    /// What the moment at `row` of column `i` was in the query: its offset, when the load was
    /// asked for it ([`SourceOptions::moments`]), or a time of the day.
    pub fn moment(&self, i: usize, row: usize) -> Option<Moment> {
        let said = self.moments.as_ref().and_then(|m| m.0.get(i));
        match said.and_then(|c| c.get(row)) {
            Some(Some(m)) => Some(*m),
            _ => (self.date_kind(i) == Some(DateKind::Time)).then_some(Moment::Time),
        }
    }

    pub(crate) fn set_moments(&mut self, moments: Vec<Vec<Option<Moment>>>) {
        self.moments = Some(Box::new(Moments(moments)));
    }

    pub(crate) fn set_date_kinds(&mut self, kinds: Vec<Option<DateKind>>) {
        self.date_kinds = kinds;
    }

    /// Gives these columns, which have no row, other types.
    pub(crate) fn retype(&mut self, types: &[(usize, DataType)]) {
        for (i, t) in types {
            if let Some(c) = self.columns.get_mut(*i).filter(|c| c.values.is_empty()) {
                c.data_type = *t;
            }
        }
    }

    /// The columns of the query an M load left out without reading them: a connector's
    /// structured values (OData navigation, complex and collection properties) and binary
    /// columns, which a Power BI model does not hold.
    pub fn left_out(&self) -> &[String] {
        &self.left_out
    }

    pub(crate) fn set_errors(&mut self, errors: Vec<usize>) {
        self.errors = if errors.iter().any(|n| *n > 0) {
            errors
        } else {
            Vec::new()
        };
    }

    pub(crate) fn set_left_out(&mut self, names: Vec<String>) {
        self.left_out = names;
    }

    /// The columns, in order.
    pub fn columns(&self) -> &[ColumnData] {
        &self.columns
    }

    /// A column by name (exact match first, then case-insensitive).
    pub fn column(&self, name: &str) -> Option<&ColumnData> {
        self.columns.iter().find(|c| c.name == name).or_else(|| {
            self.columns
                .iter()
                .find(|c| c.name.to_lowercase() == name.to_lowercase())
        })
    }

    /// Number of rows.
    pub fn row_count(&self) -> usize {
        self.rows
    }

    /// Takes the columns out.
    pub fn into_columns(self) -> Vec<ColumnData> {
        self.columns
    }

    /// The values of one row, in column order.
    pub fn row(&self, i: usize) -> Option<Vec<&CellValue>> {
        if i >= self.rows {
            return None;
        }
        self.columns.iter().map(|c| c.values.get(i)).collect()
    }
}

/// The source column name a model column reads: `sourceColumn` (with the
/// `[...]` brackets of calculated-table columns removed), else the column name.
fn source_name(c: &Column) -> &str {
    let s = c.source_column.as_deref().unwrap_or(&c.name).trim();
    match (s.find('['), s.ends_with(']')) {
        (Some(open), true) => s.get(open + 1..s.len() - 1).unwrap_or(s),
        _ => s,
    }
}

/// Where a table's columns find the source columns they read: looked up by name once for all of
/// them, as a table may have thousands of columns and come in many chunks.
struct Sources {
    exact: HashMap<String, usize>,
    /// By lower-case name.
    folded: HashMap<String, usize>,
    /// How many model columns read each lower-case name.
    readers: HashMap<String, usize>,
    /// The source columns given to the one model column that reads them.
    taken: HashSet<usize>,
}

impl Sources {
    fn new<'n>(columns: &[Column], names: impl Iterator<Item = &'n str>) -> Self {
        let mut out = Sources {
            exact: HashMap::new(),
            folded: HashMap::new(),
            readers: HashMap::new(),
            taken: HashSet::new(),
        };
        for (i, name) in names.enumerate() {
            out.exact.entry(name.to_string()).or_insert(i);
            out.folded.entry(name.to_lowercase()).or_insert(i);
        }
        for c in columns.iter().filter(|c| c.expression.is_none()) {
            *out.readers.entry(source_name(c).to_lowercase()).or_insert(0) += 1;
        }
        out
    }

    /// The source column `col` reads (exact match first, then case-insensitive), and whether another
    /// column reads it too (then it is cloned); it is given to no other column otherwise.
    fn of(&mut self, col: &Column) -> Option<(usize, bool)> {
        let wanted = source_name(col);
        // a source column named with its brackets (`Orders[id]`, a DAX query's column) is read as is, as
        // is one whose name starts or ends with a space (`Total `, a file's header)
        let whole = col.source_column.as_deref().unwrap_or(&col.name);
        let folded = wanted.to_lowercase();
        let found = [
            // spaces around a name are the name's
            self.exact.get(whole),
            self.exact.get(whole.trim()),
            self.exact.get(wanted),
            // `[a]]b]`: the reference DAX writes to the column `a]b`
            self.exact.get(&wanted.replace("]]", "]")),
            self.folded.get(&whole.to_lowercase()),
            self.folded.get(&folded),
        ];
        let idx = *found.into_iter().flatten().find(|i| !self.taken.contains(i))?;
        let shared = self.readers.get(&folded).is_some_and(|n| *n > 1);
        if !shared {
            self.taken.insert(idx);
        }
        Some((idx, shared))
    }
}

/// Whether the model declares `col` binary and reads it from a column the load left out: a binary
/// column of a model holds blanks only, so it is filled with them.
fn blank_binary(col: &Column, left_out: &[String]) -> bool {
    let mut left = Sources::new(&[], left_out.iter().map(String::as_str));
    col.data_type == DataType::Binary && left.of(col).is_some()
}

/// Whether `col` takes its values from the table's source: not a calculated column, nor the
/// engine's own `RowNumber` column, which a PBIT, a `model.bim` or a PBIX's metadata declares and
/// no source has.
pub(crate) fn loaded(col: &Column) -> bool {
    col.expression.is_none() && !col.is_row_number()
}

/// Maps loaded data onto a table's declared columns.
///
/// Every model column without a DAX `expression` (data columns and
/// calculated-table columns) is looked up by its source column name — exact
/// match first, then case-insensitive — and its values are converted to the
/// declared data type (`Unknown` keeps the source type). Calculated columns
/// and the engine's `RowNumber` column are skipped (the engine computes them)
/// and unreferenced source columns are dropped. Conversion rules are in `docs/formats/data-sources.md`; a value
/// that cannot be converted is an [`Error::Value`] naming the row and column.
pub fn conform(data: TableData, columns: &[Column]) -> Result<TableData, Error> {
    let mut source = data.columns;
    let mode = Coercion {
        parse_text: true,
        format_text: true,
    };
    let mut sources = Sources::new(columns, source.iter().map(|c| c.name.as_str()));
    let mut out = Vec::new();
    for col in columns.iter().filter(|c| loaded(c)) {
        let Some((idx, shared)) = sources.of(col) else {
            if blank_binary(col, &data.left_out) {
                out.push(ColumnData {
                    name: col.name.clone(),
                    data_type: col.data_type,
                    values: vec![CellValue::Null; data.rows],
                });
                continue;
            }
            return Err(Error::MissingColumn {
                column: col.name.clone(),
                source_column: source_name(col).to_string(),
            });
        };
        let src = match source.get_mut(idx) {
            Some(s) if shared => s.clone(),
            Some(s) => std::mem::replace(
                s,
                ColumnData {
                    name: String::new(),
                    data_type: s.data_type,
                    values: Vec::new(),
                },
            ),
            None => continue,
        };
        let target = if col.data_type == DataType::Unknown {
            src.data_type
        } else {
            col.data_type
        };
        // In place: a large column is never held twice.
        let mut values = src.values;
        for (i, slot) in values.iter_mut().enumerate() {
            if value::fits(slot, target) {
                continue;
            }
            let v = std::mem::replace(slot, CellValue::Null);
            *slot = value::coerce(v, target, mode).map_err(|message| Error::Value {
                row: i + 1,
                column: col.name.clone(),
                message,
            })?;
        }
        out.push(ColumnData {
            name: col.name.clone(),
            data_type: target,
            values,
        });
    }
    // Keep the row count when no data column is declared.
    if out.is_empty() {
        return Ok(TableData::default());
    }
    TableData::new(out)
}

/// Loads a partition's data and maps it onto `columns` (the table's columns).
///
/// `source_type` `m` → [`m::load_m`] (no file access); `calculated` →
/// [`dax::load_dax`]; anything else (or a missing expression) →
/// [`Error::UnsupportedSource`].
pub fn load_partition(partition: &Partition, columns: &[Column]) -> Result<TableData, Error> {
    load_partition_with(partition, columns, &Limits::default())
}

/// [`load_partition`] with explicit [`Limits`].
pub fn load_partition_with(
    partition: &Partition,
    columns: &[Column],
    limits: &Limits,
) -> Result<TableData, Error> {
    load_partition_opts(
        partition,
        columns,
        &SourceOptions {
            limits: *limits,
            ..SourceOptions::default()
        },
    )
}

/// [`load_partition`] with [`SourceOptions`]: limits, the file root for
/// `File.Contents`, the culture and the shared queries/parameters.
pub fn load_partition_opts(
    partition: &Partition,
    columns: &[Column],
    opts: &SourceOptions,
) -> Result<TableData, Error> {
    let limits = &opts.limits;
    let Some(expr) = partition.expression.as_deref() else {
        return Err(Error::UnsupportedSource(format!(
            "partition `{}` has no source expression",
            partition.name
        )));
    };
    let data = match partition.source_type.to_ascii_lowercase().as_str() {
        "m" => m::load_m_with(expr, opts)?,
        "calculated" => dax::load_dax(expr, limits)?,
        other => {
            return Err(Error::UnsupportedSource(format!(
                "partition `{}` has source type `{other}`; only `m` and `calculated` sources load",
                partition.name
            )));
        }
    };
    conform(data, columns)
}

#[cfg(test)]
#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_read_whole_follows_the_memory_limit() {
        assert_eq!(whole_file_bytes(None), WHOLE_FILE);
        assert_eq!(whole_file_bytes(Some(WHOLE_FILE * 100)), WHOLE_FILE);
        assert!(whole_file_bytes(Some(WHOLE_FILE)) < WHOLE_FILE / 10);
        assert_eq!(Limits::default().max_bytes, WHOLE_FILE);
    }

    fn col(name: &str, t: DataType, values: Vec<CellValue>) -> ColumnData {
        ColumnData {
            name: name.into(),
            data_type: t,
            values,
        }
    }

    fn model_col(name: &str, t: DataType, source: Option<&str>, expr: Option<&str>) -> Column {
        Column {
            name: name.into(),
            data_type: t,
            source_column: source.map(Into::into),
            expression: expr.map(Into::into),
            ..Default::default()
        }
    }

    #[test]
    fn table_validation() {
        assert!(TableData::new(vec![col("A", DataType::Int64, vec![CellValue::Int(1)])]).is_ok());
        assert!(matches!(
            TableData::new(vec![col("A", DataType::Int64, vec![CellValue::Real(1.0)])]),
            Err(Error::Value { row: 1, .. })
        ));
        assert!(matches!(
            TableData::new(vec![
                col("A", DataType::Int64, vec![]),
                col("a", DataType::Int64, vec![])
            ]),
            Err(Error::InvalidTable(_))
        ));
        assert!(matches!(
            TableData::new(vec![
                col("A", DataType::Int64, vec![CellValue::Null]),
                col("B", DataType::Int64, vec![])
            ]),
            Err(Error::InvalidTable(_))
        ));
        assert!(TableData::new(vec![col("", DataType::Int64, vec![])]).is_err());
        let t = TableData::new(vec![col(
            "A",
            DataType::Variant,
            vec![CellValue::Bool(true), CellValue::Null],
        )])
        .unwrap();
        assert_eq!(t.row_count(), 2);
        assert_eq!(t.row(0), Some(vec![&CellValue::Bool(true)]));
        assert_eq!(t.row(2), None);
        assert!(t.column("a").is_some());
    }

    #[test]
    fn conform_maps_names_types_and_skips_calculated() {
        let data = TableData::new(vec![
            col("id", DataType::Int64, vec![CellValue::Int(1), CellValue::Int(2)]),
            col(
                "Amount",
                DataType::Int64,
                vec![CellValue::Int(5), CellValue::Null],
            ),
            col("Unused", DataType::String, vec![CellValue::Null, CellValue::Null]),
        ])
        .unwrap();
        // the engine numbers a table's rows in a column no source has
        let mut row_number = model_col("RowNumber-2662979B", DataType::Int64, None, None);
        row_number
            .extra
            .insert("type".into(), serde_json::json!("rowNumber"));
        let cols = [
            model_col("ID", DataType::String, Some("id"), None),
            model_col("Montant", DataType::Decimal, Some("Amount"), None),
            model_col("Double", DataType::Double, None, Some("[Montant] * 2")),
            row_number,
        ];
        let chunk = Chunk::from(data.clone());
        assert_eq!(conform_chunk(chunk, &cols).unwrap().columns().len(), 2);
        let t = conform(data, &cols).unwrap();
        assert_eq!(t.columns().len(), 2);
        assert_eq!(t.columns()[0].name, "ID");
        assert_eq!(
            t.columns()[0].values,
            vec![CellValue::Text("1".into()), CellValue::Text("2".into())]
        );
        assert_eq!(
            t.columns()[1].values,
            vec![CellValue::Decimal(50_000), CellValue::Null]
        );
    }

    #[test]
    fn the_engines_row_number_column_is_not_read_from_the_source() {
        let mut row_number = model_col("RowNumber-2662979B", DataType::Int64, None, None);
        row_number
            .extra
            .insert("type".into(), serde_json::Value::from("rowNumber"));
        let columns = [row_number, model_col("A", DataType::String, None, None)];
        let data = TableData::new(vec![col(
            "A",
            DataType::String,
            vec![CellValue::Text("x".into())],
        )])
        .unwrap();
        let chunk = conform_chunk(data.clone().into(), &columns).unwrap();
        for t in [conform(data, &columns).unwrap(), chunk.into_table().unwrap()] {
            assert_eq!(t.columns().len(), 1);
            assert_eq!(t.columns()[0].name, "A");
        }
    }

    #[test]
    fn conform_errors_name_row_and_column() {
        let data = TableData::new(vec![col(
            "A",
            DataType::String,
            vec![CellValue::Text("1".into()), CellValue::Text("x".into())],
        )])
        .unwrap();
        let err = conform(data.clone(), &[model_col("A", DataType::Int64, None, None)]).unwrap_err();
        assert!(
            matches!(&err, Error::Value { row: 2, column, .. } if column == "A"),
            "{err}"
        );
        let err = conform(data, &[model_col("B", DataType::Int64, None, None)]).unwrap_err();
        assert!(matches!(err, Error::MissingColumn { .. }));
    }

    #[test]
    fn a_source_column_whose_name_ends_with_a_space_is_found() {
        let values = |x| vec![CellValue::Int(x)];
        let data = TableData::new(vec![
            col("Total ", DataType::Int64, values(1)),
            col("Total", DataType::Int64, values(2)),
        ])
        .unwrap();
        let cols = [
            model_col("Total ", DataType::Int64, None, None),
            model_col("Sum", DataType::Int64, Some("Total"), None),
        ];
        let t = conform(data, &cols).unwrap();
        assert_eq!(t.columns()[0].values, values(1));
        assert_eq!(t.columns()[1].values, values(2));
    }

    #[test]
    fn conform_shared_source_and_brackets() {
        let data = TableData::new(vec![col(
            "Date",
            DataType::DateTime,
            vec![CellValue::DateTime(2.0)],
        )])
        .unwrap();
        let cols = [
            model_col("Date", DataType::DateTime, Some("[Date]"), None),
            model_col("Copy", DataType::String, Some("Table[Date]"), None),
        ];
        let t = conform(data, &cols).unwrap();
        assert_eq!(t.columns()[1].values, vec![CellValue::Text("1900-01-01".into())]);
    }

    #[test]
    fn conform_reads_a_source_column_named_with_brackets() {
        // a DAX query's answer names its columns `Table[Column]` (Analysis Services)
        let data = TableData::new(vec![
            col("id", DataType::Int64, vec![CellValue::Int(9)]),
            col("Orders[id]", DataType::Int64, vec![CellValue::Int(1)]),
        ])
        .unwrap();
        let cols = [model_col("Orders[id]", DataType::Int64, Some("Orders[id]"), None)];
        let t = conform(data, &cols).unwrap();
        assert_eq!(t.columns()[0].values, vec![CellValue::Int(1)]);
    }

    /// Found by the generated chains of conversions: ` lead` was looked up as `lead`, and the column
    /// `a]b` of a calculated table under its escaped name, so neither table was written.
    #[test]
    fn conform_reads_names_with_outer_spaces_and_brackets() {
        let names = [" lead", "trail ", "a]b"];
        let data = names.map(|n| col(n, DataType::Int64, vec![CellValue::Int(n.len() as i64)]));
        let cols = [" lead", "trail ", "[a]]b]"].map(|s| model_col("C", DataType::Int64, Some(s), None));
        for (i, c) in cols.into_iter().enumerate() {
            let t = conform(TableData::new(data.to_vec()).unwrap(), &[c]).unwrap();
            assert_eq!(t.columns()[0].values, data[i].values, "{}", names[i]);
        }
    }

    #[test]
    fn load_partition_dispatch() {
        let p = Partition {
            name: "P".into(),
            source_type: "m".into(),
            expression: Some("let\n    Source = #table({\"A\"}, {{1}})\nin\n    Source".into()),
            ..Default::default()
        };
        let t = load_partition(&p, &[model_col("A", DataType::Int64, Some("A"), None)]).unwrap();
        assert_eq!(t.columns()[0].values, vec![CellValue::Int(1)]);

        let p = Partition {
            source_type: "calculated".into(),
            expression: Some("{1, 2}".into()),
            ..p
        };
        let t = load_partition(&p, &[model_col("Value", DataType::Double, Some("[Value]"), None)]).unwrap();
        assert_eq!(
            t.columns()[0].values,
            vec![CellValue::Real(1.0), CellValue::Real(2.0)]
        );

        let q = Partition {
            source_type: "query".into(),
            ..p.clone()
        };
        assert!(matches!(
            load_partition(&q, &[]),
            Err(Error::UnsupportedSource(_))
        ));
        let q = Partition {
            expression: None,
            ..p
        };
        assert!(matches!(
            load_partition(&q, &[]),
            Err(Error::UnsupportedSource(_))
        ));
    }

    /// The demo project's tables (`bicraft-demo/Demo.SemanticModel/model.bim`), as the TMSL
    /// reader hands them over: M partitions plus an auto date table.
    #[test]
    fn demo_project_tables() {
        let ventes = Partition {
            name: "Ventes".into(),
            mode: Some("import".into()),
            source_type: "m".into(),
            expression: Some(
                "let
    Source = #table(type table [Date = date, ProduitID = Int64.Type, Montant = number],                  {{#date(2026,1,5), 1, 450}, {#date(2026,1,7), 2, 60}, {#date(2026,2,3), 1, 520},                  {#date(2026,2,9), 3, 15}})
in
    Source"
                    .into(),
            ),
            ..Default::default()
        };
        let cols = [
            model_col("Date", DataType::DateTime, Some("Date"), None),
            model_col("ProduitID", DataType::Int64, Some("ProduitID"), None),
            model_col("Montant", DataType::Double, Some("Montant"), None),
        ];
        let t = load_partition(&ventes, &cols).unwrap();
        assert_eq!(t.row_count(), 4);
        assert_eq!(t.columns()[2].values[3], CellValue::Real(15.0));

        let local_dates = Partition {
            name: "LocalDateTable".into(),
            source_type: "calculated".into(),
            expression: Some("Calendar(Date(2015,1,1), Date(2015,1,1))".into()),
            ..Default::default()
        };
        let cols = [
            model_col("Date", DataType::DateTime, Some("[Date]"), None),
            model_col("Année", DataType::Int64, None, Some("YEAR([Date])")),
        ];
        let t = load_partition(&local_dates, &cols).unwrap();
        assert_eq!(t.columns().len(), 1);
        assert_eq!(t.columns()[0].values, vec![CellValue::DateTime(42_005.0)]);

        let auto = Partition {
            expression: Some(
                "Calendar(Date(Year(MIN('Ventes'[Date])), 1, 1), Date(Year(MAX('Ventes'[Date])), 12, 31))"
                    .into(),
            ),
            ..local_dates
        };
        assert!(matches!(
            load_partition(&auto, &cols),
            Err(Error::UnsupportedSource(_))
        ));
    }
}
