//! The syntax tree of the local SQL subset (docs/formats/local-sql.md): a query is its `WITH`
//! queries, then `SELECT`s joined by `UNION ALL`, then `ORDER BY`, `LIMIT` and `OFFSET`.
//!
//! Role: parse sql

/// A query: its `WITH` queries, then one or more `SELECT`s joined by `UNION ALL`, ordered and
/// limited as a whole.
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    pub ctes: Vec<Cte>,
    pub parts: Vec<Select>,
    pub order: Vec<OrderItem>,
    pub limit: Option<Expr>,
    pub offset: Option<Expr>,
}

/// `name [(columns)] AS (query)` of a `WITH`.
#[derive(Debug, Clone, PartialEq)]
pub struct Cte {
    pub name: String,
    pub columns: Vec<String>,
    pub query: std::rc::Rc<Query>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Select {
    pub distinct: bool,
    pub items: Vec<Item>,
    pub from: Option<From>,
    pub filter: Option<Expr>,
    pub group: Vec<Expr>,
    pub having: Option<Expr>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// `*`, or `t.*` with the qualifier.
    Star(Option<String>),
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
    pub schema: Option<String>,
    pub name: String,
    pub alias: Option<String>,
    pub query: Option<std::rc::Rc<Query>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Join {
    /// `LEFT [OUTER] JOIN`; else `[INNER] JOIN`.
    pub left: bool,
    pub table: TableRef,
    pub on: Expr,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrderItem {
    pub expr: Expr,
    pub desc: bool,
    /// `NULLS FIRST` (true) or `NULLS LAST` (false); `None` for the dialect's default.
    pub nulls_first: Option<bool>,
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
    },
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
}

/// `OVER (…)` of a window function.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub partition: Vec<Expr>,
    pub order: Vec<OrderItem>,
    /// The frame as written; `None` for the default.
    pub frame: Option<Frame>,
}

/// A window frame: `ROWS` (`rows`) or `RANGE` between two bounds.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub rows: bool,
    pub start: FrameBound,
    pub end: FrameBound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameBound {
    UnboundedPreceding,
    Preceding(u64),
    CurrentRow,
    Following(u64),
    UnboundedFollowing,
}
