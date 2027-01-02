//! External connectors the M evaluator may run, only when the caller registers them
//! ([`SourceOptions::connectors`](crate::SourceOptions)).
//!
//! Without a registered connector every connector function (`Sql.Database`,
//! `DatabricksMultiCloud.Catalogs`, …) is [`Error::ExternalSource`](crate::Error) and nothing
//! reaches the network; that stays the default. A connector implements one family of M
//! functions (Databricks: `DatabricksMultiCloud.Catalogs`, `Databricks.Catalogs`) over a
//! navigation tree (catalogs → schemas → tables) and answers the queries the evaluator folds into
//! a [`RemoteQuery`]: a column selection, a row filter in M semantics ([`Pred`]), a sort (when
//! the source says it can, [`Source::folds_sort`]), a row limit, a grouping with sums,
//! counts, minimums and maximums ([`Grouping`], when [`Source::folds_group`]), or left joins
//! with tables of the same connection ([`Join`], when [`Source::folds_join`]). Everything else
//! runs locally in the evaluator over the fetched rows.
//!
//! A connector function may also return a binary value instead ([`Connector::returns_binary`]:
//! `Web.Contents`), which the evaluator's own readers (`Json.Document`, `Csv.Document`, …) then
//! read.
//!
//! This crate never talks to the network itself: the implementations live in higher layers
//! (`bicraft-databricks`, `bicraft-sqlserver`, `bicraft-webdata`). The types here are plain data so the evaluator, which is
//! single-threaded and uses `Rc` values, only sees `Send` connectors through this interface.
//! See `docs/formats/data-sources.md`, *Connectors*.

use std::fmt;
use std::sync::Arc;

pub use crate::m::{ChunkMaker, ColumnChunk, ColumnChunks, Handed, MadeChunks, ValueWriter};

/// A connector family the caller explicitly allowed (`--allow-connector databricks`).
pub trait Connector: Send + Sync {
    /// The name the caller allows it by (`databricks`).
    fn name(&self) -> &'static str;
    /// Whether the M function `function` (`DatabricksMultiCloud.Catalogs`) is this connector's.
    fn handles(&self, function: &str) -> bool;
    /// One call of `function` with its evaluated arguments: a navigation root. No network
    /// access is needed here (arguments are checked, the connection is opened lazily).
    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError>;
    /// Whether [`Connector::open`] may already send a request with its arguments: the privacy
    /// firewall then checks it first.
    fn opens_online(&self) -> bool {
        false
    }
    /// Whether the M function `function` returns a binary value (`Web.Contents`) rather than a
    /// navigation root: the evaluator then calls [`Connector::contents`] instead of `open`.
    fn returns_binary(&self, function: &str) -> bool {
        let _ = function;
        false
    }
    /// Whether the bytes the binary function `function` returns ([`Connector::returns_binary`])
    /// are an Office Open XML workbook the evaluator reads as `Excel.Workbook(bytes, null, true)`,
    /// so the call is that navigation table of sheets, tables and named ranges
    /// (`GoogleSheets.Contents`, which exports a spreadsheet as a workbook).
    fn returns_workbook(&self, function: &str) -> bool {
        let _ = function;
        false
    }
    /// The bytes one call of a binary function returns, at most `max_bytes` (more is
    /// [`ConnectErrorKind::Limit`]).
    fn contents(&self, function: &str, args: &[Arg], max_bytes: usize) -> Result<Vec<u8>, ConnectError> {
        let _ = (args, max_bytes);
        Err(ConnectError::new(
            ConnectErrorKind::Unsupported,
            format!("`{function}` does not return a binary value"),
        ))
    }
    /// [`Connector::contents`] with what `Value.Metadata` gives of the value (none by default).
    fn described_contents(
        &self,
        function: &str,
        args: &[Arg],
        max_bytes: usize,
    ) -> Result<Contents, ConnectError> {
        self.contents(function, args, max_bytes).map(|bytes| Contents {
            bytes,
            metadata: Vec::new(),
        })
    }
    /// Whether the M function `function` runs a script (`Python.Execute`, `R.Execute`): the
    /// evaluator then reads its table arguments whole and calls [`Connector::run_script`].
    fn runs_script(&self, function: &str) -> bool {
        let _ = function;
        false
    }
    /// One run of `script` (the M function `function`'s text argument) with `inputs`, the tables
    /// of its arguments record by field name: the data frames the script leaves, by name, in the
    /// order the runtime lists them ([`ScriptRun`] gives the caps).
    fn run_script(
        &self,
        function: &str,
        script: &str,
        inputs: &[(String, RemoteRows)],
        run: &ScriptRun,
    ) -> Result<Vec<(String, RemoteRows)>, ConnectError> {
        let _ = (script, inputs, run);
        Err(ConnectError::new(
            ConnectErrorKind::Unsupported,
            format!("`{function}` does not run a script"),
        ))
    }
}

/// What a binary function returned ([`Connector::described_contents`]).
#[derive(Debug, Clone, Default)]
pub struct Contents {
    pub bytes: Vec<u8>,
    /// The fields of the value's metadata record.
    pub metadata: Vec<(String, RemoteValue)>,
}

/// The caps of one script run ([`Connector::run_script`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptRun {
    /// Most rows of one returned data frame.
    pub max_rows: usize,
    /// Most bytes the script's data frames may take on disk, together.
    pub max_bytes: usize,
    /// How long the script may run (the rest of the evaluation's time); `None`: the runtime's
    /// own limit.
    pub timeout: Option<std::time::Duration>,
}

/// The navigation tree and queries behind one connector call. Used from one evaluation thread at a time: each
/// evaluation of a command has its own, and the next one may take a source over (`crate::replay`, which wraps
/// one: a method added here is passed on there too).
pub trait Source: Send {
    /// The child of the node at `path` (names from the root) named `name`, when the connector
    /// can name it without listing the node (`{[Name = "main", Kind = "Database"]}`). `Ok(None)`:
    /// the evaluator lists the node ([`Source::list`]) and looks the key up there.
    fn lookup(
        &mut self,
        path: &[String],
        name: &str,
        kind: Option<&str>,
    ) -> Result<Option<NavEntry>, ConnectError>;
    /// The children of the node at `path`.
    fn list(&mut self, path: &[String]) -> Result<Vec<NavEntry>, ConnectError>;
    /// The names of the entries' own fields ([`NavEntry::fields`]) at `path`, for a list that holds none:
    /// a step that looks for a key finds no row, not a column missing. By default, none.
    fn fields(&self, path: &[String]) -> &'static [&'static str] {
        let _ = path;
        &[]
    }
    /// The columns of the table at `path` (for folding decisions), in table order.
    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError>;
    /// The columns of the table at `path` that hold the source's structured values and that a
    /// model load leaves out without reading them: OData's navigation, complex, collection and
    /// duration properties, which BIcraft's OData reader gave no column before it read them
    /// (G69). A query that expands such a column, or builds a column from it, loads that column.
    /// By default, none.
    fn structured(&mut self, path: &[String]) -> Result<Vec<String>, ConnectError> {
        let _ = path;
        Ok(Vec::new())
    }
    /// Whether the source's tables may have binary columns that reading them would transfer, or
    /// that the source refuses to read: a model load then asks for the table's columns first
    /// ([`Source::columns`]) and leaves the binary ones out of its query. By default no (a
    /// warehouse that bills each statement is not sent one more): a binary column sent all the
    /// same is dropped once read.
    fn may_hold_binary(&self) -> bool {
        false
    }
    /// The columns of the table at `path` whose values are durations ([`RemoteValue::Duration`])
    /// though their [`RemoteType`] is [`RemoteType::Any`]: the evaluator types them `duration`,
    /// so a model load stores them as Power Query loads a duration (a decimal number of days).
    /// By default, none.
    fn durations(&mut self, path: &[String]) -> Result<Vec<String>, ConnectError> {
        let _ = path;
        Ok(Vec::new())
    }
    /// The columns of the table at `path` whose type is [`RemoteType::Decimal`] though they hold whole numbers alone
    /// (a decimal of more digits than 64 bits hold, and none after the point): [`RowExpr::Whole`] reads them. By
    /// default, none.
    fn whole_decimals(&mut self, path: &[String]) -> Result<Vec<String>, ConnectError> {
        let _ = path;
        Ok(Vec::new())
    }
    /// The decimal columns of the table at `path` that hold four decimals at most, as their type says: `Currency.From`
    /// of their values is these values. None: the source does not tell.
    fn cents(&mut self, path: &[String]) -> Result<Vec<String>, ConnectError> {
        let _ = path;
        Ok(Vec::new())
    }
    /// The `Data` of the child `entry` of the node at `parent` when it is neither a table nor a
    /// navigation table: a value or a function the connector gives without a request (an OData
    /// singleton, read when used, or function import). By default, none.
    fn item(&mut self, parent: &[String], entry: &NavEntry) -> Result<Option<NavData>, ConnectError> {
        let _ = (parent, entry);
        Ok(None)
    }
    /// Runs a query; at most `max_rows` rows (more is [`ConnectErrorKind::Limit`]).
    fn fetch(&mut self, query: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError>;

    /// What the last answer of [`Source::fetch`] or its like lacks because the service, or an option of the call, gives
    /// no more, or gave otherwise than asked (from a sample), each in words for the reader; empty: nothing that the
    /// source knows of. A limit that the query itself sets is not told.
    fn cut(&mut self) -> Vec<String> {
        Vec::new()
    }
    /// [`Source::fetch`] handing the rows to `chunk` in chunks of consecutive rows as they
    /// arrive, so the answer is never held whole: at least one chunk (the first one carries the
    /// columns even without rows), every chunk with the same columns. An error `chunk` returns
    /// stops the read and is returned; the rows already handed over are then void, as they are
    /// after any other error. By default, one chunk of [`Source::fetch`]'s rows.
    fn fetch_chunked(
        &mut self,
        query: &RemoteQuery,
        max_rows: usize,
        chunk: &mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>,
    ) -> Result<(), ConnectError> {
        chunk(self.fetch(query, max_rows)?)
    }
    /// [`Source::fetch_chunked`] writing each value into its column as it is decoded (G139):
    /// [`ColumnChunks`] converts it as the load does and hands full chunks over by column. By
    /// default, the rows [`Source::fetch_chunked`] hands over.
    fn fetch_columns(
        &mut self,
        query: &RemoteQuery,
        max_rows: usize,
        out: &mut ColumnChunks<'_>,
    ) -> Result<(), ConnectError> {
        self.fetch_chunked(query, max_rows, &mut |rows| out.rows(rows))
    }
    /// Whether [`RemoteQuery::sort`] may be set (the evaluator folds `Table.Sort` only then).
    fn folds_sort(&self) -> bool {
        false
    }
    /// Whether the source accepts `pred`, a `Table.SelectRows` the evaluator could fold over its
    /// comparable columns, as one more [`RemoteQuery::filter`]; false keeps the step in the
    /// evaluator, which then filters the rows once read (a service that filters on some
    /// properties only, as the Intune Data Warehouse).
    fn folds_filter(&self, pred: &Pred) -> bool {
        let _ = pred;
        true
    }
    /// Whether a filter may compare a `datetime` or `datetimezone` column with a
    /// [`Literal::DateTime`] (the evaluator builds one only then, before asking
    /// [`Source::folds_filter`]).
    fn folds_datetime(&self) -> bool {
        false
    }
    /// Whether [`RemoteQuery::group`] may be set (the evaluator folds `Table.Group` only then).
    fn folds_group(&self) -> bool {
        false
    }
    /// Whether a [`Grouping`] may hold [`AggFn::Row`] (only when [`Source::folds_group`]): first
    /// products of columns, now any [`RowExpr`].
    fn folds_products(&self) -> bool {
        false
    }
    /// Whether a text column a [`RowCond::Texts`] list or a text filter compares exactly is also
    /// ordered by that comparison (its binary collation, or the explicit one it is written
    /// under), so [`RowCond::TextCmp`] and the order comparisons of a text [`Pred::Compare`] may
    /// be built for a caller that stores text as a model does
    /// ([`crate::SourceOptions::stored_text`]). The order is the source's binary one (code
    /// points, UTF-16 code units or code-page bytes, with or without trailing-space padding),
    /// which may differ from M's; that caller writes such comparisons only around runs of the
    /// values the column holds that every such order keeps together.
    fn folds_text_order(&self) -> bool {
        false
    }
    /// Whether [`RemoteQuery::joins`] may be set: the evaluator folds a left outer join of two
    /// tables of the same connector call (same function, same arguments) only then.
    fn folds_join(&self) -> bool {
        false
    }
    /// Whether a grouping's rows may be filtered, sorted and cut at the source
    /// ([`RemoteQuery::having`], and [`RemoteQuery::sort`] and [`RemoteQuery::limit`] beside
    /// [`RemoteQuery::group`]): only when [`Source::folds_group`].
    fn folds_having(&self) -> bool {
        false
    }
    /// Whether the source compares a join's key of type `a` with one of type `b` as M does, both
    /// comparable and of one type or both numbers: only when [`Source::folds_join`].
    fn joins_types(&self, a: RemoteType, b: RemoteType) -> bool {
        let _ = (a, b);
        true
    }
    /// What the source runs of the steps that need more than one `SELECT` over its tables (the rows
    /// of a query as a table, [`RemoteQuery::rows`]; [`RemoteQuery::skip`]; [`RemoteQuery::join_rules`]);
    /// `None`: nothing, the evaluator runs them. Only with [`Source::folds_sort`],
    /// [`Source::folds_group`], [`Source::folds_having`] and [`Source::folds_join`].
    fn folds_rows(&self) -> Option<RowsFolding> {
        None
    }
    /// Whether the source runs [`Change::Fill`] (window functions); asked for only with
    /// [`Source::folds_rows`].
    fn folds_fill(&mut self) -> Result<bool, ConnectError> {
        Ok(false)
    }
    /// The columns of the table at `path` that hold no null and the sets of them that tell its rows
    /// apart, as the source's catalog says and enforces them; asked for only with
    /// [`Source::folds_rows`]. Nothing said: nothing known.
    fn table_keys(&mut self, path: &[String]) -> Result<TableKeys, ConnectError> {
        let _ = path;
        Ok(TableKeys::default())
    }
    /// Whether a joined table may be cut to its first rows ([`RemoteQuery::join_limits`]): only
    /// when [`Source::folds_join`].
    fn folds_join_limit(&self) -> bool {
        false
    }
    /// Whether a join key may be an upper-cased text ([`JoinKey::upper`], written with the
    /// dialect's `UPPER` and `RTRIM`: `crate::sql_text::Dialect::upper`), for a caller that
    /// stores text as a model does ([`crate::SourceOptions::stored_text`]).
    fn folds_upper_key(&self) -> bool {
        false
    }
    /// Whether the source runs [`Pred::AnyCase`] (`crate::sql_text::Dialect::beyond_ascii` written).
    fn folds_any_case(&self) -> bool {
        false
    }
    /// Whether the source runs [`Pred::Not`]: `CASE WHEN p THEN 0 ELSE 1 END = 1`.
    fn folds_not(&self) -> bool {
        false
    }
    /// Whether the source compares the moments of a [`RemoteType::DateTime`] column that is not said comparable (it may hold
    /// more digits than M) with a [`Literal::DateTime`]: asked for only by a caller that stores text as a model does
    /// ([`crate::SourceOptions::stored_text`]) and says what the digits past the millisecond change.
    fn folds_moments(&self) -> bool {
        false
    }
    /// Whether the source runs [`Pred::Columns`].
    fn folds_columns(&self) -> bool {
        false
    }
    /// Whether the source runs a [`Literal::Fraction`].
    fn folds_fractions(&self) -> bool {
        false
    }
    /// The name that a condition of another table of the connection gives the table at `path`
    /// ([`Pred::Among`], `crate::sql_text::Dialect::scoped` written); `None`: the source runs no such condition.
    fn named_within(&mut self, path: &[String]) -> Result<Option<String>, ConnectError> {
        let _ = path;
        Ok(None)
    }
    /// Whether [`RemoteQuery::union`] may be set: the evaluator folds a `Table.Combine` of
    /// tables of the same connector call (same function, same arguments) only then.
    fn folds_union(&self) -> bool {
        false
    }
    /// The value the connector call itself is, when it is neither a table nor a navigation table
    /// (one entity or a number at an OData URL).
    fn root_value(&mut self) -> Result<Option<RemoteValue>, ConnectError> {
        Ok(None)
    }
    /// How many rows [`Source::fetch`] of `query` gives, asked of the source without reading them
    /// (`Table.RowCount`); `None`: the rows must be read.
    fn count(&mut self, query: &RemoteQuery) -> Result<Option<u64>, ConnectError> {
        let _ = query;
        Ok(None)
    }
    /// Whether the connector call itself is a table (a native query, `Sql.Database(…, [Query =
    /// …])`) rather than a navigation table: its rows are [`Source::fetch`] of an empty `table`
    /// path, and nothing folds into it.
    fn root_is_table(&self) -> bool {
        false
    }
    /// Whether a source whose root is a table ([`Source::root_is_table`]) still folds the steps
    /// after it: a native query run with `EnableFolding = true` ([`Source::native_query`]), whose
    /// later steps become a query over it. Its rows are then [`Source::fetch`] of an empty
    /// `table` path, which [`Source::columns`] of the empty path also describes.
    fn root_folds(&self) -> bool {
        false
    }
    /// `Value.NativeQuery(target, …)` where `target` is the navigation node at `path`: a source
    /// whose root is the query's answer ([`Source::root_is_table`]). `Ok(None)`: this connector
    /// runs no native query; an error: it does, but not at this node or with these parameters.
    fn native_query(
        &mut self,
        path: &[String],
        query: &NativeQuery,
    ) -> Result<Option<Box<dyn Source>>, ConnectError> {
        let _ = (path, query);
        Ok(None)
    }
    /// The text [`Source::fetch`] would send for `query` (a SQL statement, a URL), without
    /// running it: Power Query's *View native query*. Looking a table up may still read the
    /// source's metadata. `Ok(None)`: the connector cannot show it.
    fn native(&mut self, query: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        let _ = query;
        Ok(None)
    }
    /// The foreign keys held by the tables at `tables` (navigation paths from the root), read
    /// from the source's catalog (`Tables.GetRelationships`). It may also give keys of other
    /// tables, which the evaluator drops. `Ok(None)`: this connector reads no foreign keys.
    fn foreign_keys(&mut self, tables: &[Vec<String>]) -> Result<Option<Vec<ForeignKey>>, ConnectError> {
        let _ = tables;
        Ok(None)
    }
    /// Whether this source's tables are cubes the source runs reports of (Google Analytics):
    /// the evaluator then folds `Cube.Transform`, `Cube.AddAndExpandDimensionColumn`,
    /// `Cube.AddMeasureColumn` and `Cube.CollapseAndRemoveColumns` into a [`CubeQuery`], refuses
    /// the other cube functions, and reads the rows through [`Source::fetch_cube`] only.
    fn folds_cube(&self) -> bool {
        false
    }
    /// The view of a cube ([`Source::folds_cube`]): one row per combination of the dimension
    /// columns' values, each measure column aggregated over it, the columns in the query's order
    /// and under its names, only the rows where every [`CubeQuery::filter`] holds; at most
    /// `max_rows` rows (more is [`ConnectErrorKind::Limit`]).
    fn fetch_cube(&mut self, query: &CubeQuery, max_rows: usize) -> Result<RemoteRows, ConnectError> {
        let _ = (query, max_rows);
        Err(ConnectError::new(
            ConnectErrorKind::Unsupported,
            "this source has no cubes",
        ))
    }
    /// The fields of the cube at `path` ([`Source::folds_cube`]) a Navigator lets the user pick
    /// from: its dimensions, their hierarchies and levels, and its measures. `Ok(None)`: this
    /// source does not list them.
    fn cube_fields(&mut self, path: &[String]) -> Result<Option<CubeFields>, ConnectError> {
        let _ = path;
        Ok(None)
    }
}

/// What a cube holds ([`Source::cube_fields`]), each name the unique name a [`CubeColumn`] takes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CubeFields {
    pub dimensions: Vec<CubeDimension>,
    pub measures: Vec<CubeMeasure>,
}

/// A dimension of a cube: its unique name (`[Customer]`), caption and hierarchies.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CubeDimension {
    pub name: String,
    pub caption: String,
    pub hierarchies: Vec<CubeHierarchy>,
}

/// A hierarchy of a dimension: its unique name, caption and levels, from the top.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CubeHierarchy {
    pub name: String,
    pub caption: String,
    /// Each level's unique name (`[Customer].[City].[City]`) and caption.
    pub levels: Vec<(String, String)>,
}

/// A measure of a cube: its unique name (`[Measures].[Amount]`), caption and display folder
/// (empty: none; `\` separates nested folders).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CubeMeasure {
    pub name: String,
    pub caption: String,
    pub folder: String,
}

/// A column of a cube's view ([`Source::fetch_cube`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CubeColumn {
    /// `Cube.AddAndExpandDimensionColumn(cube, dimension, {attribute}, {name})`.
    Dimension {
        dimension: String,
        attribute: String,
        name: String,
    },
    /// `Cube.AddMeasureColumn(cube, name, measure)`, the measure named by text.
    Measure { measure: String, name: String },
}

impl CubeColumn {
    /// The column's name in the view.
    pub fn name(&self) -> &str {
        match self {
            CubeColumn::Dimension { name, .. } | CubeColumn::Measure { name, .. } => name,
        }
    }
}

/// The view of the cube at `table` (navigation names from the root) the evaluator asks for:
/// `columns` in order (empty: an empty table), the rows where every `filter` holds (a
/// `Table.SelectRows` over the view, naming its columns, built only from columns the source
/// marks [`RemoteColumn::comparable`]; the source may narrow its report with it, and applies it
/// exactly: [`Pred::holds`]), at most `limit` rows (`Table.FirstN`, taken after the filter).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CubeQuery {
    pub table: Vec<String>,
    pub columns: Vec<CubeColumn>,
    pub filter: Vec<Pred>,
    pub limit: Option<u64>,
}

/// A foreign key of a source's table ([`Source::foreign_keys`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignKey {
    /// The navigation path of the table holding the key.
    pub table: Vec<String>,
    /// Its columns, in key order.
    pub columns: Vec<String>,
    /// The navigation path of the table it references.
    pub to_table: Vec<String>,
    /// The referenced columns, in the same order.
    pub to_columns: Vec<String>,
}

impl ForeignKey {
    /// The keys in the rows of a catalog query, one row per key column, whose text cells are
    /// the key's name, the holding table's schema and name, the column, the referenced table's
    /// schema and name and the referenced column; the rows of one key are consecutive, in key
    /// order. `path` gives a table's navigation path from its schema and name. A row with a
    /// missing or non-text cell is skipped.
    pub fn from_rows(rows: &[Vec<RemoteValue>], path: impl Fn(&str, &str) -> Vec<String>) -> Vec<ForeignKey> {
        let mut out: Vec<ForeignKey> = Vec::new();
        let mut last: Option<[String; 5]> = None;
        for row in rows {
            let Some(
                [
                    RemoteValue::Text(name),
                    RemoteValue::Text(schema),
                    RemoteValue::Text(table),
                    RemoteValue::Text(column),
                    RemoteValue::Text(to_schema),
                    RemoteValue::Text(to_table),
                    RemoteValue::Text(to_column),
                ],
            ) = row.get(..7)
            else {
                continue;
            };
            let id = [name, schema, table, to_schema, to_table].map(String::clone);
            let (column, to_column) = (column.clone(), to_column.clone());
            match out.last_mut() {
                Some(k) if last.as_ref() == Some(&id) => {
                    k.columns.push(column);
                    k.to_columns.push(to_column);
                }
                _ => {
                    out.push(ForeignKey {
                        table: path(&id[1], &id[2]),
                        columns: vec![column],
                        to_table: path(&id[3], &id[4]),
                        to_columns: vec![to_column],
                    });
                    last = Some(id);
                }
            }
        }
        out
    }
}

/// The connectors an evaluation may run, in the order they were registered.
#[derive(Clone, Default)]
pub struct Connectors(Vec<Arc<dyn Connector>>);

impl Connectors {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, c: Arc<dyn Connector>) {
        self.0.push(c);
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The connector that implements `function`.
    pub fn find(&self, function: &str) -> Option<&Arc<dyn Connector>> {
        self.0.iter().find(|c| c.handles(function))
    }

    /// These connectors, each as `f` gives it.
    pub fn map(&self, f: impl Fn(&Arc<dyn Connector>) -> Arc<dyn Connector>) -> Connectors {
        Connectors(self.0.iter().map(f).collect())
    }

    /// The registered connector names.
    pub fn names(&self) -> Vec<&'static str> {
        self.0.iter().map(|c| c.name()).collect()
    }
}

impl fmt::Debug for Connectors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.names()).finish()
    }
}

impl PartialEq for Connectors {
    fn eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len() && self.0.iter().zip(&other.0).all(|(a, b)| Arc::ptr_eq(a, b))
    }
}

/// An evaluated argument of a connector function.
#[derive(Debug, Clone, PartialEq)]
pub enum Arg {
    Null,
    Logical(bool),
    Number(f64),
    /// A duration, in milliseconds.
    Duration(i64),
    /// A date: year, month 1 to 12, day 1 to 31.
    Date {
        year: i32,
        month: u8,
        day: u8,
    },
    /// A time of day, in milliseconds since midnight.
    Time(u32),
    /// A `datetime` (`offset_minutes` `None`) or a `datetimezone` (its offset from UTC, the
    /// clock local), to the millisecond.
    DateTime {
        year: i32,
        month: u8,
        day: u8,
        /// Milliseconds since midnight.
        millis: u32,
        offset_minutes: Option<i16>,
    },
    Text(String),
    /// The bytes of a binary value (a request body).
    Binary(Vec<u8>),
    /// Field names and values, in order (an options record).
    Record(Vec<(String, Arg)>),
    List(Vec<Arg>),
    /// Any other value, by its M type name.
    Other(&'static str),
}

/// A query in the source's own language, `Value.NativeQuery(target, query, parameters,
/// options)` ([`Source::native_query`]).
#[derive(Debug, Clone, PartialEq)]
pub struct NativeQuery {
    /// The text, sent as written.
    pub query: String,
    /// [`Arg::Null`], a record (named parameters) or a list (positional ones).
    pub parameters: Arg,
    /// `EnableFolding = true`: the steps after it may fold into a query over it.
    pub fold: bool,
}

impl NativeQuery {
    /// Whether `q`, a query of the native query's root, asks for its rows as they are, so the
    /// native query runs alone even when it folds.
    pub fn plain(q: &RemoteQuery) -> bool {
        *q == RemoteQuery::default()
    }

    /// The parameters as `(name, value)` pairs: a record's fields, or nothing; an error naming
    /// `connector` for a list, which it does not bind.
    pub fn named(&self, connector: &str) -> Result<Vec<(String, Arg)>, ConnectError> {
        match &self.parameters {
            Arg::Null => Ok(Vec::new()),
            Arg::Record(fields) => Ok(fields.clone()),
            Arg::List(l) if l.is_empty() => Ok(Vec::new()),
            _ => Err(ConnectError::new(
                ConnectErrorKind::Unsupported,
                format!("Value.NativeQuery: {connector} parameters are named: give them as a record"),
            )),
        }
    }
}

/// One row of a navigation table: the `Name` and `Kind` columns and whether `Data` is a table of
/// rows (a leaf) or another navigation table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NavEntry {
    pub name: String,
    pub kind: String,
    pub leaf: bool,
    /// More text columns of the navigation table, between `Data` and `Kind` (`Schema` and `Item`
    /// for SQL Server), in order; the entries of one listing name the same fields.
    pub fields: Vec<(String, String)>,
}

/// The `Data` of a navigation entry that is neither a table nor a navigation table
/// ([`Source::item`]).
#[derive(Debug, Clone, PartialEq)]
pub enum NavData {
    /// A value (a record read when used: an OData singleton).
    Value(RemoteValue),
    /// A function that asks the source when called (an OData function import).
    Function(Lazy<dyn RemoteFunction>),
}

/// A parameter of a [`RemoteFunction`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FnParam {
    pub name: String,
    /// Its M type: [`RemoteType::Any`] when the source takes no value BIcraft sends for it (the
    /// call then refuses any value but null).
    pub ty: RemoteType,
    /// Null is accepted.
    pub nullable: bool,
    /// It may be left out (null is then sent for it, or nothing).
    pub optional: bool,
}

/// A function of a source's navigation table (an OData function import).
pub trait RemoteFunction: Send + Sync + fmt::Debug {
    /// Its parameters, in order.
    fn params(&self) -> Vec<FnParam>;
    /// The M type of what it returns ([`RemoteType::Any`]: a list or another value).
    fn returns(&self) -> RemoteType;
    /// One call with `args` (one per parameter given, in order, each conforming to its
    /// parameter's type or null): a table at most `max_rows` rows long when read, a list of at
    /// most `max_rows` values, a record or a single value.
    fn call(&self, args: &[Arg], max_rows: usize) -> Result<RemoteValue, ConnectError>;
}

/// The M type a connector gives a column (before any `Table.TransformColumnTypes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteType {
    Text,
    Logical,
    Int8,
    Int16,
    Int32,
    Int64,
    Single,
    Double,
    /// `Decimal.Type`: exact decimal values.
    Decimal,
    Date,
    DateTime,
    /// `DateTimeZone.Type`.
    DateTimeZone,
    /// `Time.Type`.
    Time,
    Binary,
    /// `Record.Type`: a record of values ([`RemoteValue::Record`]).
    Record,
    /// `Table.Type`: a nested table ([`RemoteValue::Rows`]).
    Table,
    /// `any`: no type (e.g. a column of the SQL type `NULL`).
    Any,
}

/// A column of a remote table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteColumn {
    pub name: String,
    pub ty: RemoteType,
    /// Whether the source compares values of this column exactly as M does (equality and order
    /// of the values M sees): false for text with a non-binary collation, single-precision
    /// floats and the like. Filters are folded only on such columns.
    pub comparable: bool,
    /// Text the source compares exactly except that trailing spaces are ignored (`'a' = 'a '`,
    /// SQL's padded comparison under a binary collation), so not [`Self::comparable`]. Such a
    /// column groups and filters only for a caller that stores text as a model does
    /// ([`crate::SourceOptions::stored_text`]).
    pub padded_text: bool,
    /// A binary collation under which the source compares this text column exactly, up to
    /// trailing spaces at most, when its own collation does not (a case- or accent-insensitive
    /// one): SQL Server's `Latin1_General_100_BIN2`, MySQL's `utf8mb4_bin`, Snowflake's `utf8`,
    /// Databricks' `UTF8_BINARY`. For a caller that stores text as a model does
    /// ([`crate::SourceOptions::stored_text`]), such a column groups and filters as a
    /// [`Self::padded_text`] one does, the connector writing the collation on the group key, on
    /// a [`RowCond::Texts`] list ([`crate::sql_text::key`]) and on an `=`, `<>` or `IN` of
    /// `WHERE` ([`Pred::Collated`]); joins and sorts do not fold on it.
    pub binary_collation: Option<&'static str>,
}

/// A value of a remote row.
#[derive(Debug, Clone, PartialEq)]
pub enum RemoteValue {
    Null,
    Logical(bool),
    Int(i64),
    Double(f64),
    /// A decimal number as exact text (`-123.4500`).
    Decimal(String),
    Text(String),
    Date {
        year: i32,
        month: u8,
        day: u8,
    },
    /// A date and time without offset (the source's clock, UTC for Databricks).
    DateTime {
        year: i32,
        month: u8,
        day: u8,
        millis: u32,
    },
    /// A local date and time and its offset from UTC, in minutes.
    DateTimeZone {
        year: i32,
        month: u8,
        day: u8,
        millis: u32,
        offset_minutes: i16,
    },
    /// A time of day, in milliseconds since midnight.
    Time {
        millis: u32,
    },
    /// One of the three above that has digits below the millisecond, in ticks of 100 ns since midnight: a time of day
    /// without a `date`. [`RemoteValue::finer`] makes it, and only of such digits: a moment has one form.
    Ticks {
        date: Option<(i32, u8, u8)>,
        ticks: u64,
        offset_minutes: Option<i16>,
    },
    Binary(Vec<u8>),
    /// A binary value read only when it is used (a file of a SharePoint folder).
    Content(Lazy<dyn LazyContent>),
    /// A table read only when it is used (a subfolder, a list's items): a table of its own that
    /// folds nothing.
    Rows(Lazy<dyn LazyRows>),
    /// A record (field names and values, in order).
    Record(Vec<(String, RemoteValue)>),
    /// A record read only when it is used (the entity an OData navigation property points to).
    Entity(Lazy<dyn LazyRecord>),
    /// A list of values (a JSON array of a document).
    List(Vec<RemoteValue>),
    /// A duration, in ticks of 100 ns (an OData `Edm.Duration`).
    Duration {
        ticks: i64,
    },
}

/// The ticks of 100 ns in a millisecond.
const TICKS_PER_MS: u64 = 10_000;

impl RemoteValue {
    /// This date and time or time of day with the ticks of 100 ns its source gives `below` its millisecond (0 to 9999);
    /// as it is without any, and so is any other value.
    pub fn finer(self, below: u16) -> RemoteValue {
        let below = u64::from(below) % TICKS_PER_MS;
        let (date, millis, offset_minutes) = match self {
            _ if below == 0 => return self,
            RemoteValue::DateTime {
                year,
                month,
                day,
                millis,
            } => (Some((year, month, day)), millis, None),
            RemoteValue::DateTimeZone {
                year,
                month,
                day,
                millis,
                offset_minutes,
            } => (Some((year, month, day)), millis, Some(offset_minutes)),
            RemoteValue::Time { millis } => (None, millis, None),
            other => return other,
        };
        RemoteValue::Ticks {
            date,
            ticks: u64::from(millis) * TICKS_PER_MS + below,
            offset_minutes,
        }
    }

    /// The two parts [`RemoteValue::finer`] made a [`RemoteValue::Ticks`] of; `None` for any other value.
    pub fn coarse(&self) -> Option<(RemoteValue, u16)> {
        let RemoteValue::Ticks {
            date,
            ticks,
            offset_minutes,
        } = self
        else {
            return None;
        };
        // (one past the day stays past it: it is refused as a time of day)
        let millis = u32::try_from(ticks / TICKS_PER_MS).unwrap_or(u32::MAX);
        let below = u16::try_from(ticks % TICKS_PER_MS).unwrap_or(0);
        let whole = match (*date, *offset_minutes) {
            (None, _) => RemoteValue::Time { millis },
            (Some((year, month, day)), None) => RemoteValue::DateTime {
                year,
                month,
                day,
                millis,
            },
            (Some((year, month, day)), Some(offset_minutes)) => RemoteValue::DateTimeZone {
                year,
                month,
                day,
                millis,
                offset_minutes,
            },
        };
        Some((whole, below))
    }
}

/// The ticks of 100 ns below the millisecond that the time written in `text` has (`12:00:00.1234567` has 4567): the fourth
/// to seventh digits after its last point, those after them left out; 0 without them.
pub fn ticks_below(text: &str) -> u16 {
    let digits = text.rsplit_once('.').map_or("", |(_, after)| after).bytes();
    let mut digits = digits
        .take_while(u8::is_ascii_digit)
        .chain(std::iter::repeat(b'0'))
        .skip(3);
    (0..4).fold(0, |n, _| {
        n * 10 + u16::from(digits.next().unwrap_or(b'0').wrapping_sub(b'0'))
    })
}

/// The fields behind a [`RemoteValue::Entity`], read the first time the value is used; `None`
/// when there is no such record (the value is then null).
pub trait LazyRecord: Send + Sync + fmt::Debug {
    fn record(&self) -> Result<Option<Vec<(String, RemoteValue)>>, ConnectError>;
}

/// The bytes behind a [`RemoteValue::Content`], read the first time the value is used.
pub trait LazyContent: Send + Sync + fmt::Debug {
    /// At most `max_bytes` (more is [`ConnectErrorKind::Limit`]).
    fn read(&self, max_bytes: usize) -> Result<Vec<u8>, ConnectError>;
}

/// The rows behind a [`RemoteValue::Rows`], read the first time the table is used.
pub trait LazyRows: Send + Sync + fmt::Debug {
    /// At most `max_rows` rows (more is [`ConnectErrorKind::Limit`]).
    fn rows(&self, max_rows: usize) -> Result<RemoteRows, ConnectError>;
}

/// A shared lazy value; two are equal when they are the same value.
#[derive(Debug)]
pub struct Lazy<T: ?Sized>(pub Arc<T>);

impl<T: ?Sized> Clone for Lazy<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T: ?Sized> PartialEq for Lazy<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Rows of a remote query.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteRows {
    pub columns: Vec<RemoteColumn>,
    /// Row-major, one value per column.
    pub rows: Vec<Vec<RemoteValue>>,
}

impl RemoteRows {
    /// The rows with the columns `q` asks for only ([`RemoteQuery::columns`]), in the order they
    /// have here: for a source that reads its rows whole.
    pub fn of_query(mut self, q: &RemoteQuery) -> Self {
        let Some(names) = &q.columns else {
            return self;
        };
        let kept: Vec<bool> = self.columns.iter().map(|c| names.contains(&c.name)).collect();
        let mut at = kept.iter();
        self.columns.retain(|_| at.next().copied().unwrap_or(false));
        for row in &mut self.rows {
            let mut at = kept.iter();
            row.retain(|_| at.next().copied().unwrap_or(false));
        }
        self
    }
}

/// Rows in a chunk of [`Chunks`].
pub const CHUNK_ROWS: usize = 65_536;

/// Gathers rows read one by one into the chunks [`Source::fetch_chunked`] hands over.
pub struct Chunks<'a> {
    rows: Vec<Vec<RemoteValue>>,
    out: &'a mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>,
    sent: bool,
    failed: bool,
}

impl<'a> Chunks<'a> {
    pub fn new(out: &'a mut dyn FnMut(RemoteRows) -> Result<(), ConnectError>) -> Self {
        Self {
            rows: Vec::new(),
            out,
            sent: false,
            failed: false,
        }
    }

    /// One more row, of `columns`; a full chunk is handed over.
    pub fn row(&mut self, columns: &[RemoteColumn], row: Vec<RemoteValue>) -> Result<(), ConnectError> {
        if self.rows.capacity() == 0 {
            self.rows.reserve_exact(CHUNK_ROWS);
        }
        self.rows.push(row);
        if self.rows.len() >= CHUNK_ROWS {
            self.send(columns.to_vec())?;
        }
        Ok(())
    }

    fn send(&mut self, columns: Vec<RemoteColumn>) -> Result<(), ConnectError> {
        let rows = std::mem::take(&mut self.rows);
        self.sent = true;
        let r = (self.out)(RemoteRows { columns, rows });
        self.failed |= r.is_err();
        r
    }

    /// The last rows (or, when none was handed over, the columns alone).
    pub fn finish(mut self, columns: Vec<RemoteColumn>) -> Result<(), ConnectError> {
        if !self.rows.is_empty() || !self.sent {
            self.send(columns)?;
        }
        Ok(())
    }

    /// Whether the receiver refused a chunk (the read was stopped in the middle of an answer).
    pub fn failed(&self) -> bool {
        self.failed
    }
}

/// A literal a folded filter compares with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Literal {
    Logical(bool),
    /// A whole number (|n| ≤ 2^53, exact in a double).
    Int(i64),
    Text(String),
    Date {
        year: i32,
        month: u8,
        day: u8,
    },
    /// A `datetime` (`offset_minutes` `None`) or a `datetimezone` (its offset from UTC), to the
    /// millisecond; built only for a source that compares them as M does
    /// ([`Source::folds_datetime`]). Two `datetimezone` values compare by their UTC instant.
    DateTime {
        year: i32,
        month: u8,
        day: u8,
        /// Milliseconds since midnight (local time for a `datetimezone`).
        millis: u32,
        offset_minutes: Option<i16>,
    },
    /// A time of day, in milliseconds since midnight; built as [`Literal::DateTime`] is.
    Time(u32),
    /// A duration, in milliseconds; built as [`Literal::DateTime`] is.
    Duration(i64),
    /// A number that is not whole, in the shortest digits that read back as the same double (`2.5`, `1e-7`); built
    /// only for a source that compares it as M does ([`Source::folds_fractions`]): digit for digit with a decimal
    /// (`float` false), as the double it is with a double.
    Fraction {
        digits: String,
        float: bool,
    },
}

/// The error of a connector that writes no [`Literal::DateTime`] (the evaluator builds one only
/// for a source whose [`Source::folds_datetime`] is true).
pub const NO_DATETIME_LITERAL: &str = "a datetime comparison is not folded into this source";

impl Literal {
    /// Whether this is a literal built only for a source that [`Source::folds_datetime`]: a
    /// [`Literal::DateTime`], a [`Literal::Time`] or a [`Literal::Duration`].
    pub fn is_datetime(&self) -> bool {
        matches!(
            self,
            Literal::DateTime { .. } | Literal::Time(_) | Literal::Duration(_)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

impl CmpOp {
    /// Whether a first value compares so with a second, `ord` being their order.
    fn of(self, ord: std::cmp::Ordering) -> bool {
        match self {
            CmpOp::Eq => ord.is_eq(),
            CmpOp::Ne => ord.is_ne(),
            CmpOp::Lt => ord.is_lt(),
            CmpOp::Le => ord.is_le(),
            CmpOp::Gt => ord.is_gt(),
            CmpOp::Ge => ord.is_ge(),
        }
    }

    /// As SQL writes it.
    pub(crate) fn sql(self) -> &'static str {
        match self {
            CmpOp::Eq => "=",
            CmpOp::Ne => "<>",
            CmpOp::Lt => "<",
            CmpOp::Le => "<=",
            CmpOp::Gt => ">",
            CmpOp::Ge => ">=",
        }
    }
}

/// A row filter, in **M semantics**: a row is kept when the M expression is true.
///
/// - `Compare { Eq }` with a non-null literal: a null cell never matches;
/// - `Compare { Ne }`: a null cell matches (`null <> 1` is true in M);
/// - the order comparisons: a null cell never matches (`null < 1` is null, which
///   `Table.SelectRows` treats as false);
/// - `IsNull` / `NotNull`: `[c] = null` / `[c] <> null`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pred {
    Compare {
        column: String,
        op: CmpOp,
        value: Literal,
    },
    IsNull(String),
    NotNull(String),
    /// Every predicate holds.
    And(Vec<Pred>),
    /// At least one predicate holds (SQL's three-valued `OR`, as M's `or` of nulls; built only
    /// for a caller that stores text as a model does, [`crate::SourceOptions::stored_text`]).
    Or(Vec<Pred>),
    /// `List.Contains({values}, [column])`: the cell equals one of `values` (none is null, so a
    /// null cell never matches; at least one value).
    In {
        column: String,
        values: Vec<Literal>,
    },
    /// `pred`, a text [`Pred::Compare`] (`=`, `<>`, or an order where the source orders text,
    /// [`Source::folds_text_order`]) or [`Pred::In`], with its column compared
    /// under the explicit binary collation `collation` ([`RemoteColumn::binary_collation`]),
    /// under which the source compares the text exactly up to trailing spaces at most; built
    /// only for a caller that stores text as a model does ([`crate::SourceOptions::stored_text`]).
    Collated {
        collation: &'static str,
        pred: Box<Pred>,
    },
    /// The text cell is one of `values` (printable ASCII) but for the case of its letters and its
    /// trailing spaces, or holds a character that is not printable ASCII: more than
    /// `List.Contains({values}, Text.TrimEnd([column], " "), Comparer.OrdinalIgnoreCase)` keeps, for a
    /// caller that filters the rows again ([`crate::SourceOptions::wider_text`]); compared under
    /// `collation` when the column has one ([`RemoteColumn::binary_collation`]).
    AnyCase {
        column: String,
        values: Vec<String>,
        collation: Option<&'static str>,
    },
    /// The rows the predicate does not keep, those it is null for among them: M's `p <> true`.
    Not(Box<Pred>),
    /// The cell is the `key` of a row that `filter` keeps of another table of the connection, named `table`
    /// ([`Source::named_within`]) and whose columns are `columns`: M's
    /// `List.Contains(Table.Column(rows, key), [column])`. `filter` keeps no null key, so a null cell never
    /// matches.
    Among {
        column: String,
        table: String,
        key: String,
        columns: Vec<RemoteColumn>,
        filter: Vec<Pred>,
    },
    /// Neither cell is null and the first compares so with the second, both numbers or both dates the source compares as M
    /// does ([`Source::folds_columns`]).
    Columns {
        left: String,
        op: CmpOp,
        right: String,
    },
}

impl Pred {
    /// Whether one of the constants the predicate compares with is `such`.
    pub fn compares(&self, such: &dyn Fn(&Literal) -> bool) -> bool {
        match self {
            Pred::Compare { value, .. } => such(value),
            Pred::In { values, .. } => values.iter().any(such),
            Pred::And(v) | Pred::Or(v) => v.iter().any(|p| p.compares(such)),
            Pred::Collated { pred, .. } => pred.compares(such),
            Pred::Not(p) => p.compares(such),
            Pred::Among { filter, .. } => filter.iter().any(|p| p.compares(such)),
            Pred::IsNull(_) | Pred::NotNull(_) | Pred::AnyCase { .. } | Pred::Columns { .. } => false,
        }
    }

    /// Whether the predicate keeps a row whose cells `cell` gives by column name, in M
    /// semantics; `None` when it compares a value of another type than its literal, names a
    /// column `cell` does not give, or is [`Pred::Collated`] (left to the source's collation).
    pub fn holds(&self, cell: &dyn Fn(&str) -> Option<RemoteValue>) -> Option<bool> {
        use std::cmp::Ordering;
        Some(match self {
            Pred::And(v) => {
                let mut all = true;
                for p in v {
                    all &= p.holds(cell)?;
                }
                all
            }
            Pred::Or(v) => {
                let mut any = false;
                for p in v {
                    any |= p.holds(cell)?;
                }
                any
            }
            Pred::IsNull(c) => cell(c)? == RemoteValue::Null,
            Pred::NotNull(c) => cell(c)? != RemoteValue::Null,
            Pred::In { column, values } => {
                let mut any = false;
                for v in values {
                    let p = Pred::Compare {
                        column: column.clone(),
                        op: CmpOp::Eq,
                        value: v.clone(),
                    };
                    any |= p.holds(cell)?;
                }
                any
            }
            Pred::Collated { .. } | Pred::AnyCase { .. } | Pred::Among { .. } => return None,
            Pred::Not(p) => !p.holds(cell)?,
            Pred::Columns { left, op, right } => {
                let ord = match (cell(left)?, cell(right)?) {
                    (RemoteValue::Null, _) | (_, RemoteValue::Null) => return Some(false),
                    (RemoteValue::Int(a), RemoteValue::Int(b)) => a.cmp(&b),
                    (
                        RemoteValue::Date { year, month, day },
                        RemoteValue::Date {
                            year: y,
                            month: m,
                            day: d,
                        },
                    ) => (year, month, day).cmp(&(y, m, d)),
                    _ => return None,
                };
                op.of(ord)
            }
            Pred::Compare { column, op, value } => {
                let v = cell(column)?;
                if v == RemoteValue::Null {
                    return Some(*op == CmpOp::Ne);
                }
                // (a constant has no digit below the millisecond: a moment that has some is after the one it is in)
                let (v, below) = v.coarse().unwrap_or((v, 0));
                let ord: Ordering = match (&v, value) {
                    (RemoteValue::Int(a), Literal::Int(b)) => a.cmp(b),
                    (RemoteValue::Text(a), Literal::Text(b)) => a.as_str().cmp(b.as_str()),
                    (RemoteValue::Logical(a), Literal::Logical(b)) => a.cmp(b),
                    (
                        RemoteValue::Date { year, month, day },
                        Literal::Date {
                            year: y,
                            month: m,
                            day: d,
                        },
                    ) => (year, month, day).cmp(&(y, m, d)),
                    (
                        RemoteValue::DateTime {
                            year,
                            month,
                            day,
                            millis,
                        },
                        Literal::DateTime {
                            year: y,
                            month: m,
                            day: d,
                            millis: ms,
                            offset_minutes: None,
                        },
                    ) => (year, month, day, millis).cmp(&(y, m, d, ms)),
                    (
                        RemoteValue::DateTimeZone {
                            year,
                            month,
                            day,
                            millis,
                            offset_minutes,
                        },
                        Literal::DateTime {
                            year: y,
                            month: m,
                            day: d,
                            millis: ms,
                            offset_minutes: Some(o),
                        },
                    ) => utc_millis(*year, *month, *day, *millis, *offset_minutes)?
                        .cmp(&utc_millis(*y, *m, *d, *ms, *o)?),
                    _ => return None,
                };
                op.of(ord.then(below.cmp(&0)))
            }
        })
    }
}

/// A `datetimezone`'s UTC instant in milliseconds since 1970-01-01.
fn utc_millis(year: i32, month: u8, day: u8, millis: u32, offset_minutes: i16) -> Option<i64> {
    let days = crate::value::days_from_civil(i64::from(year), i64::from(month), i64::from(day));
    days.checked_mul(86_400_000)?
        .checked_add(i64::from(millis))?
        .checked_sub(i64::from(offset_minutes).checked_mul(60_000)?)
}

/// A key of a folded `Table.Sort`: a column and whether it sorts descending. Nulls come first
/// ascending and last descending, as in M.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortKey {
    pub column: String,
    pub descending: bool,
}

/// What a source runs beside [`RemoteQuery::rows`] ([`Source::folds_rows`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RowsFolding {
    /// [`JoinKind::Full`].
    pub full_join: bool,
    /// [`ListFn::Median`].
    pub median: bool,
    /// [`ListFn::Average`].
    pub average: bool,
    /// A text constant the statement writes as a column's value (the names of
    /// [`Change::Unpivot`]) compares as M compares it.
    pub exact_texts: bool,
    /// One column of [`Change::Unpivot`] holds the values of decimals of several scales as they are
    /// (SQL Server gives them one scale, which may round them).
    pub mixed_decimals: bool,
}

/// What a source's catalog says of a table ([`Source::table_keys`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TableKeys {
    /// The columns whose values, as M reads them, are never null.
    pub not_null: Vec<String>,
    /// Sets of columns no two rows have the same values of (nulls apart).
    pub unique: Vec<Vec<String>>,
}

impl TableKeys {
    /// From a listing whose rows are the name of an index and one of its columns, an index's
    /// together, or null and a column that holds no null.
    pub fn from_rows(rows: &[Vec<RemoteValue>]) -> TableKeys {
        let mut out = TableKeys::default();
        let mut last: Option<&str> = None;
        for row in rows {
            let [index, RemoteValue::Text(column)] = row.as_slice() else {
                continue;
            };
            let RemoteValue::Text(index) = index else {
                out.not_null.push(column.clone());
                continue;
            };
            match out.unique.last_mut() {
                Some(key) if last == Some(index) => key.push(column.clone()),
                _ => out.unique.push(vec![column.clone()]),
            }
            last = Some(index);
        }
        out
    }
}

/// What the evaluator asks a connector for: the table at `table` (navigation names from the
/// root), only `columns` (in that order; `None`: all, in table order), the rows where every
/// `filter` holds, ordered by `sort` (empty: the source's order; set only when
/// [`Source::folds_sort`]), at most `limit` rows (taken after the sort).
///
/// With `group` (set only when [`Source::folds_group`]), the rows where every `filter` holds are
/// grouped instead: one row per group, the key columns then the aggregates, in order; `columns`
/// only says which columns the grouping may read. `having`, `sort` and `limit` (set beside a
/// `group` only when [`Source::folds_having`]) then apply to the groups, naming their columns:
/// the groups where every `having` holds, sorted, at most `limit` of them.
///
/// With `joins` (set only when [`Source::folds_join`], and then with no `sort` and no `limit` but
/// a grouping's), each join adds columns to the rows of `table` before `filter` and `group` apply,
/// which may then name the added columns; `columns` still lists the columns of `table` the rows
/// keep. `join_limits` (only when [`Source::folds_join_limit`]) gives, for the join at an index,
/// the most rows its table gives after its filter: its first ones, in no order.
///
/// With `union` (set only when [`Source::folds_union`], two branches or more), the rows of
/// `table` are those of every branch one after the other, duplicates kept (`UNION ALL`) and in
/// no order, before anything else applies: each branch's columns have the names and
/// [`RemoteColumn`]s (types and comparisons) of `table`'s, which is the first branch's table.
///
/// With `rows` (set only when [`Source::folds_rows`], and then with no `union`), the rows are those
/// another query over the same table gives, in no order: `table` only says which table that is.
/// `skip` leaves out the first rows after the sort, before `limit` counts. `join_rules` gives, for
/// the join at an index, how it joins when it is not a left outer one by keys that are not null, and
/// `join_rows` the rows it joins where they are not its table's: `table` then only says which table
/// they come from.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteQuery {
    pub table: Vec<String>,
    pub columns: Option<Vec<String>>,
    pub filter: Vec<Pred>,
    pub sort: Vec<SortKey>,
    pub limit: Option<u64>,
    pub group: Option<Grouping>,
    pub joins: Vec<Join>,
    pub union: Vec<Branch>,
    pub having: Vec<Pred>,
    pub join_limits: Vec<(usize, u64)>,
    pub rows: Option<Box<Rows>>,
    pub skip: u64,
    pub join_rules: Vec<(usize, JoinRule)>,
    pub join_rows: Vec<(usize, Rows)>,
    /// The sums of whole numbers of `group` are M's (`List.Sum`, a double): one past 64 bits is
    /// a number, not an error nor a value cut to 64 bits. Set for every evaluation but
    /// DirectQuery's ([`crate::SourceOptions::stored_text`]), whose sums are the model's 64-bit
    /// ones; a connector that does not read it gives the 64-bit sum.
    pub wide_sums: bool,
}

/// The rows of a query, read as a table ([`RemoteQuery::rows`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Rows {
    pub query: RemoteQuery,
    /// What is done to them first; `None`: they are read as they are.
    pub change: Option<Change>,
}

/// A step over the rows of a query, in **M semantics** the library function it names.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// `Table.Unpivot(rows, columns, attribute, value)`: a row for each of `columns` that is not
    /// null, its name in the text column `attribute` and its value in `value`, after the other
    /// columns.
    Unpivot {
        columns: Vec<String>,
        attribute: String,
        value: String,
    },
    /// `Table.ReplaceValue(rows, old, new, Replacer.ReplaceValue, columns)`: `to` (`None`: null) in
    /// each column where its condition, that it equals `old`, holds.
    Replace {
        columns: Vec<(String, Pred)>,
        to: Option<Literal>,
    },
    /// `Table.ReplaceValue(rows, from, to, Replacer.ReplaceText, columns)`: `from`, not empty, is
    /// `to` wherever it is in the texts of `columns`.
    ReplaceText {
        columns: Vec<String>,
        from: String,
        to: String,
    },
    /// `Table.FillDown(rows, columns)`, or with `up` `Table.FillUp`: a null of `columns` is the last value
    /// that is not null before it, or the next one after it, in the order `sort`, which no two rows share
    /// (set only when [`Source::folds_fill`]).
    Fill {
        columns: Vec<String>,
        up: bool,
        sort: Vec<SortKey>,
    },
    /// `Table.AddIndexColumn(rows, name, start, step)`: a column of whole numbers after the others, `start` in the first row in
    /// the order `sort`, which no two rows share, and `step` more in each after it (set only when [`Source::folds_fill`]).
    Index {
        name: String,
        start: i64,
        step: i64,
        sort: Vec<SortKey>,
    },
}

/// How a [`Join`] joins ([`RemoteQuery::join_rules`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JoinRule {
    pub kind: JoinKind,
    /// The keys, by their index, whose two nulls match, as in M: both sides may hold one.
    pub nulls: Vec<usize>,
}

/// The kind of a join: M's `JoinKind.*` once the nested tables are expanded, or left out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum JoinKind {
    /// Each row, with nulls when no row of the joined table matches.
    #[default]
    Left,
    /// The rows that match.
    Inner,
    /// Each row of the joined table, with nulls in the columns before when none matches.
    Right,
    /// The rows of [`JoinKind::Left`] and of [`JoinKind::Right`].
    Full,
    /// The rows of the joined table that no row matches, with nulls in the columns before; the two sides of no key are both null
    /// ([`JoinRule::nulls`]).
    RightAnti,
    /// The rows no row of the joined table matches, once each: the join adds no column.
    Anti,
    /// The rows some row of the joined table matches, once each: the join adds no column.
    Semi,
}

/// One part of a [`RemoteQuery::union`], in **M semantics** an item of `Table.Combine` whose
/// items all have the same columns: the rows of `table` where every `filter` holds, with
/// `columns` in that order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    pub table: Vec<String>,
    pub columns: Vec<String>,
    pub filter: Vec<Pred>,
}

/// The columns of the tables of a query ([`RemoteQuery::typed`]).
#[derive(Debug, Clone, Default)]
pub struct TypedColumns {
    /// Those of [`RemoteQuery::table`].
    pub table: Vec<RemoteColumn>,
    /// Those of each joined table, in the order of [`RemoteQuery::joins`].
    pub joined: Vec<Vec<RemoteColumn>>,
    /// Those the keys and row expressions of [`RemoteQuery::group`] may read: [`RemoteQuery::own_columns`], then each
    /// join's added columns under their new names.
    pub rows: Vec<RemoteColumn>,
}

impl RemoteQuery {
    /// The rows the join at index `at` joins, where they are not its table's ([`RemoteQuery::join_rows`]).
    pub fn joined_rows(&self, at: usize) -> Option<&Rows> {
        self.join_rows.iter().find(|(i, _)| *i == at).map(|(_, r)| r)
    }

    /// The columns a statement that names its tables by their path is written by, as `source` gives them
    /// ([`Source::columns`]): none for a query that neither groups nor compares, which needs no type.
    pub fn typed(&self, source: &mut dyn Source) -> Result<TypedColumns, ConnectError> {
        fn compares(p: &Pred) -> bool {
            match p {
                Pred::Compare { .. } | Pred::In { .. } => true,
                Pred::And(v) | Pred::Or(v) => v.iter().any(compares),
                Pred::Not(p) | Pred::Collated { pred: p, .. } => compares(p),
                // (the columns of the other table come with it)
                Pred::IsNull(_)
                | Pred::NotNull(_)
                | Pred::AnyCase { .. }
                | Pred::Among { .. }
                | Pred::Columns { .. } => false,
            }
        }
        let filters = self.joins.iter().map(|j| &j.filter);
        let filters = filters.chain(self.union.iter().map(|b| &b.filter));
        let compared = filters.chain([&self.filter]).flatten().any(compares);
        let mut out = TypedColumns::default();
        if self.group.is_none() && !compared {
            return Ok(out);
        }
        out.table = source.columns(&self.table)?;
        out.rows = self.own_columns(out.table.clone());
        for j in &self.joins {
            let cols = source.columns(&j.table)?;
            for (c, n) in &j.columns {
                if let Some(col) = cols.iter().find(|x| x.name == *c) {
                    let mut col = col.clone();
                    col.name.clone_from(n);
                    out.rows.push(col);
                }
            }
            out.joined.push(cols);
        }
        Ok(out)
    }

    /// The columns of the rows before the joins, given `table`'s (`all`): `all`, or with a
    /// [`RemoteQuery::union`], those its branches return, in their order.
    pub fn own_columns(&self, all: Vec<RemoteColumn>) -> Vec<RemoteColumn> {
        match self.union.first() {
            None => all,
            Some(b) => b
                .columns
                .iter()
                .filter_map(|n| all.iter().find(|c| c.name == *n).cloned())
                .collect(),
        }
    }
}

/// A table of the same connection joined to the rows so far, in **M semantics** a
/// `Table.NestedJoin(…, JoinKind.LeftOuter)` expanded by `Table.ExpandTableColumn`: each row
/// is kept once per row of `table` (where its `filter` holds) whose `keys` equal the row's, or
/// once with nulls in the added columns when none does. `filter` holds a `NotNull` of every
/// right key, so a null key never matches (as in SQL; M would match two nulls).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Join {
    pub table: Vec<String>,
    /// Conditions on the joined table's rows, by its own column names.
    pub filter: Vec<Pred>,
    /// The key pairs: a column of the rows so far, a column of `table`, and the name the SQL
    /// gives that right key (unique among every column the query sees, never an output).
    pub keys: Vec<JoinKey>,
    /// The columns the join adds: (column of `table`, its name in the rows), names unique.
    pub columns: Vec<(String, String)>,
}

/// One key pair of a [`Join`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinKey {
    pub left: String,
    pub right: String,
    pub alias: String,
    /// The explicit binary collation both keys are compared under (`left COLLATE c = alias
    /// COLLATE c`): text keys of which one has a [`RemoteColumn::binary_collation`], joined for
    /// a caller that stores text as a model does ([`crate::SourceOptions::stored_text`]).
    pub collation: Option<&'static str>,
    /// Both keys compared by their upper-cased texts (`UPPER(left) = UPPER(right)`, under
    /// `collation` when set), each computed by a `Table.AddColumn` of `Text.Upper`
    /// ([`UpperKey`]); set only where the source folds such keys ([`Source::folds_upper_key`]).
    pub upper: Option<UpperKey>,
}

/// A text join key computed from a text column, in **M semantics** `Text.Upper([column])`, or
/// `Text.Upper(Text.TrimEnd([column], " "))` with `trim_end` (`UPPER(RTRIM(column))`). The
/// source's upper-casing agrees with M's on ASCII letters; on other characters it depends on the
/// source and its collation, so the evaluator folds such a key only for a caller that stores
/// text as a model does ([`crate::SourceOptions::stored_text`]), which checks the keys' values
/// first (DirectQuery evaluation: ASCII values only).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UpperKey {
    pub trim_end: bool,
}

/// A folded `Table.Group` (global groups, no comparer): the rows grouped by the values of
/// `keys` (nulls form a group of their own; with no key, one group of every row, and no row
/// at all when there is none), each group giving `aggregates`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grouping {
    pub keys: Vec<String>,
    pub aggregates: Vec<Aggregate>,
}

/// One aggregate of a [`Grouping`]: the output column `name` and what it computes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Aggregate {
    pub name: String,
    pub function: AggFn,
}

/// An aggregate in **M semantics** (the `each …` function of `Table.Group` it stands for).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AggFn {
    /// `List.Sum([c])`: the sum of the non-null values, null when there is none.
    Sum(String),
    /// `List.Min([c])`: the smallest non-null value, null when there is none.
    Min(String),
    /// `List.Max([c])`.
    Max(String),
    /// `List.NonNullCount([c])`: the non-null values.
    Count(String),
    /// `Table.RowCount(_)`: the rows.
    Rows,
    /// `F(Table.TransformRows(_, each e))`, `F` the [`ListFn`]: `F` of each row's value of the
    /// [`RowExpr`] `e` (set only when [`Source::folds_products`]). `e` is valid
    /// ([`RowExpr::kind`]): numbers of whole numbers with doubles, or with decimals. Unlike M,
    /// which computes in double precision, a value of whole numbers is the source's exact 64-bit
    /// one (a row past it fails the query) and one with a decimal the source's exact decimal; one
    /// with a double among its parts is a double.
    Row(ListFn, RowExpr),
}

impl AggFn {
    /// The type of the aggregate over rows of `columns`, whole numbers added in 64 bits:
    /// [`RemoteType::Any`] when it reads another column.
    pub fn column_type(&self, columns: &[RemoteColumn]) -> RemoteType {
        let of = |n: &str| columns.iter().find(|c| c.name == n).map(|c| c.ty);
        let ty = match self {
            AggFn::Sum(c) => of(c).map(|t| match t {
                RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 => RemoteType::Int64,
                t => t,
            }),
            AggFn::Min(c) | AggFn::Max(c) => of(c),
            AggFn::Count(_) | AggFn::Rows | AggFn::Row(ListFn::Count, _) => Some(RemoteType::Int64),
            AggFn::Row(ListFn::Median | ListFn::Average, _) => Some(RemoteType::Double),
            AggFn::Row(_, e) => e.kind(&of).map(|k| match k {
                RowKind::Whole => RemoteType::Int64,
                RowKind::Double => RemoteType::Double,
                RowKind::Decimal => RemoteType::Decimal,
            }),
        };
        ty.unwrap_or(RemoteType::Any)
    }

    /// The comparisons with a date among its row expression's conditions, each as the filter it would be:
    /// a source takes the aggregate only where it takes them all ([`Source::folds_filter`]).
    pub fn dates(&self) -> Vec<Pred> {
        let mut out = Vec::new();
        if let AggFn::Row(_, e) = self {
            e.dates(&mut out);
        }
        out
    }

    /// The type of the aggregate in the answer of a query with these `wide_sums`
    /// ([`RemoteQuery::wide_sums`]): [`AggFn::column_type`], but for a sum that 64 bits may not hold.
    pub fn answer_type(&self, columns: &[RemoteColumn], wide_sums: bool) -> RemoteType {
        let long = |c: &String| {
            let of = columns.iter().find(|x| x.name == *c);
            of.is_some_and(|x| x.ty == RemoteType::Int64)
        };
        match self {
            AggFn::Sum(c) if wide_sums && long(c) => RemoteType::Decimal,
            // (computed as doubles)
            AggFn::Row(ListFn::Sum, _) if wide_sums && self.column_type(columns) == RemoteType::Int64 => {
                RemoteType::Double
            }
            _ => self.column_type(columns),
        }
    }

    /// Whether it adds numbers up ([`AggFn::Sum`], a sum of row expressions, or an average): its last
    /// digits may be the source's.
    pub fn is_sum(&self) -> bool {
        matches!(self, AggFn::Sum(_) | AggFn::Row(ListFn::Sum | ListFn::Average, _))
    }
}

/// Most nodes of a [`RowExpr`] (its columns, constants and operators, conditions included). The values of its
/// lists are counted apart: [`MAX_ROW_CONSTANTS`].
pub const MAX_ROW_NODES: usize = 32;

/// Most values of the lists of a [`RowExpr`] ([`RowCond::In`], [`RowCond::Texts`], [`RowExpr::Rank`]) in all.
pub const MAX_ROW_CONSTANTS: usize = 1_000;

/// The value of an [`AggFn::Row`] for one row, in **M semantics** over the row's columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowExpr {
    /// `[c]`.
    Column(String),
    /// `Int64.From([c])` of a decimal that holds whole numbers alone ([`Source::whole_decimals`]).
    Whole(String),
    /// A whole-number constant.
    Int(i64),
    /// A constant that is not a whole number: the bits of its `f64` (never NaN or infinite).
    Real(u64),
    /// `-e`: null for null.
    Neg(Box<RowExpr>),
    /// `a * b`: null when either is.
    Mul(Box<RowExpr>, Box<RowExpr>),
    /// `List.Sum({a, b, …})`: the sum of the values that are not null, null when every one is.
    Sum(Vec<RowExpr>),
    /// `a ?? b`: `a`, or `b` when `a` is null.
    Coalesce(Box<RowExpr>, Box<RowExpr>),
    /// `if c then e else null`.
    Where(Box<RowCond>, Box<RowExpr>),
    /// `if c then a else b`.
    If(Box<RowCond>, Box<RowExpr>, Box<RowExpr>),
    /// `a / b` that is null when either side is null or `b` is 0 (M: `a / (if b = 0 then null
    /// else b)`, or `a / n` for a constant `n` other than 0, which never gives an infinity); a
    /// double, of whole numbers and doubles only.
    Div(Box<RowExpr>, Box<RowExpr>),
    /// The decimal `e` in ten-thousandths, as a double (M: `Double.From(e * 10000)`): exact while
    /// it is below 2^53, the caller's guard keeping larger values off the source.
    Units(Box<RowExpr>),
    /// The double `e` of ten-thousandths rounded half away from zero to a whole number, as the
    /// exact decimal of that many ten-thousandths (M: `Currency.From(Number.RoundAwayFromZero(e)
    /// / 10000)`): DAX's Currency result of a product or quotient, `e` holding no other `Round`.
    Round(Box<RowExpr>),
    /// The whole number of the list `of` that goes with the text of the column, or `other` for a text that is
    /// not there and for a null: M's `Record.FieldOrDefault([a = 1, b = 2, …], [c] ?? "", other)`. The
    /// source compares the column exactly, as for a [`RowCond::Texts`] list.
    Rank {
        column: String,
        of: Vec<(String, i64)>,
        other: i64,
    },
}

/// A condition of a [`RowExpr::Where`] or [`RowExpr::If`], in M semantics; it is never null.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowCond {
    /// `a and b and …`.
    And(Vec<RowCond>),
    /// `a or b or …`.
    Or(Vec<RowCond>),
    /// `not c`.
    Not(Box<RowCond>),
    /// `a op b`, neither side ever null (a constant, a `x ?? constant`, or made of them).
    Compare(RowExpr, CmpOp, RowExpr),
    /// `List.Contains({n1, n2, …}, e)` of whole-number constants: false for a null `e`.
    In(RowExpr, Vec<i64>),
    /// `List.Contains({"a", "b", …}, [c])` of texts, `c` a text column the source compares
    /// exactly (as a filter would be folded on it): false for a null cell.
    Texts(String, Vec<String>),
    /// `e <> null`; `e` a number, or a column of texts or dates ([`RowExpr::Column`]), whose test needs no
    /// comparison of its values.
    NotNull(RowExpr),
    /// `[c] op "t"` (`=`, `<`, `<=`, `>`, `>=`), `c` a text column as a [`RowCond::Texts`] list
    /// compares it, of a source that orders it by its binary collation
    /// ([`Source::folds_text_order`]); valid only within an `and` that holds `[c] <> null`
    /// ([`RowCond::NotNull`]), so the comparison never meets a null. The caller writes it only
    /// where the source's order and M's agree on the values the column holds (the bounds of a
    /// run of them).
    TextCmp(String, CmpOp, String),
    /// `[c] op #date(y, m, d)`, `c` a column of dates without a time the source compares as M does and
    /// the constant a [`Literal::Date`]; valid only within an `and` that holds `[c] <> null`, as
    /// [`RowCond::TextCmp`].
    DateCmp(String, CmpOp, Literal),
    /// `([a] ?? "") = ([b] ?? "")` of two text columns the source compares exactly under one collation
    /// (their [`RemoteColumn::binary_collation`], or their own).
    SameTexts(String, String),
}

/// The numbers a [`RowExpr`] computes with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    /// Whole numbers only: exact 64-bit integers at the source.
    Whole,
    /// Doubles, with whole numbers.
    Double,
    /// Exact decimals, with whole numbers.
    Decimal,
}

impl RowKind {
    fn of_type(t: RemoteType) -> Option<RowKind> {
        match t {
            RemoteType::Int8 | RemoteType::Int16 | RemoteType::Int32 | RemoteType::Int64 => {
                Some(RowKind::Whole)
            }
            RemoteType::Double => Some(RowKind::Double),
            RemoteType::Decimal => Some(RowKind::Decimal),
            _ => None,
        }
    }

    /// The kind of a sum of `a` and `b`; `None` for a decimal with a double, which the source
    /// would not compute as the model does.
    fn plus(a: RowKind, b: RowKind) -> Option<RowKind> {
        use RowKind::*;
        match (a, b) {
            (Whole, k) | (k, Whole) => Some(k),
            (Double, Double) => Some(Double),
            (Decimal, Decimal) => Some(Decimal),
            _ => None,
        }
    }

    /// The kind of the branches `a` and `b` of an [`RowExpr::If`]: one kind, or that of both with whole
    /// numbers; `None` for a decimal beside a double, which would not be exact.
    fn either(a: RowKind, b: RowKind) -> Option<RowKind> {
        use RowKind::*;
        match (a, b) {
            _ if a == b => Some(a),
            (Whole, k) | (k, Whole) => Some(k),
            _ => None,
        }
    }

    /// The kind of a product of `a` and `b`; `None` for a decimal by a double or by a decimal.
    fn times(a: RowKind, b: RowKind) -> Option<RowKind> {
        use RowKind::*;
        match (a, b) {
            (Whole, k) | (k, Whole) => Some(k),
            (Double, Double) => Some(Double),
            _ => None,
        }
    }
}

/// How a connector writes a [`RowExpr`] in SQL ([`RowExpr::sql`]).
pub struct RowSql<'a> {
    /// A quoted identifier.
    pub ident: &'a dyn Fn(&str) -> String,
    /// A column of type `ty` as a value of an expression of kind `kind` (its cast).
    pub value: &'a dyn Fn(&str, RemoteType, RowKind) -> String,
    /// A double constant (never NaN or infinite).
    pub real: &'a dyn Fn(f64) -> String,
    /// What starts a product of kind [`RowKind::Double`] (MySQL's `1e0 * `), else empty.
    pub double_product: &'a str,
    /// An exact decimal expression in ten-thousandths as an exact double ([`RowExpr::Units`]): its
    /// value times 10 000 cast to the 64-bit integer, then to the double.
    pub units: &'a dyn Fn(&str) -> String,
    /// A double holding a whole number cast to the 64-bit integer ([`RowExpr::Round`]).
    pub whole: &'a dyn Fn(&str) -> String,
    /// The exact decimal 0.0001 by which a [`RowExpr::Round`]'s whole number of ten-thousandths
    /// is multiplied: `0.0001` where the source reads that literal as an exact decimal.
    pub ten_thousandth: &'a str,
    /// The name of a SQL function the value uses (`COALESCE`, `NULLIF`, `SIGN`, `FLOOR`, `ABS`)
    /// as the source spells it: itself where function names are case-insensitive.
    pub function: &'a dyn Fn(&'static str) -> &'static str,
    /// A text constant of a [`RowCond::Texts`] list: a literal, or a bound parameter's
    /// placeholder (bound in the order of the text, the select list being first).
    pub text: &'a dyn Fn(&str) -> Result<String, String>,
    /// A text column as compared with the constants of a [`RowCond::Texts`] list (PostgreSQL's
    /// `"c" COLLATE "C"`, a column's [`RemoteColumn::binary_collation`], else its identifier).
    pub text_column: &'a dyn Fn(&RemoteColumn) -> String,
    /// The constant of a [`RowCond::DateCmp`], written or bound as `text` is.
    pub date: &'a dyn Fn(&Literal) -> Result<String, String>,
    /// A column of dates as M reads it: null where the source holds what M reads as null (MySQL's zero
    /// dates), else its identifier.
    pub date_column: &'a dyn Fn(&RemoteColumn) -> String,
    /// The literal of `NaN` where the source takes it for equal to itself and greater than every
    /// number (PostgreSQL's `'NaN'`), which M finds equal to nothing and greater than nothing: a
    /// comparison says that no side is one. Else empty.
    pub nan: &'a str,
    /// The integer type wide enough for a condition's products where the source wraps those of 64
    /// bits without an error (ClickHouse's `Int256`), else empty.
    pub wide_int: &'a str,
    /// The function that makes the widest decimal of a number and a scale, where the source fails to compare a decimal with a
    /// whole number that its type does not hold, in a list too (ClickHouse's `toDecimal256`), else empty.
    pub wide_decimal: &'a str,
}

impl RowExpr {
    /// The number of nodes of `self`.
    pub fn nodes(&self) -> usize {
        match self {
            RowExpr::Column(_) | RowExpr::Whole(_) | RowExpr::Int(_) | RowExpr::Real(_) => 1,
            RowExpr::Neg(e) => 1 + e.nodes(),
            RowExpr::Mul(a, b) | RowExpr::Coalesce(a, b) => 1 + a.nodes() + b.nodes(),
            RowExpr::Sum(v) => 1 + v.iter().map(RowExpr::nodes).sum::<usize>(),
            RowExpr::Where(c, e) => 1 + c.nodes() + e.nodes(),
            RowExpr::If(c, a, b) => 1 + c.nodes() + a.nodes() + b.nodes(),
            RowExpr::Div(a, b) => 1 + a.nodes() + b.nodes(),
            RowExpr::Units(e) | RowExpr::Round(e) => 1 + e.nodes(),
            RowExpr::Rank { .. } => 1,
        }
    }

    /// How many values its lists hold.
    fn constants(&self) -> usize {
        match self {
            RowExpr::Column(_) | RowExpr::Whole(_) | RowExpr::Int(_) | RowExpr::Real(_) => 0,
            RowExpr::Neg(e) | RowExpr::Units(e) | RowExpr::Round(e) => e.constants(),
            RowExpr::Mul(a, b) | RowExpr::Coalesce(a, b) | RowExpr::Div(a, b) => {
                a.constants().saturating_add(b.constants())
            }
            RowExpr::Sum(v) => v.iter().map(RowExpr::constants).fold(0, usize::saturating_add),
            RowExpr::Where(c, e) => c.constants().saturating_add(e.constants()),
            RowExpr::If(c, a, b) => {
                let branches = a.constants().saturating_add(b.constants());
                c.constants().saturating_add(branches)
            }
            RowExpr::Rank { of, .. } => of.len(),
        }
    }

    /// Whether a [`RowExpr::Round`] is among the parts (its SQL writes its operand four times, so
    /// one is never nested in another).
    fn rounds(&self) -> bool {
        match self {
            RowExpr::Column(_)
            | RowExpr::Whole(_)
            | RowExpr::Int(_)
            | RowExpr::Real(_)
            | RowExpr::Rank { .. } => false,
            RowExpr::Round(_) => true,
            RowExpr::Neg(e) | RowExpr::Units(e) => e.rounds(),
            RowExpr::Mul(a, b) | RowExpr::Coalesce(a, b) | RowExpr::Div(a, b) => a.rounds() || b.rounds(),
            RowExpr::Sum(v) => v.iter().any(RowExpr::rounds),
            RowExpr::Where(c, e) => c.rounds() || e.rounds(),
            RowExpr::If(c, a, b) => c.rounds() || a.rounds() || b.rounds(),
        }
    }

    /// The kind of the value, `None` when the expression is not one the source computes as the
    /// model does: a column that is not a number (`ty` gives the columns' types), a decimal with
    /// a double (DAX rounds a decimal by a double to 4 places: [`RowExpr::Round`] of
    /// [`RowExpr::Units`] instead), two decimals multiplied (a double in DAX), a division with a
    /// decimal, a `Round` within a `Round`, an invalid condition, more than [`MAX_ROW_NODES`]
    /// nodes or than [`MAX_ROW_CONSTANTS`] values listed.
    pub fn kind(&self, ty: &dyn Fn(&str) -> Option<RemoteType>) -> Option<RowKind> {
        if self.nodes() > MAX_ROW_NODES || self.constants() > MAX_ROW_CONSTANTS {
            return None;
        }
        self.kind_of(ty)
    }

    fn kind_of(&self, ty: &dyn Fn(&str) -> Option<RemoteType>) -> Option<RowKind> {
        match self {
            RowExpr::Column(c) => RowKind::of_type(ty(c)?),
            RowExpr::Whole(c) => (ty(c)? == RemoteType::Decimal).then_some(RowKind::Whole),
            RowExpr::Int(_) => Some(RowKind::Whole),
            RowExpr::Real(bits) => f64::from_bits(*bits).is_finite().then_some(RowKind::Double),
            RowExpr::Neg(e) => e.kind_of(ty),
            RowExpr::Mul(a, b) => RowKind::times(a.kind_of(ty)?, b.kind_of(ty)?),
            RowExpr::Coalesce(a, b) => RowKind::plus(a.kind_of(ty)?, b.kind_of(ty)?),
            RowExpr::Sum(v) => {
                let mut k = RowKind::Whole;
                for e in v {
                    k = RowKind::plus(k, e.kind_of(ty)?)?;
                }
                (!v.is_empty()).then_some(k)
            }
            RowExpr::Where(c, e) => {
                c.valid(ty, &[])?;
                e.kind_of(ty)
            }
            RowExpr::If(c, a, b) => {
                c.valid(ty, &[])?;
                RowKind::either(a.kind_of(ty)?, b.kind_of(ty)?)
            }
            RowExpr::Div(a, b) => {
                for k in [a.kind_of(ty)?, b.kind_of(ty)?] {
                    if k == RowKind::Decimal {
                        return None;
                    }
                }
                Some(RowKind::Double)
            }
            RowExpr::Units(e) => (e.kind_of(ty)? == RowKind::Decimal).then_some(RowKind::Double),
            RowExpr::Round(e) => {
                (e.kind_of(ty)? == RowKind::Double && !e.rounds()).then_some(RowKind::Decimal)
            }
            RowExpr::Rank { column, .. } => (ty(column)? == RemoteType::Text).then_some(RowKind::Whole),
        }
    }

    /// Whether the value is a constant other than 0 (`2`, `-0.5`): a divisor that needs no
    /// `NULLIF`.
    pub(crate) fn nonzero_constant(&self) -> bool {
        match self {
            RowExpr::Int(n) => *n != 0,
            RowExpr::Real(x) => f64::from_bits(*x) != 0.0,
            RowExpr::Neg(e) => e.nonzero_constant(),
            _ => false,
        }
    }

    /// The dates its conditions compare ([`RowCond::dates`]).
    fn dates(&self, out: &mut Vec<Pred>) {
        match self {
            RowExpr::Column(_)
            | RowExpr::Whole(_)
            | RowExpr::Int(_)
            | RowExpr::Real(_)
            | RowExpr::Rank { .. } => {}
            RowExpr::Neg(e) | RowExpr::Units(e) | RowExpr::Round(e) => e.dates(out),
            RowExpr::Mul(a, b) | RowExpr::Coalesce(a, b) | RowExpr::Div(a, b) => {
                a.dates(out);
                b.dates(out);
            }
            RowExpr::Sum(v) => v.iter().for_each(|e| e.dates(out)),
            RowExpr::Where(c, e) => {
                c.dates(out);
                e.dates(out);
            }
            RowExpr::If(c, a, b) => {
                c.dates(out);
                a.dates(out);
                b.dates(out);
            }
        }
    }

    /// Whether whole numbers are added, multiplied or negated in it, which 64 bits may not hold.
    fn computes(&self) -> bool {
        match self {
            RowExpr::Column(_)
            | RowExpr::Whole(_)
            | RowExpr::Int(_)
            | RowExpr::Real(_)
            | RowExpr::Rank { .. } => false,
            RowExpr::Neg(_) | RowExpr::Mul(..) | RowExpr::Sum(_) => true,
            RowExpr::Units(e) | RowExpr::Round(e) | RowExpr::Where(_, e) => e.computes(),
            RowExpr::Coalesce(a, b) | RowExpr::Div(a, b) | RowExpr::If(_, a, b) => {
                a.computes() || b.computes()
            }
        }
    }

    /// Whether a column is among the parts whose value it takes.
    fn reads_column(&self) -> bool {
        match self {
            RowExpr::Column(_) | RowExpr::Whole(_) => true,
            RowExpr::Int(_) | RowExpr::Real(_) | RowExpr::Rank { .. } => false,
            RowExpr::Neg(e) | RowExpr::Units(e) | RowExpr::Round(e) | RowExpr::Where(_, e) => {
                e.reads_column()
            }
            RowExpr::Mul(a, b) | RowExpr::Coalesce(a, b) | RowExpr::Div(a, b) | RowExpr::If(_, a, b) => {
                a.reads_column() || b.reads_column()
            }
            RowExpr::Sum(v) => v.iter().any(RowExpr::reads_column),
        }
    }

    /// Whether the value is never null: a constant, or a coalesce or negation of one.
    fn never_null(&self) -> bool {
        match self {
            RowExpr::Int(_) | RowExpr::Real(_) | RowExpr::Rank { .. } => true,
            RowExpr::Neg(e) | RowExpr::Units(e) | RowExpr::Round(e) => e.never_null(),
            RowExpr::Coalesce(a, b) => a.never_null() || b.never_null(),
            RowExpr::Mul(a, b) => a.never_null() && b.never_null(),
            RowExpr::Sum(v) => v.iter().any(RowExpr::never_null),
            RowExpr::If(_, a, b) => a.never_null() && b.never_null(),
            RowExpr::Column(_) | RowExpr::Whole(_) | RowExpr::Where(..) | RowExpr::Div(..) => false,
        }
    }

    /// The SQL of the value, of kind `kind` ([`RowExpr::kind`]), over `columns`: a sum is
    /// `CASE WHEN every term IS NULL THEN NULL ELSE COALESCE(term, 0) + … END`, a condition
    /// `CASE WHEN … THEN e [ELSE f] END`, a product of doubles starts with `double_product`, a
    /// division `(1.0 * a / NULLIF(b, 0))` with the double 1.0 first (so no source divides
    /// whole numbers or decimals) and the `NULLIF` left out for a constant divisor, a
    /// [`RowExpr::Units`] `w.units` of its decimal and a [`RowExpr::Round`] of `q`
    /// `(w.whole(SIGN(q) * (FLOOR(ABS(q)) + CASE WHEN ABS(q) - FLOOR(ABS(q)) >= 0.5 THEN 1 ELSE 0
    /// END)) * w.ten_thousandth)`, half away from zero in exact steps (the fraction of a double
    /// is exact; no source's `ROUND` of a double rounds half away from zero on every platform).
    /// Whole constants are written as they are and a condition's columns without casts.
    pub fn sql(&self, kind: RowKind, columns: &[RemoteColumn], w: &RowSql<'_>) -> Result<String, String> {
        self.write(kind, columns, w, None)
    }

    /// [`RowExpr::sql`] for a source whose SQL types a whole constant narrower than 64 bits (an
    /// `int` that overflows at 2^31, or wraps): each whole constant is `int(n)`, and the columns
    /// of a condition are cast as in the value (`w.value` with the kind of their side), so no
    /// part is computed in a narrow integer.
    pub fn sql_typed(
        &self,
        kind: RowKind,
        columns: &[RemoteColumn],
        w: &RowSql<'_>,
        int: &dyn Fn(i64) -> String,
    ) -> Result<String, String> {
        self.write(kind, columns, w, Some(int))
    }

    fn write(
        &self,
        kind: RowKind,
        columns: &[RemoteColumn],
        w: &RowSql<'_>,
        int: Option<&dyn Fn(i64) -> String>,
    ) -> Result<String, String> {
        let col = |c: &str| {
            columns
                .iter()
                .find(|x| x.name == c)
                .ok_or_else(|| format!("The column '{c}' of the table wasn't found."))
        };
        Ok(match self {
            RowExpr::Column(c) => {
                let c = col(c)?;
                (w.value)(&c.name, c.ty, kind)
            }
            RowExpr::Whole(c) => (w.value)(&col(c)?.name, RemoteType::Int64, kind),
            RowExpr::Int(n) => match int {
                Some(int) => int(*n),
                None => format!("({n})"),
            },
            RowExpr::Real(bits) => (w.real)(f64::from_bits(*bits)),
            RowExpr::Neg(e) => format!("(-{})", e.write(kind, columns, w, int)?),
            RowExpr::Mul(..) => {
                // a chain `a * b * c` (left-deep, as written) without parentheses
                let mut factors = Vec::new();
                let mut e = self;
                while let RowExpr::Mul(a, b) = e {
                    factors.push(match &**b {
                        RowExpr::Mul(..) => format!("({})", b.write(kind, columns, w, int)?),
                        b => b.write(kind, columns, w, int)?,
                    });
                    e = a;
                }
                factors.push(e.write(kind, columns, w, int)?);
                factors.reverse();
                let start = if kind == RowKind::Double {
                    w.double_product
                } else {
                    ""
                };
                format!("{start}{}", factors.join(" * "))
            }
            RowExpr::Sum(v) => {
                let terms: Vec<String> = v
                    .iter()
                    .map(|e| e.write(kind, columns, w, int))
                    .collect::<Result<_, _>>()?;
                let nulls: Vec<String> = terms.iter().map(|t| format!("{t} IS NULL")).collect();
                let coalesce = (w.function)("COALESCE");
                let values: Vec<String> = terms.iter().map(|t| format!("{coalesce}({t}, 0)")).collect();
                format!(
                    "CASE WHEN {} THEN NULL ELSE {} END",
                    nulls.join(" AND "),
                    values.join(" + ")
                )
            }
            RowExpr::Coalesce(a, b) => format!(
                "{}({}, {})",
                (w.function)("COALESCE"),
                a.write(kind, columns, w, int)?,
                b.write(kind, columns, w, int)?
            ),
            RowExpr::Where(c, e) => format!(
                "CASE WHEN {} THEN {} END",
                c.sql(columns, w, int, false)?,
                e.write(kind, columns, w, int)?
            ),
            RowExpr::If(c, a, b) => format!(
                "CASE WHEN {} THEN {} ELSE {} END",
                c.sql(columns, w, int, false)?,
                a.write(kind, columns, w, int)?,
                b.write(kind, columns, w, int)?
            ),
            RowExpr::Div(a, b) => {
                let divisor = b.write(kind, columns, w, int)?;
                let divisor = if b.nonzero_constant() {
                    divisor
                } else {
                    format!("{}({divisor}, 0)", (w.function)("NULLIF"))
                };
                format!(
                    "({} * ({}) / {divisor})",
                    (w.real)(1.0),
                    a.write(kind, columns, w, int)?
                )
            }
            RowExpr::Units(e) => (w.units)(&e.write(RowKind::Decimal, columns, w, int)?),
            RowExpr::Round(e) => {
                let q = e.write(RowKind::Double, columns, w, int)?;
                let (sign, floor, abs) = ((w.function)("SIGN"), (w.function)("FLOOR"), (w.function)("ABS"));
                let rounded = format!(
                    "{sign}({q}) * ({floor}({abs}({q})) + CASE WHEN {abs}({q}) - {floor}({abs}({q})) >= {} THEN \
                     1 ELSE 0 END)",
                    (w.real)(0.5)
                );
                format!("({} * {})", (w.whole)(&rounded), w.ten_thousandth)
            }
            RowExpr::Rank { column, of, other } => {
                let x = (w.text_column)(col(column)?);
                let int = |n: &i64| int.map_or_else(|| format!("({n})"), |int| int(*n));
                let mut by: std::collections::BTreeMap<i64, Vec<&String>> = std::collections::BTreeMap::new();
                for (t, n) in of.iter().filter(|(_, n)| n != other) {
                    by.entry(*n).or_default().push(t);
                }
                if by.is_empty() {
                    return Ok(int(other));
                }
                let mut arms = String::new();
                for (n, texts) in by {
                    let list: Vec<String> =
                        texts.into_iter().map(|t| (w.text)(t)).collect::<Result<_, _>>()?;
                    arms.push_str(&format!(" WHEN {x} IN ({}) THEN {}", list.join(", "), int(&n)));
                }
                format!("CASE{arms} ELSE {} END", int(other))
            }
        })
    }
}

impl RowCond {
    fn nodes(&self) -> usize {
        match self {
            RowCond::And(v) | RowCond::Or(v) => 1 + v.iter().map(RowCond::nodes).sum::<usize>(),
            RowCond::Not(c) => 1 + c.nodes(),
            RowCond::Compare(a, _, b) => 1 + a.nodes() + b.nodes(),
            RowCond::In(e, _) => 1 + e.nodes(),
            RowCond::Texts(..) => 2,
            RowCond::NotNull(e) => 1 + e.nodes(),
            RowCond::TextCmp(..) | RowCond::DateCmp(..) | RowCond::SameTexts(..) => 2,
        }
    }

    /// How many values its lists hold.
    fn constants(&self) -> usize {
        match self {
            RowCond::And(v) | RowCond::Or(v) => {
                v.iter().map(RowCond::constants).fold(0, usize::saturating_add)
            }
            RowCond::Not(c) => c.constants(),
            RowCond::Compare(a, _, b) => a.constants().saturating_add(b.constants()),
            RowCond::In(e, v) => e.constants().saturating_add(v.len()),
            RowCond::Texts(_, v) => v.len(),
            RowCond::NotNull(e) => e.constants(),
            RowCond::TextCmp(..) | RowCond::DateCmp(..) | RowCond::SameTexts(..) => 0,
        }
    }

    fn rounds(&self) -> bool {
        match self {
            RowCond::And(v) | RowCond::Or(v) => v.iter().any(RowCond::rounds),
            RowCond::Not(c) => c.rounds(),
            RowCond::Compare(a, _, b) => a.rounds() || b.rounds(),
            RowCond::In(e, _) | RowCond::NotNull(e) => e.rounds(),
            RowCond::Texts(..) | RowCond::TextCmp(..) | RowCond::DateCmp(..) | RowCond::SameTexts(..) => {
                false
            }
        }
    }

    /// The dates compared with a column, each as the filter it would be, for a source that does not take
    /// every one ([`Source::folds_filter`]).
    fn dates(&self, out: &mut Vec<Pred>) {
        match self {
            RowCond::And(v) | RowCond::Or(v) => v.iter().for_each(|c| c.dates(out)),
            RowCond::Not(c) => c.dates(out),
            RowCond::Compare(a, _, b) => [a, b].into_iter().for_each(|e| e.dates(out)),
            RowCond::In(e, _) | RowCond::NotNull(e) => e.dates(out),
            RowCond::Texts(..) | RowCond::TextCmp(..) | RowCond::SameTexts(..) => {}
            RowCond::DateCmp(c, op, v) => out.push(Pred::Compare {
                column: c.clone(),
                op: *op,
                value: v.clone(),
            }),
        }
    }

    /// `Some` when every comparison is of numbers never null or of a column of texts or dates `guarded` (an
    /// enclosing `and` holds its `<> null`), and every list is of whole numbers or of texts of a
    /// text column.
    fn valid(&self, ty: &dyn Fn(&str) -> Option<RemoteType>, guarded: &[&str]) -> Option<()> {
        // (a column whose test for a null compares nothing, and which is no number)
        let tested = |t: Option<RemoteType>| matches!(t, Some(RemoteType::Text | RemoteType::Date));
        match self {
            RowCond::And(v) => {
                let mut inner = guarded.to_vec();
                inner.extend(v.iter().filter_map(|c| match c {
                    RowCond::NotNull(RowExpr::Column(c)) if tested(ty(c)) => Some(c.as_str()),
                    _ => None,
                }));
                for c in v {
                    c.valid(ty, &inner)?;
                }
                (!v.is_empty()).then_some(())
            }
            RowCond::Or(v) => {
                for c in v {
                    c.valid(ty, guarded)?;
                }
                (!v.is_empty()).then_some(())
            }
            RowCond::Not(c) => c.valid(ty, guarded),
            RowCond::TextCmp(c, op, _) => {
                (ty(c)? == RemoteType::Text && *op != CmpOp::Ne && guarded.contains(&c.as_str()))
                    .then_some(())
            }
            RowCond::SameTexts(a, b) => {
                (ty(a)? == RemoteType::Text && ty(b)? == RemoteType::Text).then_some(())
            }
            RowCond::DateCmp(c, _, v) => {
                let date = ty(c)? == RemoteType::Date && matches!(v, Literal::Date { .. });
                (date && guarded.contains(&c.as_str())).then_some(())
            }
            RowCond::Compare(a, _, b) => {
                a.kind_of(ty)?;
                b.kind_of(ty)?;
                (a.never_null() && b.never_null()).then_some(())
            }
            RowCond::In(e, v) => {
                e.kind_of(ty)?;
                (!v.is_empty()).then_some(())
            }
            RowCond::Texts(c, v) => (ty(c)? == RemoteType::Text && !v.is_empty()).then_some(()),
            RowCond::NotNull(RowExpr::Column(c)) if tested(ty(c)) => Some(()),
            RowCond::NotNull(e) => e.kind_of(ty).map(|_| ()),
        }
    }

    /// The SQL of the condition, each side of a comparison never null: its columns as they are
    /// (a comparison of numbers needs no cast), or, with `int` ([`RowExpr::sql_typed`]), cast
    /// as in a value of the side's kind. Under a `NOT` (`negated`), a list is never NULL:
    /// `x IS NOT NULL AND x IN (…)`, so `NOT` of a NULL value's list is true, as in M (SQL's
    /// `NOT (NULL IN (…))` is NULL, which `CASE WHEN` takes as false).
    fn sql(
        &self,
        columns: &[RemoteColumn],
        w: &RowSql<'_>,
        int: Option<&dyn Fn(i64) -> String>,
        negated: bool,
    ) -> Result<String, String> {
        let raw = |c: &str, _: RemoteType, _: RowKind| (w.ident)(c);
        let plain = RowSql { value: &raw, ..*w };
        let cols = if int.is_some() { w } else { &plain };
        let side = |e: &RowExpr| -> Result<String, String> {
            let kind = e
                .kind_of(&|c| columns.iter().find(|x| x.name == c).map(|x| x.ty))
                .ok_or("a condition of the row is not a number")?;
            e.write(kind, columns, cols, int)
        };
        let kind = |e: &RowExpr| e.kind_of(&|c| columns.iter().find(|x| x.name == c).map(|x| x.ty));
        // whole numbers computed in the wide type, where the source would wrap them
        let wide = |e: &RowExpr| !w.wide_int.is_empty() && kind(e) == Some(RowKind::Whole) && e.computes();
        let wide_value = |c: &str, _: RemoteType, _: RowKind| {
            format!("CAST({} AS Nullable({}))", (w.ident)(c), w.wide_int)
        };
        let wide_int = |n: i64| format!("CAST({n} AS {})", w.wide_int);
        let widened = RowSql {
            value: &wide_value,
            ..*w
        };
        let side_wide = |e: &RowExpr| e.write(RowKind::Whole, columns, &widened, Some(&wide_int));
        let dated = |c: &str| columns.iter().find(|x| x.name == c && x.ty == RemoteType::Date);
        Ok(match self {
            RowCond::And(v) | RowCond::Or(v) => {
                let parts: Vec<String> = v
                    .iter()
                    .map(|c| c.sql(columns, w, int, negated))
                    .collect::<Result<_, _>>()?;
                let op = if matches!(self, RowCond::And(_)) {
                    " AND "
                } else {
                    " OR "
                };
                format!("({})", parts.join(op))
            }
            RowCond::Not(c) => format!("(NOT {})", c.sql(columns, w, int, true)?),
            RowCond::Compare(a, op, b) => {
                let [x, y] = match (kind(a), kind(b)) {
                    (Some(RowKind::Whole), Some(RowKind::Whole)) if wide(a) || wide(b) => {
                        [side_wide(a)?, side_wide(b)?]
                    }
                    // (a whole number beside a decimal)
                    (Some(RowKind::Decimal), Some(RowKind::Whole)) if !w.wide_decimal.is_empty() => {
                        [side(a)?, format!("{}({}, 0)", w.wide_decimal, side(b)?)]
                    }
                    (Some(RowKind::Whole), Some(RowKind::Decimal)) if !w.wide_decimal.is_empty() => {
                        [format!("{}({}, 0)", w.wide_decimal, side(a)?), side(b)?]
                    }
                    _ => [side(a)?, side(b)?],
                };
                let odd = |e: &RowExpr| {
                    !w.nan.is_empty() && e.reads_column() && !matches!(kind(e), None | Some(RowKind::Whole))
                };
                // (a side that is NaN: no comparison holds but `<>`)
                let (is, not) = match op {
                    CmpOp::Ne => (" OR ", "="),
                    _ => (" AND ", "<>"),
                };
                let nans: String = match op {
                    CmpOp::Eq | CmpOp::Ne if odd(a) && odd(b) => format!("{is}({x}) {not} {}", w.nan),
                    CmpOp::Gt | CmpOp::Ge if odd(a) => format!("{is}({x}) {not} {}", w.nan),
                    CmpOp::Lt | CmpOp::Le if odd(b) => format!("{is}({y}) {not} {}", w.nan),
                    _ => String::new(),
                };
                let op = op.sql();
                if nans.is_empty() {
                    format!("{x} {op} {y}")
                } else {
                    format!("({x} {op} {y}{nans})")
                }
            }
            RowCond::In(e, v) if wide(e) => {
                let x = side_wide(e)?;
                let each: Vec<String> = v.iter().map(|n| format!("{x} = {}", wide_int(*n))).collect();
                let any = each.join(" OR ");
                if negated {
                    format!("({x} IS NOT NULL AND ({any}))")
                } else {
                    format!("({any})")
                }
            }
            RowCond::In(e, v) => {
                let list: Vec<String> = v.iter().map(i64::to_string).collect();
                let x = match kind(e) {
                    Some(RowKind::Decimal) if !w.wide_decimal.is_empty() => {
                        format!("{}({}, 38)", w.wide_decimal, side(e)?)
                    }
                    _ => side(e)?,
                };
                if negated {
                    format!("({x} IS NOT NULL AND {x} IN ({}))", list.join(", "))
                } else {
                    format!("{x} IN ({})", list.join(", "))
                }
            }
            RowCond::Texts(c, v) => {
                let c = columns
                    .iter()
                    .find(|x| x.name == *c)
                    .ok_or_else(|| format!("The column '{c}' of the table wasn't found."))?;
                let list: Vec<String> = v.iter().map(|t| (w.text)(t)).collect::<Result<_, _>>()?;
                let x = (w.text_column)(c);
                if negated {
                    format!(
                        "({} IS NOT NULL AND {x} IN ({}))",
                        (w.ident)(&c.name),
                        list.join(", ")
                    )
                } else {
                    format!("{x} IN ({})", list.join(", "))
                }
            }
            RowCond::NotNull(RowExpr::Column(c))
                if columns.iter().any(|x| x.name == *c && x.ty == RemoteType::Text) =>
            {
                format!("{} IS NOT NULL", (w.ident)(c))
            }
            RowCond::NotNull(RowExpr::Column(c)) if dated(c).is_some() => {
                format!(
                    "{} IS NOT NULL",
                    (w.date_column)(dated(c).ok_or("a date of the row")?)
                )
            }
            RowCond::NotNull(e) => format!("{} IS NOT NULL", side(e)?),
            RowCond::SameTexts(a, b) => {
                let text = |c: &String| -> Result<String, String> {
                    let of = columns.iter().find(|x| x.name == *c);
                    let of = of.ok_or_else(|| format!("The column '{c}' of the table wasn't found."))?;
                    let coalesce = (w.function)("COALESCE");
                    Ok(format!("{coalesce}({}, {})", (w.text_column)(of), (w.text)("")?))
                };
                format!("{} = {}", text(a)?, text(b)?)
            }
            RowCond::DateCmp(c, op, v) => {
                let c = dated(c).ok_or_else(|| format!("The column '{c}' of the table is no date."))?;
                format!("{} {} {}", (w.date_column)(c), op.sql(), (w.date)(v)?)
            }
            RowCond::TextCmp(c, op, t) => {
                let c = columns
                    .iter()
                    .find(|x| x.name == *c)
                    .ok_or_else(|| format!("The column '{c}' of the table wasn't found."))?;
                if *op == CmpOp::Ne {
                    return Err("a text comparison `<>` of the row".into());
                }
                format!("{} {} {}", (w.text_column)(c), op.sql(), (w.text)(t)?)
            }
        })
    }
}

/// The list function of an [`AggFn::Row`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListFn {
    /// `List.Sum`: null when no product is.
    Sum,
    /// `List.Min`.
    Min,
    /// `List.Max`.
    Max,
    /// `List.NonNullCount`.
    Count,
    /// `List.Median` of numbers: the mean of the middle two of an even count, null when there is
    /// no value (only with [`RowsFolding::median`], of a column of whole numbers).
    Median,
    /// `List.Average` of numbers, made in double precision, null when there is no value (only with
    /// [`RowsFolding::average`], of a column). Its last digit is the source's: the evaluator adds how
    /// far each value is from the first one.
    Average,
}

impl ListFn {
    /// The SQL aggregate of the same meaning: `SUM`, `MIN`, `MAX`, `COUNT`.
    pub fn sql(self) -> &'static str {
        match self {
            ListFn::Sum => "SUM",
            ListFn::Min => "MIN",
            ListFn::Max => "MAX",
            ListFn::Count => "COUNT",
            ListFn::Median => "MEDIAN",
            ListFn::Average => "AVG",
        }
    }
}

/// How a connector call failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectErrorKind {
    /// No or rejected credentials: fatal (`try` cannot catch it).
    Credentials,
    /// The source refused the query (SQL error, missing table): a catchable M
    /// `DataSource.Error`, as in Desktop.
    DataSource,
    /// The network or the service failed (timeouts, HTTP errors): fatal.
    Network,
    /// A size cap: fatal.
    Limit,
    /// A function, option or argument the connector does not support: fatal.
    Unsupported,
}

thread_local! {
    /// How the last connector call of this thread failed, until [`take_failure`].
    static FAILED: std::cell::Cell<Option<ConnectErrorKind>> = const { std::cell::Cell::new(None) };
}

/// Notes that a connector call failed so: the error of an evaluation does not tell a network that was down from
/// credentials that were refused.
pub(crate) fn note_failure(kind: ConnectErrorKind) {
    FAILED.with(|f| f.set(Some(kind)));
}

/// Takes to the thread that waits for an evaluation how the last connector call of the evaluation's own thread failed.
#[derive(Default)]
pub(crate) struct FailureRelay(std::sync::Mutex<Option<ConnectErrorKind>>);

impl FailureRelay {
    /// `f`, on the thread of the evaluation.
    pub(crate) fn within<T>(&self, f: impl FnOnce() -> T) -> T {
        let made = f();
        *self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = take_failure();
        made
    }

    /// Notes it on the thread that waited.
    pub(crate) fn arrived(&self) {
        if let Some(kind) = *self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) {
            note_failure(kind);
        }
    }
}

/// How the last connector call of this thread failed since this was last asked; `None`: none did.
pub fn take_failure() -> Option<ConnectErrorKind> {
    FAILED.with(std::cell::Cell::take)
}

/// A connector error. The message never carries a credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectError {
    pub kind: ConnectErrorKind,
    pub message: String,
}

impl ConnectError {
    pub fn new(kind: ConnectErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ConnectError {}

#[cfg(test)]
mod row_tests {
    use super::*;

    /// `q` a whole number, `p` a double, `a` a decimal, `s` a text, `d` a date.
    fn ty(c: &str) -> Option<RemoteType> {
        match c {
            "q" => Some(RemoteType::Int64),
            "p" => Some(RemoteType::Double),
            "a" => Some(RemoteType::Decimal),
            "s" => Some(RemoteType::Text),
            "d" => Some(RemoteType::Date),
            _ => None,
        }
    }

    fn c(n: &str) -> RowExpr {
        RowExpr::Column(n.into())
    }

    fn div(a: RowExpr, b: RowExpr) -> RowExpr {
        RowExpr::Div(Box::new(a), Box::new(b))
    }

    /// `if (q ?? 0) > 0 then a else b`.
    fn branches(a: RowExpr, b: RowExpr) -> RowExpr {
        let positive = RowCond::Compare(
            RowExpr::Coalesce(Box::new(c("q")), Box::new(RowExpr::Int(0))),
            CmpOp::Gt,
            RowExpr::Int(0),
        );
        RowExpr::If(Box::new(positive), Box::new(a), Box::new(b))
    }

    #[test]
    fn quotients_and_branches_keep_dax_types() {
        assert_eq!(div(c("q"), RowExpr::Int(2)).kind(&ty), Some(RowKind::Double));
        assert_eq!(branches(c("q"), c("p")).kind(&ty), Some(RowKind::Double));
        assert_eq!(branches(c("a"), c("a")).kind(&ty), Some(RowKind::Decimal));
        // one type for a choice of amounts and whole numbers
        assert_eq!(
            branches(c("a"), RowExpr::Int(0)).kind(&ty),
            Some(RowKind::Decimal)
        );
        // a Currency quotient or product by a double: the rounded ten-thousandths of a double
        let units = |e: RowExpr| RowExpr::Units(Box::new(e));
        let round = |e: RowExpr| RowExpr::Round(Box::new(e));
        let quotient = round(div(units(c("a")), c("q")));
        assert_eq!(quotient.kind(&ty), Some(RowKind::Decimal));
        assert_eq!(units(c("a")).kind(&ty), Some(RowKind::Double));
        // a decimal quotient (DAX rounds a Currency quotient to 4 places), a decimal beside a double in
        // branches, the units of a double, a rounded decimal, a rounding within a rounding (its SQL would grow fourfold
        // at each level)
        let folded: Vec<RowExpr> = [
            div(c("a"), RowExpr::Int(2)),
            div(c("q"), c("a")),
            branches(c("a"), c("p")),
            units(c("p")),
            round(c("a")),
            round(div(units(quotient.clone()), RowExpr::Int(2))),
        ]
        .into_iter()
        .filter(|e| e.kind(&ty).is_some())
        .collect();
        assert!(folded.is_empty(), "{folded:?}");
    }

    #[test]
    fn lists_under_not_are_never_null_and_divisions_by_values_are_null_for_0() {
        let columns: Vec<RemoteColumn> = ["q", "p", "a", "s", "d"]
            .iter()
            .filter_map(|n| {
                Some(RemoteColumn {
                    name: (*n).into(),
                    ty: ty(n)?,
                    comparable: true,
                    padded_text: false,
                    binary_collation: None,
                })
            })
            .collect();
        let ident = |c: &str| format!("\"{c}\"");
        let value = |c: &str, _: RemoteType, _: RowKind| format!("\"{c}\"");
        let real = |x: f64| format!("{x:e}");
        let units = |e: &str| format!("UNITS({e})");
        let whole = |e: &str| format!("WHOLE({e})");
        let text = |t: &str| Ok(format!("'{t}'"));
        let text_column = |c: &RemoteColumn| format!("\"{}\" COLLATE \"C\"", c.name);
        let w = RowSql {
            ident: &ident,
            value: &value,
            real: &real,
            double_product: "",
            units: &units,
            whole: &whole,
            ten_thousandth: "0.0001",
            function: &|f| f,
            text: &text,
            text_column: &text_column,
            date: &|v| match v {
                Literal::Date { year, month, day } => Ok(format!("{year}-{month:02}-{day:02}")),
                v => Err(format!("{v:?}")),
            },
            date_column: &|c: &RemoteColumn| format!("day({})", c.name),
            nan: "",
            wide_int: "",
            wide_decimal: "",
        };
        let not_listed = RowCond::Not(Box::new(RowCond::In(c("q"), vec![1, 2])));
        let e = RowExpr::Where(
            Box::new(not_listed),
            Box::new(RowExpr::Sum(vec![
                div(c("p"), c("q")),
                div(c("p"), RowExpr::Neg(Box::new(RowExpr::Int(4)))),
            ])),
        );
        let kind = e.kind(&ty);
        assert_eq!(kind, Some(RowKind::Double));
        let sql = e.sql(RowKind::Double, &columns, &w).unwrap();
        for want in [
            // SQL's `NOT (NULL IN (1, 2))` is NULL, which `CASE WHEN` takes as false
            "CASE WHEN (NOT (\"q\" IS NOT NULL AND \"q\" IN (1, 2))) THEN ",
            // a NULL for 0, never a division by 0; a constant divisor as it is
            "(1e0 * (\"p\") / NULLIF(\"q\", 0))",
            "(1e0 * (\"p\") / (-(4)))",
        ] {
            assert!(sql.contains(want), "{want}\n{sql}");
        }
        // a Currency quotient rounds the double of ten-thousandths half away from zero in exact
        // steps; a guard tests a value for null
        let rounded = RowExpr::Round(Box::new(div(RowExpr::Units(Box::new(c("a"))), c("q"))));
        assert_eq!(rounded.kind(&ty), Some(RowKind::Decimal));
        let q = "(1e0 * (UNITS(\"a\")) / NULLIF(\"q\", 0))";
        assert_eq!(
            rounded.sql(RowKind::Decimal, &columns, &w).unwrap(),
            format!(
                "(WHOLE(SIGN({q}) * (FLOOR(ABS({q})) + CASE WHEN ABS({q}) - FLOOR(ABS({q})) >= 5e-1 THEN 1 \
                 ELSE 0 END)) * 0.0001)"
            )
        );
        let guard = RowExpr::Where(Box::new(RowCond::NotNull(c("p"))), Box::new(RowExpr::Int(1)));
        assert_eq!(guard.kind(&ty), Some(RowKind::Whole));
        assert_eq!(
            guard.sql(RowKind::Whole, &columns, &w).unwrap(),
            "CASE WHEN \"p\" IS NOT NULL THEN (1) END"
        );
        // a list of texts: under a `NOT` never NULL either, so a NULL cell is kept as in M
        let texts = |c: &str| RowCond::Texts(c.into(), vec!["East".into(), "é".into()]);
        let e = RowExpr::Where(Box::new(RowCond::Not(Box::new(texts("s")))), Box::new(c("q")));
        assert_eq!(e.kind(&ty), Some(RowKind::Whole));
        assert_eq!(
            e.sql(RowKind::Whole, &columns, &w).unwrap(),
            "CASE WHEN (NOT (\"s\" IS NOT NULL AND \"s\" COLLATE \"C\" IN ('East', 'é'))) THEN \"q\" END"
        );
        // only of a text column
        let e = RowExpr::Where(Box::new(texts("q")), Box::new(c("q")));
        assert_eq!(e.kind(&ty), None);
        // a text column tested for null, its texts not compared
        let e = RowExpr::Where(Box::new(RowCond::NotNull(c("s"))), Box::new(c("q")));
        assert_eq!(e.kind(&ty), Some(RowKind::Whole));
        assert_eq!(
            e.sql(RowKind::Whole, &columns, &w).unwrap(),
            "CASE WHEN \"s\" IS NOT NULL THEN \"q\" END"
        );
        // a range of texts only behind its column's `<> null`, which it may sit under a `NOT` of
        let range = RowCond::And(vec![
            RowCond::TextCmp("s".into(), CmpOp::Ge, "A".into()),
            RowCond::TextCmp("s".into(), CmpOp::Le, "M".into()),
        ]);
        let guarded = RowCond::And(vec![
            RowCond::NotNull(c("s")),
            RowCond::Not(Box::new(range.clone())),
        ]);
        let e = RowExpr::Where(Box::new(RowCond::Not(Box::new(guarded))), Box::new(c("q")));
        assert_eq!(e.kind(&ty), Some(RowKind::Whole));
        assert_eq!(
            e.sql(RowKind::Whole, &columns, &w).unwrap(),
            "CASE WHEN (NOT (\"s\" IS NOT NULL AND (NOT (\"s\" COLLATE \"C\" >= 'A' AND \"s\" COLLATE \"C\" \
             <= 'M')))) THEN \"q\" END"
        );
        for bare in [
            range,
            RowCond::Or(vec![
                RowCond::NotNull(c("s")),
                RowCond::TextCmp("s".into(), CmpOp::Eq, "A".into()),
            ]),
        ] {
            assert_eq!(RowExpr::Where(Box::new(bare), Box::new(c("q"))).kind(&ty), None);
        }
        // a date only behind its column's `<> null` too
        let day = |op| {
            let (year, month, day) = (2024, 2, 29);
            RowCond::DateCmp("d".into(), op, Literal::Date { year, month, day })
        };
        let kept = |cond: RowCond| RowExpr::Where(Box::new(cond), Box::new(c("q")));
        assert_eq!(kept(day(CmpOp::Ge)).kind(&ty), None);
        let e = kept(RowCond::Not(Box::new(RowCond::And(vec![
            RowCond::NotNull(c("d")),
            day(CmpOp::Lt),
        ]))));
        assert_eq!(e.kind(&ty), Some(RowKind::Whole));
        assert_eq!(
            e.sql(RowKind::Whole, &columns, &w).unwrap(),
            "CASE WHEN (NOT (day(d) IS NOT NULL AND day(d) < 2024-02-29)) THEN \"q\" END"
        );
        assert_eq!(AggFn::Row(ListFn::Sum, e).dates().len(), 1);
        // the number of each text, those of one number together, that of the others left out
        let rank = |texts: &[(&str, i64)]| RowExpr::Rank {
            column: "s".into(),
            of: texts.iter().map(|(t, n)| (t.to_string(), *n)).collect(),
            other: 0,
        };
        let e = rank(&[("East", 2), ("West", 1), ("east", 2), ("", 0)]);
        assert_eq!(e.kind(&ty), Some(RowKind::Whole));
        assert_eq!(
            e.sql(RowKind::Whole, &columns, &w).unwrap(),
            "CASE WHEN \"s\" COLLATE \"C\" IN ('West') THEN (1) WHEN \"s\" COLLATE \"C\" IN ('East', 'east') THEN (2) \
             ELSE (0) END"
        );
        assert_eq!(rank(&[]).sql(RowKind::Whole, &columns, &w).unwrap(), "(0)");
        let e = kept(RowCond::Not(Box::new(RowCond::SameTexts("s".into(), "s".into()))));
        assert_eq!(e.kind(&ty), Some(RowKind::Whole));
        assert_eq!(
            e.sql(RowKind::Whole, &columns, &w).unwrap(),
            "CASE WHEN (NOT COALESCE(\"s\" COLLATE \"C\", '') = COALESCE(\"s\" COLLATE \"C\", '')) THEN \"q\" END"
        );
        // long lists are counted apart from the parts, up to a cap of their own
        let list = |n: usize| kept(RowCond::Texts("s".into(), vec!["x".into(); n]));
        assert_eq!(list(MAX_ROW_CONSTANTS).kind(&ty), Some(RowKind::Whole));
        assert_eq!(list(MAX_ROW_CONSTANTS + 1).kind(&ty), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A moment with digits below the millisecond comes apart into what it was made of, one without has its one form,
    /// and a constant, which has none, is compared with it as M compares the two.
    #[test]
    fn a_finer_moment_is_the_moment_and_its_digits() {
        assert_eq!(ticks_below("12:00:00.1234567"), 4567);
        assert_eq!(ticks_below("2026-01-05 12:00:00.12345678901Z"), 4567);
        assert_eq!(ticks_below("12:00:00.12345+01:00"), 4500);
        assert_eq!(ticks_below("12:00:00.12"), 0);
        assert_eq!(ticks_below("12:00:00"), 0);
        let day = |millis| RemoteValue::DateTime {
            year: 2026,
            month: 1,
            day: 5,
            millis,
        };
        let zoned = RemoteValue::DateTimeZone {
            year: 2026,
            month: 1,
            day: 5,
            millis: 1,
            offset_minutes: -90,
        };
        for whole in [day(86_399_999), zoned, RemoteValue::Time { millis: 7 }] {
            assert_eq!(whole.clone().finer(0), whole);
            assert_eq!(whole.coarse(), None);
            assert_eq!(whole.clone().finer(4567).coarse(), Some((whole, 4567)));
        }
        assert_eq!(RemoteValue::Int(3).finer(5), RemoteValue::Int(3));
        let keeps = |op, millis| {
            let value = Literal::DateTime {
                year: 2026,
                month: 1,
                day: 5,
                millis,
                offset_minutes: None,
            };
            let column = "At".to_string();
            Pred::Compare { column, op, value }.holds(&|_| Some(day(500).finer(1)))
        };
        assert_eq!(keeps(CmpOp::Gt, 500), Some(true));
        assert_eq!(keeps(CmpOp::Eq, 500), Some(false));
        assert_eq!(keeps(CmpOp::Lt, 501), Some(true));
    }
}
