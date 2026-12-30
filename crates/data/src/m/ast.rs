//! Syntax tree of the supported M subset.

use std::rc::Rc;

use super::value::{MType, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnOp {
    Plus,
    Neg,
    Not,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Concat,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Coalesce,
}

#[derive(Debug, Clone)]
pub(crate) struct Param {
    pub name: Rc<str>,
    pub optional: bool,
    /// The declared type (`x as nullable number`), checked when the function is called;
    /// `None` when the parameter has no type or is `as any`.
    pub ty: Option<super::value::MType>,
}

#[derive(Debug, Clone)]
pub(crate) enum ListItem {
    One(Expr),
    Range(Expr, Expr),
}

#[derive(Debug, Clone)]
pub(crate) enum Handler {
    None,
    Otherwise(Box<Expr>),
    Catch(Rc<Vec<Param>>, Rc<Expr>),
}

/// A type written after `type` (or a field type inside one).
#[derive(Debug, Clone)]
pub(crate) enum TypeExpr {
    Prim(MType),
    Nullable(Box<TypeExpr>),
    List(Box<TypeExpr>),
    /// Record type: fields (name, type, optional) and whether it is open (`...`).
    Record(Vec<(Rc<str>, TypeExpr, bool)>, bool),
    /// `table [..]` or `table <row type expression>`.
    Table(Box<TypeExpr>),
    /// A function type whose parameters' or return type is not a primitive one's name (`x as (type text
    /// meta [..])`): its parameters, as the fields of a record type, and its return type.
    Function(Box<TypeExpr>, Box<TypeExpr>),
    /// A primary expression that must evaluate to a type value (`Int64.Type`, `_t`).
    Expr(Box<Expr>),
}

pub(crate) type Bindings = Rc<Vec<(Rc<str>, Rc<Expr>)>>;

#[derive(Debug, Clone)]
pub(crate) enum Expr {
    Const(Value),
    /// A plain (exclusive) identifier reference: inside the initializer of a let variable or
    /// record field, it does not see that binding itself.
    Ident(Rc<str>),
    /// `@name`, an inclusive identifier reference: it also sees the let variable or record field
    /// being initialized (recursion through `@f`).
    Inclusive(Rc<str>),
    /// The initializer of a let variable or record field that names its own binding by a plain
    /// reference: evaluated with that binding hidden from plain references, which reach the
    /// enclosing scope instead (`Interp::initializer`).
    HidesOwnName(Box<Expr>),
    Let(Bindings, Box<Expr>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    Func(Rc<Vec<Param>>, Rc<Expr>),
    Call(Box<Expr>, Vec<Expr>),
    /// `x[name]`, `x[name]?`.
    Field(Box<Expr>, Rc<str>, bool),
    /// `x[[a], [b]]`, optional.
    Project(Box<Expr>, Vec<Rc<str>>, bool),
    /// `x{i}`, `x{i}?`.
    Item(Box<Expr>, Box<Expr>, bool),
    List(Vec<ListItem>),
    Record(Bindings),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Is(Box<Expr>, Box<TypeExpr>),
    As(Box<Expr>, Box<TypeExpr>),
    Meta(Box<Expr>, Box<Expr>),
    Type(Box<TypeExpr>),
    Error(Box<Expr>),
    Try(Box<Expr>, Handler),
    NotImplemented,
    /// A step of a query's outermost `let` that depends on another step depending back on it:
    /// reading it fails the evaluation with the cyclic-reference error, which `try` does not
    /// catch (set by `m::mark_step_cycles`, evaluation only; Power BI Desktop 2.160.1233.0).
    StepCycle,
}
