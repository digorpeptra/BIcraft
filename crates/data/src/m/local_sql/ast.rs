//! The syntax tree of the local SQL subset (docs/formats/local-sql.md): a query is its `WITH`
//! queries, then `SELECT`s joined by `UNION`, `INTERSECT` or `EXCEPT`, then `ORDER BY`, `LIMIT` and `OFFSET`.
//!
//! Role: parse sql

use super::collate::Coll;

/// A query: its `WITH` queries, then one or more `SELECT`s joined by set operators, ordered and
/// limited as a whole.
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    pub ctes: Vec<Cte>,
    pub parts: Vec<Select>,
    /// The operator between each part and the next, and whether it keeps duplicates (`ALL`).
    pub ops: Vec<(SetOp, bool)>,
    /// Which of them is DuckDB's `UNION BY NAME`.
    pub by_name: Vec<bool>,
    pub order: Vec<OrderItem>,
    pub limit: Option<Expr>,
    pub offset: Option<Expr>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetOp {
    Union,
    Intersect,
    Except,
}

impl SetOp {
    pub fn word(self) -> &'static str {
        match self {
            SetOp::Union => "UNION",
            SetOp::Intersect => "INTERSECT",
            SetOp::Except => "EXCEPT",
        }
    }
}

/// `name [(columns)] AS (query)` of a `WITH`.
#[derive(Debug, Clone, PartialEq)]
pub struct Cte {
    pub name: String,
    pub columns: Vec<String>,
    /// `MATERIALIZED` (true) or `NOT MATERIALIZED` (false), which change no row.
    pub materialized: Option<bool>,
    /// It may name itself: after `RECURSIVE`, which SQLite does not ask for.
    pub recursive: bool,
    pub query: std::rc::Rc<Query>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Select {
    pub distinct: bool,
    pub items: Vec<Item>,
    pub from: Option<From>,
    pub filter: Option<Expr>,
    pub group: Vec<Expr>,
    /// DuckDB's `GROUP BY ALL`.
    pub group_all: bool,
    pub having: Option<Expr>,
    /// DuckDB's `QUALIFY`: a condition on the window functions' values.
    pub qualify: Option<Expr>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// `*`, or `t.*` with the qualifier.
    Star {
        table: Option<String>,
        /// The columns DuckDB's `EXCLUDE` leaves out.
        exclude: Vec<String>,
        /// The expressions its `REPLACE` gives in the place of the columns of these names.
        replace: Vec<(Expr, String)>,
        /// The columns its `RENAME` names, and their new names.
        rename: Vec<(String, String)>,
    },
    /// An expression, its alias, and its text as written (SQLite names a column by it).
    Expr {
        expr: Expr,
        alias: Option<String>,
        text: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct From {
    pub first: TableRef,
    pub joins: Vec<Join>,
}

/// A table, a view or a `WITH` name (`query` is `None`), or a subquery in `FROM` (`name` is
/// then empty).
#[derive(Debug, Clone, PartialEq)]
pub struct TableRef {
    /// The database named before the schema (DuckDB's `database.schema.table`).
    pub catalog: Option<String>,
    pub schema: Option<String>,
    pub name: String,
    pub alias: Option<String>,
    pub query: Option<std::rc::Rc<Query>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Join {
    /// `LEFT` or `FULL [OUTER] JOIN`: the rows on the left without another are kept.
    pub left: bool,
    /// `RIGHT` or `FULL [OUTER] JOIN`: those on the right.
    pub right: bool,
    /// `NATURAL`: by the columns both sides have.
    pub natural: bool,
    /// Every row with every other: by `CROSS JOIN`, or by a comma.
    pub cross: Option<Cross>,
    pub table: TableRef,
    pub on: Expr,
    /// The columns of `USING (…)`; `on` is then `TRUE`.
    pub using: Vec<String>,
}

/// How a join of every row with every other is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cross {
    Join,
    Comma,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrderItem {
    pub expr: Expr,
    pub desc: bool,
    /// `ASC` is written (DuckDB prints it in a result column's name only then).
    pub asc: bool,
    /// `NULLS FIRST` (true) or `NULLS LAST` (false); `None` for the dialect's default.
    pub nulls_first: Option<bool>,
    /// DuckDB's `ORDER BY ALL`: every result column, left to right (`expr` is then `NULL`).
    pub all: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    /// DuckDB's `//`.
    IntDiv,
    Mod,
    Concat,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

impl BinOp {
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::IntDiv => "//",
            BinOp::Mod => "%",
            BinOp::Concat => "||",
            BinOp::Eq => "=",
            BinOp::Ne => "<>",
            BinOp::Lt => "<",
            BinOp::Le => "<=",
            BinOp::Gt => ">",
            BinOp::Ge => ">=",
            BinOp::And => "AND",
            BinOp::Or => "OR",
        }
    }

    pub fn is_comparison(self) -> bool {
        matches!(
            self,
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
        )
    }
}

/// A type name in `CAST(x AS type)`: its words, upper-cased, and its numbers (`DECIMAL(9, 2)`).
#[derive(Debug, Clone, PartialEq)]
pub struct TypeName {
    pub name: String,
    pub args: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Null,
    /// `TRUE` or `FALSE`.
    Bool(bool),
    /// A number literal, as written.
    Number(String),
    Str(String),
    Column {
        qualifier: Option<String>,
        name: String,
    },
    Neg(Box<Expr>),
    /// Unary `+`.
    Pos(Box<Expr>),
    Not(Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    IsNull {
        expr: Box<Expr>,
        not: bool,
    },
    InList {
        expr: Box<Expr>,
        list: Vec<Expr>,
        not: bool,
    },
    Between {
        expr: Box<Expr>,
        low: Box<Expr>,
        high: Box<Expr>,
        not: bool,
    },
    Like {
        expr: Box<Expr>,
        pattern: Box<Expr>,
        /// `ILIKE` (DuckDB).
        insensitive: bool,
        /// The text of its `ESCAPE`: one character, or none in DuckDB.
        escape: Option<String>,
        not: bool,
    },
    Case {
        operand: Option<Box<Expr>>,
        whens: Vec<(Expr, Expr)>,
        otherwise: Option<Box<Expr>>,
    },
    Cast(Box<Expr>, TypeName),
    /// A function call; `name` lower-cased; `star` for `COUNT(*)`; `over` for a window function.
    Func {
        name: String,
        args: Vec<Expr>,
        star: bool,
        over: Option<Box<Window>>,
        mods: Option<Box<AggMods>>,
    },
    /// SQLite's `x COLLATE name`.
    Collate(Box<Expr>, Coll),
    /// `(query)` as a value.
    Subquery(std::rc::Rc<Query>),
    /// `x [NOT] IN (query)`.
    InQuery {
        expr: Box<Expr>,
        query: std::rc::Rc<Query>,
        not: bool,
    },
    /// `EXISTS (query)`.
    Exists(std::rc::Rc<Query>),
    /// DuckDB's `INTERVAL amount unit` (the amount a number, a string or `(expression)`), or
    /// `INTERVAL 'text'` without a unit.
    Interval {
        amount: Box<Expr>,
        unit: Option<IntervalUnit>,
    },
}

/// What an aggregate's call says of the values it takes: `f(DISTINCT … ORDER BY …) FILTER
/// (WHERE …)`.
#[derive(Debug, Clone, PartialEq)]
pub struct AggMods {
    pub distinct: bool,
    pub order: Vec<OrderItem>,
    pub filter: Option<Expr>,
}

impl AggMods {
    /// The expressions it holds.
    pub fn exprs(&self) -> impl Iterator<Item = &Expr> {
        self.order.iter().map(|o| &o.expr).chain(&self.filter)
    }
}

/// The unit of a DuckDB `INTERVAL amount unit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntervalUnit {
    Millennium,
    Century,
    Decade,
    Year,
    Quarter,
    Month,
    Week,
    Day,
    Hour,
    Minute,
    Second,
    Millisecond,
    Microsecond,
}

impl IntervalUnit {
    /// The unit a word names, singular or plural, in any case, as DuckDB v1.5.6 accepts it.
    pub fn from_word(w: &str) -> Option<IntervalUnit> {
        use IntervalUnit::*;
        Some(match w.to_ascii_lowercase().as_str() {
            "millennium" | "millennia" => Millennium,
            "century" | "centuries" => Century,
            "decade" | "decades" => Decade,
            "year" | "years" => Year,
            "quarter" | "quarters" => Quarter,
            "month" | "months" => Month,
            "week" | "weeks" => Week,
            "day" | "days" => Day,
            "hour" | "hours" => Hour,
            "minute" | "minutes" => Minute,
            "second" | "seconds" => Second,
            "millisecond" | "milliseconds" => Millisecond,
            "microsecond" | "microseconds" => Microsecond,
            _ => return None,
        })
    }

    /// The months, days and microseconds one unit is.
    pub fn span(self) -> [i64; 3] {
        use IntervalUnit::*;
        match self {
            Millennium => [12_000, 0, 0],
            Century => [1_200, 0, 0],
            Decade => [120, 0, 0],
            Year => [12, 0, 0],
            Quarter => [3, 0, 0],
            Month => [1, 0, 0],
            Week => [0, 7, 0],
            Day => [0, 1, 0],
            Hour => [0, 0, 3_600_000_000],
            Minute => [0, 0, 60_000_000],
            Second => [0, 0, 1_000_000],
            Millisecond => [0, 0, 1_000],
            Microsecond => [0, 0, 1],
        }
    }

    /// The function DuckDB turns `INTERVAL amount unit` into, and the type it casts the amount
    /// to (truncated first, but for seconds and milliseconds).
    pub fn duck_function(self) -> (&'static str, &'static str) {
        use IntervalUnit::*;
        match self {
            Millennium => ("to_millennia", "INTEGER"),
            Century => ("to_centuries", "INTEGER"),
            Decade => ("to_decades", "INTEGER"),
            Year => ("to_years", "INTEGER"),
            Quarter => ("to_quarters", "INTEGER"),
            Month => ("to_months", "INTEGER"),
            Week => ("to_weeks", "INTEGER"),
            Day => ("to_days", "INTEGER"),
            Hour => ("to_hours", "BIGINT"),
            Minute => ("to_minutes", "BIGINT"),
            Second => ("to_seconds", "DOUBLE"),
            Millisecond => ("to_milliseconds", "DOUBLE"),
            Microsecond => ("to_microseconds", "BIGINT"),
        }
    }
}

/// `OVER (…)` of a window function.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub partition: Vec<Expr>,
    pub order: Vec<OrderItem>,
    /// The frame as written; `None` for the default.
    pub frame: Option<Frame>,
}

/// What the bounds of a frame count: rows, or groups of rows that `ORDER BY` holds equal, one at most from the
/// current one in `RANGE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameUnit {
    Rows,
    Range,
    Groups,
}

/// The rows a frame leaves out: none, the current one, those equal to it with it, or without it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameExclude {
    NoOthers,
    CurrentRow,
    Group,
    Ties,
}

/// A window frame: between two bounds, some rows left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    pub unit: FrameUnit,
    pub start: FrameBound,
    pub end: FrameBound,
    pub exclude: FrameExclude,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameBound {
    UnboundedPreceding,
    Preceding(u64),
    CurrentRow,
    Following(u64),
    UnboundedFollowing,
}
