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

pub use crate::m::{ColumnChunk, ColumnChunks, Handed, ValueWriter};

/// A connector family the caller explicitly allowed (`--allow-connector databricks`).
pub trait Connector: Send + Sync {
    /// The name the caller allows it by (`databricks`).
    fn name(&self) -> &'static str;
    /// Whether the M function `function` (`DatabricksMultiCloud.Catalogs`) is this connector's.
    fn handles(&self, function: &str) -> bool;
    /// One call of `function` with its evaluated arguments: a navigation root. No network
    /// access is needed here (arguments are checked, the connection is opened lazily).
    fn open(&self, function: &str, args: &[Arg]) -> Result<Box<dyn Source>, ConnectError>;
    /// Whether the M function `function` returns a binary value (`Web.Contents`) rather than a
    /// navigation root: the evaluator then calls [`Connector::contents`] instead of `open`.
    fn returns_binary(&self, function: &str) -> bool {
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
}

/// The navigation tree and queries behind one connector call. Used from one evaluation thread.
pub trait Source {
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
    /// The columns of the table at `path` (for folding decisions), in table order.
    fn columns(&mut self, path: &[String]) -> Result<Vec<RemoteColumn>, ConnectError>;
    /// Runs a query; at most `max_rows` rows (more is [`ConnectErrorKind::Limit`]).
    fn fetch(&mut self, query: &RemoteQuery, max_rows: usize) -> Result<RemoteRows, ConnectError>;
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
    /// Whether [`RemoteQuery::group`] may be set (the evaluator folds `Table.Group` only then).
    fn folds_group(&self) -> bool {
        false
    }
    /// Whether a [`Grouping`] may hold [`AggFn::Row`] (only when [`Source::folds_group`]): first
    /// products of columns, now any [`RowExpr`].
    fn folds_products(&self) -> bool {
        false
    }
    /// Whether [`RemoteQuery::joins`] may be set: the evaluator folds a left outer join of two
    /// tables of the same connector call (same function, same arguments) only then.
    fn folds_join(&self) -> bool {
        false
    }
    /// Whether the connector call itself is a table (a native query, `Sql.Database(…, [Query =
    /// …])`) rather than a navigation table: its rows are [`Source::fetch`] of an empty `table`
    /// path, and nothing folds into it.
    fn root_is_table(&self) -> bool {
        false
    }
    /// The text [`Source::fetch`] would send for `query` (a SQL statement, a URL), without
    /// running it: Power Query's *View native query*. Looking a table up may still read the
    /// source's metadata. `Ok(None)`: the connector cannot show it.
    fn native(&mut self, query: &RemoteQuery) -> Result<Option<String>, ConnectError> {
        let _ = query;
        Ok(None)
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
    Text(String),
    /// The bytes of a binary value (a request body).
    Binary(Vec<u8>),
    /// Field names and values, in order (an options record).
    Record(Vec<(String, Arg)>),
    List(Vec<Arg>),
    /// Any other value, by its M type name.
    Other(&'static str),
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
    Binary(Vec<u8>),
    /// A binary value read only when it is used (a file of a SharePoint folder).
    Content(Lazy<dyn LazyContent>),
    /// A table read only when it is used (a subfolder, a list's items): a table of its own that
    /// folds nothing.
    Rows(Lazy<dyn LazyRows>),
    /// A record (field names and values, in order).
    Record(Vec<(String, RemoteValue)>),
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
    /// `List.Contains({values}, [column])`: the cell equals one of `values` (none is null, so a
    /// null cell never matches; at least one value).
    In {
        column: String,
        values: Vec<Literal>,
    },
}

/// A key of a folded `Table.Sort`: a column and whether it sorts descending. Nulls come first
/// ascending and last descending, as in M.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortKey {
    pub column: String,
    pub descending: bool,
}

/// What the evaluator asks a connector for: the table at `table` (navigation names from the
/// root), only `columns` (in that order; `None`: all, in table order), the rows where every
/// `filter` holds, ordered by `sort` (empty: the source's order; set only when
/// [`Source::folds_sort`]), at most `limit` rows (taken after the sort).
///
/// With `group` (set only when [`Source::folds_group`], and then with no `sort` and no
/// `limit`), the rows where every `filter` holds are grouped instead: one row per group, the
/// key columns then the aggregates, in order; `columns` only says which columns the grouping may
/// read.
///
/// With `joins` (set only when [`Source::folds_join`], and then with no `sort` and no `limit`),
/// each join adds columns to the rows of `table` before `filter` and `group` apply, which may
/// then name the added columns; `columns` still lists the columns of `table` the rows keep.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteQuery {
    pub table: Vec<String>,
    pub columns: Option<Vec<String>>,
    pub filter: Vec<Pred>,
    pub sort: Vec<SortKey>,
    pub limit: Option<u64>,
    pub group: Option<Grouping>,
    pub joins: Vec<Join>,
}

impl RemoteQuery {
    /// The columns the row expressions of [`RemoteQuery::group`] may read: none when it has no
    /// [`AggFn::Row`]; else the columns of `table`, then each join's added columns under their
    /// new names, as `source` gives them ([`Source::columns`]).
    pub fn row_columns(&self, source: &mut dyn Source) -> Result<Vec<RemoteColumn>, ConnectError> {
        let rows = self
            .group
            .as_ref()
            .is_some_and(|g| g.aggregates.iter().any(|a| matches!(a.function, AggFn::Row(..))));
        if !rows {
            return Ok(Vec::new());
        }
        let mut out = source.columns(&self.table)?;
        for j in &self.joins {
            let cols = source.columns(&j.table)?;
            for (c, n) in &j.columns {
                if let Some(col) = cols.iter().find(|x| x.name == *c) {
                    let mut col = col.clone();
                    col.name.clone_from(n);
                    out.push(col);
                }
            }
        }
        Ok(out)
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

/// Most nodes of a [`RowExpr`] (its columns, constants and operators, conditions included).
pub const MAX_ROW_NODES: usize = 32;

/// The value of an [`AggFn::Row`] for one row, in **M semantics** over the row's columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowExpr {
    /// `[c]`.
    Column(String),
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
}

/// A condition of a [`RowExpr::Where`], in M semantics; it is never null.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowCond {
    /// `a and b and …`.
    And(Vec<RowCond>),
    /// `a op b`, neither side ever null (a constant, a `x ?? constant`, or made of them).
    Compare(RowExpr, CmpOp, RowExpr),
    /// `List.Contains({n1, n2, …}, e)` of whole-number constants: false for a null `e`.
    In(RowExpr, Vec<i64>),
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
}

impl RowExpr {
    /// The number of nodes of `self`.
    pub fn nodes(&self) -> usize {
        match self {
            RowExpr::Column(_) | RowExpr::Int(_) | RowExpr::Real(_) => 1,
            RowExpr::Neg(e) => 1 + e.nodes(),
            RowExpr::Mul(a, b) | RowExpr::Coalesce(a, b) => 1 + a.nodes() + b.nodes(),
            RowExpr::Sum(v) => 1 + v.iter().map(RowExpr::nodes).sum::<usize>(),
            RowExpr::Where(c, e) => 1 + c.nodes() + e.nodes(),
        }
    }

    /// The kind of the value, `None` when the expression is not one the source computes as the
    /// model does: a column that is not a number (`ty` gives the columns' types), a decimal with
    /// a double (DAX rounds a decimal by a double to 4 places), two decimals multiplied (a double
    /// in DAX), an invalid condition, or more than [`MAX_ROW_NODES`] nodes.
    pub fn kind(&self, ty: &dyn Fn(&str) -> Option<RemoteType>) -> Option<RowKind> {
        if self.nodes() > MAX_ROW_NODES {
            return None;
        }
        self.kind_of(ty)
    }

    fn kind_of(&self, ty: &dyn Fn(&str) -> Option<RemoteType>) -> Option<RowKind> {
        match self {
            RowExpr::Column(c) => RowKind::of_type(ty(c)?),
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
                c.valid(ty)?;
                e.kind_of(ty)
            }
        }
    }

    /// Whether the value is never null: a constant, or a coalesce or negation of one.
    fn never_null(&self) -> bool {
        match self {
            RowExpr::Int(_) | RowExpr::Real(_) => true,
            RowExpr::Neg(e) => e.never_null(),
            RowExpr::Coalesce(a, b) => a.never_null() || b.never_null(),
            RowExpr::Mul(a, b) => a.never_null() && b.never_null(),
            RowExpr::Sum(v) => v.iter().any(RowExpr::never_null),
            RowExpr::Column(_) | RowExpr::Where(..) => false,
        }
    }

    /// The SQL of the value, of kind `kind` ([`RowExpr::kind`]), over `columns`: a sum is
    /// `CASE WHEN every term IS NULL THEN NULL ELSE COALESCE(term, 0) + … END`, a condition
    /// `CASE WHEN … THEN e END`, a product of doubles starts with `double_product`. Whole
    /// constants are written as they are and a condition's columns without casts.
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
                let values: Vec<String> = terms.iter().map(|t| format!("COALESCE({t}, 0)")).collect();
                format!(
                    "CASE WHEN {} THEN NULL ELSE {} END",
                    nulls.join(" AND "),
                    values.join(" + ")
                )
            }
            RowExpr::Coalesce(a, b) => format!(
                "COALESCE({}, {})",
                a.write(kind, columns, w, int)?,
                b.write(kind, columns, w, int)?
            ),
            RowExpr::Where(c, e) => format!(
                "CASE WHEN {} THEN {} END",
                c.sql(columns, w, int)?,
                e.write(kind, columns, w, int)?
            ),
        })
    }
}

impl RowCond {
    fn nodes(&self) -> usize {
        match self {
            RowCond::And(v) => 1 + v.iter().map(RowCond::nodes).sum::<usize>(),
            RowCond::Compare(a, _, b) => 1 + a.nodes() + b.nodes(),
            RowCond::In(e, v) => 1 + e.nodes() + v.len(),
        }
    }

    /// `Some` when every comparison is of numbers never null and every list is of whole numbers.
    fn valid(&self, ty: &dyn Fn(&str) -> Option<RemoteType>) -> Option<()> {
        match self {
            RowCond::And(v) => {
                for c in v {
                    c.valid(ty)?;
                }
                (!v.is_empty()).then_some(())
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
        }
    }

    /// The SQL of the condition, each side of a comparison never null: its columns as they are
    /// (a comparison of numbers needs no cast), or, with `int` ([`RowExpr::sql_typed`]), cast
    /// as in a value of the side's kind.
    fn sql(
        &self,
        columns: &[RemoteColumn],
        w: &RowSql<'_>,
        int: Option<&dyn Fn(i64) -> String>,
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
        Ok(match self {
            RowCond::And(v) => {
                let parts: Vec<String> = v
                    .iter()
                    .map(|c| c.sql(columns, w, int))
                    .collect::<Result<_, _>>()?;
                format!("({})", parts.join(" AND "))
            }
            RowCond::Compare(a, op, b) => {
                let op = match op {
                    CmpOp::Eq => "=",
                    CmpOp::Ne => "<>",
                    CmpOp::Lt => "<",
                    CmpOp::Le => "<=",
                    CmpOp::Gt => ">",
                    CmpOp::Ge => ">=",
                };
                format!("{} {op} {}", side(a)?, side(b)?)
            }
            RowCond::In(e, v) => {
                let list: Vec<String> = v.iter().map(i64::to_string).collect();
                format!("{} IN ({})", side(e)?, list.join(", "))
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
}

impl ListFn {
    /// The SQL aggregate of the same meaning: `SUM`, `MIN`, `MAX`, `COUNT`.
    pub fn sql(self) -> &'static str {
        match self {
            ListFn::Sum => "SUM",
            ListFn::Min => "MIN",
            ListFn::Max => "MAX",
            ListFn::Count => "COUNT",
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
