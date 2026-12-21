//! The evaluator of the local SQL subset: resolves names against the tables and views of a
//! database ([`Catalog`]), joins, filters, groups, orders and limits rows, and gives the result
//! as an M table; within the evaluation's row cap and step budget
//! (docs/formats/local-sql.md, *Evaluation*).
//!
//! Role: evaluate sql query

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use super::ast::{BinOp, Expr, FrameBound, Item, OrderItem, Query, Select, TableRef, Window};
use super::val::{self, Fold, IntTy, Key, Op, VRes, Val, int64};
use super::{Dialect, funcs, parse_view, refused};
use crate::m::decimal::Dec;
use crate::m::eval::{Interp, MS_PER_DAY};
use crate::m::lib::parquet::{UNIX_DAY, ranged};
use crate::m::lib::table::{col, make};
use crate::m::value::{Facet, Kind, MType, Num, Res, Table, Value, err, unsupported};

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
    /// A DuckDB expression without `AS` whose name BIcraft does not reproduce: the construct
    /// that keeps it from it (`Odbc.Query` refuses it; a view names it).
    pub unnamed: Option<Rc<str>>,
}

/// Rows and their columns.
#[derive(Debug, Clone)]
pub(crate) struct Rel {
    pub cols: Vec<ColMeta>,
    pub rows: Vec<Vec<Val>>,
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

/// The tables and views of one database file.
pub(crate) trait Catalog {
    fn dialect(&self) -> Dialect;
    /// The table or view `name`, in `schema` when named, else as an unqualified name seen from
    /// `scope` (the schema of the view being expanded, `None` at the top).
    fn find(&self, schema: Option<&str>, name: &str, scope: Option<&str>) -> Res<Found>;
    /// A table's rows (within the row cap) and columns.
    fn read(&self, interp: &mut Interp, key: &TableKey) -> Res<Rel>;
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
    let mut rows = Vec::with_capacity(rel.rows.len());
    for r in rel.rows {
        interp.tick(r.len().max(1) as u64)?;
        rows.push(r.into_iter().map(m_value).collect::<Res<Vec<_>>>()?);
    }
    match make(interp, columns, rows)? {
        Value::Table(t) => Ok(t),
        other => crate::m::lib::conv_err(&other, "Table"),
    }
}

/// A value as M.
pub(crate) fn m_value(v: Val) -> Res<Value> {
    let ms = |us: i64| us.div_euclid(1000).checked_add(UNIX_DAY * MS_PER_DAY);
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
        Val::Time(us) if (0..MS_PER_DAY * 1000).contains(&us) => Value::Time(us / 1000),
        Val::Ts(us) => match ms(us) {
            Some(ms) => ranged(Value::DateTime(ms))?,
            None => Value::Null,
        },
        Val::TsTz(us) => match ms(us) {
            Some(ms) => ranged(Value::DateTimeZone(ms, 0))?,
            None => Value::Null,
        },
        Val::Time(_) => Value::Null,
        Val::Other(v, _) => v,
    })
}

/// The M type of a computed column, from its values: one kind of value gives that kind's type,
/// several (or none) `any`.
fn infer_type(rows: &[Vec<Val>], i: usize, d: Dialect) -> MType {
    let mut ty: Option<MType> = None;
    let mut widest: Option<IntTy> = None;
    for r in rows {
        let t = match r.get(i) {
            None | Some(Val::Null) => continue,
            Some(Val::Int(_, it, _)) => {
                widest = Some(match widest {
                    Some(w) => IntTy::combine(w, *it),
                    None => *it,
                });
                MType::facet(Kind::Number, Facet::Int64)
            }
            Some(Val::Real(_)) if d == Dialect::Duckdb => MType::facet(Kind::Number, Facet::Double),
            Some(Val::Real(_)) => MType::prim(Kind::Number),
            Some(Val::Float(_)) => MType::facet(Kind::Number, Facet::Single),
            Some(Val::Dec(..)) => MType::facet(Kind::Number, Facet::Decimal),
            Some(Val::Text(_)) => MType::prim(Kind::Text),
            Some(Val::Blob(_)) => MType::prim(Kind::Binary),
            Some(Val::Bool(_)) => MType::prim(Kind::Logical),
            Some(Val::Date(_)) => MType::prim(Kind::Date),
            Some(Val::Time(_)) => MType::prim(Kind::Time),
            Some(Val::Ts(_)) => MType::prim(Kind::DateTime),
            Some(Val::TsTz(_)) => MType::prim(Kind::DateTimeZone),
            Some(Val::Other(..)) => return MType::any(),
        };
        match &ty {
            None => ty = Some(t),
            Some(prev) if format!("{prev:?}") == format!("{t:?}") => {}
            Some(_) => return MType::any(),
        }
    }
    match (ty, widest) {
        (Some(_), Some(w)) if d == Dialect::Duckdb => int_type(w),
        (Some(t), _) => t,
        (None, _) => MType::any(),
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
    Like(Box<B>, Box<B>, Fold, bool),
    Case(Option<Box<B>>, Vec<(B, B, Coerce)>, Option<Box<B>>, Fam),
    Cast(Box<B>, String, Vec<u32>),
    Func(Func, Vec<B>, Fam),
    /// An aggregate's value in the current group.
    Agg(usize),
    /// A GROUP BY expression's value in the current group.
    Key(usize),
    /// A subquery as a value, after `IN` or in `EXISTS`.
    Sub(Rc<SubPlan>),
    /// DuckDB's DATE or TIMESTAMP plus (or minus, `true`) an amount times an interval of
    /// months, days and microseconds.
    Shift(Box<B>, Box<B>, [i64; 3], bool),
    /// DuckDB's DATE minus DATE, in days.
    DateDiff(Box<B>, Box<B>),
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
}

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
}

/// A window function bound in a query's result: its function, arguments, partition, order and
/// frame. Its values are computed for every row before the results, at `slot` in the row.
#[derive(Debug)]
struct WinSpec {
    f: WinFn,
    args: Vec<B>,
    partition: Vec<B>,
    order: Vec<(B, bool, Option<bool>)>,
    frame: (bool, FrameBound, FrameBound),
    fam: Fam,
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

/// SQLite's affinity to apply to each side of a comparison (datatype3 §4.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Coerce(char, char);

const NO_COERCE: Coerce = Coerce(' ', ' ');

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Func {
    Lower,
    Upper,
    Length,
    Substr,
    Abs,
    Round,
    Coalesce,
    NullIf,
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
    Extreme(bool, Option<IntTy>),
    TypeOf,
    /// SQLite's `date`, `time` and `datetime` (their output format), or `strftime` (`None`: the
    /// format is the first argument).
    SqliteDate(Option<&'static str>),
    /// DuckDB's `year`, `month` or `day` (0, 1, 2).
    DuckPart(usize),
    DateTrunc,
    DuckStrftime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AggFn {
    CountStar,
    Count,
    Sum,
    Avg,
    Min,
    Max,
}

#[derive(Debug, Clone)]
struct AggSpec {
    f: AggFn,
    arg: Option<B>,
}

/// A bound expression with its DuckDB family and SQLite affinity.
struct Bound {
    b: B,
    fam: Fam,
    aff: char,
    /// A DuckDB integer column's declared type.
    int: Option<IntTy>,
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
            if c.name.eq_ignore_ascii_case(name) {
                if found.is_some() {
                    return fail(format!("The column name `{name}` is ambiguous."));
                }
                found = Some((off + i, c));
            }
        }
    }
    Ok(found)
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
        _ => return None,
    })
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
        Expr::Neg(x) | Expr::Pos(x) | Expr::Not(x) | Expr::Cast(x, _) => has_aggregate(x),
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
                }));
            }
            self.within(env, frames, || self.query_body(q, view, depth, probe))
        };
        self.nest.set(n);
        out
    }

    fn query_body(&self, q: &Query, view: Option<&str>, depth: usize, probe: bool) -> Res<Rel> {
        let single = q.parts.len() == 1;
        let mut out: Option<Rel> = None;
        for part in &q.parts {
            let order = if single { q.order.as_slice() } else { &[] };
            let rel = self.select(part, view, depth, order, probe)?;
            out = Some(match out {
                None => rel,
                Some(mut acc) => {
                    if acc.cols.len() != rel.cols.len() {
                        return fail("The parts of a UNION ALL have different numbers of columns.".into());
                    }
                    for (a, b) in acc.cols.iter_mut().zip(&rel.cols) {
                        if self.d == Dialect::Duckdb {
                            a.fam = match common_fam(&[a.fam, b.fam]) {
                                Some(f) => f,
                                None => {
                                    return refuse(format!(
                                        "UNION ALL of {} and {} columns in DuckDB",
                                        a.fam.name(),
                                        b.fam.name()
                                    ));
                                }
                            };
                        }
                        if !(a.typed && b.typed && format!("{:?}", a.ty) == format!("{:?}", b.ty)) {
                            a.typed = false;
                        }
                        if a.aff != b.aff {
                            a.aff = ' ';
                        }
                    }
                    let n = acc.rows.len().saturating_add(rel.rows.len());
                    self.check_rows(n)?;
                    acc.rows.extend(rel.rows);
                    acc
                }
            });
        }
        let Some(mut rel) = out else {
            return refuse("an empty query");
        };
        if !single {
            if self.d == Dialect::Duckdb {
                for (i, c) in rel.cols.iter().enumerate() {
                    if c.fam.numeric() {
                        let fam = c.fam;
                        for r in &mut rel.rows {
                            if let Some(x) = r.get_mut(i) {
                                *x = widen(std::mem::replace(x, Val::Null), fam);
                            }
                        }
                    }
                }
            }
            for i in 0..rel.cols.len() {
                if rel.cols.get(i).is_some_and(|c| !c.typed) {
                    let t = infer_type(&rel.rows, i, self.d);
                    if let Some(c) = rel.cols.get_mut(i) {
                        c.ty = t;
                    }
                }
            }
            if !q.order.is_empty() {
                let mut keys = Vec::new();
                for o in &q.order {
                    let pos = match &o.expr {
                        Expr::Column {
                            qualifier: None,
                            name,
                        } => rel.cols.iter().position(|c| c.name.eq_ignore_ascii_case(name)),
                        e => literal_int(e)
                            .and_then(|k| usize::try_from(k).ok())
                            .filter(|&k| k >= 1 && k <= rel.cols.len())
                            .map(|k| k - 1),
                    };
                    match pos {
                        Some(p) => keys.push((p, o.desc, o.nulls_first)),
                        None => {
                            return refuse(
                                "ORDER BY an expression after UNION ALL (order by a result column)",
                            );
                        }
                    }
                }
                let mut rows: Vec<(Vec<Val>, Vec<Val>)> = rel
                    .rows
                    .into_iter()
                    .map(|r| {
                        let k = keys
                            .iter()
                            .map(|(p, ..)| r.get(*p).cloned().unwrap_or(Val::Null))
                            .collect();
                        (r, k)
                    })
                    .collect();
                let dirs: Vec<(bool, Option<bool>)> = keys.iter().map(|(_, d, n)| (*d, *n)).collect();
                self.sort(&mut rows, &dirs)?;
                rel.rows = rows.into_iter().map(|(r, _)| r).collect();
            }
        }
        if self.d == Dialect::Duckdb {
            align_decimals(&mut rel);
        }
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
        if offset > 0 || limit.is_some() {
            let rows = std::mem::take(&mut rel.rows);
            rel.rows = rows
                .into_iter()
                .skip(offset)
                .take(limit.unwrap_or(usize::MAX))
                .collect();
        }
        Ok(rel)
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
        let names = if !listed.is_empty() {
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
            return refuse(format!(
                "a WITH query that names itself (`{}`: WITH RECURSIVE)",
                c.name
            ));
        }
        if !probe && let Some(r) = c.rel.try_borrow().ok().and_then(|r| r.clone()) {
            return Ok(r);
        }
        c.busy.set(true);
        let rel = self.within(Some(Rc::clone(c)), c.frames.clone(), || {
            self.query(&c.query, c.view.as_deref(), c.depth, probe)
        });
        c.busy.set(false);
        let mut rel = rel?;
        if !c.columns.is_empty() {
            if c.columns.len() != rel.cols.len() {
                return fail(format!(
                    "The WITH query `{}` names {} columns but its query gives {}.",
                    c.name,
                    c.columns.len(),
                    rel.cols.len()
                ));
            }
            for (col, n) in rel.cols.iter_mut().zip(&c.columns) {
                col.name = Rc::from(n.as_str());
                col.unnamed = None;
            }
        }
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
        match self.cat.find(t.schema.as_deref(), &t.name, view)? {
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
        probe: bool,
    ) -> Res<Rel> {
        self.tick(1)?;
        // FROM and its joins: the relations, each ON bound against the ones up to its own
        let mut rels: Vec<(String, Rc<Rel>)> = Vec::new();
        let mut ons = Vec::new();
        if let Some(from) = &s.from {
            let first = self.source(&from.first, view, depth, probe)?;
            rels.push((qualifier(&from.first), first));
            for j in &from.joins {
                let right = self.source(&j.table, view, depth, probe)?;
                rels.push((qualifier(&j.table), right));
                let sc = scope_of(&rels, view, depth);
                let on = self.bind(&j.on, &sc, &mut Vec::new(), &Mode::Row("ON"))?;
                self.condition_fam(on.fam, "ON")?;
                ons.push((j.left, on.b));
            }
        }
        let mut rows: Vec<Vec<Val>> = if probe { Vec::new() } else { vec![Vec::new()] };
        if !probe && let Some((_, first)) = rels.first() {
            rows = first.rows.clone();
            for ((left, on), (_, right)) in ons.iter().zip(rels.iter().skip(1)) {
                let width = right.cols.len();
                let mut out = Vec::new();
                for l in &rows {
                    let mut matched = false;
                    for r in &right.rows {
                        self.tick(1)?;
                        let mut row = Vec::with_capacity(l.len() + width);
                        row.extend(l.iter().cloned());
                        row.extend(r.iter().cloned());
                        if self.truth(&self.eval(on, &row, None)?)? == Some(true) {
                            matched = true;
                            out.push(row);
                            self.check_rows(out.len())?;
                        }
                    }
                    if *left && !matched {
                        let mut row = l.clone();
                        row.resize(l.len() + width, Val::Null);
                        out.push(row);
                        self.check_rows(out.len())?;
                    }
                }
                rows = out;
            }
        }
        let sc = scope_of(&rels, view, depth);
        if let Some(w) = &s.filter {
            let w = self.bind(w, &sc, &mut Vec::new(), &Mode::Row("WHERE"))?;
            self.condition_fam(w.fam, "WHERE")?;
            let mut kept = Vec::with_capacity(rows.len());
            for r in rows {
                self.tick(1)?;
                if self.truth(&self.eval(&w.b, &r, None)?)? == Some(true) {
                    kept.push(r);
                }
            }
            rows = kept;
        }
        // the result columns: `*` expanded
        let mut items: Vec<(Option<&Expr>, ColMeta, Option<usize>)> = Vec::new();
        for it in &s.items {
            match it {
                Item::Star(q) => {
                    let mut any = false;
                    for (name, cols, off) in &sc.rels {
                        if q.as_deref().is_some_and(|q| !q.eq_ignore_ascii_case(name)) {
                            continue;
                        }
                        any = true;
                        for (i, c) in cols.iter().enumerate() {
                            items.push((None, c.clone(), Some(off + i)));
                        }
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
                    items.push((
                        Some(expr),
                        ColMeta {
                            name,
                            ty: MType::any(),
                            typed: false,
                            aff: ' ',
                            fam: Fam::Any,
                            int: None,
                            unnamed,
                        },
                        None,
                    ));
                }
            }
        }
        let aggregate = !s.group.is_empty()
            || s.having.is_some()
            || s.items
                .iter()
                .any(|i| matches!(i, Item::Expr { expr, .. } if has_aggregate(expr)))
            || order.iter().any(|o| has_aggregate(&o.expr));
        // GROUP BY terms: a position or an alias names a result column
        let mut group_ast = Vec::new();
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
                    meta.aff = b.aff;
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
        let mut dirs: Vec<(bool, Option<bool>)> = order.iter().map(|o| (o.desc, o.nulls_first)).collect();
        for o in order {
            let by_name = match &o.expr {
                Expr::Column {
                    qualifier: None,
                    name,
                } => items
                    .iter()
                    .position(|(_, c, _)| c.name.eq_ignore_ascii_case(name)),
                _ => None,
            };
            let k = if let Some(k) = literal_int(&o.expr) {
                match usize::try_from(k).ok().filter(|&k| k >= 1 && k <= items.len()) {
                    Some(k) => OrderKey::Out(k - 1),
                    None => return fail(format!("ORDER BY {k} names no result column.")),
                }
            } else if let Some(k) = by_name {
                OrderKey::Out(k)
            } else {
                if s.distinct {
                    return refuse("ORDER BY an expression that is not a result column of SELECT DISTINCT");
                }
                OrderKey::Expr(self.bind(&o.expr, &sc, &mut specs, &mode)?.b)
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
        let wins = wins.into_inner();
        // without ORDER BY, rows come sorted by the first window's partition and order
        if order.is_empty()
            && let Some(w) = wins.first()
        {
            for p in &w.partition {
                keys.push(OrderKey::Expr(p.clone()));
                dirs.push((false, None));
            }
            for (b, desc, nf) in &w.order {
                keys.push(OrderKey::Expr(b.clone()));
                dirs.push((*desc, *nf));
            }
        }
        if probe {
            let cols = items.into_iter().map(|(_, c, _)| c).collect();
            return Ok(Rel {
                cols,
                rows: Vec::new(),
            });
        }
        for w in &wins {
            let vals = self.window(w, &rows)?;
            for (r, x) in rows.iter_mut().zip(vals) {
                r.push(x);
            }
        }
        // rows or groups
        let mut result: Vec<(Vec<Val>, Vec<Val>)> = Vec::new();
        let mut emit = |cx: &Self, row: &[Val], g: Option<(&[Val], &[Val])>| -> Res<()> {
            if let Some(h) = &having
                && cx.truth(&cx.eval(h, row, g)?)? != Some(true)
            {
                return Ok(());
            }
            let mut out = Vec::with_capacity(out_b.len());
            for b in &out_b {
                out.push(cx.eval(b, row, g)?);
            }
            let mut k = Vec::with_capacity(keys.len());
            for key in &keys {
                k.push(match key {
                    OrderKey::Out(i) => out.get(*i).cloned().unwrap_or(Val::Null),
                    OrderKey::Expr(b) => cx.eval(b, row, g)?,
                });
            }
            result.push((out, k));
            Ok(())
        };
        if aggregate {
            let mut index: HashMap<Vec<Key>, usize> = HashMap::new();
            let mut groups: Vec<(Vec<Val>, Vec<Acc>)> = Vec::new();
            for r in &rows {
                self.tick(1)?;
                let mut kv = Vec::with_capacity(group.len());
                for g in &group {
                    kv.push(self.eval(&g.b, r, None)?);
                }
                let k = kv
                    .iter()
                    .map(|x| v(val::key(x, self.d)))
                    .collect::<Res<Vec<_>>>()?;
                let gi = match index.get(&k) {
                    Some(&gi) => gi,
                    None => {
                        groups.push((kv, specs.iter().map(|s| Acc::new(s.f)).collect()));
                        self.check_rows(groups.len())?;
                        index.insert(k, groups.len() - 1);
                        groups.len() - 1
                    }
                };
                let Some((_, accs)) = groups.get_mut(gi) else {
                    continue;
                };
                for (acc, spec) in accs.iter_mut().zip(&specs) {
                    let x = match &spec.arg {
                        Some(a) => Some(self.eval(a, r, None)?),
                        None => None,
                    };
                    v(acc.step(x, self.d))?;
                }
            }
            if groups.is_empty() && group.is_empty() {
                groups.push((Vec::new(), specs.iter().map(|s| Acc::new(s.f)).collect()));
            }
            for (kv, accs) in groups {
                let aggs = accs
                    .into_iter()
                    .map(|a| v(a.finish(self.d)))
                    .collect::<Res<Vec<_>>>()?;
                emit(self, &[], Some((&kv, &aggs)))?;
            }
        } else {
            for r in &rows {
                self.tick(1)?;
                emit(self, r, None)?;
            }
        }
        if s.distinct {
            let mut seen = std::collections::HashSet::new();
            let mut kept = Vec::with_capacity(result.len());
            for (r, k) in result {
                let key = r
                    .iter()
                    .map(|x| v(val::key(x, self.d)))
                    .collect::<Res<Vec<_>>>()?;
                if seen.insert(key) {
                    kept.push((r, k));
                }
            }
            result = kept;
        }
        if !dirs.is_empty() {
            self.sort(&mut result, &dirs)?;
        }
        let mut cols: Vec<ColMeta> = items.into_iter().map(|(_, c, _)| c).collect();
        let rows: Vec<Vec<Val>> = result.into_iter().map(|(r, _)| r).collect();
        for (i, c) in cols.iter_mut().enumerate() {
            if !c.typed {
                c.ty = infer_type(&rows, i, self.d);
            }
        }
        Ok(Rel { cols, rows })
    }

    /// A window function's value for each row (rows after WHERE, in their order): rows split by
    /// the partition, each partition sorted by the window's order (ties in row order), then
    /// each row's value from its position, its peers and its frame.
    fn window(&self, w: &WinSpec, rows: &[Vec<Val>]) -> Res<Vec<Val>> {
        let d = self.d;
        self.tick(rows.len() as u64)?;
        let mut index: HashMap<Vec<Key>, usize> = HashMap::new();
        let mut parts: Vec<Vec<usize>> = Vec::new();
        for (i, r) in rows.iter().enumerate() {
            let mut k = Vec::with_capacity(w.partition.len());
            for p in &w.partition {
                k.push(v(val::key(&self.eval(p, r, None)?, d))?);
            }
            let pi = match index.get(&k) {
                Some(&pi) => pi,
                None => {
                    parts.push(Vec::new());
                    index.insert(k, parts.len() - 1);
                    parts.len() - 1
                }
            };
            if let Some(p) = parts.get_mut(pi) {
                p.push(i);
            }
        }
        let dirs: Vec<(bool, Option<bool>)> = w.order.iter().map(|(_, d, n)| (*d, *n)).collect();
        let mut out = vec![Val::Null; rows.len()];
        for part in parts {
            let mut sorted: Vec<(usize, Vec<Val>)> = Vec::with_capacity(part.len());
            for i in part {
                let r = rows.get(i).map_or(&[][..], Vec::as_slice);
                let mut k = Vec::with_capacity(w.order.len());
                for (b, ..) in &w.order {
                    k.push(self.eval(b, r, None)?);
                }
                sorted.push((i, k));
            }
            self.sort(&mut sorted, &dirs)?;
            // peer groups (rows whose ORDER BY values are equal): each row's group, first and
            // last position
            let m = sorted.len();
            let mut group = Vec::with_capacity(m);
            let mut g = 0usize;
            for (p, pair) in sorted.windows(2).enumerate() {
                if p == 0 {
                    group.push(0);
                }
                if let [(_, a), (_, b)] = pair
                    && !self.peers(a, b)?
                {
                    g += 1;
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
            let row = |p: usize| -> &[Val] {
                sorted
                    .get(p)
                    .and_then(|(i, _)| rows.get(*i))
                    .map_or(&[][..], Vec::as_slice)
            };
            let arg = |k: usize, p: usize| -> Res<Val> {
                match w.args.get(k) {
                    Some(b) => self.eval(b, row(p), None),
                    None => Ok(Val::Null),
                }
            };
            // the frame of the row at p: its first and last positions (None when empty)
            let frame = |p: usize| -> Option<(usize, usize)> {
                let (rows_frame, a, b) = w.frame;
                let at = |x: FrameBound, start: bool| -> Option<usize> {
                    match x {
                        FrameBound::UnboundedPreceding => Some(0),
                        FrameBound::UnboundedFollowing => m.checked_sub(1),
                        FrameBound::CurrentRow if !rows_frame => {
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
            let grows = w.frame.1 == FrameBound::UnboundedPreceding;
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
                    WinFn::FirstValue => match frame(p) {
                        Some((s, _)) => arg(0, s)?,
                        None => Val::Null,
                    },
                    WinFn::LastValue => match frame(p) {
                        Some((_, e)) => arg(0, e)?,
                        None => Val::Null,
                    },
                    WinFn::Agg(f) => {
                        let fr = frame(p);
                        let step = |acc: &mut Acc, q: usize| -> Res<()> {
                            self.tick(1)?;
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
                            v(acc.step(x, d))
                        };
                        let acc = if grows {
                            // frames from the partition's start only grow: add what each gains
                            let (acc, upto) = running.get_or_insert_with(|| (Acc::new(f), 0));
                            if let Some((_, e)) = fr {
                                for q in *upto..=e {
                                    step(acc, q)?;
                                }
                                *upto = (*upto).max(e + 1);
                            }
                            acc.clone()
                        } else {
                            let mut acc = Acc::new(f);
                            if let Some((s, e)) = fr {
                                for q in s..=e {
                                    step(&mut acc, q)?;
                                }
                            }
                            acc
                        };
                        v(acc.finish(d))?
                    }
                };
                if let Some(slot) = sorted.get(p).and_then(|(i, _)| out.get_mut(*i)) {
                    *slot = x;
                }
            }
        }
        Ok(out)
    }

    /// Whether two rows are peers in a window: their ORDER BY values equal (NULLs equal).
    fn peers(&self, a: &[Val], b: &[Val]) -> Res<bool> {
        for (x, y) in a.iter().zip(b) {
            let same = match (x.is_null(), y.is_null()) {
                (true, true) => true,
                (false, false) => v(val::compare(x, y, self.d))?.is_eq(),
                _ => false,
            };
            if !same {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Sorts rows by their keys: each key ascending or descending, NULLs first or last as
    /// written, else as the dialect places them (SQLite: NULLs are the smallest values; DuckDB:
    /// NULLs last).
    fn sort<T>(&self, rows: &mut [(T, Vec<Val>)], dirs: &[(bool, Option<bool>)]) -> Res<()> {
        self.tick(rows.len() as u64)?;
        let d = self.d;
        let mut error: Option<String> = None;
        rows.sort_by(|(_, a), (_, b)| {
            for (i, (desc, nulls_first)) in dirs.iter().enumerate() {
                let (x, y) = (a.get(i).unwrap_or(&Val::Null), b.get(i).unwrap_or(&Val::Null));
                let nf = nulls_first.unwrap_or(match d {
                    Dialect::Sqlite => !desc,
                    Dialect::Duckdb => false,
                });
                let o = match (x.is_null(), y.is_null()) {
                    (true, true) => std::cmp::Ordering::Equal,
                    (true, false) => {
                        if nf {
                            std::cmp::Ordering::Less
                        } else {
                            std::cmp::Ordering::Greater
                        }
                    }
                    (false, true) => {
                        if nf {
                            std::cmp::Ordering::Greater
                        } else {
                            std::cmp::Ordering::Less
                        }
                    }
                    (false, false) => match val::compare(x, y, d) {
                        Ok(o) if *desc => o.reverse(),
                        Ok(o) => o,
                        Err(e) => {
                            error.get_or_insert(e);
                            std::cmp::Ordering::Equal
                        }
                    },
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
        Bound {
            b,
            fam,
            aff,
            int: None,
        }
    }

    /// SQLite's affinities for a comparison of `a` and `b`; DuckDB's check that the two can be
    /// compared, with a string literal read as the other side's type.
    fn coerce(&self, a: &mut Bound, b: &mut Bound, what: &str) -> Res<Coerce> {
        match self.d {
            Dialect::Sqlite => {
                let num = |c: char| matches!(c, 'i' | 'r' | 'n');
                let (l, r) = (a.aff, b.aff);
                Ok(if num(l) && matches!(r, 't' | 'b' | ' ') {
                    Coerce(' ', 'n')
                } else if num(r) && matches!(l, 't' | 'b' | ' ') {
                    Coerce('n', ' ')
                } else if l == 't' && r == ' ' {
                    Coerce(' ', 't')
                } else if r == 't' && l == ' ' {
                    Coerce('t', ' ')
                } else {
                    NO_COERCE
                })
            }
            Dialect::Duckdb => {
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
        if let Mode::Group { group_ast, group } = mode {
            if let Some(k) = group_ast.iter().position(|g| g == e) {
                let g = group.get(k);
                return Ok(Bound {
                    b: B::Key(k),
                    fam: g.map_or(Fam::Any, |g| g.fam),
                    aff: g.map_or(' ', |g| g.aff),
                    int: g.and_then(|g| g.int),
                });
            }
            if let Expr::Column { qualifier, name } = e
                && let Some((p, c)) = sc.find(qualifier.as_deref(), name)?
            {
                if let Some(k) = group.iter().position(|g| matches!(g.b, B::Col(q) if q == p)) {
                    return Ok(Bound {
                        b: B::Key(k),
                        fam: c.fam,
                        aff: c.aff,
                        int: c.int,
                    });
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
            Expr::Column { qualifier, name } => match self.resolve(sc, qualifier.as_deref(), name)? {
                Resolved::Local(p, c) => Bound {
                    b: B::Col(p),
                    fam: c.fam,
                    aff: c.aff,
                    int: c.int,
                },
                // a column of an enclosing query: its value in the row the subquery runs for
                Resolved::Outer(x, c) => Bound {
                    b: B::Lit(x),
                    fam: c.fam,
                    aff: c.aff,
                    int: c.int,
                },
            },
            Expr::Neg(x) => {
                let x = self.bind(x, sc, specs, mode)?;
                if (d == Dialect::Duckdb && !(x.fam.numeric() || x.fam == Fam::Null)) || x.fam == Fam::Float {
                    return refuse(format!("negating {} values in DuckDB", x.fam.name()));
                }
                self.bound(B::Neg(bx(x.b)), x.fam, ' ')
            }
            Expr::Pos(x) => {
                let x = self.bind(x, sc, specs, mode)?;
                self.bound(x.b, x.fam, ' ')
            }
            Expr::Not(x) => {
                let x = self.bind(x, sc, specs, mode)?;
                self.condition_fam(x.fam, "NOT")?;
                self.bound(B::Not(bx(x.b)), Fam::Bool, ' ')
            }
            Expr::Binary(op @ (BinOp::Add | BinOp::Sub), a, b)
                if d == Dialect::Duckdb
                    && (matches!(**a, Expr::Interval { .. }) || matches!(**b, Expr::Interval { .. })) =>
            {
                self.bind_shift(*op, a, b, sc, specs, mode)?
            }
            Expr::Interval { .. } => {
                return refuse("an INTERVAL value outside `+` or `-` with a DATE or a TIMESTAMP");
            }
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
                        // DuckDB's DATE minus DATE: the days between them, as BIGINT
                        if d == Dialect::Duckdb && o == Op::Sub && a.fam == Fam::Date && b.fam == Fam::Date {
                            return Ok(self.bound(B::DateDiff(bx(a.b), bx(b.b)), Fam::Int, ' '));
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
                let mut items = Vec::with_capacity(list.len());
                for i in list {
                    let mut b = self.bind(i, sc, specs, mode)?;
                    let c = self.coerce(&mut x, &mut b, "IN")?;
                    items.push((b.b, c));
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
                not,
            } => {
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
                self.bound(B::Like(bx(x.b), bx(p.b), fold, *not), Fam::Bool, ' ')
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
                let mut fams = Vec::new();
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
                    arms.push((w.b, t.b, c));
                }
                let otherwise = match otherwise {
                    Some(o) => {
                        let o = self.bind(o, sc, specs, mode)?;
                        fams.push(o.fam);
                        Some(bx(o.b))
                    }
                    None => None,
                };
                let fam = self.common(&fams, "CASE")?;
                self.bound(B::Case(op.map(|o| bx(o.b)), arms, otherwise, fam), fam, ' ')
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
                        None => return refuse(format!("CAST to {} in DuckDB", ty.name)),
                    },
                };
                Bound {
                    b: B::Cast(bx(x.b), ty.name.clone(), ty.args.clone()),
                    fam,
                    aff,
                    int: None,
                }
            }
            Expr::Func {
                name,
                args,
                star,
                over: Some(w),
            } => self.bind_window(name, args, *star, w, sc, mode)?,
            Expr::Func {
                name,
                args,
                star,
                over: None,
            } => self.bind_func(name, args, *star, sc, specs, mode)?,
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
                    b: B::Lit(Val::Null),
                    fam: c.fam,
                    aff: c.aff,
                    int: c.int,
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
        };
        Ok(self.bound(B::Sub(Rc::new(plan)), fam, aff))
    }

    /// A window function: its arguments, partition and order bound row by row, its values
    /// given a place after the row's columns.
    fn bind_window(
        &self,
        name: &str,
        args: &[Expr],
        star: bool,
        w: &Window,
        sc: &Scope<'_>,
        mode: &Mode<'_>,
    ) -> Res<Bound> {
        let upper = name.to_ascii_uppercase();
        let (wins, width) = match mode {
            Mode::Items { wins, width } => (*wins, *width),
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
                (Some(AggFn::Count), true, 0) => (WinFn::Agg(AggFn::CountStar), Fam::Int),
                (Some(f), false, 1) => {
                    let fam = match f {
                        AggFn::Count | AggFn::CountStar => Fam::Int,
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
            partition.push(self.bind(p, sc, &mut Vec::new(), &row)?.b);
        }
        let mut order = Vec::with_capacity(w.order.len());
        for o in &w.order {
            order.push((
                self.bind(&o.expr, sc, &mut Vec::new(), &row)?.b,
                o.desc,
                o.nulls_first,
            ));
        }
        let frame = match &w.frame {
            Some(f) => (f.rows, f.start, f.end),
            None => (false, FrameBound::UnboundedPreceding, FrameBound::CurrentRow),
        };
        let spec = WinSpec {
            f,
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

    fn bind_func(
        &self,
        name: &str,
        args: &[Expr],
        star: bool,
        sc: &Scope<'_>,
        specs: &mut Vec<AggSpec>,
        mode: &Mode<'_>,
    ) -> Res<Bound> {
        let d = self.d;
        let upper = name.to_ascii_uppercase();
        let scalar_minmax = matches!(name, "min" | "max") && args.len() > 1;
        if let Some(f) = is_aggregate(name).filter(|_| !scalar_minmax) {
            let Mode::Group { .. } = mode else {
                let Mode::Row(clause) = mode else {
                    return refuse(format!("{upper}() here"));
                };
                return refuse(format!("the aggregate {upper}() in {clause}"));
            };
            let (f, arg) = match (f, star, args) {
                (AggFn::Count, true, []) => (AggFn::CountStar, None),
                (_, false, [a]) => {
                    let a = self.bind(a, sc, &mut Vec::new(), &Mode::Row("an aggregate's argument"))?;
                    (f, Some(a))
                }
                _ => return refuse(format!("{upper}() with these arguments")),
            };
            let fam = match (f, arg.as_ref().map(|a| a.fam)) {
                (AggFn::CountStar | AggFn::Count, _) => Fam::Int,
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
                (_, Some(Fam::StrLit)) => Fam::Text,
                (_, Some(a)) => a,
            };
            specs.push(AggSpec {
                f,
                arg: arg.map(|a| a.b),
            });
            let (b, fam) = (B::Agg(specs.len() - 1), fam);
            return Ok(self.bound(b, fam, ' '));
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
                (Func::NullIf, fams.first().copied().unwrap_or(Fam::Null))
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
                            Fam::Text | Fam::StrLit | Fam::Null | Fam::Int | Fam::Dec | Fam::Bool | Fam::Date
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
            "min" | "max" if scalar_minmax && d == Dialect::Sqlite => {
                (Func::Extreme(name == "max", None), Fam::Any)
            }
            "greatest" | "least" if d == Dialect::Duckdb => {
                arity(!args.is_empty())?;
                // DuckDB types the result from its columns' declared types, on every row
                let declared = bound.iter().filter_map(|b| b.int).reduce(IntTy::combine);
                (
                    Func::Extreme(name == "greatest", declared),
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
                match fams.get(date_at) {
                    Some(Fam::Date | Fam::Ts | Fam::Null) | None => {}
                    Some(other) => return refuse(format!("{upper}() of {} values in DuckDB", other.name())),
                }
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
        let b = B::Func(f, bound.into_iter().map(|b| b.b).collect(), fam);
        Ok(self.bound(b, fam, ' '))
    }

    /// DuckDB's type of `op` on two families.
    /// DuckDB's `x + INTERVAL …`, `INTERVAL … + x` or `x - INTERVAL …` for a DATE or TIMESTAMP
    /// `x`: a TIMESTAMP. The amount is a whole number: a column, a literal or a string of one.
    fn bind_shift(
        &self,
        op: BinOp,
        a: &Expr,
        b: &Expr,
        sc: &Scope<'_>,
        specs: &mut Vec<AggSpec>,
        mode: &Mode<'_>,
    ) -> Res<Bound> {
        let (base, amount, unit) = match (a, b) {
            (Expr::Interval { .. }, Expr::Interval { .. }) => {
                return refuse("arithmetic on two INTERVAL values");
            }
            (Expr::Interval { amount, unit }, base) if op == BinOp::Add => (base, amount, unit),
            (Expr::Interval { .. }, _) => return refuse("subtracting a value from an INTERVAL"),
            (base, Expr::Interval { amount, unit }) => (base, amount, unit),
            _ => return refuse("an INTERVAL value outside `+` or `-` with a DATE or a TIMESTAMP"),
        };
        let x = self.bind(base, sc, specs, mode)?;
        if !matches!(x.fam, Fam::Date | Fam::Ts | Fam::Null) {
            return refuse(format!(
                "INTERVAL arithmetic on {} values in DuckDB",
                x.fam.name()
            ));
        }
        let (n, per) = match (unit, &**amount) {
            (None, Expr::Str(text)) => match funcs::interval_text(text) {
                Some(per) => (B::Lit(int64(1)), per),
                None => return refuse(format!("the INTERVAL '{text}'")),
            },
            (None, _) => return refuse("an INTERVAL without its unit"),
            (Some(u), Expr::Str(text)) => match text.trim().parse::<i64>() {
                Ok(n) => (B::Lit(int64(n)), u.span()),
                Err(_) => return refuse(format!("an INTERVAL amount '{text}' that is not a whole number")),
            },
            (Some(u), e) => {
                let n = self.bind(e, sc, specs, mode)?;
                if !matches!(n.fam, Fam::Int | Fam::Null) {
                    return refuse(format!("an INTERVAL amount of {} values", n.fam.name()));
                }
                (n.b, u.span())
            }
        };
        Ok(self.bound(
            B::Shift(Box::new(x.b), Box::new(n), per, op == BinOp::Sub),
            Fam::Ts,
            ' ',
        ))
    }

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
            B::Like(x, p, fold, not) => {
                let (x, p) = (self.eval(x, row, g)?, self.eval(p, row, g)?);
                let text = |x: &Val| match d {
                    Dialect::Sqlite => val::sqlite_text(x),
                    Dialect::Duckdb => val::duck_text(x),
                };
                match (v(text(&x))?, v(text(&p))?) {
                    (Some(x), Some(p)) => {
                        let m = v(val::like(&x, &p, *fold))?;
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
            B::Cast(x, name, args) => v(val::cast(&self.eval(x, row, g)?, name, args, d))?,
            B::Func(f, args, fam) => self.func(*f, args, *fam, row, g)?,
            B::Sub(p) => self.sub(p, row, g)?,
            B::Shift(x, n, per, sub) => match (self.eval(x, row, g)?, self.eval(n, row, g)?) {
                (Val::Null, _) | (_, Val::Null) => Val::Null,
                (x, Val::Int(n, ..)) => v(funcs::duck_shift(&x, n, *per, *sub))?,
                _ => return refuse("an INTERVAL amount that is not a whole number"),
            },
            B::DateDiff(a, b) => match (self.eval(a, row, g)?, self.eval(b, row, g)?) {
                (Val::Date(a), Val::Date(b)) => Val::Int(i128::from(a) - i128::from(b), IntTy::I64, false),
                (Val::Null, _) | (_, Val::Null) => Val::Null,
                _ => return refuse("subtracting an infinite DATE"),
            },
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
        let first = |r: &Vec<Val>| r.first().cloned().unwrap_or(Val::Null);
        Ok(match &p.kind {
            SubKind::Exists => self.boolean(Some(!rel.rows.is_empty())),
            SubKind::Scalar => match rel.rows.as_slice() {
                [] => Val::Null,
                [r] => first(r),
                [r, ..] if d == Dialect::Sqlite => first(r),
                _ => return fail("More than one row returned by a subquery used as an expression.".into()),
            },
            SubKind::In(x, co, not) => {
                if rel.rows.is_empty() {
                    return Ok(self.boolean(Some(*not)));
                }
                let x = self.eval(x, row, g)?;
                self.tick(rel.rows.len() as u64)?;
                let mut unknown = x.is_null();
                let mut hit = false;
                if !unknown {
                    for r in &rel.rows {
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

    /// The order of two values for a comparison, after SQLite's affinities; `None` when either
    /// is NULL.
    fn cmp(&self, a: Val, b: Val, co: Coerce) -> Res<Option<std::cmp::Ordering>> {
        if a.is_null() || b.is_null() {
            return Ok(None);
        }
        let apply = |x: Val, c: char| -> Res<Val> {
            match c {
                'n' => Ok(val::sqlite_numeric_affinity(x)),
                't' => v(val::sqlite_text_affinity(x)),
                _ => Ok(x),
            }
        };
        let (a, b) = (apply(a, co.0)?, apply(b, co.1)?);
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
            Func::NullIf => {
                let (a, b) = (arg(0)?, arg(1)?);
                match self.cmp(a.clone(), b, NO_COERCE)? {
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
            Func::Extreme(max, declared) => {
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
                            let o = v(val::compare(&x, &b, d))?;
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
            Func::DuckPart(part) => v(funcs::duck_part(&arg(0)?, part))?,
            Func::DateTrunc => v(funcs::duck_date_trunc(&arg(0)?, &arg(1)?))?,
            Func::DuckStrftime => v(funcs::duck_strftime(&arg(0)?, &arg(1)?))?,
        })
    }
}

fn qualifier(t: &TableRef) -> String {
    t.alias.clone().unwrap_or_else(|| t.name.clone())
}

fn scope_of<'a>(rels: &'a [(String, Rc<Rel>)], view: Option<&'a str>, depth: usize) -> Scope<'a> {
    let mut off = 0;
    let mut out = Vec::with_capacity(rels.len());
    for (q, r) in rels {
        out.push((q.clone(), r.cols.as_slice(), off));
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

/// A DuckDB number cast to the common family of its CASE, COALESCE or UNION ALL.
/// DuckDB gives a DECIMAL column one scale, the largest of its parts' (a CASE, COALESCE or
/// UNION ALL of an integer and a DECIMAL(9,2) is a DECIMAL(12,2)): every value takes it.
fn align_decimals(rel: &mut Rel) {
    for (i, c) in rel.cols.iter().enumerate() {
        if c.fam != Fam::Dec {
            continue;
        }
        let scale = rel
            .rows
            .iter()
            .filter_map(|r| match r.get(i) {
                Some(Val::Dec(_, s)) => Some(*s),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        for r in &mut rel.rows {
            let Some(x) = r.get_mut(i) else { continue };
            let (v, s) = match x {
                Val::Dec(v, s) => (*v, *s),
                Val::Int(v, ..) => (*v, 0),
                _ => continue,
            };
            if let Some(v) = val::pow10(u32::from(scale.saturating_sub(s))).and_then(|k| v.checked_mul(k)) {
                *x = Val::Dec(v, scale);
            }
        }
    }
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
    Min(Option<Val>),
    Max(Option<Val>),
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
    fn new(f: AggFn) -> Acc {
        match f {
            AggFn::CountStar | AggFn::Count => Acc::Count(0),
            AggFn::Sum | AggFn::Avg => Acc::SumSqlite {
                avg: f == AggFn::Avg,
                n: 0,
                i: 0,
                approx: false,
                overflow: false,
                r: 0.0,
                e: 0.0,
            },
            AggFn::Min => Acc::Min(None),
            AggFn::Max => Acc::Max(None),
        }
    }

    fn step(&mut self, x: Option<Val>, d: Dialect) -> VRes<()> {
        let want = if matches!(self, Acc::Min(_)) {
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
                        *scale = s;
                        *i = i.checked_add(v).ok_or("Overflow in SUM of DECIMAL values.")?;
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
            Acc::Min(best) | Acc::Max(best) => {
                let Some(x) = x.filter(|x| !x.is_null()) else {
                    return Ok(());
                };
                let replace = match best {
                    None => true,
                    Some(b) => val::compare(&x, b, d)? == want,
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
                n,
                i,
                approx,
                overflow,
                r,
                e,
            } => {
                if n == 0 {
                    return Ok(Val::Null);
                }
                let total = if !e.is_finite() { r } else { r + e };
                if avg {
                    let s = if approx { total } else { i as f64 };
                    Val::Real(s / n as f64)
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
            Acc::Min(b) | Acc::Max(b) => {
                let _ = d;
                b.unwrap_or(Val::Null)
            }
        })
    }
}
