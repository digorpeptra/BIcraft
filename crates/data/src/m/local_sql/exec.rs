//! The evaluator of the local SQL subset: resolves names against the tables and views of a
//! database ([`Catalog`]), joins, filters, groups, orders and limits rows, and gives the result
//! as an M table; within the evaluation's row cap and step budget
//! (docs/formats/local-sql.md, *Evaluation*).
//!
//! Role: evaluate sql query

use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::ast::{
    AggMods, BinOp, Expr, Frame, FrameBound, FrameExclude, FrameUnit, IntervalUnit, Item, Join, OrderItem,
    Query, Select, SetOp, TableRef, Window,
};
use super::collate::{Coll, explicit};
use super::funcs::Calendar;
use super::parts::{self, Part};
use super::store::{self, Column, Different, Placed, Store};
use super::val::{self, Fold, IntTy, Key, Op, VRes, Val, int64};
use super::{Dialect, funcs, parse_view, printf, refused};
use crate::m::cols::{Cell as Held, Joined, NONE, Rows};
use crate::m::decimal::Dec;
use crate::m::eval::{Interp, TICKS_PER_DAY};
use crate::m::lib::duckdb::TICKS_PER_US;
use crate::m::lib::parquet::{UNIX_DAY, ranged};
use crate::m::lib::table::{col, make, make_rows};
use crate::m::value::{Facet, Kind, MType, Num, Res, Table, Value, err, unsupported};

#[path = "matching.rs"]
mod matching;
#[path = "recursive.rs"]
mod recursive;
#[path = "stream.rs"]
mod stream;
#[cfg(test)]
pub(crate) use stream::streamed;
pub(crate) use stream::{query_table, view_table};

use matching::Matches;

/// Rows kept beyond those a `LIMIT` asks for before the first of them are sorted out.
const SORTED_AT_ONCE: usize = 4096;

/// The deepest nesting of views in views.
pub const MAX_VIEW_DEPTH: usize = 16;
/// The most views one statement expands, nested or not.
pub const MAX_VIEW_EXPANSIONS: usize = 256;
/// The deepest nesting of queries run inside queries (views, subqueries, `WITH` queries).
pub const MAX_QUERY_NESTING: usize = 32;

/// A column of a relation: its name, its M type when the column is passed through, its SQLite
/// affinity (`i`, `r`, `n`, `t`, `b`, or ` ` for none) and its DuckDB type family.
#[derive(Debug, Clone)]
pub(crate) struct ColMeta {
    pub name: Rc<str>,
    pub ty: MType,
    /// Whether `ty` is a source column's type passed through (else it comes from the values).
    pub typed: bool,
    pub aff: char,
    pub fam: Fam,
    /// A DuckDB integer column's declared type, which holds even where the column is NULL.
    pub int: Option<IntTy>,
    /// The digits after the point of a DuckDB `DECIMAL` column, where they are known.
    pub dec: Option<u8>,
    /// A DuckDB expression without `AS` whose name BIcraft does not reproduce: the construct
    /// that keeps it from it (`Odbc.Query` refuses it; a view names it).
    pub unnamed: Option<Rc<str>>,
    /// The collation SQLite compares its text by: a table column's own, or the one an
    /// expression's `COLLATE` gives it; `None` for an expression without one.
    pub coll: Option<Coll>,
    /// The right side's copy of a `USING` column: named only with its table, and left out of `*`.
    pub merged: bool,
    /// It holds the values of the other table of a join too, for the rows its own table has none for.
    pub filled: bool,
}

/// Rows and their columns.
#[derive(Debug, Clone)]
pub(crate) struct Rel {
    pub cols: Vec<ColMeta>,
    pub rows: Store,
}

/// A table of the database, as the catalog names it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct TableKey {
    pub schema: String,
    pub name: String,
}

/// A view of the database: its statement and the column names the database recorded.
#[derive(Debug, Clone)]
pub(crate) struct ViewDef {
    pub schema: String,
    pub name: String,
    pub sql: String,
    pub columns: Vec<String>,
}

pub(crate) enum Found {
    Table(TableKey),
    View(ViewDef),
}

/// The rows of a table read one after the other.
pub(crate) type RowsOf<'c> = Box<dyn Iterator<Item = Res<Vec<Val>>> + 'c>;

/// The tables and views of one database file.
pub(crate) trait Catalog {
    fn dialect(&self) -> Dialect;
    /// The table or view `t` names, in its schema when it names one, else as an unqualified name
    /// seen from `scope` (the schema of the view being expanded, `None` at the top).
    fn find(&self, t: &TableRef, scope: Option<&str>) -> Res<Found>;
    /// A table's rows (within the row cap) and columns.
    fn read(&self, interp: &mut Interp, key: &TableKey) -> Res<Rel>;
    /// The columns of a table whose rows [`Catalog::rows`] reads one after the other.
    fn columns(&self, _: &TableKey) -> Option<Vec<ColMeta>> {
        None
    }
    /// The rows of such a table, as [`Catalog::read`] gives them.
    fn rows(&self, _: &TableKey) -> Option<RowsOf<'_>> {
        None
    }
}

/// A DuckDB type family, for the checks DuckDB's binder makes (SQLite values have none).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fam {
    /// SQLite: any storage class.
    Any,
    Null,
    Int,
    Float,
    Double,
    Dec,
    Text,
    /// A string literal, which DuckDB casts to the type it is compared with.
    StrLit,
    Bool,
    Date,
    Time,
    Ts,
    TsTz,
    Blob,
    Interval,
    Other,
}

impl Fam {
    fn numeric(self) -> bool {
        matches!(self, Fam::Int | Fam::Float | Fam::Double | Fam::Dec)
    }
    fn text(self) -> bool {
        matches!(self, Fam::Text | Fam::StrLit)
    }
    fn name(self) -> &'static str {
        match self {
            Fam::Any => "any",
            Fam::Null => "NULL",
            Fam::Int => "integer",
            Fam::Float => "FLOAT",
            Fam::Double => "DOUBLE",
            Fam::Dec => "DECIMAL",
            Fam::Text | Fam::StrLit => "VARCHAR",
            Fam::Bool => "BOOLEAN",
            Fam::Date => "DATE",
            Fam::Time => "TIME",
            Fam::Ts => "TIMESTAMP",
            Fam::TsTz => "TIMESTAMP WITH TIME ZONE",
            Fam::Blob => "BLOB",
            Fam::Interval => "INTERVAL",
            Fam::Other => "nested or other",
        }
    }
}

fn refuse<T>(what: impl std::fmt::Display) -> Res<T> {
    unsupported(refused(what).0)
}

fn fail<T>(message: String) -> Res<T> {
    err("DataSource.Error", message)
}

fn v<T>(r: VRes<T>) -> Res<T> {
    r.or_else(fail)
}

impl<'a> Cx<'a> {
    fn new(interp: &'a mut Interp, cat: &'a dyn Catalog) -> Self {
        Cx {
            interp: RefCell::new(interp),
            cat,
            d: cat.dialect(),
            expansions: Cell::new(0),
            nest: Cell::new(0),
            cache: RefCell::new(HashMap::new()),
            views: RefCell::new(HashMap::new()),
            env: Cell::new(None),
            frames: Cell::new(None),
        }
    }
}

/// Runs a statement's query against a database.
pub(crate) fn run_query(interp: &mut Interp, cat: &dyn Catalog, q: &Query) -> Res<Rel> {
    let cx = Cx::new(interp, cat);
    let rel = cx.query(q, None, 0, false)?;
    if let Some((c, why)) = rel.cols.iter().find_map(|c| Some((c, c.unnamed.as_ref()?))) {
        return refuse(format!(
            "naming a DuckDB result column without AS that holds {why} (`{}`: name it with AS)",
            c.name
        ));
    }
    Ok(rel)
}

/// Runs a view.
pub(crate) fn run_view(interp: &mut Interp, cat: &dyn Catalog, view: &ViewDef) -> Res<Rel> {
    let cx = Cx::new(interp, cat);
    Ok(Rc::unwrap_or_clone(cx.view(view, 0)?))
}

/// A relation as an M table: each column typed by its source column when it passes one
/// through, else by its values.
pub(crate) fn to_table(interp: &mut Interp, rel: Rel) -> Res<Rc<Table>> {
    let columns = rel
        .cols
        .iter()
        .map(|c| col(Rc::clone(&c.name), c.ty.clone()))
        .collect();
    let table = if interp.by_rows {
        let mut rows = Vec::with_capacity(rel.rows.len());
        for r in rel.rows.iter() {
            interp.tick(r.len().max(1) as u64)?;
            rows.push(r.into_iter().map(m_value).collect::<Res<Vec<_>>>()?);
        }
        make(interp, columns, rows)?
    } else {
        let count = rel.rows.len();
        interp.tick((rel.cols.len().max(1) as u64).saturating_mul(count as u64))?;
        let mut cols = Vec::with_capacity(rel.cols.len());
        for of in rel.rows.into_columns() {
            let mut col = Joined::with_capacity(count);
            for row in 0..count {
                match of.text(row) {
                    Some(t) => col.push_cell(&Held::Text(Cow::Borrowed(t))),
                    None => stream::push(&mut col, &of.get(row))?,
                }
            }
            cols.push(col);
        }
        make_rows(interp, columns, Rows::of_joined(count, cols))?
    };
    match table {
        Value::Table(t) => Ok(t),
        other => crate::m::lib::conv_err(&other, "Table"),
    }
}

/// A value as M.
pub(crate) fn m_value(v: Val) -> Res<Value> {
    let ticks = |us: i64| {
        us.checked_mul(TICKS_PER_US)?
            .checked_add(UNIX_DAY * TICKS_PER_DAY)
    };
    Ok(match v {
        Val::Null => Value::Null,
        Val::Int(i, ..) => Value::Number(Num::int(i)),
        Val::Real(f) => Value::num(f),
        Val::Float(f) => Value::num(f64::from(f)),
        Val::Dec(x, s) => match Dec::from_parts(x.unsigned_abs(), u32::from(s), x < 0) {
            Some(d) => Value::dec(d),
            None => Value::num(x as f64 / 10f64.powi(i32::from(s))),
        },
        Val::Text(t) => Value::Text(t),
        Val::Blob(b) => Value::bytes(b.to_vec()),
        Val::Bool(b) => Value::Logical(b),
        Val::Date(d) => ranged(Value::Date(i64::from(d) + UNIX_DAY))?,
        Val::Time(us) if (0..TICKS_PER_DAY / TICKS_PER_US).contains(&us) => Value::Time(us * TICKS_PER_US),
        Val::Ts(us) => match ticks(us) {
            Some(t) => ranged(Value::DateTime(t))?,
            None => Value::Null,
        },
        Val::TsTz(us) => match ticks(us) {
            Some(t) => ranged(Value::DateTimeZone(t, 0))?,
            None => Value::Null,
        },
        Val::Time(_) => Value::Null,
        // an interval's length, a month counted as 30 days, as a column of them loads
        Val::Interval([months, days, micros]) => match (i32::try_from(months), i32::try_from(days)) {
            (Ok(months), Ok(days)) => {
                crate::m::lib::duckdb::m_value(bicraft_duckdb::Value::Interval { months, days, micros })?
            }
            _ => Value::Null,
        },
        Val::Other(v, _) => v,
    })
}

/// The M type of a computed column, from its values: one kind of value gives that kind's type,
/// several (or none) `any`.
fn infer_type(rows: &Store, i: usize, d: Dialect) -> MType {
    let mut seen = Inferred::default();
    let held = rows.column(i).map(Column::samples).unwrap_or_default();
    held.iter().for_each(|v| seen.add(v));
    seen.finish(d)
}

/// What [`infer_type`] knows of the values met so far.
#[derive(Default)]
struct Inferred {
    /// The first value that is not NULL, for its kind; a text or a blob is not kept.
    first: Option<Val>,
    widest: Option<IntTy>,
    /// Values of several kinds, or of one BIcraft does not compute with.
    mixed: bool,
}

impl Inferred {
    fn add(&mut self, v: &Val) {
        match v {
            Val::Null => return,
            Val::Other(..) => self.mixed = true,
            Val::Int(_, t, _) => {
                self.widest = Some(self.widest.map_or(*t, |w| IntTy::combine(w, *t)));
            }
            _ => {}
        }
        match &self.first {
            Some(first) => self.mixed |= std::mem::discriminant(first) != std::mem::discriminant(v),
            None => {
                self.first = Some(match v {
                    Val::Text(_) => Val::Text(Rc::from("")),
                    Val::Blob(_) => Val::Blob(Rc::from([])),
                    v => v.clone(),
                });
            }
        }
    }

    fn finish(self, d: Dialect) -> MType {
        let Some(first) = self.first.filter(|_| !self.mixed) else {
            return MType::any();
        };
        match first {
            Val::Null | Val::Other(..) => MType::any(),
            Val::Int(..) => match self.widest {
                Some(w) if d == Dialect::Duckdb => int_type(w),
                _ => MType::facet(Kind::Number, Facet::Int64),
            },
            Val::Real(_) if d == Dialect::Duckdb => MType::facet(Kind::Number, Facet::Double),
            Val::Real(_) => MType::prim(Kind::Number),
            Val::Float(_) => MType::facet(Kind::Number, Facet::Single),
            Val::Dec(..) => MType::facet(Kind::Number, Facet::Decimal),
            Val::Text(_) => MType::prim(Kind::Text),
            Val::Blob(_) => MType::prim(Kind::Binary),
            Val::Bool(_) => MType::prim(Kind::Logical),
            Val::Date(_) => MType::prim(Kind::Date),
            Val::Time(_) => MType::prim(Kind::Time),
            Val::Ts(_) => MType::prim(Kind::DateTime),
            Val::TsTz(_) => MType::prim(Kind::DateTimeZone),
            Val::Interval(_) => MType::prim(Kind::Duration),
        }
    }
}

/// The M type of a DuckDB integer type, as the DuckDB tables give it.
fn int_type(t: IntTy) -> MType {
    let f = match (t.bits, t.signed) {
        (8, true) => Facet::Int8,
        (16, true) => Facet::Int16,
        (32, true) | (16, false) => Facet::Int32,
        (64, true) | (32, false) => Facet::Int64,
        (8, false) => Facet::Byte,
        _ => return MType::prim(Kind::Number),
    };
    MType::facet(Kind::Number, f)
}

/// A bound expression: names resolved to column positions, functions and literals checked.
#[derive(Debug, Clone)]
enum B {
    Lit(Val),
    Col(usize),
    Neg(Box<B>),
    Not(Box<B>),
    Arith(Op, Box<B>, Box<B>),
    Concat(Box<B>, Box<B>),
    Cmp(BinOp, Box<B>, Box<B>, Coerce),
    And(Box<B>, Box<B>),
    Or(Box<B>, Box<B>),
    IsNull(Box<B>, bool),
    In(Box<B>, Vec<(B, Coerce)>, bool),
    Between(Box<B>, Box<B>, Box<B>, Coerce, Coerce, bool),
    Like(Box<B>, Box<B>, Fold, Option<char>, bool),
    /// A DuckDB `DECIMAL` at the scale all its values have (a CASE's, a COALESCE's).
    Scaled(Box<B>, u8),
    Case(Option<Box<B>>, Vec<(B, B, Coerce)>, Option<Box<B>>, Fam),
    Cast(Box<B>, String, Vec<u32>),
    /// A text as its collation compares it (sorting and grouping).
    Fold(Box<B>, Coll),
    Func(Func, Vec<B>, Fam),
    /// An aggregate's value in the current group.
    Agg(usize),
    /// A GROUP BY expression's value in the current group.
    Key(usize),
    /// A subquery as a value, after `IN` or in `EXISTS`.
    Sub(Rc<SubPlan>),
    /// DuckDB's arithmetic on dates, timestamps and intervals.
    Calendar(Calendar, Box<B>, Box<B>),
    /// DuckDB's `INTERVAL amount unit`.
    Interval(Box<B>, IntervalUnit),
}

/// What a subquery gives its expression.
#[derive(Debug)]
enum SubKind {
    /// Its one value (NULL for no row).
    Scalar,
    Exists,
    /// `x [NOT] IN (query)`: `x`, the comparison's affinities, `NOT`.
    In(B, Coerce, bool),
}

/// A subquery bound in its expression: the query, the columns of the query holding it (which a
/// correlated subquery names), and its result once run when it names none of them.
#[derive(Debug)]
struct SubPlan {
    kind: SubKind,
    query: Rc<Query>,
    scope: Rc<OwnedScope>,
    view: Option<String>,
    depth: usize,
    correlated: bool,
    once: RefCell<Option<Rc<Rel>>>,
    /// Its values, once `IN` looked one up among them.
    values: RefCell<Option<Rc<Listed>>>,
}

/// The values of a subquery after `IN`, found by what equals them.
#[derive(Debug)]
struct Listed {
    held: Store,
    index: Different,
    /// Their kinds ([`val::compare_class`]), and whether one is NULL.
    classes: u16,
    nulls: bool,
}

/// Fewest rows of a subquery worth it.
const LISTED: usize = if cfg!(test) { 2 } else { 16 };

/// A scope's relations as owned data: qualifier, columns, offset in the row.
type OwnedScope = Vec<(String, Vec<ColMeta>, usize)>;

/// The row of an enclosing query that a correlated subquery sees, and the enclosing frames.
struct OuterFrame {
    scope: Rc<OwnedScope>,
    row: Vec<Val>,
    /// The enclosing query is an aggregate one: its rows are groups, refused to subqueries.
    grouped: bool,
    /// Whether a name was found here (the subquery is correlated).
    used: Cell<bool>,
    parent: Option<Rc<OuterFrame>>,
}

/// A `WITH` query in reach: its definition, what it sees, and its rows once run.
struct CteEnv {
    name: String,
    columns: Vec<String>,
    query: Rc<Query>,
    view: Option<String>,
    depth: usize,
    frames: Option<Rc<OuterFrame>>,
    parent: Option<Rc<CteEnv>>,
    rel: RefCell<Option<Rc<Rel>>>,
    /// Its query is running: a name that finds it is its own.
    busy: Cell<bool>,
    /// It may name itself.
    recursive: bool,
    /// The rows its own name stands for while its last part runs.
    turn: RefCell<Option<Rc<Rel>>>,
}

impl CteEnv {
    /// Gives the columns the names listed after the query's.
    fn name_columns(&self, rel: &mut Rel) -> Res<()> {
        if self.columns.is_empty() {
            return Ok(());
        }
        if self.columns.len() != rel.cols.len() {
            return fail(format!(
                "The WITH query `{}` names {} columns but its query gives {}.",
                self.name,
                self.columns.len(),
                rel.cols.len()
            ));
        }
        for (col, n) in rel.cols.iter_mut().zip(&self.columns) {
            col.name = Rc::from(n.as_str());
            col.unnamed = None;
        }
        Ok(())
    }
}

/// A window function bound in a query's result: its function, arguments, partition, order and
/// frame. Its values are computed for every row before the results, at `slot` in the row.
#[derive(Debug)]
struct WinSpec {
    f: WinFn,
    args: Vec<B>,
    partition: Vec<B>,
    order: Vec<(B, bool, Option<bool>)>,
    frame: Frame,
    fam: Fam,
    /// The rows an aggregate's `FILTER` keeps.
    filter: Option<B>,
    /// The collation `MIN` and `MAX` compare by.
    coll: Coll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WinFn {
    RowNumber,
    Rank,
    DenseRank,
    Ntile,
    Lag,
    Lead,
    FirstValue,
    LastValue,
    Agg(AggFn),
}

impl WinSpec {
    /// The expressions it reads the rows by.
    fn exprs(&self) -> impl Iterator<Item = &B> {
        let order = self.order.iter().map(|(b, ..)| b);
        (self.args.iter().chain(&self.partition).chain(order)).chain(&self.filter)
    }
}

/// An expression read from rows held, the columns it reads and room for a row of them.
struct Read<'b> {
    b: &'b B,
    columns: Vec<usize>,
    row: RefCell<Vec<Val>>,
}

impl<'b> Read<'b> {
    fn new(b: &'b B, width: usize) -> Self {
        Self {
            b,
            columns: reads_of(std::iter::once(b), width),
            row: RefCell::new(vec![Val::Null; width]),
        }
    }
}

/// A join, its condition, and the columns `USING` completes: one of the row and the one of the right side it is.
type On<'e> = (&'e Join, B, Vec<(usize, usize)>);

/// What a query's rows are made from: its tables, their joins,
/// `WHERE`, and the columns some expression reads, of the `width` ones of a row.
struct Input<'q, 'e> {
    rels: &'q [Source],
    ons: &'q [On<'e>],
    filter: Option<&'q B>,
    read: &'q [usize],
    width: usize,
}

/// A join while its rows are made.
struct Step<'q> {
    left: bool,
    on: &'q B,
    pairs: &'q [(usize, usize)],
    /// The table on the right, where its columns are in the row, and those read.
    rows: &'q Store,
    places: std::ops::Range<usize>,
    read: Vec<usize>,
    matches: Option<Matches<'q>>,
    /// The rows on the right that one on the left went with, when the others are given too.
    met: Vec<bool>,
    /// How many rows it gave.
    given: usize,
    /// For the row on the left: the next row to try on the right, and whether one went with it.
    next: Next,
    matched: bool,
}

/// The next row of a join's right side to try.
enum Next {
    /// Found by the values an equality asks.
    Found(Option<u32>),
    /// Each of them.
    Each(usize),
}

impl Step<'_> {
    fn advance(&mut self) -> Option<usize> {
        match &mut self.next {
            Next::Found(next) => {
                let row = (*next)?;
                *next = self.matches.as_ref().and_then(|m| m.after(row));
                Some(row as usize)
            }
            Next::Each(next) => {
                let row = *next;
                *next = row.saturating_add(1);
                (row < self.rows.len()).then_some(row)
            }
        }
    }

    /// Writes a row of the right side to its places.
    fn load(&self, i: usize, row: &mut [Val]) {
        if let Some(to) = row.get_mut(self.places.clone()) {
            self.rows.load(i, &self.read, to);
        }
    }
}

/// The columns, of a row of `width`, that expressions read.
fn reads_of<'b>(exprs: impl Iterator<Item = &'b B>, width: usize) -> Vec<usize> {
    let mut read = vec![false; width];
    let mut waiting: Vec<&B> = exprs.collect();
    while let Some(b) = waiting.pop() {
        match b {
            B::Col(i) => {
                if let Some(r) = read.get_mut(*i) {
                    *r = true;
                }
            }
            // (a subquery may read any column of the row it runs for)
            B::Sub(_) => return (0..width).collect(),
            B::Lit(_) | B::Agg(_) | B::Key(_) => {}
            B::Neg(a)
            | B::Not(a)
            | B::IsNull(a, _)
            | B::Scaled(a, _)
            | B::Cast(a, ..)
            | B::Fold(a, _)
            | B::Interval(a, _) => waiting.push(a),
            B::Arith(_, a, c)
            | B::Concat(a, c)
            | B::Cmp(_, a, c, _)
            | B::And(a, c)
            | B::Or(a, c)
            | B::Like(a, c, ..)
            | B::Calendar(_, a, c) => waiting.extend([&**a, &**c]),
            B::Between(a, c, e, ..) => waiting.extend([&**a, &**c, &**e]),
            B::In(a, list, _) => {
                waiting.push(a);
                waiting.extend(list.iter().map(|(b, _)| b));
            }
            B::Case(of, arms, otherwise, _) => {
                waiting.extend(of.iter().chain(otherwise).map(|b| &**b));
                waiting.extend(arms.iter().flat_map(|(w, t, _)| [w, t]));
            }
            B::Func(_, args, _) => waiting.extend(args),
        }
    }
    let places = read.iter().enumerate();
    places.filter_map(|(i, read)| read.then_some(i)).collect()
}

/// SQLite's affinity to apply to each side of a comparison (datatype3 §4.2), then the collation
/// it compares text by (§7.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Coerce(char, char, Coll);

const NO_COERCE: Coerce = Coerce(' ', ' ', Coll::Binary);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Func {
    Lower,
    Upper,
    Length,
    Substr,
    Abs,
    Round,
    Coalesce,
    NullIf(Coll),
    /// `TRIM` (both ends), `LTRIM` (the start) or `RTRIM` (the end).
    Trim(bool, bool),
    Replace,
    Instr,
    Concat,
    Sign,
    /// `FLOOR`, or `CEIL` (`true`).
    FloorCeil(bool),
    /// SQLite's `MAX`/`MIN` of several values, DuckDB's `GREATEST`/`LEAST` (`true` for the
    /// largest).
    /// … with the declared type of its DuckDB integer column arguments.
    Extreme(bool, Option<IntTy>, Coll),
    TypeOf,
    /// SQLite's `date`, `time` and `datetime` (their output format), or `strftime` (`None`: the
    /// format is the first argument).
    SqliteDate(Option<&'static str>),
    /// DuckDB's `year`, `month` or `day` (0, 1, 2).
    DuckPart(usize),
    /// A part of a date or timestamp of DuckDB; of its second argument (`true`) when the first names it.
    Part(Part, bool),
    DateDiff(Part),
    /// `DAYNAME`, or `MONTHNAME` (`true`).
    DateName(bool),
    LastDay,
    MakeDate,
    /// `LEFT`, or `RIGHT` (`true`).
    Side(bool),
    SplitPart,
    /// `CONTAINS`, `STARTS_WITH` or `ENDS_WITH`.
    Holds(Place),
    /// SQLite's `JULIANDAY`, or `UNIXEPOCH` (`true`).
    SqliteNumber(bool),
    Printf,
    DateTrunc,
    DuckStrftime,
}

/// Where a text is looked for in another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Anywhere,
    Start,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AggFn {
    CountStar,
    Count,
    Sum,
    Avg,
    Min,
    Max,
    /// `GROUP_CONCAT`, `STRING_AGG`: the texts of its values, a separator before each but the
    /// first.
    Concat,
    /// SQLite's `TOTAL`: a sum that is always a real number, 0 of no value.
    Total,
    /// DuckDB's `MEDIAN`.
    Median,
}

#[derive(Debug, Clone)]
struct AggSpec {
    f: AggFn,
    arg: Option<B>,
    /// `STRING_AGG`'s separator.
    sep: Option<B>,
    distinct: bool,
    order: Vec<(B, bool, Option<bool>)>,
    filter: Option<B>,
    /// The collation its values are compared and told apart by.
    coll: Coll,
}

impl AggSpec {
    /// The expressions it reads the rows by.
    fn exprs(&self) -> impl Iterator<Item = &B> {
        let order = self.order.iter().map(|(b, ..)| b);
        (self.arg.iter().chain(&self.sep).chain(order)).chain(&self.filter)
    }
}

/// A function's call as written.
#[derive(Clone, Copy)]
struct Call<'e> {
    name: &'e str,
    args: &'e [Expr],
    star: bool,
    mods: Option<&'e AggMods>,
}

/// A bound expression with its DuckDB family and SQLite affinity.
struct Bound {
    b: B,
    fam: Fam,
    aff: char,
    /// A DuckDB integer column's declared type.
    int: Option<IntTy>,
    /// The digits after the point of a DuckDB `DECIMAL`, where they are known.
    dec: Option<u8>,
    /// The collation it gives a comparison, and whether by a `COLLATE` of the statement, which
    /// comes before a column's own.
    coll: Option<(Coll, bool)>,
}

impl Bound {
    /// A column read as an expression.
    fn column(b: B, c: &ColMeta) -> Bound {
        Bound {
            b,
            fam: c.fam,
            aff: c.aff,
            int: c.int,
            dec: c.dec,
            coll: Some((c.coll.unwrap_or(Coll::Binary), false)),
        }
    }

    fn collation(&self) -> Option<Coll> {
        self.coll.map(|(c, _)| c)
    }
}

/// The collation as one BIcraft compares by: `BINARY` when there is none.
fn known(c: Option<Coll>) -> Res<Coll> {
    match c.unwrap_or(Coll::Binary) {
        Coll::Unknown => refuse(
            "comparing, sorting or grouping by a column with a collation of its own that BIcraft does not follow \
             (it follows SQLite's BINARY, NOCASE and RTRIM)",
        ),
        c => Ok(c),
    }
}

/// The first collation among a function's arguments, which `MIN`, `MAX` and `NULLIF` compare by.
fn first_collation(args: &[Bound]) -> Res<Coll> {
    known(args.iter().find_map(Bound::collation))
}

/// An expression to sort or group by, as its collation compares it.
fn folded(b: Bound) -> Res<B> {
    Ok(match known(b.collation())? {
        Coll::Binary => b.b,
        c => B::Fold(Box::new(b.b), c),
    })
}

/// The columns an expression may name: each relation of FROM with its qualifier, at its offset
/// in the joined row; and where the query runs (a view's schema, the view nesting).
struct Scope<'a> {
    rels: Vec<(String, &'a [ColMeta], usize)>,
    view: Option<&'a str>,
    depth: usize,
    owned: OnceCell<Rc<OwnedScope>>,
}

/// The column `qualifier.name` among relations: its position and metadata, `None` when no
/// relation has it, an error when several do.
fn find_col<'c, C: AsRef<[ColMeta]> + 'c>(
    rels: impl Iterator<Item = (&'c str, &'c C, usize)>,
    qualifier: Option<&str>,
    name: &str,
) -> Res<Option<(usize, &'c ColMeta)>> {
    let mut found = None;
    for (q, cols, off) in rels {
        if qualifier.is_some_and(|w| !w.eq_ignore_ascii_case(q)) {
            continue;
        }
        for (i, c) in cols.as_ref().iter().enumerate() {
            if c.name.eq_ignore_ascii_case(name) && !(c.merged && qualifier.is_none()) {
                if found.is_some() {
                    return fail(format!("The column name `{name}` is ambiguous."));
                }
                if c.filled && qualifier.is_some() {
                    return completed(q, name);
                }
                found = Some((off + i, c));
            }
        }
    }
    Ok(found)
}

/// A column of the table `of` that a join holds the other table's values in too, asked for as its own.
fn completed<T>(of: &str, name: &str) -> Res<T> {
    refuse(format!(
        "`{of}.{name}`, a column that a RIGHT or FULL JOIN with USING completes (name it without its table)"
    ))
}

fn no_column<T>(qualifier: Option<&str>, name: &str) -> Res<T> {
    match qualifier {
        Some(q) => fail(format!("There is no column `{q}.{name}`.")),
        None => fail(format!("There is no column `{name}`.")),
    }
}

impl Scope<'_> {
    fn find(&self, qualifier: Option<&str>, name: &str) -> Res<Option<(usize, &ColMeta)>> {
        find_col(
            self.rels.iter().map(|(q, c, o)| (q.as_str(), c, *o)),
            qualifier,
            name,
        )
    }

    fn resolve(&self, qualifier: Option<&str>, name: &str) -> Res<(usize, &ColMeta)> {
        match self.find(qualifier, name)? {
            Some(f) => Ok(f),
            None => no_column(qualifier, name),
        }
    }

    /// The width of the joined row.
    fn width(&self) -> usize {
        self.rels.last().map_or(0, |(_, c, o)| o + c.len())
    }

    fn owned(&self) -> Rc<OwnedScope> {
        Rc::clone(self.owned.get_or_init(|| {
            Rc::new(
                self.rels
                    .iter()
                    .map(|(q, c, o)| (q.clone(), c.to_vec(), *o))
                    .collect(),
            )
        }))
    }
}

/// A column found in the query's FROM, or in an enclosing query's row.
enum Resolved<'s> {
    Local(usize, &'s ColMeta),
    Outer(Val, ColMeta),
}

/// Where aggregates and window functions may appear while binding.
enum Mode<'g> {
    /// Row by row (WHERE, ON, GROUP BY, the arguments of aggregates): no aggregate.
    Row(&'static str),
    /// The result and ORDER BY of a query without aggregates: window functions, each given a
    /// place in the row after its `width` columns.
    Items {
        wins: &'g RefCell<Vec<WinSpec>>,
        width: usize,
        /// What `QUALIFY` may name besides the columns: the result columns' expressions.
        aliases: &'g [(Rc<str>, &'g Expr)],
    },
    /// Per group: GROUP BY expressions and aggregates, nothing else from the rows.
    Group {
        group_ast: &'g [Expr],
        group: &'g [Bound],
    },
}

/// One statement's evaluation. Its state is behind cells so that evaluating an expression can
/// run the subqueries it holds; no borrow is held across a call that may come back here.
struct Cx<'a> {
    interp: RefCell<&'a mut Interp>,
    cat: &'a dyn Catalog,
    d: Dialect,
    expansions: Cell<usize>,
    /// Queries running inside queries.
    nest: Cell<usize>,
    cache: RefCell<HashMap<TableKey, Rc<Rel>>>,
    views: RefCell<HashMap<(String, String), Rc<Rel>>>,
    /// The `WITH` queries in reach.
    env: Cell<Option<Rc<CteEnv>>>,
    /// The rows of the enclosing queries, innermost first.
    frames: Cell<Option<Rc<OuterFrame>>>,
}

fn busy<T>() -> Res<T> {
    fail("BIcraft's SQL evaluator was entered again while busy.".into())
}

fn is_aggregate(name: &str) -> Option<AggFn> {
    Some(match name {
        "count" => AggFn::Count,
        "sum" => AggFn::Sum,
        "avg" => AggFn::Avg,
        "min" => AggFn::Min,
        "max" => AggFn::Max,
        "group_concat" | "string_agg" | "listagg" => AggFn::Concat,
        "total" => AggFn::Total,
        "median" => AggFn::Median,
        _ => return None,
    })
}

/// An aggregate the other engine has alone.
fn no_aggregate(f: AggFn, d: Dialect) -> bool {
    matches!(
        (f, d),
        (AggFn::Total, Dialect::Duckdb) | (AggFn::Median, Dialect::Sqlite)
    )
}

fn has_aggregate(e: &Expr) -> bool {
    match e {
        Expr::Func { name, args, over, .. } => {
            (over.is_none()
                && is_aggregate(name).is_some()
                && !(matches!(name.as_str(), "min" | "max") && args.len() > 1))
                || args.iter().any(has_aggregate)
                || over.as_deref().is_some_and(|w| {
                    w.partition.iter().any(has_aggregate) || w.order.iter().any(|o| has_aggregate(&o.expr))
                })
        }
        Expr::InQuery { expr, .. } => has_aggregate(expr),
        Expr::Neg(x) | Expr::Pos(x) | Expr::Not(x) | Expr::Cast(x, _) | Expr::Collate(x, _) => {
            has_aggregate(x)
        }
        Expr::IsNull { expr, .. } | Expr::Interval { amount: expr, .. } => has_aggregate(expr),
        Expr::Binary(_, a, b) => has_aggregate(a) || has_aggregate(b),
        Expr::InList { expr, list, .. } => has_aggregate(expr) || list.iter().any(has_aggregate),
        Expr::Between { expr, low, high, .. } => {
            has_aggregate(expr) || has_aggregate(low) || has_aggregate(high)
        }
        Expr::Like { expr, pattern, .. } => has_aggregate(expr) || has_aggregate(pattern),
        Expr::Case {
            operand,
            whens,
            otherwise,
        } => {
            operand.as_deref().is_some_and(has_aggregate)
                || whens.iter().any(|(a, b)| has_aggregate(a) || has_aggregate(b))
                || otherwise.as_deref().is_some_and(has_aggregate)
        }
        _ => false,
    }
}

/// A literal integer (`3`, `-1`) of LIMIT, OFFSET or an ORDER BY position.
fn literal_int(e: &Expr) -> Option<i64> {
    match e {
        Expr::Number(n) => n.parse::<i64>().ok(),
        Expr::Neg(x) => literal_int(x).and_then(i64::checked_neg),
        _ => None,
    }
}

impl Cx<'_> {
    fn tick(&self, n: u64) -> Res<()> {
        match self.interp.try_borrow_mut() {
            Ok(mut i) => i.tick(n),
            Err(_) => busy(),
        }
    }

    fn check_rows(&self, n: usize) -> Res<()> {
        match self.interp.try_borrow() {
            Ok(i) => i.check_rows(n),
            Err(_) => busy(),
        }
    }

    /// Rows are numbered in 32 bits where they are held.
    fn numbered(&self, n: usize) -> Res<()> {
        if n >= NONE as usize {
            return fail(format!("The SQL query holds more than {} rows.", NONE - 1));
        }
        Ok(())
    }

    /// The statement is run as its rows make it, each pair of a join asked and each table held: what the other ways
    /// are compared with.
    fn by_rows(&self) -> bool {
        self.interp.try_borrow().is_ok_and(|i| i.by_rows)
    }

    /// A table of the file and its rows, read as they are asked for; `None` for another source, a table held already,
    /// and in a query that the rows of another run again and again.
    fn streamed_source(&self, t: &TableRef, view: Option<&str>) -> Res<Option<(Rel, RowsOf<'_>)>> {
        if t.query.is_some() || self.frames().is_some() || self.by_rows() {
            return Ok(None);
        }
        let mut e = self.env().filter(|_| t.schema.is_none());
        while let Some(c) = e {
            if c.name.eq_ignore_ascii_case(&t.name) {
                return Ok(None);
            }
            e = c.parent.clone();
        }
        let Found::Table(key) = self.cat.find(t, view)? else {
            return Ok(None);
        };
        if self.cache.try_borrow().map_or(true, |c| c.contains_key(&key)) {
            return Ok(None);
        }
        let Some(cols) = self.cat.columns(&key) else {
            return Ok(None);
        };
        let rel = Rel {
            cols,
            rows: Store::default(),
        };
        Ok(self.cat.rows(&key).map(|rows| (rel, rows)))
    }

    fn frames(&self) -> Option<Rc<OuterFrame>> {
        let f = self.frames.take();
        self.frames.set(f.clone());
        f
    }

    fn env(&self) -> Option<Rc<CteEnv>> {
        let e = self.env.take();
        self.env.set(e.clone());
        e
    }

    /// Runs `f` with these `WITH` queries and enclosing rows in reach, then puts back the ones
    /// before.
    fn within<T>(&self, env: Option<Rc<CteEnv>>, frames: Option<Rc<OuterFrame>>, f: impl FnOnce() -> T) -> T {
        let e = self.env.replace(env);
        let fr = self.frames.replace(frames);
        let out = f();
        self.env.set(e);
        self.frames.set(fr);
        out
    }

    /// Runs a query; with `probe`, only binds it: its columns, no rows (how a subquery's column
    /// types are known, and whether it names the query holding it, before it runs).
    fn query(&self, q: &Query, view: Option<&str>, depth: usize, probe: bool) -> Res<Rel> {
        let n = self.nest.get();
        if n >= MAX_QUERY_NESTING {
            return refuse(format!("queries nested more than {MAX_QUERY_NESTING} deep"));
        }
        self.nest.set(n + 1);
        let out = if q.ctes.is_empty() {
            self.query_body(q, view, depth, probe)
        } else {
            let mut env = self.env();
            let frames = self.frames();
            for c in &q.ctes {
                env = Some(Rc::new(CteEnv {
                    name: c.name.clone(),
                    columns: c.columns.clone(),
                    query: Rc::clone(&c.query),
                    view: view.map(str::to_string),
                    depth,
                    frames: frames.clone(),
                    parent: env,
                    rel: RefCell::new(None),
                    busy: Cell::new(false),
                    recursive: c.recursive,
                    turn: RefCell::new(None),
                }));
            }
            self.within(env, frames, || self.query_body(q, view, depth, probe))
        };
        self.nest.set(n);
        out
    }

    fn query_body(&self, q: &Query, view: Option<&str>, depth: usize, probe: bool) -> Res<Rel> {
        let single = q.parts.len() == 1;
        // LIMIT and OFFSET
        let bound = |e: &Option<Expr>, what: &str| -> Res<Option<usize>> {
            let Some(e) = e else { return Ok(None) };
            match literal_int(e) {
                Some(n) if n >= 0 => Ok(Some(usize::try_from(n).unwrap_or(usize::MAX))),
                Some(_) if self.d == Dialect::Sqlite => Ok(None),
                _ => refuse(format!("{what} other than a literal non-negative integer")),
            }
        };
        let limit = bound(&q.limit, "LIMIT")?;
        let offset = bound(&q.offset, "OFFSET")?.unwrap_or(0);
        let kept = limit.map(|n| n.saturating_add(offset));
        // SQLite's set operators run from left to right; DuckDB's INTERSECT goes before the others
        let mut done: Option<(Rel, SetOp, bool, bool)> = None;
        let mut term: Option<(Rel, SetOp, bool)> = None;
        let mut out: Option<Rel> = None;
        for (i, part) in q.parts.iter().enumerate() {
            let order = if single { q.order.as_slice() } else { &[] };
            let kept = kept.filter(|_| single);
            let mut rel = self.select(part, view, depth, order, kept, probe)?;
            if let Some((left, op, all)) = term.take() {
                rel = self.set_op(left, op, all, rel)?;
            }
            match q.ops.get(i) {
                Some((op, all)) if self.d == Dialect::Sqlite || *op == SetOp::Intersect => {
                    term = Some((rel, *op, *all));
                }
                next => {
                    if let Some((mut left, op, all, named)) = done.take() {
                        if named {
                            by_name(&mut left, &mut rel)?;
                        }
                        rel = self.set_op(left, op, all, rel)?;
                    }
                    match next {
                        Some((op, all)) => {
                            let named = q.by_name.get(i).copied().unwrap_or(false);
                            done = Some((rel, *op, *all, named));
                        }
                        None => out = Some(rel),
                    }
                }
            }
        }
        let Some(mut rel) = out else {
            return refuse("an empty query");
        };
        if !single {
            match self.d {
                Dialect::Duckdb => one_int_type(&mut rel),
                // SQLite sorts the rows by every column to run any of its operators but UNION ALL
                Dialect::Sqlite if q.ops.iter().any(|op| *op != (SetOp::Union, true)) => {
                    let keys = rel
                        .cols
                        .iter()
                        .enumerate()
                        .map(|(i, c)| Ok((i, known(c.coll)?)))
                        .collect::<Res<Vec<_>>>()?;
                    let dirs = vec![(false, None); keys.len()];
                    self.sort_columns(&mut rel, &keys, &dirs)?;
                }
                Dialect::Sqlite => {}
            }
            for i in 0..rel.cols.len() {
                if rel.cols.get(i).is_some_and(|c| !c.typed) {
                    let t = infer_type(&rel.rows, i, self.d);
                    if let Some(c) = rel.cols.get_mut(i) {
                        c.ty = t;
                    }
                }
            }
            self.order_whole(&mut rel, &q.order)?;
        }
        if self.d == Dialect::Duckdb {
            align_decimals(&mut rel);
        }
        if offset > 0 || limit.is_some() {
            let end = offset
                .saturating_add(limit.unwrap_or(usize::MAX))
                .min(rel.rows.len());
            if offset > 0 || end < rel.rows.len() {
                rel.rows = rel.rows.part(offset..end);
            }
        }
        Ok(rel)
    }

    /// Sorts the rows of a query of several parts, by its result columns.
    fn order_whole(&self, rel: &mut Rel, order: &[OrderItem]) -> Res<()> {
        if order.is_empty() {
            return Ok(());
        }
        let mut keys = Vec::new();
        let mut dirs = Vec::new();
        for o in order {
            let (term, given) = match &o.expr {
                Expr::Collate(x, c) => (&**x, Some(*c)),
                e => (e, None),
            };
            let at = match term {
                _ if o.all => 0..rel.cols.len(),
                Expr::Column {
                    qualifier: None,
                    name,
                } => match rel.cols.iter().position(|c| c.name.eq_ignore_ascii_case(name)) {
                    Some(p) => p..p + 1,
                    None => 0..0,
                },
                e => match literal_int(e).and_then(|k| usize::try_from(k).ok()) {
                    Some(k) if k >= 1 && k <= rel.cols.len() => k - 1..k,
                    _ => 0..0,
                },
            };
            if at.is_empty() {
                return refuse("ORDER BY an expression after a set operator (order by a result column)");
            }
            for p in at {
                keys.push((p, known(given.or(rel.cols.get(p).and_then(|c| c.coll)))?));
                dirs.push((o.desc, o.nulls_first));
            }
        }
        self.sort_columns(rel, &keys, &dirs)
    }

    fn sort_columns(&self, rel: &mut Rel, keys: &[(usize, Coll)], dirs: &[(bool, Option<bool>)]) -> Res<()> {
        let rows = self.order_of(&rel.rows, rel.rows.len(), keys, dirs)?;
        rel.rows.keep(&rows);
        Ok(())
    }

    /// The numbers of the `rows` rows of `of`, sorted by these of its columns, each by its collation.
    fn order_of(
        &self,
        of: &Store,
        rows: usize,
        keys: &[(usize, Coll)],
        dirs: &[(bool, Option<bool>)],
    ) -> Res<Vec<u32>> {
        let mut by = Store::new(keys.len());
        for (at, (p, c)) in keys.iter().enumerate() {
            if *c != Coll::Binary
                && let (Some(to), Some(of)) = (by.column_mut(at), of.column(*p))
            {
                *to = of.map(|v| c.fold(v));
            }
        }
        let keys = keys.iter().enumerate().map(|(at, (p, c))| match c {
            Coll::Binary => of.column(*p),
            _ => by.column(at),
        });
        self.sorted(rows, &keys.collect::<Vec<_>>(), dirs)
    }

    /// The numbers of `rows` rows, sorted by these columns.
    fn sorted(&self, rows: usize, keys: &[Option<&Column>], dirs: &[(bool, Option<bool>)]) -> Res<Vec<u32>> {
        self.numbered(rows)?;
        self.tick(rows as u64)?;
        let mut order: Vec<u32> = (0..rows as u32).collect();
        v(store::sort(&mut order, &self.placed(keys, dirs), self.d))?;
        Ok(order)
    }

    fn placed<'k>(
        &self,
        keys: &[Option<&'k Column>],
        dirs: &[(bool, Option<bool>)],
    ) -> Vec<(&'k Column, Placed)> {
        let pairs = keys.iter().zip(dirs);
        pairs
            .filter_map(|(c, dir)| Some(((*c)?, Placed::of(*dir, self.d))))
            .collect()
    }

    /// `a op b`: the rows of both (`UNION`), of `a` that `b` has (`INTERSECT`) or has not
    /// (`EXCEPT`), each row once, or with `all` as many times as the counts of the two leave.
    fn set_op(&self, mut a: Rel, op: SetOp, all: bool, mut b: Rel) -> Res<Rel> {
        let shown = format!("{}{}", op.word(), if all { " ALL" } else { "" });
        if a.cols.len() != b.cols.len() {
            return fail(format!("The parts of {shown} have different numbers of columns."));
        }
        for (i, (x, y)) in a.cols.iter_mut().zip(&b.cols).enumerate() {
            if self.d == Dialect::Duckdb {
                let Some(fam) = common_fam(&[x.fam, y.fam]) else {
                    return refuse(format!(
                        "{shown} of {} and {} columns in DuckDB",
                        x.fam.name(),
                        y.fam.name()
                    ));
                };
                for (rows, was) in [(&mut a.rows, x.fam), (&mut b.rows, y.fam)] {
                    if fam.numeric()
                        && was != fam
                        && let Some(c) = rows.column_mut(i)
                    {
                        *c = c.map(|v| widen(v, fam));
                    }
                }
                x.dec = one_scale(fam, [(x.fam, x.dec), (y.fam, y.dec)].into_iter());
                x.fam = fam;
                x.int = x.int.zip(y.int).map(|(s, t)| IntTy::combine(s, t));
            }
            if !(x.typed && y.typed && format!("{:?}", x.ty) == format!("{:?}", y.ty)) {
                x.typed = false;
            }
            // two numeric affinities compare alike
            let numeric = |aff: char| matches!(aff, 'i' | 'r' | 'n');
            if x.aff != y.aff && !(numeric(x.aff) && numeric(y.aff)) {
                x.aff = ' ';
            }
            // the first part's that has one; in DuckDB one BIcraft does not follow is refused either way
            x.coll = match y.coll {
                Some(Coll::Unknown) if self.d == Dialect::Duckdb => y.coll,
                _ => x.coll.or(y.coll),
            };
        }
        if op == SetOp::Union && all {
            self.check_rows(a.rows.len().saturating_add(b.rows.len()))?;
            a.rows.append(&b.rows);
            return Ok(a);
        }
        let colls = a.cols.iter().map(|c| known(c.coll)).collect::<Res<Vec<_>>>()?;
        self.tick(a.rows.len().saturating_add(b.rows.len()) as u64)?;
        if self.d == Dialect::Duckdb {
            // DuckDB casts both sides to one type before it compares them
            let left = a.rows.len();
            a.rows.append(&b.rows);
            one_int_type(&mut a);
            align_decimals(&mut a);
            b.rows = a.rows.part(left..a.rows.len());
            a.rows = a.rows.part(0..left);
        }
        if op == SetOp::Union {
            // of equal rows SQLite gives the right side's first (`1 UNION 1.0` is 1.0)
            if self.d == Dialect::Sqlite {
                std::mem::swap(&mut a.rows, &mut b.rows);
            }
            a.rows.append(&b.rows);
            let kept = self.different(&a.rows, colls)?;
            a.rows.keep(&kept);
            self.check_rows(a.rows.len())?;
        } else {
            // how many times the right side has each row, by the first of them, and which the left side has given
            let mut right = Different::new(colls.clone(), self.d);
            let mut times = vec![0u64; b.rows.len()];
            for (i, r) in b.rows.iter().enumerate() {
                let at = match v(right.find(&b.rows, &r))? {
                    Ok(at) => at as usize,
                    Err(hash) => {
                        right.add(i, hash);
                        i
                    }
                };
                if let Some(n) = times.get_mut(at) {
                    *n = n.saturating_add(1);
                }
            }
            let mut given = Different::new(colls, self.d);
            let mut kept = Vec::new();
            for (i, r) in a.rows.iter().enumerate() {
                let found = v(right.find(&b.rows, &r))?.ok();
                let shared = match found.and_then(|at| times.get_mut(at as usize)) {
                    Some(n) if all => {
                        let left = *n > 0;
                        *n = n.saturating_sub(1);
                        left
                    }
                    n => n.is_some(),
                };
                if shared != (op == SetOp::Intersect) {
                    continue;
                }
                if !all {
                    match v(given.find(&a.rows, &r))? {
                        Ok(_) => continue,
                        Err(hash) => given.add(i, hash),
                    }
                }
                kept.push(i as u32);
            }
            a.rows.keep(&kept);
        }
        Ok(a)
    }

    /// The first of each of the different rows.
    fn different(&self, rows: &Store, colls: Vec<Coll>) -> Res<Vec<u32>> {
        self.numbered(rows.len())?;
        let mut seen = Different::new(colls, self.d);
        let mut kept = Vec::new();
        for (i, r) in rows.iter().enumerate() {
            if let Err(hash) = v(seen.find(rows, &r))? {
                seen.add(i, hash);
                kept.push(i as u32);
            }
        }
        Ok(kept)
    }

    /// A view's rows, run once per statement; a view sees neither the `WITH` queries nor the
    /// rows of the query that names it.
    fn view(&self, view: &ViewDef, depth: usize) -> Res<Rc<Rel>> {
        let key = (view.schema.clone(), view.name.clone());
        if let Some(r) = self.views.try_borrow().ok().and_then(|m| m.get(&key).cloned()) {
            return Ok(r);
        }
        if depth >= MAX_VIEW_DEPTH {
            return refuse(format!("views nested more than {MAX_VIEW_DEPTH} deep"));
        }
        let e = self.expansions.get().saturating_add(1);
        self.expansions.set(e);
        if e > MAX_VIEW_EXPANSIONS {
            return refuse(format!(
                "a statement that expands more than {MAX_VIEW_EXPANSIONS} views"
            ));
        }
        let (listed, q) = match parse_view(&view.sql, self.d) {
            Ok(p) => p,
            Err(e) => {
                return unsupported(format!("the view `{}`: {e}", view.name));
            }
        };
        let rel = self.within(None, None, || {
            self.query(&q, Some(view.schema.as_str()), depth + 1, false)
        });
        let mut rel = rel?;
        // DuckDB lets a view name its first columns only; the names it recorded hold them all
        let names = if !listed.is_empty() && (self.d == Dialect::Sqlite || view.columns.is_empty()) {
            &listed
        } else {
            &view.columns
        };
        if !names.is_empty() {
            if names.len() != rel.cols.len() {
                return fail(format!(
                    "The view `{}` names {} columns but its query gives {}.",
                    view.name,
                    names.len(),
                    rel.cols.len()
                ));
            }
            for (c, n) in rel.cols.iter_mut().zip(names) {
                c.name = Rc::from(n.as_str());
                c.unnamed = None;
            }
        }
        let rel = Rc::new(rel);
        if let Ok(mut m) = self.views.try_borrow_mut() {
            m.insert(key, Rc::clone(&rel));
        }
        Ok(rel)
    }

    /// A `WITH` query's rows, run once when first named (each probe binds it again).
    fn cte(&self, c: &Rc<CteEnv>, probe: bool) -> Res<Rc<Rel>> {
        if c.busy.get() {
            if let Some(turn) = c.turn.try_borrow().ok().and_then(|t| t.clone()) {
                return Ok(turn);
            }
            return refuse(format!(
                "a WITH query that names itself (`{}`: WITH RECURSIVE)",
                c.name
            ));
        }
        if !probe && let Some(r) = c.rel.try_borrow().ok().and_then(|r| r.clone()) {
            return Ok(r);
        }
        c.busy.set(true);
        let itself = match c.recursive {
            true => recursive::readings(&c.query, &c.name),
            false => 0,
        };
        let rel = self.within(Some(Rc::clone(c)), c.frames.clone(), || match itself {
            0 => self.query(&c.query, c.view.as_deref(), c.depth, probe),
            n => self.recursive(c, n, probe),
        });
        c.busy.set(false);
        let mut rel = rel?;
        c.name_columns(&mut rel)?;
        let rel = Rc::new(rel);
        if !probe && let Ok(mut r) = c.rel.try_borrow_mut() {
            *r = Some(Rc::clone(&rel));
        }
        Ok(rel)
    }

    /// The rows and columns a FROM item names: a subquery, a `WITH` query, a table or a view.
    fn source(&self, t: &TableRef, view: Option<&str>, depth: usize, probe: bool) -> Res<Rc<Rel>> {
        if let Some(q) = &t.query {
            return Ok(Rc::new(self.query(q, view, depth, probe)?));
        }
        if t.schema.is_none() {
            let mut e = self.env();
            while let Some(c) = e {
                if c.name.eq_ignore_ascii_case(&t.name) {
                    return self.cte(&c, probe);
                }
                e = c.parent.clone();
            }
        }
        match self.cat.find(t, view)? {
            Found::Table(key) => {
                if let Some(r) = self.cache.try_borrow().ok().and_then(|m| m.get(&key).cloned()) {
                    return Ok(r);
                }
                let rel = match self.interp.try_borrow_mut() {
                    Ok(mut i) => self.cat.read(&mut i, &key)?,
                    Err(_) => return busy(),
                };
                let rel = Rc::new(rel);
                if let Ok(mut m) = self.cache.try_borrow_mut() {
                    m.insert(key, Rc::clone(&rel));
                }
                Ok(rel)
            }
            Found::View(v) => self.view(&v, depth),
        }
    }

    /// A column by name: in the query's FROM, else in the rows of the enclosing queries,
    /// innermost first.
    fn resolve<'s>(&self, sc: &'s Scope<'_>, qualifier: Option<&str>, name: &str) -> Res<Resolved<'s>> {
        if let Some((p, c)) = sc.find(qualifier, name)? {
            return Ok(Resolved::Local(p, c));
        }
        let mut f = self.frames();
        while let Some(frame) = f {
            if let Some((p, c)) = find_col(
                frame.scope.iter().map(|(q, c, o)| (q.as_str(), c, *o)),
                qualifier,
                name,
            )? {
                if frame.grouped {
                    return refuse(format!(
                        "a correlated subquery in an aggregate query's result or HAVING (`{name}`)"
                    ));
                }
                frame.used.set(true);
                let x = frame.row.get(p).cloned().unwrap_or(Val::Null);
                return Ok(Resolved::Outer(x, c.clone()));
            }
            f = frame.parent.clone();
        }
        no_column(qualifier, name)
    }

    fn select(
        &self,
        s: &Select,
        view: Option<&str>,
        depth: usize,
        order: &[OrderItem],
        kept: Option<usize>,
        probe: bool,
    ) -> Res<Rel> {
        self.tick(1)?;
        // the rows of the first table of FROM, read as they are asked for rather than held
        let mut stream: Option<RowsOf<'_>> = None;
        // FROM and its joins: the relations, each ON bound against the ones up to its own
        let mut rels: Vec<Source> = Vec::new();
        let mut ons = Vec::new();
        if let Some(from) = &s.from {
            // (a table joined with itself is read once)
            let named = |t: &TableRef| t.query.is_none() && t.name.eq_ignore_ascii_case(&from.first.name);
            let alone = !probe && !from.joins.iter().any(|j| named(&j.table));
            let alone = alone.then(|| self.streamed_source(&from.first, view));
            let first = match alone.transpose()?.flatten() {
                Some((rel, rows)) => {
                    stream = Some(rows);
                    Rc::new(rel)
                }
                None => self.source(&from.first, view, depth, probe)?,
            };
            rels.push(Source::new(&from.first, first));
            for j in &from.joins {
                let right = self.source(&j.table, view, depth, probe)?;
                let mut right = Source::new(&j.table, right);
                let common = self.common_names(j, &rels, &right)?;
                if !common.is_empty() {
                    let (on, pairs) = self.using(&common, &mut rels, &mut right, (view, depth), j.right)?;
                    rels.push(right);
                    ons.push((j, on, pairs));
                    continue;
                }
                rels.push(right);
                let sc = scope_of(&rels, view, depth);
                let on = self.bind(&j.on, &sc, &mut Vec::new(), &Mode::Row("ON"))?;
                self.condition_fam(on.fam, "ON")?;
                ons.push((j, on.b, Vec::new()));
            }
        }
        let sc = scope_of(&rels, view, depth);
        let filter = match &s.filter {
            Some(w) => {
                let w = self.bind(w, &sc, &mut Vec::new(), &Mode::Row("WHERE"))?;
                self.condition_fam(w.fam, "WHERE")?;
                Some(w.b)
            }
            None => None,
        };
        // the result columns: `*` expanded
        let mut items: Vec<(Option<&Expr>, ColMeta, Option<usize>)> = Vec::new();
        for it in &s.items {
            match it {
                Item::Star {
                    table: q,
                    exclude,
                    replace,
                    rename,
                } => {
                    let mut any = false;
                    let before = items.len();
                    let mut absent: Vec<&String> = exclude.iter().collect();
                    let mut replaced: Vec<&String> = Vec::new();
                    for (name, cols, off) in &sc.rels {
                        if q.as_deref().is_some_and(|q| !q.eq_ignore_ascii_case(name)) {
                            continue;
                        }
                        any = true;
                        for (i, c) in cols.iter().enumerate() {
                            if c.merged && q.is_none() {
                                continue;
                            }
                            if c.filled && q.is_some() {
                                return completed(name, &c.name);
                            }
                            if exclude.iter().any(|x| x.eq_ignore_ascii_case(&c.name)) {
                                absent.retain(|x| !x.eq_ignore_ascii_case(&c.name));
                                continue;
                            }
                            let mut c = c.clone();
                            c.merged = false;
                            c.filled = false;
                            if let Some((e, name)) =
                                replace.iter().find(|(_, x)| x.eq_ignore_ascii_case(&c.name))
                            {
                                if replaced.contains(&name) {
                                    // (DuckDB leaves the second one out)
                                    return refuse(format!("REPLACE of `{name}`, which two tables have"));
                                }
                                replaced.push(name);
                                items.push((Some(e), made_column(Rc::from(name.as_str()), None), None));
                                continue;
                            }
                            if let Some((_, to)) =
                                rename.iter().find(|(x, _)| x.eq_ignore_ascii_case(&c.name))
                            {
                                c.name = Rc::from(to.as_str());
                            }
                            items.push((None, c, Some(off + i)));
                        }
                    }
                    if let Some(x) = absent.first().filter(|_| any) {
                        return fail(format!("There is no column `{x}` to EXCLUDE."));
                    }
                    let lacks = replace.iter().find(|(_, x)| !replaced.contains(&x));
                    if let Some((_, x)) = lacks.filter(|_| any) {
                        return fail(format!("There is no column `{x}` to REPLACE."));
                    }
                    if any && !exclude.is_empty() && items.len() == before {
                        return fail("EXCLUDE leaves no column of the *.".into());
                    }
                    if !any {
                        return match q {
                            Some(q) => fail(format!("There is no table `{q}` for `{q}.*`.")),
                            None => refuse("SELECT * without FROM"),
                        };
                    }
                }
                Item::Expr { expr, alias, text } => {
                    let mut unnamed = None;
                    let name: Rc<str> = match (alias, expr) {
                        (Some(a), _) => Rc::from(a.as_str()),
                        (None, Expr::Column { qualifier, name }) => {
                            match self.resolve(&sc, qualifier.as_deref(), name)? {
                                Resolved::Local(_, c) => Rc::clone(&c.name),
                                Resolved::Outer(_, c) => c.name,
                            }
                        }
                        (None, _) if self.d == Dialect::Duckdb => match super::names::duck_name(expr) {
                            Ok(n) => Rc::from(n),
                            Err(why) => {
                                unnamed = Some(Rc::from(why));
                                Rc::from(text.as_str())
                            }
                        },
                        (None, _) => Rc::from(text.as_str()),
                    };
                    items.push((Some(expr), made_column(name, unnamed), None));
                }
            }
        }
        let aggregate = !s.group.is_empty()
            || s.group_all
            || s.having.is_some()
            || s.items.iter().any(|i| match i {
                Item::Expr { expr, .. } => has_aggregate(expr),
                Item::Star { replace, .. } => replace.iter().any(|(e, _)| has_aggregate(e)),
            })
            || order.iter().any(|o| has_aggregate(&o.expr));
        // GROUP BY terms: a position or an alias names a result column
        let mut group_ast = Vec::new();
        // GROUP BY ALL: by every result expression that holds no aggregate
        for (e, ..) in items.iter().filter(|_| s.group_all) {
            match e {
                Some(e) if has_aggregate(e) => {}
                Some(e) => group_ast.push((*e).clone()),
                None => return refuse("GROUP BY ALL with * among the results"),
            }
        }
        for g in &s.group {
            let e = if let Some(k) = literal_int(g) {
                match usize::try_from(k)
                    .ok()
                    .and_then(|k| k.checked_sub(1))
                    .and_then(|k| items.get(k))
                {
                    Some((Some(e), ..)) => (*e).clone(),
                    _ => return fail(format!("GROUP BY {k} names no result expression.")),
                }
            } else if let Expr::Column {
                qualifier: None,
                name,
            } = g
                && sc.resolve(None, name).is_err()
                && let Some((Some(e), ..)) = items.iter().find(|(_, c, _)| c.name.eq_ignore_ascii_case(name))
            {
                (*e).clone()
            } else {
                g.clone()
            };
            if has_aggregate(&e) {
                return refuse("an aggregate in GROUP BY");
            }
            group_ast.push(e);
        }
        let mut specs: Vec<AggSpec> = Vec::new();
        let group: Vec<Bound> = group_ast
            .iter()
            .map(|g| self.bind(g, &sc, &mut Vec::new(), &Mode::Row("GROUP BY")))
            .collect::<Res<_>>()?;
        let wins = RefCell::new(Vec::new());
        let mode = if aggregate {
            Mode::Group {
                group_ast: &group_ast,
                group: &group,
            }
        } else {
            Mode::Items {
                wins: &wins,
                width: sc.width(),
                aliases: &[],
            }
        };
        // bind the result expressions
        let mut out_b: Vec<B> = Vec::with_capacity(items.len());
        for (e, meta, pos) in &mut items {
            match (*e, *pos) {
                (_, Some(p)) => {
                    if aggregate {
                        let found = group.iter().position(|g| matches!(g.b, B::Col(c) if c == p));
                        match found {
                            Some(k) => out_b.push(B::Key(k)),
                            None => {
                                return refuse(format!(
                                    "the column `{}` in an aggregate query without grouping it",
                                    meta.name
                                ));
                            }
                        }
                    } else {
                        out_b.push(B::Col(p));
                    }
                }
                (Some(e), None) => {
                    let b = self.bind(e, &sc, &mut specs, &mode)?;
                    meta.fam = b.fam;
                    meta.dec = b.dec;
                    meta.aff = b.aff;
                    meta.coll = b.collation();
                    if let Expr::Column { qualifier, name } = e {
                        let c = match self.resolve(&sc, qualifier.as_deref(), name)? {
                            Resolved::Local(_, c) => c.clone(),
                            Resolved::Outer(_, c) => c,
                        };
                        meta.ty = c.ty;
                        meta.typed = c.typed;
                    }
                    out_b.push(b.b);
                }
                (None, None) => return refuse("an empty result column"),
            }
        }
        // ORDER BY: a position, a result name, else an expression of the rows
        enum OrderKey {
            Out(usize),
            Expr(B),
        }
        let mut keys = Vec::new();
        let mut dirs: Vec<(bool, Option<bool>)> = Vec::new();
        let collation = |k: usize| items.get(k).and_then(|(_, c, _)| c.coll);
        for o in order {
            if o.all {
                for k in 0..items.len() {
                    keys.push((OrderKey::Out(k), known(collation(k))?));
                    dirs.push((o.desc, o.nulls_first));
                }
                continue;
            }
            dirs.push((o.desc, o.nulls_first));
            // `ORDER BY 1 COLLATE NOCASE`, `ORDER BY name COLLATE NOCASE`: the result column still
            let (term, given) = match &o.expr {
                Expr::Collate(x, c) => (&**x, Some(*c)),
                e => (e, None),
            };
            let by_name = match term {
                Expr::Column {
                    qualifier: None,
                    name,
                } => {
                    let named = |c: &ColMeta| c.name.eq_ignore_ascii_case(name);
                    // in SQLite a column of `*` or an `AS` name before a column written as it is
                    let given = |item: &(Option<&Expr>, ColMeta, Option<usize>)| {
                        named(&item.1)
                            && !matches!(item.0, Some(Expr::Column { name: n, .. }) if n.eq_ignore_ascii_case(name))
                    };
                    let first = items.iter().position(given).filter(|_| self.d == Dialect::Sqlite);
                    first.or_else(|| items.iter().position(|(_, c, _)| named(c)))
                }
                _ => None,
            };
            let k = if let Some(k) = literal_int(term) {
                match usize::try_from(k).ok().filter(|&k| k >= 1 && k <= items.len()) {
                    Some(k) => (OrderKey::Out(k - 1), known(given.or(collation(k - 1)))?),
                    None => return fail(format!("ORDER BY {k} names no result column.")),
                }
            } else if let Some(k) = by_name {
                (OrderKey::Out(k), known(given.or(collation(k)))?)
            } else {
                if s.distinct {
                    return refuse("ORDER BY an expression that is not a result column of SELECT DISTINCT");
                }
                let b = self.bind(&o.expr, &sc, &mut specs, &mode)?;
                let c = known(b.collation())?;
                (OrderKey::Expr(b.b), c)
            };
            keys.push(k);
        }
        let having = match &s.having {
            Some(h) => {
                let b = self.bind(h, &sc, &mut specs, &mode)?;
                self.condition_fam(b.fam, "HAVING")?;
                Some(b.b)
            }
            None => None,
        };
        let qualify = match &s.qualify {
            Some(_) if aggregate => return refuse("QUALIFY in an aggregate query"),
            Some(q) => {
                let aliases: Vec<(Rc<str>, &Expr)> = items
                    .iter()
                    .filter_map(|(e, c, _)| e.map(|e| (Rc::clone(&c.name), e)))
                    .collect();
                let mode = Mode::Items {
                    wins: &wins,
                    width: sc.width(),
                    aliases: &aliases,
                };
                let b = self.bind(q, &sc, &mut specs, &mode)?;
                self.condition_fam(b.fam, "QUALIFY")?;
                Some(b.b)
            }
            None => None,
        };
        let wins = wins.into_inner();
        if qualify.is_some() && wins.is_empty() {
            return fail("QUALIFY needs a window function in it or among the results.".into());
        }
        // without ORDER BY, rows come sorted by the first window's partition and order
        if order.is_empty()
            && let Some(w) = wins.first()
        {
            for p in &w.partition {
                keys.push((OrderKey::Expr(p.clone()), Coll::Binary));
                dirs.push((false, None));
            }
            for (b, desc, nf) in &w.order {
                keys.push((OrderKey::Expr(b.clone()), Coll::Binary));
                dirs.push((*desc, *nf));
            }
        }
        if probe {
            let cols: Vec<ColMeta> = items.into_iter().map(|(_, c, _)| c).collect();
            let rows = Store::new(cols.len());
            return Ok(Rel { cols, rows });
        }
        // the columns some expression reads: the others are not held
        let width = sc.width();
        let of_keys = keys.iter().filter_map(|(k, _)| match k {
            OrderKey::Expr(b) => Some(b),
            OrderKey::Out(_) => None,
        });
        let of_wins = wins.iter().flat_map(WinSpec::exprs);
        let all = (out_b.iter().chain(of_keys).chain(of_wins))
            .chain(group.iter().map(|g| &g.b))
            .chain(specs.iter().flat_map(AggSpec::exprs))
            .chain(having.iter().chain(&qualify).chain(&filter))
            .chain(ons.iter().map(|(_, on, _)| on));
        let read = reads_of(all, width + wins.len());
        let input = Input {
            rels: &rels,
            ons: &ons,
            filter: filter.as_ref(),
            read: &read,
            width,
        };
        // rows or groups, and what they are sorted by besides their own columns
        let mut result = Store::new(items.len());
        let mut by = Store::new(keys.len());
        let sorted_by = |result: &Store, by: &Store| -> Res<Vec<u32>> {
            let columns = keys.iter().enumerate().map(|(at, k)| match k {
                (OrderKey::Out(i), Coll::Binary) => result.column(*i),
                _ => by.column(at),
            });
            self.sorted(result.len(), &columns.collect::<Vec<_>>(), &dirs)
        };
        let mut seen = match s.distinct {
            true => {
                let colls = items.iter().map(|(_, c, _)| known(c.coll));
                Some(Different::new(colls.collect::<Res<Vec<_>>>()?, self.d))
            }
            false => None,
        };
        // the first ones only, when no more are kept: sorted now and then, the others let go
        let unsorted = dirs.is_empty();
        let kept = kept.filter(|_| (unsorted || !s.distinct) && !self.by_rows());
        let mut emit = |row: &[Val], g: Option<(&[Val], &[Val])>| -> Res<bool> {
            for condition in having.iter().chain(&qualify) {
                if self.truth(&self.eval(condition, row, g)?)? != Some(true) {
                    return Ok(true);
                }
            }
            let mut out = Vec::with_capacity(out_b.len());
            for b in &out_b {
                out.push(self.eval(b, row, g)?);
            }
            if let Some(seen) = &mut seen {
                match v(seen.find(&result, &out))? {
                    Ok(_) => return Ok(true),
                    Err(hash) => {
                        self.numbered(result.len())?;
                        seen.add(result.len(), hash);
                    }
                }
            }
            for (at, (key, coll)) in keys.iter().enumerate() {
                let k = match key {
                    OrderKey::Out(_) if *coll == Coll::Binary => continue,
                    OrderKey::Out(i) => out.get(*i).cloned().unwrap_or(Val::Null),
                    OrderKey::Expr(b) => self.eval(b, row, g)?,
                };
                if let Some(c) = by.column_mut(at) {
                    c.push(&coll.fold(k));
                }
            }
            result.push(&out);
            let Some(n) = kept else { return Ok(true) };
            if unsorted {
                return Ok(result.len() < n);
            }
            if result.len() >= n.saturating_mul(2).saturating_add(SORTED_AT_ONCE) {
                let mut first = sorted_by(&result, &by)?;
                first.truncate(n);
                result.keep(&first);
                by.keep(&first);
            }
            Ok(true)
        };
        // each row that FROM gives and WHERE keeps, the window functions' values after it
        let rows = |take: &mut dyn FnMut(&[Val]) -> Res<bool>| -> Res<()> {
            if wins.is_empty() {
                return self.input(&input, stream, take);
            }
            let mut held = Store::new(width);
            self.input(&input, stream, &mut |row| {
                held.push(row);
                Ok(true)
            })?;
            for w in &wins {
                let values = self.window(w, &held)?;
                held.add_column(values);
            }
            let mut row = vec![Val::Null; held.width()];
            for i in 0..held.len() {
                held.load(i, &read, &mut row);
                if !take(&row)? {
                    break;
                }
            }
            Ok(())
        };
        if aggregate {
            let colls = group
                .iter()
                .map(|g| known(g.collation()))
                .collect::<Res<Vec<_>>>()?;
            let picks =
                self.d == Dialect::Sqlite && specs.iter().any(|s| matches!(s.f, AggFn::Min | AggFn::Max));
            // each group's values, those of its first row, and what is gathered of its rows
            let mut firsts = Store::new(group.len());
            let mut index = Different::new(colls.clone(), self.d);
            let mut groups: Vec<Vec<Gather>> = Vec::new();
            let mut kv = Vec::with_capacity(group.len());
            rows(&mut |r| {
                self.tick(1)?;
                kv.clear();
                for g in &group {
                    kv.push(self.eval(&g.b, r, None)?);
                }
                let gi = match v(index.find(&firsts, &kv))? {
                    Ok(gi) => {
                        // SQLite then takes the group's columns from the row of the MIN or MAX
                        if picks
                            && (kv.iter().enumerate())
                                .any(|(i, x)| !same_value(&firsts.get(gi as usize, i), x))
                        {
                            return refuse(
                                "MIN() or MAX() beside a GROUP BY whose equal values are written differently",
                            );
                        }
                        gi as usize
                    }
                    Err(hash) => {
                        self.check_rows(groups.len().saturating_add(1))?;
                        self.numbered(groups.len())?;
                        index.add(groups.len(), hash);
                        firsts.push(&kv);
                        groups.push(specs.iter().map(Gather::new).collect());
                        groups.len() - 1
                    }
                };
                for (acc, spec) in groups.get_mut(gi).into_iter().flatten().zip(&specs) {
                    self.gather(acc, spec, r)?;
                }
                Ok(true)
            })?;
            drop(index);
            if groups.is_empty() && group.is_empty() {
                groups.push(specs.iter().map(Gather::new).collect());
            }
            // SQLite sorts the rows by the GROUP BY to group them
            let order = match self.d {
                Dialect::Sqlite => {
                    let by: Vec<(usize, Coll)> = colls.into_iter().enumerate().collect();
                    self.order_of(&firsts, groups.len(), &by, &vec![(false, None); by.len()])?
                }
                Dialect::Duckdb => (0..groups.len() as u32).collect(),
            };
            for at in order {
                let accs = groups
                    .get_mut(at as usize)
                    .map(std::mem::take)
                    .unwrap_or_default();
                let aggs = accs
                    .into_iter()
                    .zip(&specs)
                    .map(|(a, spec)| self.gathered(a, spec))
                    .collect::<Res<Vec<_>>>()?;
                if !emit(&[], Some((&firsts.row(at as usize), &aggs)))? {
                    break;
                }
            }
        } else if kept != Some(0) {
            rows(&mut |r| {
                self.tick(1)?;
                emit(r, None)
            })?;
        }
        if !dirs.is_empty() {
            let order = sorted_by(&result, &by)?;
            drop(by);
            result.keep(&order);
        }
        let mut cols: Vec<ColMeta> = items.into_iter().map(|(_, c, _)| c).collect();
        for (i, c) in cols.iter_mut().enumerate() {
            if !c.typed {
                c.ty = infer_type(&result, i, self.d);
            }
        }
        Ok(Rel { cols, rows: result })
    }

    /// Gives `take` the rows of `FROM` that `WHERE` keeps, one after the other, until it asks for no more: a row of the
    /// first table, then each row on the right that goes with it, and so on for the next join. `stream`: the first
    /// table's rows, when it is not held.
    fn input(
        &self,
        of: &Input<'_, '_>,
        stream: Option<RowsOf<'_>>,
        take: &mut dyn FnMut(&[Val]) -> Res<bool>,
    ) -> Res<()> {
        let mut give = |row: &[Val]| -> Res<bool> {
            if let Some(w) = of.filter {
                self.tick(1)?;
                if self.truth(&self.eval(w, row, None)?)? != Some(true) {
                    return Ok(true);
                }
            }
            take(row)
        };
        let mut row = vec![Val::Null; of.width];
        let Some(first) = of.rels.first() else {
            give(&row)?;
            return Ok(());
        };
        let outer = of.ons.iter().any(|(j, ..)| j.right);
        let mut steps = Vec::with_capacity(of.ons.len());
        let mut before = first.cols.len();
        for ((j, on, pairs), right) in of.ons.iter().zip(of.rels.iter().skip(1)) {
            let (rows, width) = (&right.rel.rows, right.cols.len());
            // what WHERE asks of two tables of a comma holds in their join too, unless a later one adds rows to it
            let mut asked = vec![on];
            asked.extend(of.filter.filter(|_| !j.left && !outer));
            let end = before.saturating_add(width);
            let read = of.read.iter().filter(|c| (before..end).contains(*c));
            steps.push(Step {
                left: j.left,
                on,
                pairs,
                rows,
                places: before..end,
                read: read.map(|c| c - before).collect(),
                matches: match self.by_rows() {
                    true => None,
                    false => Matches::of(self, &asked, before, rows, width)?,
                },
                met: vec![false; if j.right { rows.len() } else { 0 }],
                given: 0,
                next: Next::Each(0),
                matched: false,
            });
            before = end;
        }
        let read: Vec<usize> = of
            .read
            .iter()
            .copied()
            .filter(|c| *c < first.cols.len())
            .collect();
        if let Some(rows) = stream {
            let cost = 1 + of.width as u64 / 64;
            for (i, r) in rows.enumerate() {
                let mut r = r?;
                self.check_rows(i.saturating_add(1))?;
                self.tick(cost)?;
                for c in &read {
                    if let Some(to) = row.get_mut(*c) {
                        *to = r.get_mut(*c).map_or(Val::Null, std::mem::take);
                    }
                }
                if !self.joined(&mut steps, 0, &mut row, &mut give)? {
                    return Ok(());
                }
            }
        } else {
            for i in 0..first.rel.rows.len() {
                first.rel.rows.load(i, &read, &mut row);
                if !self.joined(&mut steps, 0, &mut row, &mut give)? {
                    return Ok(());
                }
            }
        }
        // the rows on the right that none on the left goes with, their columns of USING with those
        for at in 0..steps.len() {
            let Some(step) = steps.get_mut(at) else { continue };
            let met = std::mem::take(&mut step.met);
            for (i, _) in met.iter().enumerate().filter(|(_, met)| !**met) {
                let Some(step) = steps.get_mut(at) else { continue };
                step.given = step.given.saturating_add(1);
                self.check_rows(step.given)?;
                row.iter_mut().for_each(|v| *v = Val::Null);
                step.load(i, &mut row);
                for (l, c) in step.pairs {
                    if let Some(to) = row.get_mut(*l) {
                        *to = step.rows.get(i, *c);
                    }
                }
                if !self.joined(&mut steps, at + 1, &mut row, &mut give)? {
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    /// Gives `give` the rows that the joins from `start` on make of `row`; `false` when it asks for no more.
    fn joined(
        &self,
        steps: &mut [Step<'_>],
        start: usize,
        row: &mut [Val],
        give: &mut dyn FnMut(&[Val]) -> Res<bool>,
    ) -> Res<bool> {
        if start >= steps.len() {
            return give(row);
        }
        let mut at = start;
        // whether the join `at` begins with the row made so far
        let mut begins = true;
        loop {
            let Some(step) = steps.get_mut(at) else {
                return Ok(true);
            };
            if begins {
                self.tick(1)?;
                step.matched = false;
                step.next = match step.matches.as_mut().and_then(|m| m.first(self, row)) {
                    Some(found) => Next::Found(found),
                    None => Next::Each(0),
                };
            }
            match step.advance() {
                Some(i) => {
                    self.tick(1)?;
                    step.load(i, row);
                    if self.truth(&self.eval(step.on, row, None)?)? != Some(true) {
                        begins = false;
                        continue;
                    }
                    step.matched = true;
                    if let Some(met) = step.met.get_mut(i) {
                        *met = true;
                    }
                }
                // a row on the left that none goes with is given once
                None if step.left && !step.matched => {
                    step.matched = true;
                    for v in row.get_mut(step.places.clone()).unwrap_or_default() {
                        *v = Val::Null;
                    }
                }
                None if at == start => return Ok(true),
                None => {
                    at -= 1;
                    begins = false;
                    continue;
                }
            }
            step.given = step.given.saturating_add(1);
            self.check_rows(step.given)?;
            // the next join has the row, or it is whole
            begins = at + 1 < steps.len();
            if begins {
                at += 1;
            } else if !give(row)? {
                return Ok(false);
            }
        }
    }

    /// A window function's value for each row (rows after WHERE, in their order): rows split by
    /// the partition, each partition sorted by the window's order (ties in row order), then
    /// each row's value from its position, its peers and its frame.
    fn window(&self, w: &WinSpec, rows: &Store) -> Res<Column> {
        let d = self.d;
        let n = rows.len();
        self.numbered(n)?;
        self.tick(n as u64)?;
        // the partition of each row, and the values of each partition
        let by: Vec<Read<'_>> = w.partition.iter().map(|b| Read::new(b, rows.width())).collect();
        let mut parts = Store::new(by.len());
        let mut index = Different::new(vec![Coll::Binary; by.len()], d);
        let mut of = Vec::with_capacity(if by.is_empty() { 0 } else { n });
        let mut sizes: Vec<usize> = vec![n; usize::from(by.is_empty() && n > 0)];
        for i in (0..n).take_while(|_| !by.is_empty()) {
            let key = by
                .iter()
                .map(|b| self.read(b, rows, i))
                .collect::<Res<Vec<_>>>()?;
            let at = match v(index.find(&parts, &key))? {
                Ok(at) => at,
                Err(hash) => {
                    index.add(parts.len(), hash);
                    parts.push(&key);
                    sizes.push(0);
                    (parts.len() - 1) as u32
                }
            };
            of.push(at);
            if let Some(size) = sizes.get_mut(at as usize) {
                *size += 1;
            }
        }
        drop((parts, index));
        // the rows, one partition after the other
        let mut order: Vec<u32> = (0..n as u32).collect();
        if !of.is_empty() {
            let mut ends = Vec::with_capacity(sizes.len());
            let mut end = 0;
            for size in &sizes {
                ends.push(end);
                end += size;
            }
            for (i, at) in of.iter().enumerate() {
                if let Some(end) = ends.get_mut(*at as usize) {
                    if let Some(to) = order.get_mut(*end) {
                        *to = i as u32;
                    }
                    *end += 1;
                }
            }
        }
        drop(of);
        // what they are sorted by: a column of theirs, or one made
        let mut made = Store::new(w.order.len());
        for (at, (b, ..)) in w.order.iter().enumerate() {
            if let Some(c) = made.column_mut(at).filter(|_| !matches!(b, B::Col(_))) {
                let b = Read::new(b, rows.width());
                for i in 0..n {
                    c.push(&self.read(&b, rows, i)?);
                }
            }
        }
        let keys = w.order.iter().enumerate().map(|(at, (b, ..))| match b {
            B::Col(c) => rows.column(*c),
            _ => made.column(at),
        });
        let dirs: Vec<(bool, Option<bool>)> = w.order.iter().map(|(_, d, n)| (*d, *n)).collect();
        let keys = self.placed(&keys.collect::<Vec<_>>(), &dirs);
        let args: Vec<Read<'_>> = w.args.iter().map(|b| Read::new(b, rows.width())).collect();
        let keep = w.filter.as_ref().map(|b| Read::new(b, rows.width()));
        let mut out = Column::default();
        let mut from = 0usize;
        for m in sizes {
            let Some(sorted) = order.get_mut(from..from.saturating_add(m)) else {
                continue;
            };
            from += m;
            self.tick(m as u64)?;
            if !keys.is_empty() {
                v(store::sort(sorted, &keys, d))?;
            }
            let sorted = &*sorted;
            // peer groups (rows whose ORDER BY values are equal): each row's group, first and
            // last position
            let mut group = Vec::with_capacity(m);
            let mut g = 0usize;
            for (p, pair) in sorted.windows(2).enumerate() {
                if p == 0 {
                    group.push(0);
                }
                if let [a, b] = pair {
                    let (o, why) = store::compare(&keys, *a as usize, *b as usize, d);
                    if let Some(why) = why {
                        return fail(why);
                    }
                    g += usize::from(o.is_ne());
                }
                group.push(g);
            }
            if m == 1 {
                group.push(0);
            }
            let mut first = Vec::with_capacity(m);
            for p in 0..m {
                let start = match (p.checked_sub(1), group.get(p)) {
                    (Some(q), Some(gp)) if group.get(q) == Some(gp) => first.get(q).copied().unwrap_or(p),
                    _ => p,
                };
                first.push(start);
            }
            let mut last = vec![0usize; m];
            for p in (0..m).rev() {
                let end = match group.get(p) {
                    Some(gp) if group.get(p + 1) == Some(gp) => last.get(p + 1).copied().unwrap_or(p),
                    _ => p,
                };
                if let Some(l) = last.get_mut(p) {
                    *l = end;
                }
            }
            let row = |p: usize| sorted.get(p).map_or(usize::MAX, |i| *i as usize);
            let arg = |k: usize, p: usize| -> Res<Val> {
                match args.get(k) {
                    Some(b) => self.read(b, rows, row(p)),
                    None => Ok(Val::Null),
                }
            };
            // the frame of the row at p: its first and last positions (None when empty)
            let frame = |p: usize| -> Option<(usize, usize)> {
                let (a, b) = (w.frame.start, w.frame.end);
                let at = |x: FrameBound, start: bool| -> Option<usize> {
                    match x {
                        FrameBound::Preceding(n) | FrameBound::Following(n)
                            if w.frame.unit == FrameUnit::Groups =>
                        {
                            let (g, last_group) = (*group.get(p)?, *group.last()?);
                            let n = usize::try_from(n).unwrap_or(usize::MAX);
                            let to = match x {
                                FrameBound::Preceding(_) => match g.checked_sub(n) {
                                    Some(to) => to,
                                    None if start => 0,
                                    None => return None,
                                },
                                _ => match g.saturating_add(n) {
                                    to if to <= last_group => to,
                                    _ if start => return None,
                                    _ => last_group,
                                },
                            };
                            let of = group.partition_point(|g| *g < to);
                            if start { Some(of) } else { last.get(of).copied() }
                        }
                        FrameBound::UnboundedPreceding => Some(0),
                        FrameBound::UnboundedFollowing => m.checked_sub(1),
                        FrameBound::CurrentRow if w.frame.unit != FrameUnit::Rows => {
                            if start {
                                first.get(p).copied()
                            } else {
                                last.get(p).copied()
                            }
                        }
                        FrameBound::CurrentRow => Some(p),
                        FrameBound::Preceding(n) => {
                            match usize::try_from(n).ok().and_then(|n| p.checked_sub(n)) {
                                Some(x) => Some(x),
                                None if start => Some(0),
                                None => None,
                            }
                        }
                        FrameBound::Following(n) => usize::try_from(n).ok().and_then(|n| p.checked_add(n)),
                    }
                };
                let s = at(a, true)?;
                let e = at(b, false)?.min(m.checked_sub(1)?);
                (s <= e).then_some((s, e))
            };
            // whether the frame of the row at p leaves out the one at q
            let out_of = |p: usize, q: usize| -> bool {
                let equal = || first.get(p) == first.get(q);
                match w.frame.exclude {
                    FrameExclude::NoOthers => false,
                    FrameExclude::CurrentRow => p == q,
                    FrameExclude::Group => equal(),
                    FrameExclude::Ties => p != q && equal(),
                }
            };
            let grows =
                w.frame.start == FrameBound::UnboundedPreceding && w.frame.exclude == FrameExclude::NoOthers;
            let mut running: Option<(Acc, usize)> = None;
            for p in 0..m {
                let pos = |x: usize| int64(i64::try_from(x.saturating_add(1)).unwrap_or(i64::MAX));
                let x = match w.f {
                    WinFn::RowNumber => pos(p),
                    WinFn::Rank => pos(first.get(p).copied().unwrap_or(p)),
                    WinFn::DenseRank => pos(group.get(p).copied().unwrap_or(0)),
                    WinFn::Ntile => {
                        let n = match arg(0, p)? {
                            Val::Int(n, ..) if n > 0 => usize::try_from(n).unwrap_or(usize::MAX),
                            _ => return fail("The argument of NTILE must be a positive integer.".into()),
                        };
                        // m rows in n groups: the first m % n groups one row larger
                        let size = m / n;
                        let big = (m % n).saturating_mul(size + 1);
                        let bucket = if p < big {
                            p / (size + 1)
                        } else {
                            (m % n) + (p - big) / size.max(1)
                        };
                        pos(bucket)
                    }
                    WinFn::Lag | WinFn::Lead => {
                        let k = if w.args.len() > 1 {
                            match arg(1, p)? {
                                Val::Int(k, ..) if k >= 0 => Some(usize::try_from(k).unwrap_or(usize::MAX)),
                                Val::Null => None,
                                _ => {
                                    return fail(format!(
                                        "The offset of {} must be a non-negative integer.",
                                        if w.f == WinFn::Lag { "LAG" } else { "LEAD" }
                                    ));
                                }
                            }
                        } else {
                            Some(1)
                        };
                        let target = k.and_then(|k| {
                            if w.f == WinFn::Lag {
                                p.checked_sub(k)
                            } else {
                                p.checked_add(k).filter(|&t| t < m)
                            }
                        });
                        match (k, target) {
                            (None, _) => Val::Null,
                            (_, Some(t)) => widen(arg(0, t)?, w.fam),
                            (_, None) => widen(arg(2, p)?, w.fam),
                        }
                    }
                    WinFn::FirstValue => match frame(p).and_then(|(s, e)| (s..=e).find(|q| !out_of(p, *q))) {
                        Some(q) => arg(0, q)?,
                        None => Val::Null,
                    },
                    WinFn::LastValue => {
                        match frame(p).and_then(|(s, e)| (s..=e).rev().find(|q| !out_of(p, *q))) {
                            Some(q) => arg(0, q)?,
                            None => Val::Null,
                        }
                    }
                    WinFn::Agg(f) => {
                        let fr = frame(p);
                        let step = |acc: &mut Acc, q: usize| -> Res<()> {
                            self.tick(1)?;
                            if let Some(keep) = &keep
                                && self.truth(&self.read(keep, rows, row(q))?)? != Some(true)
                            {
                                return Ok(());
                            }
                            let x = if f == AggFn::CountStar {
                                None
                            } else {
                                Some(arg(0, q)?)
                            };
                            if !grows
                                && matches!(f, AggFn::Sum | AggFn::Avg)
                                && matches!(
                                    x,
                                    Some(Val::Real(_) | Val::Float(_) | Val::Text(_) | Val::Blob(_))
                                )
                            {
                                return refuse(format!(
                                    "{}() of values other than integers over a window frame whose start moves",
                                    if f == AggFn::Sum { "SUM" } else { "AVG" }
                                ));
                            }
                            let sep = match f {
                                AggFn::Concat if w.args.len() > 1 => Some(arg(1, q)?),
                                _ => None,
                            };
                            v(acc.step(x, sep, d))
                        };
                        let acc = if grows {
                            // frames from the partition's start only grow: add what each gains
                            let (acc, upto) = running.get_or_insert_with(|| (Acc::new(f, w.coll), 0));
                            if let Some((_, e)) = fr {
                                for q in *upto..=e {
                                    step(acc, q)?;
                                }
                                *upto = (*upto).max(e + 1);
                            }
                            acc.clone()
                        } else {
                            let mut acc = Acc::new(f, w.coll);
                            if let Some((s, e)) = fr {
                                for q in (s..=e).filter(|q| !out_of(p, *q)) {
                                    step(&mut acc, q)?;
                                }
                            }
                            acc
                        };
                        let x = v(acc.finish(d))?;
                        // each row holds its own text: a running one grows with the partition
                        if let (AggFn::Concat, Val::Text(t)) = (f, &x) {
                            self.tick(t.len() as u64)?;
                        }
                        x
                    }
                };
                out.push(&x);
            }
        }
        // from the order of the partitions to that of the rows
        let mut place = vec![0u32; n];
        for (at, row) in order.iter().enumerate() {
            if let Some(to) = place.get_mut(*row as usize) {
                *to = at as u32;
            }
        }
        Ok(out.pick(&place))
    }

    /// The value of an expression for a row held.
    fn read(&self, of: &Read<'_>, rows: &Store, row: usize) -> Res<Val> {
        if let B::Col(c) = of.b {
            return Ok(rows.get(row, *c));
        }
        let Ok(mut values) = of.row.try_borrow_mut() else {
            return busy();
        };
        rows.load(row, &of.columns, &mut values);
        self.eval(of.b, &values, None)
    }

    /// Sorts rows by their keys: each key ascending or descending, NULLs first or last as
    /// written, else as the dialect places them (SQLite: NULLs are the smallest values; DuckDB:
    /// NULLs last).
    fn sort<T>(&self, rows: &mut [(T, Vec<Val>)], dirs: &[(bool, Option<bool>)]) -> Res<()> {
        self.tick(rows.len() as u64)?;
        let d = self.d;
        let mut error: Option<String> = None;
        let placed: Vec<Placed> = dirs.iter().map(|dir| Placed::of(*dir, d)).collect();
        rows.sort_by(|(_, a), (_, b)| {
            for (i, by) in placed.iter().enumerate() {
                let (x, y) = (a.get(i).unwrap_or(&Val::Null), b.get(i).unwrap_or(&Val::Null));
                let o = match (x.is_null(), y.is_null()) {
                    (true, true) => std::cmp::Ordering::Equal,
                    (true, false) => by.null,
                    (false, true) => by.null.reverse(),
                    (false, false) => {
                        let (o, why) = store::ordered(x, y, d);
                        if let Some(why) = why {
                            error.get_or_insert(why);
                        }
                        if by.desc { o.reverse() } else { o }
                    }
                };
                if o != std::cmp::Ordering::Equal {
                    return o;
                }
            }
            std::cmp::Ordering::Equal
        });
        match error {
            Some(e) => fail(e),
            None => Ok(()),
        }
    }

    fn condition_fam(&self, f: Fam, clause: &str) -> Res<()> {
        if self.d == Dialect::Duckdb && !matches!(f, Fam::Bool | Fam::Int | Fam::Null) {
            return refuse(format!("a {} value as the condition of {clause}", f.name()));
        }
        Ok(())
    }

    fn truth(&self, x: &Val) -> Res<Option<bool>> {
        match self.d {
            Dialect::Sqlite => v(val::sqlite_truth(x)),
            Dialect::Duckdb => match x {
                Val::Null => Ok(None),
                Val::Bool(b) => Ok(Some(*b)),
                Val::Int(i, ..) => Ok(Some(*i != 0)),
                other => fail(format!(
                    "BIcraft's SQL subset does not use {} values as conditions.",
                    other.type_name(self.d)
                )),
            },
        }
    }

    fn boolean(&self, b: Option<bool>) -> Val {
        match (b, self.d) {
            (None, _) => Val::Null,
            (Some(b), Dialect::Sqlite) => int64(i64::from(b)),
            (Some(b), Dialect::Duckdb) => Val::Bool(b),
        }
    }

    fn bound(&self, b: B, fam: Fam, aff: char) -> Bound {
        let fam = if self.d == Dialect::Sqlite { Fam::Any } else { fam };
        let dec = match &b {
            B::Lit(Val::Dec(_, s)) | B::Scaled(_, s) => Some(*s),
            _ => None,
        };
        Bound {
            b,
            fam,
            aff,
            int: None,
            dec,
            coll: None,
        }
    }

    /// The columns `j` joins by: those of `USING`, or in a `NATURAL` join those that both sides have.
    fn common_names(&self, j: &Join, left: &[Source], right: &Source) -> Res<Vec<String>> {
        if !j.natural {
            return Ok(j.using.clone());
        }
        let has = |c: &&ColMeta| {
            let mut all = left.iter().flat_map(|s| &s.cols);
            all.any(|l| l.name.eq_ignore_ascii_case(&c.name))
        };
        let common: Vec<String> = right
            .cols
            .iter()
            .filter(has)
            .map(|c| c.name.to_string())
            .collect();
        if common.is_empty() && self.d == Dialect::Duckdb {
            return fail("The tables of a NATURAL JOIN have no column of the same name.".into());
        }
        Ok(common)
    }

    /// The condition of `JOIN right USING (names)`: each name's column on the left equal to the
    /// one on the right, whose copy is then named only with its table. `completed`: the join keeps rows of the
    /// right alone, whose values the columns on the left then hold; where these are, and those on the right.
    fn using(
        &self,
        names: &[String],
        left: &mut [Source],
        right: &mut Source,
        (view, depth): (Option<&str>, usize),
        completed: bool,
    ) -> Res<(B, Vec<(usize, usize)>)> {
        let sc = scope_of(left, view, depth);
        let mut on: Option<B> = None;
        let mut pairs = Vec::new();
        for name in names {
            let missing = || format!("USING ({name}) needs a column `{name}` on both sides of the JOIN.");
            let same = |c: &ColMeta| c.name.eq_ignore_ascii_case(name);
            // SQLite takes the first table that has it; in DuckDB two are ambiguous
            let l = match self.d {
                Dialect::Sqlite => sc.rels.iter().find_map(|(_, cols, off)| {
                    cols.iter()
                        .position(same)
                        .and_then(|i| Some((off + i, cols.get(i)?)))
                }),
                Dialect::Duckdb => sc.find(None, name)?,
            };
            let (Some((lp, lc)), Some(ri)) = (l, right.cols.iter().position(same)) else {
                return fail(missing());
            };
            let Some(rc) = right.cols.get_mut(ri) else {
                return fail(missing());
            };
            let mut a = Bound::column(B::Col(lp), lc);
            let mut b = Bound::column(B::Col(sc.width() + ri), rc);
            rc.merged = true;
            if completed {
                if self.d == Dialect::Duckdb && (lc.fam != rc.fam || lc.int != rc.int) {
                    return refuse("a RIGHT or FULL JOIN by columns of two types");
                }
                pairs.push((lp, ri));
            }
            let co = self.coerce(&mut a, &mut b, "USING")?;
            let equal = B::Cmp(BinOp::Eq, Box::new(a.b), Box::new(b.b), co);
            on = Some(match on {
                Some(on) => B::And(Box::new(on), Box::new(equal)),
                None => equal,
            });
        }
        for (at, _) in &pairs {
            let mut at = *at;
            for s in left.iter_mut() {
                match s.cols.get_mut(at) {
                    Some(c) => {
                        c.filled = true;
                        break;
                    }
                    None => at -= s.cols.len(),
                }
            }
        }
        match on {
            Some(on) => Ok((on, pairs)),
            None => refuse("USING without a column"),
        }
    }

    /// One row's value taken into an aggregate, unless its `FILTER` leaves the row out or its
    /// `DISTINCT` has met the value.
    fn gather(&self, g: &mut Gather, spec: &AggSpec, row: &[Val]) -> Res<()> {
        if let Some(keep) = &spec.filter
            && self.truth(&self.eval(keep, row, None)?)? != Some(true)
        {
            return Ok(());
        }
        let x = match &spec.arg {
            Some(a) => Some(self.eval(a, row, None)?),
            None => None,
        };
        if spec.distinct
            && let Some(x) = &x
            && (x.is_null() || !g.seen.insert(v(val::key(&spec.coll.fold(x.clone()), self.d))?))
        {
            return Ok(());
        }
        let sep = match &spec.sep {
            Some(b) => Some(self.eval(b, row, None)?),
            None => None,
        };
        if spec.order.is_empty() {
            return v(g.acc.step(x, sep, self.d));
        }
        let keys = spec
            .order
            .iter()
            .map(|(b, ..)| self.eval(b, row, None))
            .collect::<Res<Vec<_>>>()?;
        g.waiting.push(((x, sep), keys));
        Ok(())
    }

    /// An aggregate's value once every row is in, those of an `ORDER BY` in its order.
    fn gathered(&self, mut g: Gather, spec: &AggSpec) -> Res<Val> {
        if !spec.order.is_empty() {
            let dirs: Vec<(bool, Option<bool>)> = spec.order.iter().map(|(_, d, n)| (*d, *n)).collect();
            self.sort(&mut g.waiting, &dirs)?;
            for ((x, sep), _) in g.waiting {
                v(g.acc.step(x, sep, self.d))?;
            }
        }
        v(g.acc.finish(self.d))
    }

    /// SQLite's affinities for a comparison of `a` and `b`; DuckDB's check that the two can be
    /// compared, with a string literal read as the other side's type.
    fn coerce(&self, a: &mut Bound, b: &mut Bound, what: &str) -> Res<Coerce> {
        match self.d {
            Dialect::Sqlite => {
                let num = |c: char| matches!(c, 'i' | 'r' | 'n');
                let (l, r) = (a.aff, b.aff);
                let (l, r) = if num(l) && matches!(r, 't' | 'b' | ' ') {
                    (' ', 'n')
                } else if num(r) && matches!(l, 't' | 'b' | ' ') {
                    ('n', ' ')
                } else if l == 't' && r == ' ' {
                    (' ', 't')
                } else if r == 't' && l == ' ' {
                    ('t', ' ')
                } else {
                    (' ', ' ')
                };
                // a COLLATE of the statement first, then a column's own, the left side's before
                let stated = |x: &Bound| x.coll.filter(|(_, stated)| *stated);
                let coll = stated(a).or_else(|| stated(b)).or(a.coll).or(b.coll);
                Ok(Coerce(l, r, known(coll.map(|(c, _)| c))?))
            }
            Dialect::Duckdb => {
                known(a.collation())?;
                known(b.collation())?;
                let (fa, fb) = (a.fam, b.fam);
                let ok = fa == fb
                    || fa == Fam::Null
                    || fb == Fam::Null
                    || (fa.numeric() && fb.numeric())
                    || (fa.text() && fb.text());
                if ok {
                    return Ok(NO_COERCE);
                }
                if fa == Fam::StrLit {
                    fold_literal(a, fb)?;
                } else if fb == Fam::StrLit {
                    fold_literal(b, fa)?;
                } else {
                    return refuse(format!(
                        "{what} of {} and {} values in DuckDB",
                        fa.name(),
                        fb.name()
                    ));
                }
                Ok(NO_COERCE)
            }
        }
    }

    fn bind(&self, e: &Expr, sc: &Scope<'_>, specs: &mut Vec<AggSpec>, mode: &Mode<'_>) -> Res<Bound> {
        let mut b = self.bind_expr(e, sc, specs, mode)?;
        if self.d == Dialect::Sqlite && b.coll.is_none() {
            b.coll = explicit(e).map(|c| (c, true));
        }
        Ok(b)
    }

    fn bind_expr(&self, e: &Expr, sc: &Scope<'_>, specs: &mut Vec<AggSpec>, mode: &Mode<'_>) -> Res<Bound> {
        if let Mode::Group { group_ast, group } = mode {
            if let Some(k) = group_ast.iter().position(|g| g == e) {
                let g = group.get(k);
                return Ok(Bound {
                    b: B::Key(k),
                    fam: g.map_or(Fam::Any, |g| g.fam),
                    aff: g.map_or(' ', |g| g.aff),
                    int: g.and_then(|g| g.int),
                    dec: g.and_then(|g| g.dec),
                    coll: g.and_then(|g| g.coll),
                });
            }
            if let Expr::Column { qualifier, name } = e
                && let Some((p, c)) = sc.find(qualifier.as_deref(), name)?
            {
                if let Some(k) = group.iter().position(|g| matches!(g.b, B::Col(q) if q == p)) {
                    return Ok(Bound::column(B::Key(k), c));
                }
                return refuse(format!(
                    "the column `{name}` in an aggregate query without grouping it"
                ));
            }
        }
        let d = self.d;
        let bx = |b: B| Box::new(b);
        Ok(match e {
            Expr::Null => self.bound(B::Lit(Val::Null), Fam::Null, ' '),
            Expr::Bool(b) => match d {
                Dialect::Sqlite => self.bound(B::Lit(int64(i64::from(*b))), Fam::Any, ' '),
                Dialect::Duckdb => self.bound(B::Lit(Val::Bool(*b)), Fam::Bool, ' '),
            },
            Expr::Number(n) => {
                let (x, fam) = number_literal(n, d)?;
                self.bound(B::Lit(x), fam, ' ')
            }
            Expr::Str(s) => self.bound(B::Lit(Val::Text(Rc::from(s.as_str()))), Fam::StrLit, ' '),
            Expr::Column { qualifier, name } => {
                if let Mode::Items { wins, width, aliases } = mode
                    && qualifier.is_none()
                    && let Some((_, aliased)) = aliases.iter().find(|(a, _)| a.eq_ignore_ascii_case(name))
                    && sc.find(None, name)?.is_none()
                {
                    let mode = Mode::Items {
                        wins,
                        width: *width,
                        aliases: &[],
                    };
                    return self.bind(aliased, sc, specs, &mode);
                }
                match self.resolve(sc, qualifier.as_deref(), name)? {
                    Resolved::Local(p, c) => Bound::column(B::Col(p), c),
                    // a column of an enclosing query: its value in the row the subquery runs for
                    Resolved::Outer(x, c) => Bound::column(B::Lit(x), &c),
                }
            }
            Expr::Collate(x, c) => {
                let mut x = self.bind(x, sc, specs, mode)?;
                x.coll = Some((*c, true));
                x
            }
            Expr::Neg(x) => {
                let x = self.bind(x, sc, specs, mode)?;
                if (d == Dialect::Duckdb && !(x.fam.numeric() || matches!(x.fam, Fam::Null | Fam::Interval)))
                    || x.fam == Fam::Float
                {
                    return refuse(format!("negating {} values in DuckDB", x.fam.name()));
                }
                self.bound(B::Neg(bx(x.b)), x.fam, ' ')
            }
            Expr::Pos(x) => {
                let x = self.bind(x, sc, specs, mode)?;
                let coll = x.coll;
                Bound {
                    coll,
                    ..self.bound(x.b, x.fam, ' ')
                }
            }
            Expr::Not(x) => {
                let x = self.bind(x, sc, specs, mode)?;
                self.condition_fam(x.fam, "NOT")?;
                self.bound(B::Not(bx(x.b)), Fam::Bool, ' ')
            }
            Expr::Interval { amount, unit } => match (unit, &**amount) {
                (None, Expr::Str(text)) => match funcs::interval_text(text) {
                    Some(x) => self.bound(B::Lit(Val::Interval(x)), Fam::Interval, ' '),
                    None => return refuse(format!("the INTERVAL '{text}'")),
                },
                (None, _) => return refuse("an INTERVAL without its unit"),
                (Some(unit), amount) => {
                    let n = self.bind(amount, sc, specs, mode)?;
                    if !matches!(n.fam, Fam::Int | Fam::Dec | Fam::Double | Fam::Null | Fam::StrLit) {
                        return refuse(format!("an INTERVAL amount of {} values", n.fam.name()));
                    }
                    self.bound(B::Interval(bx(n.b), *unit), Fam::Interval, ' ')
                }
            },
            Expr::Binary(op, a, b) => {
                let mut a = self.bind(a, sc, specs, mode)?;
                let mut b = self.bind(b, sc, specs, mode)?;
                match op {
                    BinOp::And | BinOp::Or => {
                        self.condition_fam(a.fam, op.symbol())?;
                        self.condition_fam(b.fam, op.symbol())?;
                        let node = if *op == BinOp::And {
                            B::And(bx(a.b), bx(b.b))
                        } else {
                            B::Or(bx(a.b), bx(b.b))
                        };
                        self.bound(node, Fam::Bool, ' ')
                    }
                    BinOp::Concat => {
                        if d == Dialect::Duckdb {
                            for f in [a.fam, b.fam] {
                                if !matches!(
                                    f,
                                    Fam::Text
                                        | Fam::StrLit
                                        | Fam::Int
                                        | Fam::Dec
                                        | Fam::Bool
                                        | Fam::Null
                                        | Fam::Date
                                        | Fam::Time
                                        | Fam::Ts
                                        | Fam::Interval
                                        | Fam::Double
                                ) {
                                    return refuse(format!("`||` with {} values in DuckDB", f.name()));
                                }
                            }
                        }
                        self.bound(B::Concat(bx(a.b), bx(b.b)), Fam::Text, ' ')
                    }
                    op if op.is_comparison() => {
                        let c = self.coerce(&mut a, &mut b, "comparisons")?;
                        self.bound(B::Cmp(*op, bx(a.b), bx(b.b), c), Fam::Bool, ' ')
                    }
                    _ => {
                        let o = match op {
                            BinOp::Add => Op::Add,
                            BinOp::Sub => Op::Sub,
                            BinOp::Mul => Op::Mul,
                            BinOp::Div => Op::Div,
                            BinOp::IntDiv => Op::IntDiv,
                            _ => Op::Mod,
                        };
                        if let Some((op, swap, fam)) = calendar(o, a.fam, b.fam)? {
                            let (a, b) = if swap { (b, a) } else { (a, b) };
                            return Ok(self.bound(B::Calendar(op, bx(a.b), bx(b.b)), fam, ' '));
                        }
                        let fam = self.arith_fam(o, a.fam, b.fam)?;
                        self.bound(B::Arith(o, bx(a.b), bx(b.b)), fam, ' ')
                    }
                }
            }
            Expr::IsNull { expr, not } => {
                let x = self.bind(expr, sc, specs, mode)?;
                self.bound(B::IsNull(bx(x.b), *not), Fam::Bool, ' ')
            }
            Expr::InList { expr, list, not } => {
                let mut x = self.bind(expr, sc, specs, mode)?;
                // the collation is the left side's alone
                let coll = known(x.collation())?;
                let mut items = Vec::with_capacity(list.len());
                for i in list {
                    let mut b = self.bind(i, sc, specs, mode)?;
                    if self.d == Dialect::Sqlite {
                        // the values of the list have no affinity, a column's or a cast's neither
                        // (sqlite.org, datatype3 §4.2)
                        b.aff = ' ';
                    }
                    let Coerce(l, r, _) = self.coerce(&mut x, &mut b, "IN")?;
                    items.push((b.b, Coerce(l, r, coll)));
                }
                self.bound(B::In(bx(x.b), items, *not), Fam::Bool, ' ')
            }
            Expr::Between { expr, low, high, not } => {
                let mut x = self.bind(expr, sc, specs, mode)?;
                let mut lo = self.bind(low, sc, specs, mode)?;
                let mut hi = self.bind(high, sc, specs, mode)?;
                let c1 = self.coerce(&mut x, &mut lo, "BETWEEN")?;
                let c2 = self.coerce(&mut x, &mut hi, "BETWEEN")?;
                self.bound(
                    B::Between(bx(x.b), bx(lo.b), bx(hi.b), c1, c2, *not),
                    Fam::Bool,
                    ' ',
                )
            }
            Expr::Like {
                expr,
                pattern,
                insensitive,
                escape,
                not,
            } => {
                let escape = escape.as_ref().and_then(|s| s.chars().next());
                let x = self.bind(expr, sc, specs, mode)?;
                let p = self.bind(pattern, sc, specs, mode)?;
                if d == Dialect::Duckdb {
                    for f in [x.fam, p.fam] {
                        if !(f.text() || f == Fam::Null) {
                            return refuse(format!("LIKE on {} values in DuckDB", f.name()));
                        }
                    }
                }
                let fold = match (d, insensitive) {
                    (Dialect::Sqlite, _) => Fold::Ascii,
                    (Dialect::Duckdb, true) => Fold::Unicode,
                    (Dialect::Duckdb, false) => Fold::None,
                };
                self.bound(B::Like(bx(x.b), bx(p.b), fold, escape, *not), Fam::Bool, ' ')
            }
            Expr::Case {
                operand,
                whens,
                otherwise,
            } => {
                let mut op = match operand {
                    Some(o) => Some(self.bind(o, sc, specs, mode)?),
                    None => None,
                };
                let mut arms = Vec::with_capacity(whens.len());
                let (mut fams, mut scales) = (Vec::new(), Vec::new());
                for (w, t) in whens {
                    let mut w = self.bind(w, sc, specs, mode)?;
                    let c = match &mut op {
                        Some(o) => self.coerce(o, &mut w, "CASE")?,
                        None => {
                            self.condition_fam(w.fam, "CASE WHEN")?;
                            NO_COERCE
                        }
                    };
                    let t = self.bind(t, sc, specs, mode)?;
                    fams.push(t.fam);
                    scales.push((t.fam, t.dec));
                    arms.push((w.b, t.b, c));
                }
                let otherwise = match otherwise {
                    Some(o) => {
                        let o = self.bind(o, sc, specs, mode)?;
                        fams.push(o.fam);
                        scales.push((o.fam, o.dec));
                        Some(bx(o.b))
                    }
                    None => None,
                };
                let fam = self.common(&fams, "CASE")?;
                let made = B::Case(op.map(|o| bx(o.b)), arms, otherwise, fam);
                let scale = one_scale(fam, scales.into_iter());
                self.bound(scaled(made, scale), fam, ' ')
            }
            Expr::Cast(x, ty) => {
                let x = self.bind(x, sc, specs, mode)?;
                let (fam, aff) = match d {
                    Dialect::Sqlite => (Fam::Any, val::sqlite_affinity(&ty.name)),
                    Dialect::Duckdb => match val::duck_type(&ty.name, &ty.args) {
                        Some(val::DuckTy::Int(_)) => (Fam::Int, ' '),
                        Some(val::DuckTy::Double) => (Fam::Double, ' '),
                        Some(val::DuckTy::Text) => (Fam::Text, ' '),
                        Some(val::DuckTy::Bool) => (Fam::Bool, ' '),
                        Some(val::DuckTy::Dec(..)) => (Fam::Dec, ' '),
                        Some(val::DuckTy::Date) => (Fam::Date, ' '),
                        Some(val::DuckTy::Time) => (Fam::Time, ' '),
                        Some(val::DuckTy::Ts) => (Fam::Ts, ' '),
                        Some(val::DuckTy::Interval) => (Fam::Interval, ' '),
                        None => return refuse(format!("CAST to {} in DuckDB", ty.name)),
                    },
                };
                Bound {
                    b: B::Cast(bx(x.b), ty.name.clone(), ty.args.clone()),
                    fam,
                    aff,
                    int: None,
                    dec: match val::duck_type(&ty.name, &ty.args) {
                        Some(val::DuckTy::Dec(_, s)) if d == Dialect::Duckdb => Some(s),
                        _ => None,
                    },
                    coll: x.coll,
                }
            }
            Expr::Func {
                name,
                args,
                star,
                over,
                mods,
            } => {
                let call = Call {
                    name,
                    args,
                    star: *star,
                    mods: mods.as_deref(),
                };
                match over {
                    Some(w) => self.bind_window(call, w, sc, mode)?,
                    None => self.bind_func(call, sc, specs, mode)?,
                }
            }
            Expr::Subquery(q) => self.bind_sub(q, SubKind::Scalar, sc, mode, None)?,
            Expr::Exists(q) => self.bind_sub(q, SubKind::Exists, sc, mode, None)?,
            Expr::InQuery { expr, query, not } => {
                let x = self.bind(expr, sc, specs, mode)?;
                self.bind_sub(query, SubKind::Scalar, sc, mode, Some((x, *not)))?
            }
        })
    }

    /// A subquery in an expression: bound once (a probe) for its columns and to learn whether
    /// it names the query holding it; `x IN` takes the left side and `NOT`.
    fn bind_sub(
        &self,
        q: &Rc<Query>,
        kind: SubKind,
        sc: &Scope<'_>,
        mode: &Mode<'_>,
        within: Option<(Bound, bool)>,
    ) -> Res<Bound> {
        let scope = sc.owned();
        let frame = Rc::new(OuterFrame {
            scope: Rc::clone(&scope),
            row: vec![Val::Null; sc.width()],
            grouped: matches!(mode, Mode::Group { .. }),
            used: Cell::new(false),
            parent: self.frames(),
        });
        let probe = self.within(self.env(), Some(Rc::clone(&frame)), || {
            self.query(q, sc.view, sc.depth, true)
        })?;
        let correlated = frame.used.get();
        let what = match (&kind, &within) {
            (SubKind::Exists, _) => "EXISTS",
            (_, Some(_)) => "IN",
            _ => "a value",
        };
        let col = match (&kind, probe.cols.as_slice()) {
            (SubKind::Exists, _) => None,
            (_, [c]) => Some(c.clone()),
            (_, cols) => {
                return fail(format!(
                    "A subquery used as {what} gives {} columns; it must give one.",
                    cols.len()
                ));
            }
        };
        let (kind, fam, aff) = match (kind, within, col) {
            (SubKind::Scalar, Some((mut x, not)), Some(c)) => {
                let mut y = Bound {
                    coll: match q.parts.first().map(|s| s.items.as_slice()) {
                        Some([Item::Expr { expr, .. }]) => explicit(expr).map(|c| (c, true)),
                        _ => None,
                    }
                    .or(c.coll.map(|c| (c, false))),
                    ..Bound::column(B::Lit(Val::Null), &c)
                };
                let co = self.coerce(&mut x, &mut y, "IN")?;
                (SubKind::In(x.b, co, not), Fam::Bool, ' ')
            }
            (SubKind::Scalar, None, Some(c)) => (SubKind::Scalar, c.fam, c.aff),
            (kind, ..) => (kind, Fam::Bool, ' '),
        };
        let plan = SubPlan {
            kind,
            query: Rc::clone(q),
            scope,
            view: sc.view.map(str::to_string),
            depth: sc.depth,
            correlated,
            once: RefCell::new(None),
            values: RefCell::new(None),
        };
        Ok(self.bound(B::Sub(Rc::new(plan)), fam, aff))
    }

    /// A window function: its arguments, partition and order bound row by row, its values
    /// given a place after the row's columns.
    fn bind_window(&self, call: Call<'_>, w: &Window, sc: &Scope<'_>, mode: &Mode<'_>) -> Res<Bound> {
        let Call {
            name,
            args,
            star,
            mods,
        } = call;
        let upper = name.to_ascii_uppercase();
        let (wins, width) = match mode {
            Mode::Items { wins, width, .. } => (*wins, *width),
            Mode::Row(clause) => return refuse(format!("the window function {upper}() in {clause}")),
            Mode::Group { .. } => {
                return refuse(format!("the window function {upper}() in an aggregate query"));
            }
        };
        let row = Mode::Row("a window function's argument");
        let mut bound = Vec::with_capacity(args.len());
        for a in args {
            bound.push(self.bind(a, sc, &mut Vec::new(), &row)?);
        }
        let fams: Vec<Fam> = bound.iter().map(|b| b.fam).collect();
        let first = fams.first().copied().unwrap_or(Fam::Null);
        let arity = |ok: bool| -> Res<()> {
            if ok {
                Ok(())
            } else {
                refuse(format!("{upper}() with {} arguments", args.len()))
            }
        };
        let d = self.d;
        let (f, fam) = match name {
            "row_number" | "rank" | "dense_rank" => {
                arity(args.is_empty() && !star)?;
                let f = match name {
                    "row_number" => WinFn::RowNumber,
                    "rank" => WinFn::Rank,
                    _ => WinFn::DenseRank,
                };
                (f, Fam::Int)
            }
            "ntile" => {
                arity(args.len() == 1)?;
                if d == Dialect::Duckdb && !matches!(first, Fam::Int) {
                    return refuse(format!("NTILE() with a {} argument in DuckDB", first.name()));
                }
                (WinFn::Ntile, Fam::Int)
            }
            "lag" | "lead" => {
                arity((1..=3).contains(&args.len()))?;
                if d == Dialect::Duckdb && fams.get(1).is_some_and(|f| !matches!(f, Fam::Int | Fam::Null)) {
                    return refuse(format!(
                        "{upper}() with a {} offset in DuckDB",
                        fams.get(1).map_or("", |f| f.name())
                    ));
                }
                let mut both = vec![first];
                both.extend(fams.get(2).copied());
                let fam = self.common(&both, &upper)?;
                (if name == "lag" { WinFn::Lag } else { WinFn::Lead }, fam)
            }
            "first_value" | "last_value" => {
                arity(args.len() == 1)?;
                (
                    if name == "first_value" {
                        WinFn::FirstValue
                    } else {
                        WinFn::LastValue
                    },
                    first,
                )
            }
            _ => match (is_aggregate(name), star, args.len()) {
                (Some(f), ..) if no_aggregate(f, d) || f == AggFn::Median => {
                    return refuse(format!("the window function {upper}()"));
                }
                (Some(AggFn::Count), true, 0) => (WinFn::Agg(AggFn::CountStar), Fam::Int),
                (Some(AggFn::Concat), false, n) => {
                    self.concat_args(name, &fams, bound.get(1).map(|b| &b.b), n)?;
                    (WinFn::Agg(AggFn::Concat), Fam::Text)
                }
                (Some(f), false, 1) => {
                    let fam = match f {
                        AggFn::Count | AggFn::CountStar => Fam::Int,
                        AggFn::Concat => Fam::Text,
                        AggFn::Total | AggFn::Median => Fam::Double,
                        AggFn::Sum | AggFn::Avg => {
                            if d == Dialect::Duckdb && !matches!(first, Fam::Int | Fam::Dec | Fam::Null) {
                                // DuckDB adds a window's doubles in a tree of partial sums
                                return refuse(format!(
                                    "{upper}() of {} values over a window in DuckDB",
                                    first.name()
                                ));
                            }
                            if f == AggFn::Avg { Fam::Double } else { first }
                        }
                        _ if first == Fam::StrLit => Fam::Text,
                        _ => first,
                    };
                    (WinFn::Agg(f), fam)
                }
                (Some(_), ..) => return refuse(format!("{upper}() with these arguments over a window")),
                (None, ..) => return refuse(format!("the window function {upper}()")),
            },
        };
        let mut partition = Vec::with_capacity(w.partition.len());
        for p in &w.partition {
            partition.push(folded(self.bind(p, sc, &mut Vec::new(), &row)?)?);
        }
        let mut order = Vec::with_capacity(w.order.len());
        for o in &w.order {
            order.push((
                folded(self.bind(&o.expr, sc, &mut Vec::new(), &row)?)?,
                o.desc,
                o.nulls_first,
            ));
        }
        let frame = w.frame.unwrap_or(Frame {
            unit: FrameUnit::Range,
            start: FrameBound::UnboundedPreceding,
            end: FrameBound::CurrentRow,
            exclude: FrameExclude::NoOthers,
        });
        let filter = match mods {
            None => None,
            Some(m) if m.distinct => return refuse(format!("{upper}(DISTINCT …) over a window")),
            Some(m) if !m.order.is_empty() => {
                return refuse(format!("ORDER BY inside {upper}() over a window"));
            }
            Some(_) if !matches!(f, WinFn::Agg(_)) => {
                return refuse(format!("FILTER after {upper}(), which is not an aggregate"));
            }
            Some(m) => self.filter(m, sc)?,
        };
        let coll = match f {
            WinFn::Agg(AggFn::Min | AggFn::Max) => first_collation(&bound)?,
            _ => Coll::Binary,
        };
        let spec = WinSpec {
            f,
            filter,
            coll,
            args: bound.into_iter().map(|b| b.b).collect(),
            partition,
            order,
            frame,
            fam,
        };
        let Ok(mut list) = wins.try_borrow_mut() else {
            return busy();
        };
        list.push(spec);
        let slot = width + list.len() - 1;
        Ok(self.bound(B::Col(slot), fam, ' '))
    }

    /// The condition of an aggregate's `FILTER`, bound row by row.
    fn filter(&self, mods: &AggMods, sc: &Scope<'_>) -> Res<Option<B>> {
        let Some(e) = &mods.filter else { return Ok(None) };
        let b = self.bind(e, sc, &mut Vec::new(), &Mode::Row("FILTER"))?;
        self.condition_fam(b.fam, "FILTER")?;
        Ok(Some(b.b))
    }

    /// Checks the arguments of `GROUP_CONCAT` or `STRING_AGG`: the values' text and the separator,
    /// a comma when left out (SQLite's `STRING_AGG` needs one; DuckDB's is a constant).
    fn concat_args(&self, name: &str, fams: &[Fam], sep: Option<&B>, n: usize) -> Res<()> {
        let upper = name.to_ascii_uppercase();
        if self.d == Dialect::Sqlite {
            return match (name, n) {
                ("listagg", _) => refuse("the function LISTAGG()"),
                ("group_concat", 1 | 2) | (_, 2) => Ok(()),
                _ => refuse(format!("{upper}() with {n} arguments")),
            };
        }
        if !matches!(n, 1 | 2) {
            return refuse(format!("{upper}() with {n} arguments"));
        }
        if !matches!(sep, None | Some(B::Lit(Val::Text(_)))) {
            return refuse(format!("{upper}() with a separator that is not a text in quotes"));
        }
        match fams.first() {
            Some(
                Fam::Text
                | Fam::StrLit
                | Fam::Int
                | Fam::Dec
                | Fam::Bool
                | Fam::Date
                | Fam::Time
                | Fam::Ts
                | Fam::Interval
                | Fam::Null,
            ) => Ok(()),
            f => refuse(format!(
                "{upper}() of {} values in DuckDB",
                f.map_or("no", |f| f.name())
            )),
        }
    }

    fn bind_func(
        &self,
        call: Call<'_>,
        sc: &Scope<'_>,
        specs: &mut Vec<AggSpec>,
        mode: &Mode<'_>,
    ) -> Res<Bound> {
        let Call {
            name,
            args,
            star,
            mods,
        } = call;
        let d = self.d;
        let upper = name.to_ascii_uppercase();
        let scalar_minmax = matches!(name, "min" | "max") && args.len() > 1;
        if let Some(f) = is_aggregate(name).filter(|_| !scalar_minmax) {
            if no_aggregate(f, d) {
                return refuse(format!("the function {upper}()"));
            }
            let Mode::Group { .. } = mode else {
                let Mode::Row(clause) = mode else {
                    return refuse(format!("{upper}() here"));
                };
                return refuse(format!("the aggregate {upper}() in {clause}"));
            };
            let row = Mode::Row("an aggregate's argument");
            let mut sep = None;
            let (f, arg) = match (f, star, args) {
                (AggFn::Count, true, []) => (AggFn::CountStar, None),
                (AggFn::Concat, false, [x, rest @ ..]) => {
                    let x = self.bind(x, sc, &mut Vec::new(), &row)?;
                    if let [s] = rest {
                        sep = Some(self.bind(s, sc, &mut Vec::new(), &row)?.b);
                    }
                    self.concat_args(name, &[x.fam], sep.as_ref(), args.len())?;
                    if mods.is_some_and(|m| m.distinct) && d == Dialect::Sqlite && sep.is_some() {
                        return refuse(format!("{upper}(DISTINCT …) with a separator in SQLite"));
                    }
                    (f, Some(x))
                }
                (_, false, [a]) => {
                    let a = self.bind(a, sc, &mut Vec::new(), &row)?;
                    (f, Some(a))
                }
                _ => return refuse(format!("{upper}() with these arguments")),
            };
            let fam = match (f, arg.as_ref().map(|a| a.fam)) {
                (AggFn::CountStar | AggFn::Count, _) => Fam::Int,
                (AggFn::Concat, _) => Fam::Text,
                (_, None) => Fam::Any,
                (AggFn::Avg, Some(a)) => {
                    if d == Dialect::Duckdb && !(a.numeric() || a == Fam::Null) {
                        return refuse(format!("AVG of {} values in DuckDB", a.name()));
                    }
                    Fam::Double
                }
                (AggFn::Sum, Some(a)) => {
                    if d == Dialect::Duckdb && !(a.numeric() || a == Fam::Null) {
                        return refuse(format!("SUM of {} values in DuckDB", a.name()));
                    }
                    if a == Fam::Float { Fam::Double } else { a }
                }
                (AggFn::Total, _) => Fam::Double,
                (AggFn::Median, Some(a)) => match a {
                    Fam::Int | Fam::Double => Fam::Double,
                    Fam::Date | Fam::Ts => Fam::Ts,
                    Fam::Float | Fam::Dec | Fam::Null => a,
                    _ => return refuse(format!("MEDIAN of {} values in DuckDB", a.name())),
                },
                (_, Some(Fam::StrLit)) => Fam::Text,
                (_, Some(a)) => a,
            };
            let mut order = Vec::new();
            for o in mods.iter().flat_map(|m| &m.order) {
                if mods.is_some_and(|m| m.distinct) && !args.contains(&o.expr) {
                    return refuse(format!(
                        "{upper}(DISTINCT … ORDER BY …) ordered by anything but its argument"
                    ));
                }
                let b = folded(self.bind(&o.expr, sc, &mut Vec::new(), &row)?)?;
                order.push((b, o.desc, o.nulls_first));
            }
            let distinct = mods.is_some_and(|m| m.distinct);
            let compares = distinct || matches!(f, AggFn::Min | AggFn::Max);
            specs.push(AggSpec {
                f,
                sep,
                distinct,
                order,
                filter: match mods {
                    Some(m) => self.filter(m, sc)?,
                    None => None,
                },
                coll: known(arg.as_ref().filter(|_| compares).and_then(Bound::collation))?,
                arg: arg.map(|a| a.b),
            });
            let (b, fam) = (B::Agg(specs.len() - 1), fam);
            return Ok(self.bound(b, fam, ' '));
        }
        if mods.is_some() {
            return refuse(format!(
                "DISTINCT, ORDER BY or FILTER in {upper}(), which is not an aggregate"
            ));
        }
        if star {
            return refuse(format!("{upper}(*)"));
        }
        let mut bound = Vec::with_capacity(args.len());
        for a in args {
            bound.push(self.bind(a, sc, specs, mode)?);
        }
        let fams: Vec<Fam> = bound.iter().map(|b| b.fam).collect();
        let text_arg = |i: usize| -> Res<()> {
            match fams.get(i) {
                Some(f) if d == Dialect::Duckdb && !(f.text() || *f == Fam::Null) => {
                    refuse(format!("{upper}() of {} values in DuckDB", f.name()))
                }
                _ => Ok(()),
            }
        };
        let int_arg = |i: usize| -> Res<()> {
            match fams.get(i) {
                Some(f) if d == Dialect::Duckdb && !matches!(f, Fam::Int | Fam::Null) => {
                    refuse(format!("{upper}() with a {} argument in DuckDB", f.name()))
                }
                _ => Ok(()),
            }
        };
        let date_arg = |i: usize| -> Res<()> {
            match fams.get(i) {
                Some(Fam::Date | Fam::Ts | Fam::Null) | None => Ok(()),
                Some(f) => refuse(format!("{upper}() of {} values in DuckDB", f.name())),
            }
        };
        let arity = |ok: bool| -> Res<()> {
            if ok {
                Ok(())
            } else {
                refuse(format!("{upper}() with {} arguments", args.len()))
            }
        };
        let (f, fam) = match name {
            "lower" | "lcase" | "upper" | "ucase" => {
                arity(args.len() == 1)?;
                text_arg(0)?;
                let up = name.starts_with('u');
                (if up { Func::Upper } else { Func::Lower }, Fam::Text)
            }
            "length" | "len" | "char_length" | "character_length" => {
                arity(args.len() == 1)?;
                text_arg(0)?;
                (Func::Length, Fam::Int)
            }
            "substr" | "substring" => {
                arity(args.len() == 2 || args.len() == 3)?;
                text_arg(0)?;
                int_arg(1)?;
                int_arg(2)?;
                (Func::Substr, Fam::Text)
            }
            "abs" => {
                arity(args.len() == 1)?;
                let f = fams.first().copied().unwrap_or(Fam::Null);
                if d == Dialect::Duckdb && !matches!(f, Fam::Int | Fam::Dec | Fam::Double | Fam::Null) {
                    return refuse(format!("ABS() of {} values in DuckDB", f.name()));
                }
                (Func::Abs, f)
            }
            "round" => {
                arity(args.len() == 1 || args.len() == 2)?;
                let f = fams.first().copied().unwrap_or(Fam::Null);
                if d == Dialect::Duckdb && !matches!(f, Fam::Int | Fam::Dec | Fam::Double | Fam::Null) {
                    return refuse(format!("ROUND() of {} values in DuckDB", f.name()));
                }
                int_arg(1)?;
                (Func::Round, if d == Dialect::Sqlite { Fam::Any } else { f })
            }
            "coalesce" | "ifnull" => {
                arity(if name == "ifnull" {
                    args.len() == 2
                } else {
                    args.len() >= if d == Dialect::Sqlite { 2 } else { 1 }
                })?;
                (Func::Coalesce, self.common(&fams, &upper)?)
            }
            "nullif" => {
                arity(args.len() == 2)?;
                let mut it = bound.iter_mut();
                if let (Some(a), Some(b)) = (it.next(), it.next()) {
                    self.coerce(a, b, "NULLIF")?;
                }
                (
                    Func::NullIf(first_collation(&bound)?),
                    fams.first().copied().unwrap_or(Fam::Null),
                )
            }
            "trim" | "ltrim" | "rtrim" => {
                arity(args.len() == 1 || args.len() == 2)?;
                text_arg(0)?;
                text_arg(1)?;
                (Func::Trim(name != "rtrim", name != "ltrim"), Fam::Text)
            }
            "replace" => {
                arity(args.len() == 3)?;
                for i in 0..3 {
                    text_arg(i)?;
                }
                (Func::Replace, Fam::Text)
            }
            "instr" => {
                arity(args.len() == 2)?;
                text_arg(0)?;
                text_arg(1)?;
                (Func::Instr, Fam::Int)
            }
            "strpos" if d == Dialect::Duckdb => {
                arity(args.len() == 2)?;
                text_arg(0)?;
                text_arg(1)?;
                (Func::Instr, Fam::Int)
            }
            "concat" => {
                arity(!args.is_empty())?;
                if d == Dialect::Duckdb
                    && let Some(f) = fams.iter().find(|f| {
                        !matches!(
                            f,
                            Fam::Text
                                | Fam::StrLit
                                | Fam::Null
                                | Fam::Int
                                | Fam::Dec
                                | Fam::Bool
                                | Fam::Date
                                | Fam::Time
                                | Fam::Ts
                                | Fam::Interval
                        )
                    })
                {
                    return refuse(format!("CONCAT() of {} values in DuckDB", f.name()));
                }
                (Func::Concat, Fam::Text)
            }
            "sign" | "floor" | "ceil" | "ceiling" => {
                arity(args.len() == 1)?;
                let f = fams.first().copied().unwrap_or(Fam::Null);
                let fam = match (d, f) {
                    (Dialect::Sqlite, _) if name != "sign" => {
                        return refuse(format!(
                            "{upper}() in SQLite (a math function that SQLite builds include only on request)"
                        ));
                    }
                    (Dialect::Sqlite, _) => Fam::Any,
                    (_, Fam::Int | Fam::Dec | Fam::Double | Fam::Null) if name == "sign" => Fam::Int,
                    (_, Fam::Int | Fam::Double | Fam::Null) => Fam::Double,
                    (_, Fam::Dec) => Fam::Dec,
                    _ => return refuse(format!("{upper}() of {} values in DuckDB", f.name())),
                };
                match name {
                    "sign" => (Func::Sign, fam),
                    _ => (Func::FloorCeil(name != "floor"), fam),
                }
            }
            "min" | "max" if scalar_minmax && d == Dialect::Sqlite => (
                Func::Extreme(name == "max", None, first_collation(&bound)?),
                Fam::Any,
            ),
            "greatest" | "least" if d == Dialect::Duckdb => {
                arity(!args.is_empty())?;
                // DuckDB types the result from its columns' declared types, on every row
                let declared = bound.iter().filter_map(|b| b.int).reduce(IntTy::combine);
                (
                    Func::Extreme(name == "greatest", declared, Coll::Binary),
                    self.common(&fams, &upper)?,
                )
            }
            "typeof" if d == Dialect::Sqlite => {
                arity(args.len() == 1)?;
                (Func::TypeOf, Fam::Text)
            }
            "date" | "time" | "datetime" if d == Dialect::Sqlite => {
                if args.is_empty() {
                    return refuse(format!("{upper}() without a time value (the time it runs)"));
                }
                let format = match name {
                    "date" => "%Y-%m-%d",
                    "time" => "%H:%M:%S",
                    _ => "%Y-%m-%d %H:%M:%S",
                };
                (Func::SqliteDate(Some(format)), Fam::Text)
            }
            "strftime" if d == Dialect::Sqlite => {
                if args.len() < 2 {
                    return refuse("STRFTIME() without a time value (the time it runs)");
                }
                (Func::SqliteDate(None), Fam::Text)
            }
            "julianday" | "unixepoch" if d == Dialect::Sqlite => {
                if args.is_empty() {
                    return refuse(format!("{upper}() without a time value (the time it runs)"));
                }
                let whole = name == "unixepoch";
                let fam = if whole { Fam::Int } else { Fam::Double };
                (Func::SqliteNumber(whole), fam)
            }
            "printf" | "format" if d == Dialect::Sqlite => {
                arity(!args.is_empty())?;
                (Func::Printf, Fam::Text)
            }
            "left" | "right" if d == Dialect::Duckdb => {
                arity(args.len() == 2)?;
                text_arg(0)?;
                int_arg(1)?;
                (Func::Side(name == "right"), Fam::Text)
            }
            "split_part" if d == Dialect::Duckdb => {
                arity(args.len() == 3)?;
                text_arg(0)?;
                text_arg(1)?;
                int_arg(2)?;
                (Func::SplitPart, Fam::Text)
            }
            "contains" | "starts_with" | "prefix" | "ends_with" | "suffix" if d == Dialect::Duckdb => {
                arity(args.len() == 2)?;
                text_arg(0)?;
                text_arg(1)?;
                let place = match name {
                    "contains" => Place::Anywhere,
                    "starts_with" | "prefix" => Place::Start,
                    _ => Place::End,
                };
                (Func::Holds(place), Fam::Bool)
            }
            "make_date" if d == Dialect::Duckdb => {
                arity(args.len() == 3)?;
                (0..3).try_for_each(int_arg)?;
                (Func::MakeDate, Fam::Date)
            }
            "extract" | "date_part" | "datepart" | "date_diff" | "datediff" if d == Dialect::Duckdb => {
                let of_two = matches!(name, "date_diff" | "datediff");
                arity(args.len() == if of_two { 3 } else { 2 })?;
                let part = match args.first() {
                    Some(Expr::Str(s)) => match Part::named(s) {
                        Some(part) => part,
                        None => return refuse(format!("the part '{s}' of {upper}()")),
                    },
                    _ => return refuse(format!("{upper}() of a part that is not a text written there")),
                };
                (1..args.len()).try_for_each(date_arg)?;
                match (of_two, part) {
                    (true, p) => (Func::DateDiff(p), Fam::Int),
                    (_, Part::Epoch) => (Func::Part(part, true), Fam::Double),
                    _ => (Func::Part(part, true), Fam::Int),
                }
            }
            "dayname" | "monthname" | "last_day" if d == Dialect::Duckdb => {
                arity(args.len() == 1)?;
                date_arg(0)?;
                match name {
                    "last_day" => (Func::LastDay, Fam::Date),
                    _ => (Func::DateName(name == "monthname"), Fam::Text),
                }
            }
            _ if let Some(part) = Part::of_function(name).filter(|_| d == Dialect::Duckdb) => {
                arity(args.len() == 1)?;
                date_arg(0)?;
                let fam = if part == Part::Epoch {
                    Fam::Double
                } else {
                    Fam::Int
                };
                (Func::Part(part, false), fam)
            }
            "year" | "month" | "day" | "date_trunc" | "strftime" if d == Dialect::Duckdb => {
                // the function, its result, its arity, and the argument that is a date
                let (f, fam, n, date_at) = match name {
                    "year" => (Func::DuckPart(0), Fam::Int, 1, 0),
                    "month" => (Func::DuckPart(1), Fam::Int, 1, 0),
                    "day" => (Func::DuckPart(2), Fam::Int, 1, 0),
                    "date_trunc" => (Func::DateTrunc, Fam::Ts, 2, 1),
                    _ => (Func::DuckStrftime, Fam::Text, 2, 0),
                };
                arity(args.len() == n)?;
                date_arg(date_at)?;
                if n == 2 {
                    text_arg(1 - date_at)?;
                }
                (f, fam)
            }
            "now"
            | "today"
            | "current_date"
            | "current_time"
            | "current_timestamp"
            | "localtimestamp"
            | "get_current_timestamp"
            | "get_current_time"
            | "transaction_timestamp"
            | "random" => {
                return refuse(format!("{upper}(), which changes from one run to the next"));
            }
            _ => return refuse(format!("the function {upper}()")),
        };
        let scale = matches!(f, Func::Coalesce | Func::Extreme(..))
            .then(|| one_scale(fam, bound.iter().map(|b| (b.fam, b.dec))))
            .flatten();
        let b = scaled(B::Func(f, bound.into_iter().map(|b| b.b).collect(), fam), scale);
        Ok(self.bound(b, fam, ' '))
    }

    /// DuckDB's type of `op` on two families.
    fn arith_fam(&self, op: Op, a: Fam, b: Fam) -> Res<Fam> {
        if self.d == Dialect::Sqlite {
            return Ok(Fam::Any);
        }
        let ok = |f: Fam| matches!(f, Fam::Int | Fam::Dec | Fam::Double | Fam::Null);
        if !ok(a) || !ok(b) {
            let bad = if ok(a) { b } else { a };
            return refuse(format!("arithmetic on {} values in DuckDB", bad.name()));
        }
        if op == Op::IntDiv && (a != Fam::Int && a != Fam::Null || b != Fam::Int && b != Fam::Null) {
            return refuse("`//` on values other than integers in DuckDB");
        }
        Ok(match (a, b) {
            (Fam::Null, Fam::Null) => Fam::Null,
            _ if op == Op::Div => Fam::Double,
            (Fam::Double, _) | (_, Fam::Double) => Fam::Double,
            (Fam::Dec, _) | (_, Fam::Dec) => Fam::Dec,
            _ => Fam::Int,
        })
    }

    /// The common family of CASE branches or COALESCE arguments in DuckDB.
    fn common(&self, fams: &[Fam], what: &str) -> Res<Fam> {
        if self.d == Dialect::Sqlite {
            return Ok(Fam::Any);
        }
        match common_fam(fams) {
            Some(f) => Ok(f),
            None => {
                let names: Vec<&str> = fams.iter().map(|f| f.name()).collect();
                refuse(format!("{what} mixing {} values in DuckDB", names.join(", ")))
            }
        }
    }

    fn eval(&self, b: &B, row: &[Val], g: Option<(&[Val], &[Val])>) -> Res<Val> {
        let d = self.d;
        Ok(match b {
            B::Lit(x) => x.clone(),
            B::Col(i) => row.get(*i).cloned().unwrap_or(Val::Null),
            B::Key(k) => g.and_then(|(keys, _)| keys.get(*k)).cloned().unwrap_or(Val::Null),
            B::Agg(k) => g.and_then(|(_, aggs)| aggs.get(*k)).cloned().unwrap_or(Val::Null),
            B::Neg(x) => v(val::negate(&self.eval(x, row, g)?, d))?,
            B::Not(x) => {
                let t = self.truth(&self.eval(x, row, g)?)?;
                self.boolean(t.map(|t| !t))
            }
            B::Arith(op, a, c) => {
                let (a, c) = (self.eval(a, row, g)?, self.eval(c, row, g)?);
                v(val::arith(*op, &a, &c, d))?
            }
            B::Concat(a, c) => {
                let (a, c) = (self.eval(a, row, g)?, self.eval(c, row, g)?);
                let text = |x: &Val| match d {
                    Dialect::Sqlite => val::sqlite_text(x),
                    Dialect::Duckdb => val::duck_text(x),
                };
                match (v(text(&a))?, v(text(&c))?) {
                    (Some(a), Some(c)) => Val::Text(Rc::from(format!("{a}{c}"))),
                    _ => Val::Null,
                }
            }
            B::Cmp(op, a, c, co) => {
                let (a, c) = (self.eval(a, row, g)?, self.eval(c, row, g)?);
                let o = self.cmp(a, c, *co)?;
                self.boolean(o.map(|o| match op {
                    BinOp::Eq => o.is_eq(),
                    BinOp::Ne => o.is_ne(),
                    BinOp::Lt => o.is_lt(),
                    BinOp::Le => o.is_le(),
                    BinOp::Gt => o.is_gt(),
                    _ => o.is_ge(),
                }))
            }
            B::And(a, c) => {
                let x = self.truth(&self.eval(a, row, g)?)?;
                if x == Some(false) {
                    return Ok(self.boolean(Some(false)));
                }
                let y = self.truth(&self.eval(c, row, g)?)?;
                self.boolean(match (x, y) {
                    (_, Some(false)) => Some(false),
                    (Some(true), Some(true)) => Some(true),
                    _ => None,
                })
            }
            B::Or(a, c) => {
                let x = self.truth(&self.eval(a, row, g)?)?;
                if x == Some(true) {
                    return Ok(self.boolean(Some(true)));
                }
                let y = self.truth(&self.eval(c, row, g)?)?;
                self.boolean(match (x, y) {
                    (_, Some(true)) => Some(true),
                    (Some(false), Some(false)) => Some(false),
                    _ => None,
                })
            }
            B::IsNull(x, not) => {
                let n = self.eval(x, row, g)?.is_null();
                self.boolean(Some(n != *not))
            }
            B::In(x, list, not) => {
                if list.is_empty() {
                    return Ok(self.boolean(Some(*not)));
                }
                let x = self.eval(x, row, g)?;
                let mut unknown = x.is_null();
                let mut hit = false;
                if !unknown {
                    for (b, co) in list {
                        match self.cmp(x.clone(), self.eval(b, row, g)?, *co)? {
                            Some(o) if o.is_eq() => {
                                hit = true;
                                break;
                            }
                            Some(_) => {}
                            None => unknown = true,
                        }
                    }
                }
                let r = if hit {
                    Some(true)
                } else if unknown {
                    None
                } else {
                    Some(false)
                };
                self.boolean(r.map(|r| r != *not))
            }
            B::Between(x, lo, hi, c1, c2, not) => {
                let x = self.eval(x, row, g)?;
                let ge = self
                    .cmp(x.clone(), self.eval(lo, row, g)?, *c1)?
                    .map(|o| o.is_ge());
                let le = self.cmp(x, self.eval(hi, row, g)?, *c2)?.map(|o| o.is_le());
                let r = match (ge, le) {
                    (Some(false), _) | (_, Some(false)) => Some(false),
                    (Some(true), Some(true)) => Some(true),
                    _ => None,
                };
                self.boolean(r.map(|r| r != *not))
            }
            B::Like(x, p, fold, escape, not) => {
                let (x, p) = (self.eval(x, row, g)?, self.eval(p, row, g)?);
                let text = |x: &Val| match d {
                    Dialect::Sqlite => val::sqlite_text(x),
                    Dialect::Duckdb => val::duck_text(x),
                };
                match (v(text(&x))?, v(text(&p))?) {
                    (Some(x), Some(p)) => {
                        let m = v(val::like(&x, &p, *fold, *escape, d))?;
                        self.boolean(Some(m != *not))
                    }
                    _ => Val::Null,
                }
            }
            B::Case(op, arms, otherwise, fam) => {
                let base = match op {
                    Some(o) => Some(self.eval(o, row, g)?),
                    None => None,
                };
                for (w, t, co) in arms {
                    let hit = match &base {
                        Some(b) => self
                            .cmp(b.clone(), self.eval(w, row, g)?, *co)?
                            .is_some_and(|o| o.is_eq()),
                        None => self.truth(&self.eval(w, row, g)?)? == Some(true),
                    };
                    if hit {
                        return Ok(widen(self.eval(t, row, g)?, *fam));
                    }
                }
                match otherwise {
                    Some(o) => widen(self.eval(o, row, g)?, *fam),
                    None => Val::Null,
                }
            }
            B::Fold(x, c) => c.fold(self.eval(x, row, g)?),
            B::Cast(x, name, args) => v(val::cast(&self.eval(x, row, g)?, name, args, d))?,
            B::Func(f, args, fam) => self.func(*f, args, *fam, row, g)?,
            B::Scaled(x, scale) => match self.eval(x, row, g)? {
                Val::Dec(x, s) if s < *scale => {
                    let k = val::pow10(u32::from(scale.saturating_sub(s)));
                    let x = k.and_then(|k| x.checked_mul(k));
                    Val::Dec(v(x.ok_or("a DECIMAL out of its range".to_string()))?, *scale)
                }
                x => x,
            },
            B::Sub(p) => self.sub(p, row, g)?,
            B::Calendar(op, a, c) => {
                let (a, c) = (self.eval(a, row, g)?, self.eval(c, row, g)?);
                v(funcs::duck_calendar(*op, &a, &c))?
            }
            B::Interval(n, unit) => v(funcs::duck_interval(&self.eval(n, row, g)?, *unit))?,
        })
    }

    /// A subquery's value for the row: run for each row when correlated, else once.
    fn sub(&self, p: &SubPlan, row: &[Val], g: Option<(&[Val], &[Val])>) -> Res<Val> {
        let run = |frames: Option<Rc<OuterFrame>>| -> Res<Rc<Rel>> {
            let env = self.env();
            Ok(Rc::new(self.within(env, frames, || {
                self.query(&p.query, p.view.as_deref(), p.depth, false)
            })?))
        };
        let rel = if p.correlated {
            run(Some(Rc::new(OuterFrame {
                scope: Rc::clone(&p.scope),
                row: row.to_vec(),
                grouped: false,
                used: Cell::new(false),
                parent: self.frames(),
            })))?
        } else if let Some(r) = p.once.try_borrow().ok().and_then(|r| r.clone()) {
            r
        } else {
            let r = run(self.frames())?;
            if let Ok(mut once) = p.once.try_borrow_mut() {
                *once = Some(Rc::clone(&r));
            }
            r
        };
        let d = self.d;
        let first = |r: usize| rel.rows.get(r, 0);
        Ok(match &p.kind {
            SubKind::Exists => self.boolean(Some(!rel.rows.is_empty())),
            SubKind::Scalar => match rel.rows.len() {
                0 => Val::Null,
                1 => first(0),
                _ if d == Dialect::Sqlite => first(0),
                _ => return fail("More than one row returned by a subquery used as an expression.".into()),
            },
            SubKind::In(x, co, not) => {
                if rel.rows.is_empty() {
                    return Ok(self.boolean(Some(*not)));
                }
                let x = self.eval(x, row, g)?;
                let mut unknown = x.is_null();
                let mut hit = false;
                let found = match unknown || p.correlated || rel.rows.len() < LISTED || self.by_rows() {
                    true => None,
                    false => self.listed(p, &rel.rows, &x, *co)?,
                };
                if let Some(found) = found {
                    self.tick(1)?;
                    (hit, unknown) = found;
                } else if !unknown {
                    self.tick(rel.rows.len() as u64)?;
                    for r in 0..rel.rows.len() {
                        match self.cmp(x.clone(), first(r), *co)? {
                            Some(o) if o.is_eq() => {
                                hit = true;
                                break;
                            }
                            Some(_) => {}
                            None => unknown = true,
                        }
                    }
                }
                let r = if hit {
                    Some(true)
                } else if unknown {
                    None
                } else {
                    Some(false)
                };
                self.boolean(r.map(|r| r != *not))
            }
        })
    }

    /// Whether a value of the subquery's `rows` equals `x`, and whether one is NULL; `None` when they are of kinds whose
    /// comparison is not that of their keys: each is then compared.
    fn listed(&self, p: &SubPlan, rows: &Store, x: &Val, how: Coerce) -> Res<Option<(bool, bool)>> {
        let held = p.values.try_borrow().ok().and_then(|l| l.clone());
        let list = match held {
            Some(list) => list,
            None => {
                self.numbered(rows.len())?;
                self.tick(rows.len() as u64)?;
                let mut list = Listed {
                    held: Store::new(1),
                    index: Different::new(vec![Coll::Binary], self.d),
                    classes: 0,
                    nulls: false,
                };
                for row in 0..rows.len() {
                    let value = rows.get(row, 0);
                    if value.is_null() {
                        list.nulls = true;
                        continue;
                    }
                    let value = [self.as_compared(value, how.1, how.2)?];
                    list.classes |= value.iter().map(val::compare_class).sum::<u16>();
                    if !val::equal_by_key(list.classes, self.d) {
                        break;
                    }
                    if let Err(hash) = v(list.index.find(&list.held, &value))? {
                        list.index.add(list.held.len(), hash);
                        list.held.push(&value);
                    }
                }
                let list = Rc::new(list);
                if let Ok(mut values) = p.values.try_borrow_mut() {
                    *values = Some(Rc::clone(&list));
                }
                list
            }
        };
        let x = [self.as_compared(x.clone(), how.0, how.2)?];
        let classes = x.iter().fold(list.classes, |c, x| c | val::compare_class(x));
        if !val::equal_by_key(classes, self.d) {
            return Ok(None);
        }
        Ok(Some((v(list.index.find(&list.held, &x))?.is_ok(), list.nulls)))
    }

    /// A value as a comparison takes it: after SQLite's affinity for its side, folded by the collation.
    fn as_compared(&self, x: Val, affinity: char, coll: Coll) -> Res<Val> {
        Ok(coll.fold(match affinity {
            'n' => val::sqlite_numeric_affinity(x),
            't' => v(val::sqlite_text_affinity(x))?,
            _ => x,
        }))
    }

    /// The order of two values for a comparison, after SQLite's affinities; `None` when either
    /// is NULL.
    fn cmp(&self, a: Val, b: Val, co: Coerce) -> Res<Option<std::cmp::Ordering>> {
        if a.is_null() || b.is_null() {
            return Ok(None);
        }
        let (a, b) = (self.as_compared(a, co.0, co.2)?, self.as_compared(b, co.1, co.2)?);
        v(val::compare(&a, &b, self.d)).map(Some)
    }

    fn func(&self, f: Func, args: &[B], fam: Fam, row: &[Val], g: Option<(&[Val], &[Val])>) -> Res<Val> {
        let d = self.d;
        let arg = |i: usize| -> Res<Val> {
            match args.get(i) {
                Some(b) => self.eval(b, row, g),
                None => Ok(Val::Null),
            }
        };
        let text = |x: &Val| -> Res<Option<Rc<str>>> {
            v(match d {
                Dialect::Sqlite => val::sqlite_text(x),
                Dialect::Duckdb => val::duck_text(x),
            })
        };
        let int = |x: &Val| -> Res<Option<i64>> {
            Ok(match x {
                Val::Null => None,
                Val::Int(i, ..) => {
                    Some(i64::try_from(*i).unwrap_or(if *i < 0 { i64::MIN } else { i64::MAX }))
                }
                other if d == Dialect::Sqlite => match v(val::cast(other, "INTEGER", &[], d))? {
                    Val::Int(i, ..) => i64::try_from(i).ok(),
                    _ => None,
                },
                other => {
                    return fail(format!(
                        "BIcraft's SQL subset expects an integer, not a {} value.",
                        other.type_name(d)
                    ));
                }
            })
        };
        Ok(match f {
            Func::Lower | Func::Upper => match text(&arg(0)?)? {
                Some(t) => Val::Text(Rc::from(v(val::change_case(&t, f == Func::Upper, d))?)),
                None => Val::Null,
            },
            Func::Length => match arg(0)? {
                Val::Null => Val::Null,
                Val::Blob(b) if d == Dialect::Sqlite => int64(i64::try_from(b.len()).unwrap_or(i64::MAX)),
                x => match text(&x)? {
                    // SQLite counts characters up to the first NUL
                    Some(t) => {
                        let n = match d {
                            Dialect::Sqlite => t.chars().take_while(|&c| c != '\0').count(),
                            Dialect::Duckdb => t.chars().count(),
                        };
                        int64(i64::try_from(n).unwrap_or(i64::MAX))
                    }
                    None => Val::Null,
                },
            },
            Func::Substr => {
                let s = arg(0)?;
                if matches!(s, Val::Blob(_)) {
                    return fail("BIcraft's SQL subset does not run SUBSTR on BLOB values.".into());
                }
                let (Some(s), Some(start)) = (text(&s)?, int(&arg(1)?)?) else {
                    return Ok(Val::Null);
                };
                let len = if args.len() > 2 {
                    match int(&arg(2)?)? {
                        Some(l) => Some(l),
                        None => return Ok(Val::Null),
                    }
                } else {
                    None
                };
                Val::Text(Rc::from(val::substr(&s, start, len)))
            }
            Func::Abs => v(val::abs(&arg(0)?, d))?,
            Func::Round => {
                let n = if args.len() > 1 {
                    match int(&arg(1)?)? {
                        Some(n) => n,
                        None => return Ok(Val::Null),
                    }
                } else {
                    0
                };
                v(val::round(&arg(0)?, n, d))?
            }
            Func::Coalesce => {
                for i in 0..args.len() {
                    let x = arg(i)?;
                    if !x.is_null() {
                        return Ok(widen(x, fam));
                    }
                }
                Val::Null
            }
            Func::NullIf(coll) => {
                let (a, b) = (arg(0)?, arg(1)?);
                match self.cmp(a.clone(), b, Coerce(' ', ' ', coll))? {
                    Some(o) if o.is_eq() => Val::Null,
                    _ => a,
                }
            }
            Func::Trim(left, right) => {
                let set = match args.len() {
                    1 => Some(Rc::from(" ")),
                    _ => text(&arg(1)?)?,
                };
                match (text(&arg(0)?)?, set) {
                    (Some(s), Some(set)) => Val::Text(Rc::from(funcs::trim(&s, &set, left, right))),
                    _ => Val::Null,
                }
            }
            Func::Replace => match (text(&arg(0)?)?, text(&arg(1)?)?, text(&arg(2)?)?) {
                (Some(s), Some(from), Some(to)) => Val::Text(Rc::from(v(funcs::replace(&s, &from, &to))?)),
                _ => Val::Null,
            },
            Func::Instr => match (arg(0)?, arg(1)?) {
                (Val::Null, _) | (_, Val::Null) => Val::Null,
                (Val::Blob(a), Val::Blob(b)) if d == Dialect::Sqlite => int64(funcs::instr_bytes(&a, &b)),
                (a, b) => match (text(&a)?, text(&b)?) {
                    (Some(a), Some(b)) => int64(funcs::instr(&a, &b)),
                    _ => Val::Null,
                },
            },
            Func::Concat => {
                let mut parts = Vec::with_capacity(args.len());
                for i in 0..args.len() {
                    if let Some(t) = text(&arg(i)?)? {
                        parts.push(t);
                    }
                }
                Val::Text(Rc::from(v(funcs::concat(&parts))?))
            }
            Func::Sign => v(funcs::sign(&arg(0)?, d == Dialect::Duckdb))?,
            Func::FloorCeil(up) => v(funcs::floor_ceil(&arg(0)?, up))?,
            Func::Extreme(max, declared, coll) => {
                let mut vals = Vec::with_capacity(args.len());
                for i in 0..args.len() {
                    let x = arg(i)?;
                    if x.is_null() {
                        // SQLite: NULL when an argument is; DuckDB skips NULLs
                        if d == Dialect::Sqlite {
                            return Ok(Val::Null);
                        }
                        continue;
                    }
                    vals.push(x);
                }
                let int_ty = extreme_int_type(&vals, declared);
                let mut best: Option<Val> = None;
                for x in vals {
                    let x = widen(x, fam);
                    best = Some(match best {
                        None => x,
                        Some(b) => {
                            // of equal values, MAX keeps the first and MIN takes the later
                            let o = v(val::compare(&coll.fold(x.clone()), &coll.fold(b.clone()), d))?;
                            if (max && o.is_gt()) || (!max && o.is_le()) {
                                x
                            } else {
                                b
                            }
                        }
                    });
                }
                match (best, int_ty) {
                    (Some(Val::Int(i, ..)), Some(t)) if d == Dialect::Duckdb => Val::Int(i, t, false),
                    (Some(b), _) => b,
                    (None, _) => Val::Null,
                }
            }
            Func::TypeOf => Val::Text(Rc::from(funcs::sqlite_typeof(&arg(0)?))),
            Func::SqliteDate(format) => {
                let mut vals = Vec::with_capacity(args.len());
                for i in 0..args.len() {
                    vals.push(arg(i)?);
                }
                let (format, rest) = match format {
                    Some(f) => (Some(Rc::from(f)), vals.as_slice()),
                    None => match vals.split_first() {
                        Some((f, rest)) => (text(f)?, rest),
                        None => (None, vals.as_slice()),
                    },
                };
                match (format, rest.split_first()) {
                    (Some(format), Some((value, mods))) => match v(funcs::sqlite_moment(value, mods))? {
                        Some(ms) => Val::Text(Rc::from(v(funcs::sqlite_strftime(&format, ms))?)),
                        None => Val::Null,
                    },
                    _ => Val::Null,
                }
            }
            Func::SqliteNumber(whole) => {
                let mods = (1..args.len()).map(arg).collect::<Res<Vec<Val>>>()?;
                match v(funcs::sqlite_moment(&arg(0)?, &mods))? {
                    None => Val::Null,
                    Some(ms) if whole => int64(ms.div_euclid(1000)),
                    // (the milliseconds from noon of November 24th, 4714 BC)
                    Some(ms) => Val::Real(ms.saturating_add(210_866_760_000_000) as f64 / 86_400_000.0),
                }
            }
            Func::Printf => match text(&arg(0)?)? {
                None => Val::Null,
                Some(format) => {
                    let vals = (1..args.len()).map(arg).collect::<Res<Vec<Val>>>()?;
                    Val::Text(Rc::from(v(printf::printf(&format, &vals))?))
                }
            },
            Func::Part(part, second) => v(parts::part(part, &arg(usize::from(second))?))?,
            Func::DateDiff(part) => v(parts::diff(part, &arg(1)?, &arg(2)?))?,
            Func::DateName(month) => v(parts::name(&arg(0)?, month))?,
            Func::LastDay => v(parts::last_day(&arg(0)?))?,
            Func::MakeDate => v(parts::make_date([int(&arg(0)?)?, int(&arg(1)?)?, int(&arg(2)?)?]))?,
            Func::Side(right) => match (text(&arg(0)?)?, int(&arg(1)?)?) {
                (Some(s), Some(n)) => Val::Text(Rc::from(parts::side(&s, n, right))),
                _ => Val::Null,
            },
            Func::SplitPart => match (text(&arg(0)?)?, text(&arg(1)?)?, int(&arg(2)?)?) {
                (Some(s), Some(sep), Some(n)) => Val::Text(Rc::from(parts::split_part(&s, &sep, n))),
                _ => Val::Null,
            },
            Func::Holds(place) => match (text(&arg(0)?)?, text(&arg(1)?)?) {
                (Some(s), Some(x)) => self.boolean(Some(match place {
                    Place::Anywhere => s.contains(&*x),
                    Place::Start => s.starts_with(&*x),
                    Place::End => s.ends_with(&*x),
                })),
                _ => Val::Null,
            },
            Func::DuckPart(part) => v(funcs::duck_part(&arg(0)?, part))?,
            Func::DateTrunc => v(funcs::duck_date_trunc(&arg(0)?, &arg(1)?))?,
            Func::DuckStrftime => v(funcs::duck_strftime(&arg(0)?, &arg(1)?))?,
        })
    }
}

/// A table of `FROM`: the name it goes by, its columns as this query sees them, its rows.
struct Source {
    name: String,
    cols: Vec<ColMeta>,
    rel: Rc<Rel>,
}

impl Source {
    fn new(t: &TableRef, rel: Rc<Rel>) -> Source {
        Source {
            name: t.alias.clone().unwrap_or_else(|| t.name.clone()),
            cols: rel.cols.clone(),
            rel,
        }
    }
}

/// A result column whose type its values give.
fn made_column(name: Rc<str>, unnamed: Option<Rc<str>>) -> ColMeta {
    ColMeta {
        name,
        ty: MType::any(),
        typed: false,
        aff: ' ',
        fam: Fam::Any,
        int: None,
        dec: None,
        unnamed,
        coll: None,
        merged: false,
        filled: false,
    }
}

/// Gives both sides of a `UNION BY NAME` the same columns: those of the left one, then those the right one has alone, a
/// column a side lacks being NULL there.
fn by_name(a: &mut Rel, b: &mut Rel) -> Res<()> {
    for side in [&*a, &*b] {
        for (i, c) in side.cols.iter().enumerate() {
            if side
                .cols
                .iter()
                .take(i)
                .any(|d| d.name.eq_ignore_ascii_case(&c.name))
            {
                return fail(format!("UNION BY NAME of a query with two columns `{}`.", c.name));
            }
        }
    }
    let of = |cols: &[ColMeta], name: &str| cols.iter().position(|c| c.name.eq_ignore_ascii_case(name));
    let more: Vec<ColMeta> = b
        .cols
        .iter()
        .filter(|c| of(&a.cols, &c.name).is_none())
        .cloned()
        .collect();
    let width = a.cols.len().saturating_add(more.len());
    a.cols.extend(more);
    let wider: Vec<Option<usize>> = (0..width).map(Some).collect();
    a.rows = std::mem::take(&mut a.rows).placed(&wider);
    let places: Vec<Option<usize>> = a.cols.iter().map(|c| of(&b.cols, &c.name)).collect();
    b.rows = std::mem::take(&mut b.rows).placed(&places);
    let placed = a.cols.iter().zip(&places);
    let cols = placed.map(|(c, at)| at.and_then(|at| b.cols.get(at)).unwrap_or(c).clone());
    b.cols = cols.collect();
    Ok(())
}

fn scope_of<'a>(rels: &'a [Source], view: Option<&'a str>, depth: usize) -> Scope<'a> {
    let mut off = 0;
    let mut out = Vec::with_capacity(rels.len());
    for r in rels {
        out.push((r.name.clone(), r.cols.as_slice(), off));
        off += r.cols.len();
    }
    Scope {
        rels: out,
        view,
        depth,
        owned: OnceCell::new(),
    }
}

/// A number literal: SQLite reads an integer that fits 64 bits as INTEGER, any other as REAL;
/// DuckDB reads an integer as INTEGER, BIGINT or HUGEINT, a number with a point as an exact
/// DECIMAL, one with an exponent as DOUBLE.
fn number_literal(n: &str, d: Dialect) -> Res<(Val, Fam)> {
    let exact = !n.contains(['e', 'E']);
    let point = n.contains('.');
    match d {
        Dialect::Sqlite => {
            if exact
                && !point
                && let Ok(i) = n.parse::<i64>()
            {
                return Ok((int64(i), Fam::Any));
            }
            match n.parse::<f64>() {
                Ok(f) => Ok((Val::Real(f), Fam::Any)),
                Err(_) => refuse(format!("the number {n}")),
            }
        }
        Dialect::Duckdb => {
            if exact && !point {
                return match n.parse::<i128>() {
                    Ok(i) => Ok((Val::Int(i, IntTy::literal(i), true), Fam::Int)),
                    Err(_) => refuse(format!("the number {n}")),
                };
            }
            if exact && let Some((x, s)) = val::parse_decimal(n) {
                return Ok((Val::Dec(x, s), Fam::Dec));
            }
            match n.parse::<f64>() {
                Ok(f) => Ok((Val::Real(f), Fam::Double)),
                Err(_) => refuse(format!("the number {n}")),
            }
        }
    }
}

/// A DuckDB string literal compared with a value of family `to`, read as that type.
fn fold_literal(b: &mut Bound, to: Fam) -> Res<()> {
    let B::Lit(Val::Text(t)) = &b.b else {
        return refuse(format!("comparing text with {} values in DuckDB", to.name()));
    };
    let sample = match to {
        Fam::Int => Val::Int(0, IntTy::I64, false),
        Fam::Double | Fam::Float => Val::Real(0.0),
        Fam::Dec => Val::Dec(0, 0),
        Fam::Bool => Val::Bool(false),
        Fam::Date => Val::Date(0),
        Fam::Ts => Val::Ts(0),
        Fam::Time => Val::Time(0),
        Fam::Interval => Val::Interval([0; 3]),
        Fam::TsTz => Val::TsTz(0),
        other => return refuse(format!("comparing text with {} values in DuckDB", other.name())),
    };
    let x = v(val::duck_literal_as(t, &sample))?;
    b.b = B::Lit(x);
    b.fam = to;
    Ok(())
}

/// The family DuckDB gives values of several families together (CASE, COALESCE, UNION ALL):
/// the one family, or the widest number; text literals read as text only among text.
fn common_fam(fams: &[Fam]) -> Option<Fam> {
    let mut out: Option<Fam> = None;
    for &f in fams {
        if f == Fam::Null || f == Fam::Any {
            continue;
        }
        let f = if f == Fam::StrLit { Fam::Text } else { f };
        out = Some(match out {
            None => f,
            Some(o) if o == f => o,
            Some(o) if o.numeric() && f.numeric() && o != Fam::Float && f != Fam::Float => {
                if o == Fam::Double || f == Fam::Double {
                    Fam::Double
                } else if o == Fam::Dec || f == Fam::Dec {
                    Fam::Dec
                } else {
                    Fam::Int
                }
            }
            Some(_) => return None,
        });
    }
    Some(out.unwrap_or(if fams.contains(&Fam::Any) {
        Fam::Any
    } else {
        Fam::Null
    }))
}

/// The digits after the point that the values of `parts` have together as a DuckDB `DECIMAL`: the most of any, a
/// whole number having none; `None` where one is not known, or for another type.
fn one_scale(fam: Fam, parts: impl Iterator<Item = (Fam, Option<u8>)>) -> Option<u8> {
    if fam != Fam::Dec {
        return None;
    }
    let of = |(f, s): (Fam, Option<u8>)| if f == Fam::Dec { s } else { Some(0) };
    parts.map(of).try_fold(0, |most, s| Some(most.max(s?)))
}

/// `b` with its decimals at `scale`, when that is known.
fn scaled(b: B, scale: Option<u8>) -> B {
    match scale {
        Some(s) => B::Scaled(Box::new(b), s),
        None => b,
    }
}

/// A DuckDB number cast to the common family of its CASE, COALESCE or UNION ALL.
/// DuckDB gives a DECIMAL column one scale, the largest of its parts' (a CASE, COALESCE or
/// UNION ALL of an integer and a DECIMAL(9,2) is a DECIMAL(12,2)): every value takes it.
fn align_decimals(rel: &mut Rel) {
    for (i, c) in rel.cols.iter().enumerate() {
        if c.fam != Fam::Dec {
            continue;
        }
        let Some(column) = rel.rows.column_mut(i) else {
            continue;
        };
        let held = column.samples();
        let scales = held.iter().filter_map(|v| match v {
            Val::Dec(_, s) => Some(*s),
            _ => None,
        });
        let scale = scales.max().unwrap_or(0);
        let whole = |v: &Val| match v {
            Val::Int(..) => true,
            Val::Dec(_, s) => *s != scale,
            _ => false,
        };
        if !held.iter().any(whole) {
            continue;
        }
        *column = column.map(|x| {
            let (v, s) = match x {
                Val::Dec(v, s) => (v, s),
                Val::Int(v, ..) => (v, 0),
                x => return x,
            };
            let scaled = val::pow10(u32::from(scale.saturating_sub(s))).and_then(|k| v.checked_mul(k));
            scaled.map_or(x, |v| Val::Dec(v, scale))
        });
    }
}

/// Whether two SQLite values that compare equal are also written alike (`1` and `1.0` are not,
/// nor are `a` and `A` by NOCASE).
fn same_value(a: &Val, b: &Val) -> bool {
    match (a, b) {
        (Val::Text(a), Val::Text(b)) => a == b,
        (Val::Int(..), Val::Real(_)) | (Val::Real(_), Val::Int(..)) => false,
        _ => true,
    }
}

/// DuckDB gives an integer column of a set operator one type, wide enough for every part's.
fn one_int_type(rel: &mut Rel) {
    for (i, c) in rel.cols.iter().enumerate().filter(|(_, c)| c.fam == Fam::Int) {
        let Some(column) = rel.rows.column_mut(i) else {
            continue;
        };
        let held = column.samples();
        let types = held.iter().filter_map(|v| match v {
            Val::Int(_, t, _) => Some(*t),
            _ => None,
        });
        if let Some(ty) = types.chain(c.int).reduce(IntTy::combine) {
            column.of_int_type(ty);
        }
    }
}

/// DuckDB's arithmetic on dates, timestamps and intervals: the operation, whether its operands
/// change places, and the result's family; `None` when neither side is one of them.
fn calendar(op: Op, a: Fam, b: Fam) -> Res<Option<(Calendar, bool, Fam)>> {
    let point = |f: Fam| matches!(f, Fam::Date | Fam::Ts | Fam::Null);
    let sub = op == Op::Sub;
    let known = match (op, a, b) {
        (Op::Add | Op::Sub, Fam::Interval, Fam::Interval) => {
            Some((Calendar::Spans(sub), false, Fam::Interval))
        }
        (Op::Add | Op::Sub, a, Fam::Interval) if point(a) => Some((Calendar::Shift(sub), false, Fam::Ts)),
        (Op::Add, Fam::Interval, b) if point(b) => Some((Calendar::Shift(false), true, Fam::Ts)),
        (Op::Mul, Fam::Interval, Fam::Int) => Some((Calendar::Times, false, Fam::Interval)),
        (Op::Mul, Fam::Int, Fam::Interval) => Some((Calendar::Times, true, Fam::Interval)),
        (Op::Sub, Fam::Date, Fam::Date) => Some((Calendar::Between, false, Fam::Int)),
        (Op::Sub, Fam::Date | Fam::Ts, Fam::Date | Fam::Ts) => {
            Some((Calendar::Between, false, Fam::Interval))
        }
        (Op::Add | Op::Sub, Fam::Date, Fam::Int) => Some((Calendar::Days(sub), false, Fam::Date)),
        (Op::Add, Fam::Int, Fam::Date) => Some((Calendar::Days(false), true, Fam::Date)),
        _ => None,
    };
    if known.is_none() && op == Op::Sub && a == Fam::Interval {
        return refuse("subtracting a value from an INTERVAL");
    }
    if known.is_none() && (a == Fam::Interval || b == Fam::Interval) {
        let other = if a == Fam::Interval { b } else { a };
        return refuse(format!(
            "INTERVAL arithmetic on {} values in DuckDB",
            other.name()
        ));
    }
    Ok(known)
}

/// DuckDB's integer type of `GREATEST` or `LEAST` over these values: the declared types of its
/// integer columns (NULL on this row or not) and the types of the other integers that are not
/// literals together, an integer literal adding its own only when its value does not fit them
/// (`greatest(tiny, 1)` is TINYINT, `greatest(tiny, 300)` INTEGER).
fn extreme_int_type(vals: &[Val], declared: Option<IntTy>) -> Option<IntTy> {
    let mut ty: Option<IntTy> = declared;
    for v in vals {
        if let Val::Int(_, t, false) = v {
            ty = Some(ty.map_or(*t, |a| IntTy::combine(a, *t)));
        }
    }
    for v in vals {
        if let Val::Int(i, t, true) = v {
            ty = match ty {
                Some(a) if a.fits(*i) => Some(a),
                Some(a) => Some(IntTy::combine(a, *t)),
                None => Some(*t),
            };
        }
    }
    ty
}

fn widen(x: Val, fam: Fam) -> Val {
    match (x, fam) {
        (Val::Int(i, ..), Fam::Dec) => Val::Dec(i, 0),
        (Val::Int(i, ..), Fam::Double) => Val::Real(i as f64),
        (Val::Dec(x, s), Fam::Double) => Val::Real(x as f64 / 10f64.powi(i32::from(s))),
        (x, _) => x,
    }
}

/// An aggregate's running state.
#[derive(Clone)]
enum Acc {
    Count(i64),
    /// SQLite's sum: an exact integer sum until a REAL or an overflow, then a
    /// Kahan-Babuska-Neumaier sum of doubles (as SQLite 3.43 and later sum).
    SumSqlite {
        avg: bool,
        /// `TOTAL`.
        real: bool,
        n: i64,
        i: i64,
        approx: bool,
        overflow: bool,
        r: f64,
        e: f64,
    },
    /// DuckDB's sum of integers (as HUGEINT), decimals (at their scale) or doubles.
    SumDuck {
        avg: bool,
        n: i64,
        i: i128,
        scale: u8,
        f: f64,
        kind: u8,
    },
    Min(Option<Val>, Coll),
    Max(Option<Val>, Coll),
    Concat(Option<String>),
    /// The values `MEDIAN` takes the middle of.
    Median(Vec<Val>),
}

/// A value an aggregate takes, and its separator.
type Taken = (Option<Val>, Option<Val>);

/// An aggregate's state over a group: the values `DISTINCT` has met, and those an `ORDER BY`
/// inside it keeps until the last row.
struct Gather {
    acc: Acc,
    seen: HashSet<Key>,
    waiting: Vec<(Taken, Vec<Val>)>,
}

impl Gather {
    fn new(s: &AggSpec) -> Gather {
        Gather {
            acc: Acc::new(s.f, s.coll),
            seen: HashSet::new(),
            waiting: Vec::new(),
        }
    }
}

fn kbn_step(sum: &mut f64, err: &mut f64, x: f64) {
    let s = *sum;
    let t = s + x;
    if s.abs() > x.abs() {
        *err += (s - t) + x;
    } else {
        *err += (x - t) + s;
    }
    *sum = t;
}

/// SQLite's split of a large integer into two exact doubles for its sum.
fn kbn_split(i: i64) -> (f64, f64) {
    if !(-4_503_599_627_370_496..4_503_599_627_370_496).contains(&i) {
        let small = i % 16384;
        ((i - small) as f64, small as f64)
    } else {
        (i as f64, 0.0)
    }
}

impl Acc {
    fn new(f: AggFn, coll: Coll) -> Acc {
        match f {
            AggFn::CountStar | AggFn::Count => Acc::Count(0),
            AggFn::Median => Acc::Median(Vec::new()),
            AggFn::Sum | AggFn::Avg | AggFn::Total => Acc::SumSqlite {
                avg: f == AggFn::Avg,
                real: f == AggFn::Total,
                n: 0,
                i: 0,
                approx: false,
                overflow: false,
                r: 0.0,
                e: 0.0,
            },
            AggFn::Min => Acc::Min(None, coll),
            AggFn::Max => Acc::Max(None, coll),
            AggFn::Concat => Acc::Concat(None),
        }
    }

    fn step(&mut self, x: Option<Val>, sep: Option<Val>, d: Dialect) -> VRes<()> {
        let want = if matches!(self, Acc::Min(..)) {
            std::cmp::Ordering::Less
        } else {
            std::cmp::Ordering::Greater
        };
        if let (Acc::SumSqlite { avg, .. }, Dialect::Duckdb) = (&*self, d) {
            *self = Acc::SumDuck {
                avg: *avg,
                n: 0,
                i: 0,
                scale: 0,
                f: 0.0,
                kind: 0,
            };
        }
        match self {
            Acc::Count(n) => {
                if x.as_ref().is_none_or(|x| !x.is_null()) {
                    *n = n.saturating_add(1);
                }
            }
            Acc::SumSqlite {
                n,
                i,
                approx,
                overflow,
                r,
                e,
                ..
            } => {
                let Some(x) = x.filter(|x| !x.is_null()) else {
                    return Ok(());
                };
                *n += 1;
                // a text that is a whole number is summed as one
                let x = match x {
                    Val::Text(t) => match val::sqlite_prefix(&t) {
                        (v @ Val::Int(..), true) => v,
                        _ => Val::Text(t),
                    },
                    x => x,
                };
                match x {
                    Val::Int(v, ..) => {
                        let v = i64::try_from(v).unwrap_or_default();
                        if !*approx {
                            match i.checked_add(v) {
                                Some(s) => *i = s,
                                None => {
                                    *overflow = true;
                                    (*r, *e) = kbn_split(*i);
                                    *approx = true;
                                    let (a, b) = kbn_split(v);
                                    kbn_step(r, e, a);
                                    if b != 0.0 {
                                        kbn_step(r, e, b);
                                    }
                                }
                            }
                        } else {
                            let (a, b) = kbn_split(v);
                            kbn_step(r, e, a);
                            if b != 0.0 {
                                kbn_step(r, e, b);
                            }
                        }
                    }
                    other => {
                        let f = match other {
                            Val::Real(f) => f,
                            Val::Text(t) => match val::sqlite_prefix(&t).0 {
                                Val::Int(i, ..) => i as f64,
                                Val::Real(f) => f,
                                _ => 0.0,
                            },
                            o => {
                                return Err(format!(
                                    "BIcraft's SQL subset does not sum {} values.",
                                    o.type_name(d)
                                ));
                            }
                        };
                        if !*approx {
                            (*r, *e) = kbn_split(*i);
                            *approx = true;
                        } else {
                            *overflow = false;
                        }
                        kbn_step(r, e, f);
                    }
                }
            }
            Acc::SumDuck {
                n, i, scale, f, kind, ..
            } => {
                let Some(x) = x.filter(|x| !x.is_null()) else {
                    return Ok(());
                };
                *n += 1;
                match x {
                    Val::Int(v, ..) if *kind <= 1 => {
                        *kind = 1;
                        *i = i.checked_add(v).ok_or("Overflow in SUM of integer values.")?;
                    }
                    Val::Dec(v, s) if *kind == 0 || *kind == 2 => {
                        *kind = 2;
                        // the values of a CASE or a COALESCE may have several scales: the largest
                        let to = s.max(*scale);
                        let at = |x: i128, s: u8| {
                            val::pow10(u32::from(to.saturating_sub(s))).and_then(|k| x.checked_mul(k))
                        };
                        *i = at(*i, *scale)
                            .zip(at(v, s))
                            .and_then(|(a, b)| a.checked_add(b))
                            .ok_or("Overflow in SUM of DECIMAL values.")?;
                        *scale = to;
                    }
                    Val::Real(v) if *kind == 0 || *kind == 3 => {
                        *kind = 3;
                        *f += v;
                    }
                    Val::Float(v) if *kind == 0 || *kind == 3 => {
                        *kind = 3;
                        *f += f64::from(v);
                    }
                    o => {
                        return Err(format!(
                            "BIcraft's SQL subset does not sum {} values here.",
                            o.type_name(d)
                        ));
                    }
                }
            }
            Acc::Median(all) => all.extend(x.filter(|x| !x.is_null())),
            Acc::Concat(all) => {
                let text = |x: &Val| match d {
                    Dialect::Sqlite => val::sqlite_text(x),
                    Dialect::Duckdb => val::duck_text(x),
                };
                let Some(x) = x.as_ref().map(text).transpose()?.flatten() else {
                    return Ok(());
                };
                match all {
                    None => *all = Some(x.to_string()),
                    Some(all) => {
                        match &sep {
                            Some(sep) => all.push_str(text(sep)?.as_deref().unwrap_or_default()),
                            None => all.push(','),
                        }
                        all.push_str(&x);
                    }
                }
                if all.as_ref().is_some_and(|t| t.len() > funcs::MAX_TEXT_BYTES) {
                    return funcs::too_long();
                }
            }
            Acc::Min(best, coll) | Acc::Max(best, coll) => {
                let Some(x) = x.filter(|x| !x.is_null()) else {
                    return Ok(());
                };
                let replace = match best {
                    None => true,
                    Some(b) => val::compare(&coll.fold(x.clone()), &coll.fold(b.clone()), d)? == want,
                };
                if replace {
                    *best = Some(x);
                }
            }
        }
        Ok(())
    }

    fn finish(self, d: Dialect) -> VRes<Val> {
        Ok(match self {
            Acc::Count(n) => int64(n),
            Acc::SumSqlite {
                avg,
                real,
                n,
                i,
                approx,
                overflow,
                r,
                e,
            } => {
                if n == 0 {
                    return Ok(if real { Val::Real(0.0) } else { Val::Null });
                }
                let total = if !e.is_finite() { r } else { r + e };
                if avg {
                    let s = if approx { total } else { i as f64 };
                    Val::Real(s / n as f64)
                } else if real {
                    Val::Real(if approx { total } else { i as f64 })
                } else if approx && overflow {
                    return Err("integer overflow".into());
                } else if approx {
                    Val::Real(total)
                } else {
                    int64(i)
                }
            }
            Acc::SumDuck {
                avg,
                n,
                i,
                scale,
                f,
                kind,
            } => {
                if n == 0 {
                    return Ok(Val::Null);
                }
                match (kind, avg) {
                    (1, false) => Val::Int(i, IntTy::I128, false),
                    (1, true) => Val::Real(i as f64 / n as f64),
                    (2, false) => Val::Dec(i, scale),
                    (2, true) => Val::Real(i as f64 / (n as f64 * 10f64.powi(i32::from(scale)))),
                    (_, false) => Val::Real(f),
                    (_, true) => Val::Real(f / n as f64),
                }
            }
            Acc::Min(b, _) | Acc::Max(b, _) => {
                let _ = d;
                b.unwrap_or(Val::Null)
            }
            Acc::Median(all) => parts::median(all)?,
            Acc::Concat(t) => t.map_or(Val::Null, |t| Val::Text(Rc::from(t))),
        })
    }
}
