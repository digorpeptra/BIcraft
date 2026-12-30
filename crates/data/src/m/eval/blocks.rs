//! Row functions compiled once and run over blocks of rows on the scan pool (G248;
//! docs/formats/data-sources.md, *Steps by blocks*).
//!
//! Role: evaluate m-expression (fast-path)
//!
//! A function of a row (`each [Amount] * [Qty]`) or of a cell (`each Text.Trim(_)`, `Text.Upper`)
//! made of field reads, literals, scalar names already evaluated, operators, `if`, `let`,
//! `try`, `is`, `as`, `List.Contains` of a known list, the pure library functions of [`PURE`], those of
//! a list written there, the fields of a record written there and the functions of the query made of
//! these becomes a [`Node`] tree, which the workers run over the table's columns ([`Cells`]).
//! Anything else is not compiled, and every row takes the evaluator.
//!
//! The evaluator stays the reference: a row whose compiled form meets anything but a plain result
//! (a value of the wrong type, an error value, a function that raises, a name not evaluated yet)
//! is given up and evaluated by it, in row order, so errors are its own; an error that a `try` of
//! the function catches is not one of them. The operators without a
//! form here and the library functions are the evaluator's, called on an interpreter of the
//! worker's. The steps counted against the budget are those the evaluator counts.

use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use bicraft_scan::pool;

use super::carried::{Carried, Got, Own, Plain};
use super::{BinOp, Env, Expr, Func, Interp, Slot, UnOp, Value, cmp_text, kind_conforms, lib};
use crate::SourceOptions;
use crate::m::ast::{Bindings, Handler, ListItem, TypeExpr};
use crate::m::cols::{Builder, Cell, Cells, Col, Cols, Joined, NONE, View, ready, tag};
use crate::m::convert::CultureInfo;
use crate::m::value::{Flow, Kind, Record, Res, Table};

/// Rows of a block: what a worker takes at a time, and between two looks at the deadline (tiny in
/// tests, so that small tables have many).
#[cfg(not(test))]
pub(crate) const BLOCK: usize = 1 << 14;
#[cfg(test)]
pub(crate) const BLOCK: usize = 7;
/// Rows run before a name not evaluated yet is looked at again.
const FIRST: usize = 4 * BLOCK;
/// Rows of a block of a function carried to the workers ([`Carried`]), each of which takes the
/// evaluator's time.
pub(crate) const CARRIED_BLOCK: usize = if cfg!(test) { BLOCK } else { 1 << 10 };
/// Fewest rows a function is carried for.
pub(crate) const CARRIED_MIN: usize = if cfg!(test) { 1 } else { 1 << 10 };

/// The library functions run by the workers: a scalar of scalars, that reads nothing but its
/// arguments, the culture and the limits.
const PURE: &[&str] = &[
    "Currency.From",
    "Date.AddDays",
    "Date.AddMonths",
    "Date.AddQuarters",
    "Date.AddWeeks",
    "Date.AddYears",
    "Date.Day",
    "Date.DayOfWeek",
    "Date.DayOfWeekName",
    "Date.DayOfYear",
    "Date.DaysInMonth",
    "Date.EndOfDay",
    "Date.EndOfMonth",
    "Date.EndOfQuarter",
    "Date.EndOfWeek",
    "Date.EndOfYear",
    "Date.From",
    "Date.FromText",
    "Date.IsLeapYear",
    "Date.Month",
    "Date.MonthName",
    "Date.QuarterOfYear",
    "Date.StartOfDay",
    "Date.StartOfMonth",
    "Date.StartOfQuarter",
    "Date.StartOfWeek",
    "Date.StartOfYear",
    "Date.ToText",
    "Date.WeekOfMonth",
    "Date.WeekOfYear",
    "Date.Year",
    "DateTime.Date",
    "DateTime.From",
    "DateTime.Time",
    "Decimal.From",
    "Double.From",
    "Duration.Days",
    "Duration.Hours",
    "Duration.Minutes",
    "Duration.Seconds",
    "Duration.TotalDays",
    "Duration.TotalHours",
    "Duration.TotalMinutes",
    "Duration.TotalSeconds",
    "Int64.From",
    "Logical.From",
    "Number.Abs",
    "Number.Acos",
    "Number.Asin",
    "Number.Atan",
    "Number.Cos",
    "Number.Exp",
    "Number.Factorial",
    "Number.From",
    "Number.IntegerDivide",
    "Number.IsEven",
    "Number.IsNaN",
    "Number.IsOdd",
    "Number.Ln",
    "Number.Log",
    "Number.Log10",
    "Number.Mod",
    "Number.Power",
    "Number.Round",
    "Number.RoundAwayFromZero",
    "Number.RoundDown",
    "Number.RoundTowardZero",
    "Number.RoundUp",
    "Number.Sign",
    "Number.Sin",
    "Number.Sqrt",
    "Number.Tan",
    "Number.ToText",
    "Text.AfterDelimiter",
    "Text.BeforeDelimiter",
    "Text.BetweenDelimiters",
    "Text.Clean",
    "Text.Contains",
    "Text.End",
    "Text.EndsWith",
    "Text.From",
    "Text.Length",
    "Text.Lower",
    "Text.Middle",
    "Text.PadEnd",
    "Text.PadStart",
    "Text.Proper",
    "Text.Replace",
    "Text.Start",
    "Text.StartsWith",
    "Text.Trim",
    "Text.TrimEnd",
    "Text.TrimStart",
    "Text.Upper",
    "Time.EndOfHour",
    "Time.Hour",
    "Time.Minute",
    "Time.Second",
    "Time.StartOfHour",
];

/// The library functions of a list run by the workers as [`PURE`] are, on a list written in the row
/// function: those that give a scalar, and those that give a list.
const OF_LIST: &[&str] = &[
    "List.Average",
    "List.Contains",
    "List.Count",
    "List.First",
    "List.IsEmpty",
    "List.Last",
    "List.Max",
    "List.Median",
    "List.Min",
    "List.NonNullCount",
    "List.Product",
    "List.StandardDeviation",
    "List.Sum",
    "Text.Combine",
];
const TO_LIST: &[&str] = &[
    "List.Distinct",
    "List.FirstN",
    "List.LastN",
    "List.RemoveNulls",
    "List.Reverse",
    "List.Skip",
    "Text.Split",
    "Text.SplitAny",
    "Text.ToList",
];

/// The library functions that also give a cell to literals: they read nothing but them, or the clock,
/// which one evaluation reads once.
const OF_LITERALS: &[&str] = &[
    "#date",
    "#datetime",
    "#duration",
    "#time",
    "DateTime.FixedLocalNow",
    "DateTime.LocalNow",
];

/// Most expressions of a row function compiled, those of the functions it calls included.
const MOST_NODES: usize = 2_000;

/// Why a worker has no value of an expression.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Stop {
    /// The row is left to the evaluator.
    Slow,
    /// The evaluator raises an error here: a `try` around it catches it, or the row is left to the
    /// evaluator, whose error it is.
    Raised,
    /// The value has no cell: it is [`Worker::other`].
    Other,
}

use Stop::{Raised, Slow};

/// A compiled expression. Each node counts the steps the evaluator counts for it.
enum Node {
    /// The cell of an input column, and the steps of reading it.
    Read(usize, u64),
    Const(Cell<'static>),
    /// A call of literals alone (`#date(2024, 1, 1)`), and the steps of making its value.
    Made(Cell<'static>, u64),
    /// Whether every cell of a row of so many columns is in the list ([`Compiler::blank`]).
    Blank(Box<Among>, usize),
    /// What only the evaluator can do, should a row reach it.
    Slow,
    /// `[A]?` of a column there is not.
    Missing,
    If(Box<[Node; 3]>),
    Unary(UnOp, Box<Node>),
    Binary(BinOp, Box<[Node; 2]>),
    /// A library function; `true`: called by its name, `false`: the function itself of the cell.
    Call(&'static lib::Builtin, Vec<Node>, bool),
    /// `let … in` the expression: its names are [`Node::Local`]s.
    Let(Box<Node>),
    /// The value of a binding of a `let` ([`Each::locals`]), evaluated where a row first reads it.
    Local(usize),
    /// `try … otherwise …`, or `catch` a function that reads nothing of the error.
    Try(Box<[Node; 2]>),
    /// A record, or a `try` without a handler: these bindings evaluated, whatever they raise. No
    /// value by itself.
    Record(Vec<usize>),
    /// A field of the record the node is, already evaluated in this binding; `true`: optional.
    Part(Box<Node>, usize, Which, bool),
    /// `x{i}`; `true`: optional.
    Item(Box<[Node; 2]>, bool),
    /// A list: an argument, or what an item is taken of.
    List(Vec<Node>),
    /// A function of the query: its arguments, bindings each of a type if any, then its body.
    Apply(Vec<(usize, Option<Type>)>, Box<Node>),
    /// `List.Contains` of the list.
    Among(Box<Among>, Box<Node>),
    /// `is` (`false`) or `as` (`true`) of a type.
    Typed(Box<Node>, Type, bool),
}

/// Which part of a record.
#[derive(Clone, Copy)]
enum Which {
    /// The binding's value.
    Value,
    /// Of a `try`: whether the binding raised an error, its value if not, the error if so.
    HasError,
    Tried,
    Error,
    /// The record has no such field.
    Missing,
}

/// What a binding of a record is.
#[derive(Clone)]
enum Shape {
    /// `try` of this binding.
    Tried(usize),
    /// The fields, a binding each.
    Record(Vec<(Rc<str>, usize)>),
}

/// What `is` and `as` look at of a type, and the steps of naming it.
#[derive(Clone, Copy)]
struct Type {
    kind: Kind,
    nullable: bool,
    steps: u64,
}

/// The list of a `List.Contains`.
struct Among {
    texts: HashSet<Box<str>>,
    others: Vec<Cell<'static>>,
    len: u64,
    /// The steps of the list itself.
    steps: u64,
}

impl Among {
    /// `None` when a value of the list is one only the evaluator compares.
    fn of<'v>(values: impl Iterator<Item = &'v Value>, steps: u64) -> Option<Self> {
        let mut out = Self {
            texts: HashSet::new(),
            others: Vec::new(),
            len: 0,
            steps,
        };
        for v in values {
            out.len = out.len.saturating_add(1);
            match Cell::of(v)? {
                Cell::Text(t) => {
                    out.texts.insert(t.into());
                }
                c => out.others.push(c.into_owned()),
            }
        }
        Some(out)
    }

    /// Whether a value of the list is equal to `c`, as `=` compares them.
    fn has(&self, c: &Cell<'_>) -> bool {
        if let Cell::Text(t) = c {
            return self.texts.contains(&**t);
        }
        self.others.iter().any(|o| match (o, c) {
            (Cell::Null, Cell::Null) => true,
            (Cell::Logical(x), Cell::Logical(y)) => x == y,
            (Cell::Date(x), Cell::Date(y))
            | (Cell::DateTime(x), Cell::DateTime(y))
            | (Cell::Time(x), Cell::Time(y))
            | (Cell::Duration(x), Cell::Duration(y)) => x == y,
            (o, c) => o.double().is_some_and(|x| c.double() == Some(x)),
        })
    }
}

/// A compiled function of a row or of a cell.
pub(crate) struct Each {
    node: Node,
    /// The bindings of its `let`s that it reads.
    locals: Vec<Node>,
    /// It names a binding not evaluated yet: compiled again, it may leave fewer rows.
    pending: bool,
}

/// What the function's parameter is.
#[derive(Clone, Copy)]
pub(crate) enum Input<'a> {
    /// A row of the table.
    Row(&'a Table),
    /// The cell of one column.
    Cell,
}

struct Compiler<'a> {
    interp: &'a mut Interp,
    env: &'a Env,
    /// The function's parameter.
    param: &'a str,
    input: Input<'a>,
    pending: bool,
    depth: usize,
    /// The depth the evaluator reaches, in expressions.
    deepest: usize,
    /// The names of the `let`s around the expression being compiled, the innermost last.
    scope: Vec<Binding<'a>>,
    locals: Vec<Node>,
    /// The bindings that are records.
    shapes: Vec<(usize, Shape)>,
    /// How many expressions were compiled.
    nodes: usize,
}

/// A name of a `let`.
struct Binding<'a> {
    name: &'a str,
    expr: &'a Expr,
    /// Where the names of its `let` end in [`Compiler::scope`]: those its expression may read.
    end: usize,
    state: Bound,
}

#[derive(Clone, Copy)]
enum Bound {
    /// Not read yet: it may be an expression without a compiled form.
    Unread,
    /// Being compiled: reading it again is a cycle.
    Busy,
    /// Its place in [`Each::locals`], and how much deeper the evaluator goes for it.
    Done(usize, usize),
    /// The error a `catch` is given: what reads it is the evaluator's.
    Error,
}

impl<'a> Compiler<'a> {
    /// `e` compiled; `None` when some part of it has no compiled form.
    fn node(&mut self, e: &'a Expr) -> Option<Node> {
        self.deeper(|me| me.inner(e))
    }

    /// `make` one expression deeper.
    fn deeper<T>(&mut self, make: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        self.nodes += 1;
        self.depth += 1;
        self.reaches(self.depth).filter(|()| self.nodes <= MOST_NODES)?;
        let n = make(self);
        self.depth -= 1;
        n
    }

    /// `e` as an argument of a library function, or as what an item is taken of: a list too.
    fn arg(&mut self, e: &'a Expr) -> Option<Node> {
        match e {
            Expr::List(items) => self.deeper(|me| {
                let one = |i: &'a ListItem| match i {
                    ListItem::One(e) => me.node(e),
                    ListItem::Range(..) => None,
                };
                Some(Node::List(items.iter().map(one).collect::<Option<_>>()?))
            }),
            Expr::Call(f, args) => match &**f {
                Expr::Ident(name) if self.library(name).is_some_and(|b| listed(TO_LIST, b.name)) => {
                    self.deeper(|me| me.call(name, args))
                }
                _ => self.node(e),
            },
            _ => self.node(e),
        }
    }

    /// The library function `name` called with `args`.
    fn call(&mut self, name: &str, args: &'a [Expr]) -> Option<Node> {
        let b = self.library(name)?;
        let literals = listed(OF_LITERALS, b.name);
        let args = if literals || listed(PURE, b.name) {
            args.iter().map(|a| self.node(a)).collect::<Option<Vec<_>>>()?
        } else if listed(OF_LIST, b.name) || listed(TO_LIST, b.name) {
            args.iter().map(|a| self.arg(a)).collect::<Option<Vec<_>>>()?
        } else {
            return None;
        };
        if args.len() < b.min || args.len() > b.max {
            return Some(Node::Slow);
        }
        match self.made(b, &args) {
            Some(made) => Some(made),
            None if literals => None,
            None => Some(Node::Call(b, args, true)),
        }
    }

    /// The value of the library function `b` of `args`, made once for every row when they are literals;
    /// `None`: they are not, or it has no cell.
    fn made(&mut self, b: &'static lib::Builtin, args: &[Node]) -> Option<Node> {
        if listed(OF_LIST, b.name) || listed(TO_LIST, b.name) {
            return None;
        }
        // the call, the name and calling it
        let mut steps = 3u64;
        let mut vals = Vec::with_capacity(b.max);
        for a in args {
            let (c, n) = match a {
                Node::Const(c) => (c, 1),
                Node::Made(c, n) => (c, *n),
                Node::Unary(UnOp::Neg, x) => match &**x {
                    Node::Const(c) => {
                        steps = steps.saturating_add(2);
                        vals.push(self.interp.unary(UnOp::Neg, c.value()).ok()?);
                        continue;
                    }
                    _ => return None,
                },
                _ => return None,
            };
            steps = steps.saturating_add(n);
            vals.push(c.value());
        }
        vals.resize(b.max, Value::Null);
        lib::check_args(b, &vals).ok()?;
        let before = self.interp.steps;
        let v = (b.f)(self.interp, &vals);
        let inside = self.interp.steps.saturating_sub(before);
        self.interp.steps = before;
        let c = Cell::of(&v.ok()?)?.into_owned();
        Some(Node::Made(c, steps.saturating_add(inside)))
    }

    /// `List.IsEmpty(List.RemoveMatchingItems(Record.FieldValues(_), {…}))` of a row and a list of
    /// literals, which the editor's Remove Blank Rows writes.
    fn blank(&mut self, args: &'a [Expr]) -> Option<Node> {
        let Input::Row(t) = self.input else { return None };
        let called = |me: &Self, e: &'a Expr, name: &str| -> Option<&'a [Expr]> {
            let Expr::Call(f, args) = e else { return None };
            let Expr::Ident(n) = &**f else { return None };
            me.library(n)
                .is_some_and(|b| b.name == name)
                .then_some(args.as_slice())
        };
        let [inner] = args else { return None };
        let [of, Expr::List(items)] = called(self, inner, "List.RemoveMatchingItems")? else {
            return None;
        };
        let [Expr::Ident(row)] = called(self, of, "Record.FieldValues")? else {
            return None;
        };
        if !self.is_param(row) {
            return None;
        }
        let literal = |i: &ListItem| match i {
            ListItem::One(Expr::Const(v)) => Some(v.clone()),
            _ => None,
        };
        let values = items.iter().map(literal).collect::<Option<Vec<_>>>()?;
        // three calls, the row, the list and its literals, then each cell against each of them
        let (n, width) = (values.len() as u64, t.columns.len());
        let steps = (width as u64)
            .saturating_mul(n)
            .saturating_add(n)
            .saturating_add(11);
        self.reaches(self.depth.saturating_add(4))?;
        Some(Node::Blank(Box::new(Among::of(values.iter(), steps)?), width))
    }

    /// The function `name` of the query called with `args`: its body in the place of the call.
    fn apply(&mut self, name: &str, args: &'a [Expr]) -> Option<Node> {
        if self.is_ours(name) {
            return None;
        }
        let f = match self.plain(name)? {
            Known::Value(Value::Function(f)) => f,
            Known::Pending => {
                self.pending = true;
                return Some(Node::Slow);
            }
            _ => return None,
        };
        let Func::Closure { params, body, env } = &*f else {
            return None;
        };
        if args.len() != params.len() {
            return None;
        }
        let mut given = Vec::with_capacity(args.len());
        for (a, p) in args.iter().zip(params.iter()) {
            let ty = match &p.ty {
                Some(t) if t.fields.is_some() || t.ext.is_some() => return None,
                Some(t) => Some(Type {
                    kind: t.kind,
                    nullable: t.nullable || p.optional,
                    steps: 0,
                }),
                None => None,
            };
            let a = self.node(a)?;
            self.locals.push(a);
            given.push((self.locals.len().saturating_sub(1), ty));
        }
        // its names are those of its own scope
        let mut inside = Compiler {
            interp: &mut *self.interp,
            env,
            param: "",
            input: Input::Cell,
            pending: self.pending,
            depth: self.depth.saturating_add(1),
            deepest: self.deepest,
            scope: params
                .iter()
                .zip(&given)
                .map(|(p, (place, _))| Binding {
                    name: &p.name,
                    expr: body,
                    end: params.len(),
                    state: Bound::Done(*place, 0),
                })
                .collect(),
            locals: std::mem::take(&mut self.locals),
            shapes: std::mem::take(&mut self.shapes),
            nodes: self.nodes,
        };
        let made = inside.node(body);
        (self.pending, self.deepest, self.nodes) = (inside.pending, inside.deepest, inside.nodes);
        (self.locals, self.shapes) = (inside.locals, inside.shapes);
        Some(Node::Apply(given, Box::new(made?)))
    }

    /// `e` when it is a record written there or a `try` without a handler, and what its bindings are.
    fn record(&mut self, e: &'a Expr) -> Option<(Node, Shape)> {
        self.deeper(|me| match e {
            Expr::Try(x, Handler::None) => {
                let x = me.node(x)?;
                me.locals.push(x);
                let place = me.locals.len().saturating_sub(1);
                Some((Node::Record(vec![place]), Shape::Tried(place)))
            }
            Expr::Record(fields) => {
                let outer = me.scope.len();
                me.bind(fields);
                let mut made = Vec::with_capacity(fields.len());
                for (i, (name, _)) in fields.iter().enumerate() {
                    if made.iter().any(|(n, _)| n == name) {
                        return None;
                    }
                    let Node::Local(place) = me.local(outer.saturating_add(i))? else {
                        return None;
                    };
                    made.push((Rc::clone(name), place));
                }
                me.scope.truncate(outer);
                let places = made.iter().map(|(_, p)| *p).collect();
                Some((Node::Record(places), Shape::Record(made)))
            }
            _ => None,
        })
    }

    /// The field `name` of a record of the function's own.
    fn part(&mut self, of: &'a Expr, name: &str, opt: bool) -> Option<Node> {
        let (node, shape) = match of {
            // of the error of a `try`: there is none, or the evaluator reads it
            Expr::Field(inner, error, inner_opt) if **error == *"Error" => {
                let error = self.deeper(|me| me.part(inner, error, *inner_opt))?;
                return matches!(error, Node::Part(_, _, Which::Error, false))
                    .then(|| Node::Let(Box::new(error)));
            }
            Expr::Ident(n) => {
                let i = self.scope.iter().rposition(|b| *b.name == **n)?;
                if matches!(self.scope.get(i)?.state, Bound::Error) {
                    return Some(Node::Slow);
                }
                let place = self.place(i)?;
                let (_, shape) = self.shapes.iter().find(|(p, _)| *p == place)?;
                (Node::Local(place), shape.clone())
            }
            of => self.record(of)?,
        };
        let (place, part) = match shape {
            Shape::Tried(place) => (
                place,
                match name {
                    "HasError" => Which::HasError,
                    "Value" => Which::Tried,
                    "Error" => Which::Error,
                    _ => Which::Missing,
                },
            ),
            Shape::Record(fields) => match fields.iter().find(|(n, _)| **n == *name) {
                Some((_, place)) => (*place, Which::Value),
                None => (0, Which::Missing),
            },
        };
        Some(Node::Part(Box::new(node), place, part, opt))
    }

    /// Notes that the evaluator goes `depth` expressions deep; `None` past its limit, which it says.
    fn reaches(&mut self, depth: usize) -> Option<()> {
        self.deepest = self.deepest.max(depth);
        let most = self.interp.depth.saturating_add(depth.saturating_mul(2));
        (most < self.interp.limits.max_eval_depth).then_some(())
    }

    /// Whether `name` is the function's parameter here.
    fn is_param(&self, name: &str) -> bool {
        *name == *self.param && self.scope.iter().all(|b| *b.name != *name)
    }

    fn inner(&mut self, e: &'a Expr) -> Option<Node> {
        Some(match e {
            Expr::Const(v) => Node::Const(Cell::of(v)?.into_owned()),
            Expr::Ident(name) if self.is_param(name) => match self.input {
                Input::Cell => Node::Read(0, 1),
                Input::Row(_) => return None,
            },
            Expr::Ident(name) => match self.scope.iter().rposition(|b| *b.name == **name) {
                Some(i) => self.local(i)?,
                None => self.name(name)?,
            },
            Expr::Field(of, name, opt) => match (&**of, self.input) {
                (Expr::Ident(p), Input::Row(t)) if self.is_param(p) => match t.index(name) {
                    Some(i) => Node::Read(i, 2),
                    // a record's missing field: null, or an error
                    None if *opt => Node::Missing,
                    None => Node::Slow,
                },
                _ => self.part(of, name, *opt)?,
            },
            Expr::Item(x, i, opt) => Node::Item(Box::new([self.arg(x)?, self.node(i)?]), *opt),
            Expr::If(c, t, f) => Node::If(Box::new([self.node(c)?, self.node(t)?, self.node(f)?])),
            Expr::Unary(op, x) => Node::Unary(*op, Box::new(self.node(x)?)),
            Expr::Binary(op, a, b) => Node::Binary(*op, Box::new([self.node(a)?, self.node(b)?])),
            Expr::Call(f, args) => {
                let Expr::Ident(name) = &**f else { return None };
                let Some(b) = self.library(name) else {
                    return self.apply(name, args);
                };
                if b.name == "List.IsEmpty"
                    && let Some(n) = self.blank(args)
                {
                    return Some(n);
                }
                if let [list, x] = args.as_slice()
                    && b.name == "List.Contains"
                    && let Some(n) = self.among(list, x)
                {
                    return Some(n);
                }
                // a list is only an argument ([`Self::arg`])
                if listed(TO_LIST, b.name) {
                    return None;
                }
                self.call(name, args)?
            }
            Expr::Let(bindings, body) => {
                let outer = self.scope.len();
                self.bind(bindings);
                let body = self.node(body);
                self.scope.truncate(outer);
                Node::Let(Box::new(body?))
            }
            Expr::Try(x, Handler::Otherwise(o)) => Node::Try(Box::new([self.node(x)?, self.node(o)?])),
            Expr::Try(x, Handler::Catch(params, body)) => {
                let x = self.node(x)?;
                let outer = self.scope.len();
                match params.as_slice() {
                    [] => {}
                    [p] if p.ty.is_none() => self.scope.push(Binding {
                        name: &p.name,
                        expr: body,
                        end: outer,
                        state: Bound::Error,
                    }),
                    _ => return None,
                }
                let body = self.node(body);
                self.scope.truncate(outer);
                // calling the function counts as a `let` does
                Node::Try(Box::new([x, Node::Let(Box::new(body?))]))
            }
            Expr::Is(x, t) | Expr::As(x, t) => {
                let t = self.ty(t)?;
                Node::Typed(Box::new(self.node(x)?), t, matches!(e, Expr::As(..)))
            }
            _ => return None,
        })
    }

    fn bind(&mut self, bindings: &'a Bindings) {
        let end = self.scope.len().saturating_add(bindings.len());
        self.scope.extend(bindings.iter().map(|(name, expr)| Binding {
            name,
            expr,
            end,
            state: Bound::Unread,
        }));
    }

    /// The name at place `i` of the scope.
    fn local(&mut self, i: usize) -> Option<Node> {
        if matches!(self.scope.get(i)?.state, Bound::Error) {
            return Some(Node::Slow);
        }
        let place = self.place(i)?;
        // a record is read by its fields alone
        self.shapes
            .iter()
            .all(|(p, _)| *p != place)
            .then_some(Node::Local(place))
    }

    /// Where the name at place `i` of the scope is among [`Each::locals`].
    fn place(&mut self, i: usize) -> Option<usize> {
        let b = self.scope.get_mut(i)?;
        match b.state {
            Bound::Done(place, deeper) => {
                self.reaches(self.depth.saturating_add(deeper))?;
                return Some(place);
            }
            Bound::Busy | Bound::Error => return None,
            Bound::Unread => b.state = Bound::Busy,
        }
        let (expr, end) = (b.expr, b.end);
        // the names of the `let`s inside its own are not its expression's
        let inside = self.scope.split_off(end);
        let around = std::mem::replace(&mut self.deepest, self.depth);
        let (made, shape) = match expr {
            Expr::Record(_) | Expr::Try(_, Handler::None) => match self.record(expr) {
                Some((node, shape)) => (Some(node), Some(shape)),
                None => (None, None),
            },
            _ => (self.node(expr), None),
        };
        let deeper = self.deepest.saturating_sub(self.depth);
        self.deepest = self.deepest.max(around);
        self.scope.extend(inside);
        self.locals.push(made?);
        let place = self.locals.len().saturating_sub(1);
        self.scope.get_mut(i)?.state = Bound::Done(place, deeper);
        self.shapes.extend(shape.map(|s| (place, s)));
        Some(place)
    }

    /// `List.Contains(list, x)`: `list` is made of literals, or a name whose value is a list already
    /// evaluated.
    fn among(&mut self, list: &'a Expr, x: &'a Expr) -> Option<Node> {
        let list = match list {
            Expr::Ident(name) if !self.is_ours(name) => match self.plain(name)? {
                Known::Value(Value::List(l)) => Among::of(l.iter(), 1)?,
                Known::Pending => {
                    self.pending = true;
                    return Some(Node::Slow);
                }
                _ => return None,
            },
            Expr::List(items) => {
                let mut steps = 1u64;
                let mut values = Vec::with_capacity(items.len());
                for i in items {
                    let (v, n) = match i {
                        ListItem::One(Expr::Const(v)) => (v.clone(), 1),
                        ListItem::One(Expr::Unary(UnOp::Neg, x)) => match &**x {
                            Expr::Const(v) => (self.interp.unary(UnOp::Neg, v.clone()).ok()?, 2),
                            _ => return None,
                        },
                        _ => return None,
                    };
                    steps = steps.saturating_add(n);
                    values.push(v);
                }
                Among::of(values.iter(), steps)?
            }
            _ => return None,
        };
        Some(Node::Among(Box::new(list), Box::new(self.node(x)?)))
    }

    /// The type `t` names: a primitive one, or a constant of the library.
    fn ty(&self, t: &TypeExpr) -> Option<Type> {
        match t {
            TypeExpr::Prim(t) => Some(Type {
                kind: t.kind,
                nullable: t.nullable,
                steps: 0,
            }),
            TypeExpr::Nullable(t) => self.ty(t).map(|t| Type { nullable: true, ..t }),
            TypeExpr::Expr(e) => {
                let Expr::Ident(name) = &**e else { return None };
                if self.is_ours(name) || !unbound(self.interp, self.env, name) {
                    return None;
                }
                let Value::Type(t) = lib::constant(name, self.interp)? else {
                    return None;
                };
                Some(Type {
                    kind: t.kind,
                    nullable: t.nullable,
                    steps: 1,
                })
            }
            _ => None,
        }
    }

    /// Whether the function itself binds `name`.
    fn is_ours(&self, name: &str) -> bool {
        *name == *self.param || self.scope.iter().any(|b| *b.name == *name)
    }

    /// A name the function does not bind: a scalar step, query or parameter already evaluated, or
    /// a constant of the library.
    fn name(&mut self, name: &str) -> Option<Node> {
        let v = match self.plain(name) {
            Some(Known::Value(v)) => v,
            Some(Known::Pending) => {
                self.pending = true;
                return Some(Node::Slow);
            }
            Some(Known::Other) => return None,
            None => lib::constant(name, self.interp)?,
        };
        Some(Node::Const(Cell::of(&v)?.into_owned()))
    }

    /// [`known`], a value without its metadata: what is made here reads none.
    fn plain(&self, name: &str) -> Option<Known> {
        Some(match known(self.interp, self.env, name)? {
            Known::Value(v) => Known::Value(v.bare()),
            other => other,
        })
    }

    /// The library function `name` is, when nothing in scope has that name.
    fn library(&self, name: &str) -> Option<&'static lib::Builtin> {
        library(self.interp, self.env, name).filter(|_| !self.is_ours(name))
    }
}

/// What a name bound outside the function is.
pub(super) enum Known {
    Value(Value),
    /// Not evaluated yet.
    Pending,
    /// What only the evaluator reads.
    Other,
}

/// What `name` is bound to from `env`, a value with its metadata; `None`: nothing.
pub(super) fn known(interp: &Interp, env: &Env, name: &str) -> Option<Known> {
    let bound = match Interp::bound(env, name, false) {
        Ok(b) => Some(b),
        Err(true) => return Some(Known::Other),
        Err(false) => interp.globals.clone().and_then(|g| {
            let i = g.names.iter().position(|n| **n == *name)?;
            Some((g, i))
        }),
    };
    let (frame, i) = bound?;
    let slot = frame.slots.get(i).and_then(|s| s.try_borrow().ok());
    Some(match slot.as_deref() {
        // a value the privacy firewall follows is read by the evaluator, which passes it on
        Some(Slot::Done(v, 0)) => Known::Value(v.clone()),
        Some(Slot::Pending(_)) => Known::Pending,
        _ => Known::Other,
    })
}

/// Whether nothing in `env` nor among the queries has the name `name`.
pub(super) fn unbound(interp: &Interp, env: &Env, name: &str) -> bool {
    matches!(Interp::bound(env, name, false), Err(false))
        && interp
            .globals
            .as_ref()
            .is_none_or(|g| g.names.iter().all(|n| **n != *name))
}

/// The library function `name` is in `env`, when nothing in scope has that name.
pub(crate) fn library(interp: &Interp, env: &Env, name: &str) -> Option<&'static lib::Builtin> {
    unbound(interp, env, name).then(|| interp.builtin(name)).flatten()
}

/// Whether `names`, in order, have `name`.
fn listed(names: &[&str], name: &str) -> bool {
    names.binary_search(&name).is_ok()
}

/// `f` compiled; `None` when it has no compiled form.
fn compile(interp: &mut Interp, f: &Value, input: Input<'_>) -> Option<Each> {
    let Value::Function(func) = f else { return None };
    match (&**func, input) {
        (Func::Builtin(b), Input::Cell) => {
            let b = interp
                .builtin(b.name)
                .filter(|b| listed(PURE, b.name) && b.min <= 1 && b.max >= 1)?;
            Some(Each {
                node: Node::Call(b, vec![Node::Read(0, 0)], false),
                locals: Vec::new(),
                pending: false,
            })
        }
        (Func::Closure { params, body, env }, _) => {
            let [p] = params.as_slice() else { return None };
            if p.ty.is_some() {
                return None;
            }
            let mut c = Compiler {
                interp,
                env,
                param: &p.name,
                input,
                pending: false,
                depth: 0,
                deepest: 0,
                scope: Vec::new(),
                locals: Vec::new(),
                shapes: Vec::new(),
                nodes: 0,
            };
            let node = c.node(body)?;
            Some(Each {
                node,
                locals: c.locals,
                pending: c.pending,
            })
        }
        _ => None,
    }
}

/// The row a compiled function is run on.
struct Row<'c, 'r> {
    cols: &'r [Option<View<'c>>],
    at: usize,
    locals: &'c [Node],
    /// The bindings read so far; empty until one is.
    done: Vec<Option<Result<Cell<'c>, Stop>>>,
}

/// What a worker keeps between the cells of a block.
pub(crate) struct Worker<'a> {
    culture: &'a CultureInfo,
    limits: crate::Limits,
    interp: Option<Interp>,
    /// The carried function this worker made its own.
    own: Option<Own>,
    /// The names of the table's columns, once a row was made a record.
    names: Option<Rc<Vec<Rc<str>>>>,
    /// The value of a row that has no cell ([`Stop::Other`]).
    other: Option<Plain>,
    /// The evaluator's steps counted for the current block.
    pub steps: u64,
    /// Text a conversion rewrites.
    pub buf: String,
}

impl Worker<'_> {
    /// The worker's own interpreter: for the operators and functions, which only read its culture
    /// and limits.
    fn interp(&mut self) -> &mut Interp {
        self.interp.get_or_insert_with(|| {
            let mut limits = self.limits;
            limits.max_steps = u64::MAX;
            limits.max_millis = 0;
            let mut i = Interp::new(
                &SourceOptions {
                    limits,
                    ..SourceOptions::default()
                },
                Vec::new(),
            );
            i.culture = self.culture.clone();
            i
        })
    }

    /// `f` on the worker's interpreter, its steps counted; a value only the evaluator holds is left
    /// to it.
    pub fn general(&mut self, f: impl FnOnce(&mut Interp) -> Res<Value>) -> Result<Cell<'static>, Stop> {
        let v = self.any(f)?;
        Cell::of(&v).map(Cell::into_owned).ok_or(Slow)
    }

    /// [`Self::general`] of any value.
    fn any(&mut self, f: impl FnOnce(&mut Interp) -> Res<Value>) -> Result<Value, Stop> {
        let i = self.interp();
        let before = i.steps;
        let v = f(i);
        let steps = i.steps.saturating_sub(before);
        self.steps = self.steps.saturating_add(steps);
        match v {
            Ok(v) => Ok(v),
            Err(Flow::Err(_)) => Err(Raised),
            Err(Flow::Fatal(_)) => Err(Slow),
        }
    }

    /// `f` called with `args` by an evaluator of the worker's, its steps counted.
    pub fn carried(&mut self, f: &Carried, args: Vec<Value>) -> Result<Cell<'static>, Stop> {
        let (got, steps) = self.own.get_or_insert_with(|| f.own()).call(args)?;
        self.steps = self.steps.saturating_add(steps);
        match got {
            Got::Cell(c) => Ok(c),
            Got::Other(v) => {
                self.other = Some(v);
                Err(Stop::Other)
            }
        }
    }

    /// A row of the columns `names` as the record a function is given.
    fn record(&mut self, names: &[&str], values: Vec<Value>) -> Value {
        let shared = || Rc::new(names.iter().map(|n| Rc::from(*n)).collect());
        Value::Record(Rc::new(Record {
            names: Rc::clone(self.names.get_or_insert_with(shared)),
            view_error: false,
            ty: None,
            values: values.into(),
        }))
    }

    /// The value of an argument, which may be a list.
    fn arg<'c>(&mut self, n: &'c Node, row: &mut Row<'c, '_>) -> Result<Value, Stop> {
        match n {
            Node::List(items) => {
                self.steps = self.steps.saturating_add(1);
                let mut out = Vec::with_capacity(items.len());
                for i in items {
                    match self.eval(i, row) {
                        Ok(c) => out.push(c.value()),
                        // an item that is an error is one in the list
                        Err(_) => return Err(Slow),
                    }
                }
                Ok(Value::list(out))
            }
            Node::Call(b, args, named) => {
                self.steps = self.steps.saturating_add(u64::from(*named) * 2);
                self.called(b, args, *named, row)
            }
            n => self.eval(n, row).map(|c| c.value()),
        }
    }

    /// The library function `b` of `args`, its call counted when it is `named`.
    fn called<'c>(
        &mut self,
        b: &'static lib::Builtin,
        args: &'c [Node],
        named: bool,
        row: &mut Row<'c, '_>,
    ) -> Result<Value, Stop> {
        let mut vals = Vec::with_capacity(b.max);
        for a in args {
            vals.push(self.arg(a, row)?);
        }
        vals.resize(b.max, Value::Null);
        self.steps = self.steps.saturating_add(u64::from(named));
        self.any(|i| {
            lib::check_args(b, &vals)?;
            (b.f)(i, &vals)
        })
    }

    /// The binding `i`, evaluated the first time.
    fn binding<'c>(&mut self, i: usize, row: &mut Row<'c, '_>) -> Result<Cell<'c>, Stop> {
        if let Some(Some(done)) = row.done.get(i) {
            return done.clone();
        }
        let made = self.eval(row.locals.get(i).ok_or(Slow)?, row);
        row.done.resize_with(row.locals.len(), || None);
        if let Some(d) = row.done.get_mut(i) {
            *d = Some(made.clone());
        }
        made
    }

    fn eval<'c>(&mut self, n: &'c Node, row: &mut Row<'c, '_>) -> Result<Cell<'c>, Stop> {
        self.steps += match n {
            Node::Read(_, steps) => *steps,
            // the call and the name, or none of them
            Node::Call(_, _, named) => u64::from(*named) * 2,
            Node::Among(list, _) => list.steps.saturating_add(2),
            Node::Made(_, steps) => *steps,
            Node::Blank(list, _) => list.steps,
            Node::Missing => 2,
            _ => 1,
        };
        match n {
            Node::Read(c, _) => row
                .cols
                .get(*c)
                .copied()
                .flatten()
                .and_then(|c| c.cell(row.at))
                .ok_or(Slow),
            Node::Missing => Ok(Cell::Null),
            Node::Const(c) | Node::Made(c, _) => Ok(borrowed(c)),
            Node::Slow => Err(Slow),
            Node::If(parts) => {
                let [c, t, f] = &**parts;
                match self.eval(c, row)? {
                    Cell::Logical(true) => self.eval(t, row),
                    Cell::Logical(false) => self.eval(f, row),
                    _ => Err(Raised),
                }
            }
            Node::Unary(op, x) => match (op, self.eval(x, row)?) {
                (_, Cell::Null) => Ok(Cell::Null),
                (UnOp::Not, Cell::Logical(b)) => Ok(Cell::Logical(!b)),
                (UnOp::Neg, Cell::Double(x)) => Ok(Cell::Double(-x)),
                (op, x) => {
                    let x = x.value();
                    self.general(|i| i.unary(*op, x))
                }
            },
            Node::Binary(op @ (BinOp::And | BinOp::Or), parts) => {
                let [a, b] = &**parts;
                // the value that decides the result whatever the other side is
                let decides = *op == BinOp::Or;
                let a = self.eval(a, row)?;
                match a {
                    Cell::Logical(x) if x == decides => return Ok(Cell::Logical(x)),
                    Cell::Logical(_) | Cell::Null => {}
                    _ => return Err(Raised),
                }
                match (a, self.eval(b, row)?) {
                    (_, Cell::Logical(y)) if y == decides => Ok(Cell::Logical(y)),
                    (Cell::Logical(_), Cell::Logical(y)) => Ok(Cell::Logical(y)),
                    (_, Cell::Logical(_) | Cell::Null) => Ok(Cell::Null),
                    _ => Err(Raised),
                }
            }
            Node::Binary(BinOp::Coalesce, parts) => {
                let [a, b] = &**parts;
                match self.eval(a, row)? {
                    Cell::Null => self.eval(b, row),
                    a => Ok(a),
                }
            }
            Node::Binary(op, parts) => {
                let [a, b] = &**parts;
                let a = self.eval(a, row)?;
                let b = self.eval(b, row)?;
                self.binary(*op, a, b)
            }
            Node::Call(b, args, named) => {
                let v = self.called(b, args, *named, row)?;
                Cell::of(&v).map(Cell::into_owned).ok_or(Slow)
            }
            Node::Let(body) => self.eval(body, row),
            Node::Local(i) => self.binding(*i, row),
            Node::Try(parts) => {
                let [x, otherwise] = &**parts;
                match self.eval(x, row) {
                    Err(Raised) => self.eval(otherwise, row),
                    r => r,
                }
            }
            Node::Among(list, x) => {
                let x = self.eval(x, row)?;
                // calling the function, and the values it goes through
                self.steps = self.steps.saturating_add(1).saturating_add(list.len);
                Ok(Cell::Logical(list.has(&x)))
            }
            Node::Typed(x, ty, cast) => {
                let x = self.eval(x, row)?;
                self.steps = self.steps.saturating_add(ty.steps);
                match (kind_conforms(x.kind(), ty.kind, ty.nullable), *cast) {
                    (true, true) => Ok(x),
                    (false, true) => Err(Raised),
                    (is, false) => Ok(Cell::Logical(is)),
                }
            }
            n => self.composite(n, row),
        }
    }

    /// [`Self::eval`] of the nodes of lists, records and functions, its step already counted: apart, so
    /// that the others take less of the stack.
    #[inline(never)]
    fn composite<'c>(&mut self, n: &'c Node, row: &mut Row<'c, '_>) -> Result<Cell<'c>, Stop> {
        match n {
            Node::Item(parts, opt) => {
                let [x, i] = &**parts;
                let x = self.arg(x, row)?;
                let i = self.eval(i, row)?.value();
                self.general(|interp| interp.item(&x, &i, *opt))
            }
            Node::Record(places) => {
                for i in places {
                    if let Err(Slow) = self.binding(*i, row) {
                        return Err(Slow);
                    }
                }
                Ok(Cell::Null)
            }
            Node::Part(record, place, part, opt) => {
                self.eval(record, row)?;
                let missing = || if *opt { Ok(Cell::Null) } else { Err(Raised) };
                let value = match part {
                    Which::Missing => return missing(),
                    _ => self.binding(*place, row),
                };
                match (part, value) {
                    (Which::HasError, v) => Ok(Cell::Logical(v.is_err())),
                    (Which::Tried, Err(_)) | (Which::Error, Ok(_)) => missing(),
                    (Which::Error, Err(_)) => Err(Slow),
                    (_, v) => v,
                }
            }
            Node::Apply(args, body) => {
                // the function's name
                self.steps = self.steps.saturating_add(1);
                for (i, _) in args {
                    self.binding(*i, row)?;
                }
                // calling it
                self.steps = self.steps.saturating_add(1);
                for (i, ty) in args {
                    let kind = self.binding(*i, row)?.kind();
                    if ty.is_some_and(|t| !kind_conforms(kind, t.kind, t.nullable)) {
                        return Err(Raised);
                    }
                }
                self.eval(body, row)
            }
            Node::Blank(list, width) => {
                let mut blank = true;
                for c in 0..*width {
                    let v = row.cols.get(c).copied().flatten().ok_or(Slow)?;
                    if v.tag(row.at) == tag::ODD {
                        return Err(Slow);
                    }
                    blank = blank && list.has(&v.cell(row.at).ok_or(Slow)?);
                }
                Ok(Cell::Logical(blank))
            }
            // a list has no cell, and the others are not here
            _ => Err(Slow),
        }
    }

    /// An operator on two values ([`Interp::binary`]): the usual ones here, the others by it.
    fn binary<'c>(&mut self, op: BinOp, a: Cell<'c>, b: Cell<'c>) -> Result<Cell<'c>, Stop> {
        use std::cmp::Ordering;
        let ordered = |o: Ordering| match op {
            BinOp::Eq => o.is_eq(),
            BinOp::Ne => o.is_ne(),
            BinOp::Lt => o.is_lt(),
            BinOp::Le => o.is_le(),
            BinOp::Gt => o.is_gt(),
            _ => o.is_ge(),
        };
        let compares = matches!(
            op,
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge
        );
        match (&a, &b) {
            (Cell::Null, Cell::Null) if matches!(op, BinOp::Eq | BinOp::Ne) => {
                return Ok(Cell::Logical(op == BinOp::Eq));
            }
            (Cell::Null, _) | (_, Cell::Null) => {
                return Ok(match op {
                    BinOp::Eq => Cell::Logical(false),
                    BinOp::Ne => Cell::Logical(true),
                    _ => Cell::Null,
                });
            }
            (Cell::Text(x), Cell::Text(y)) if compares => {
                return Ok(Cell::Logical(match op {
                    BinOp::Eq => x == y,
                    BinOp::Ne => x != y,
                    _ => ordered(cmp_text(x, y, false)),
                }));
            }
            // a text past the limit is the evaluator's to refuse
            (Cell::Text(x), Cell::Text(y))
                if op == BinOp::Concat && x.len().saturating_add(y.len()) <= self.limits.max_cell_bytes =>
            {
                let mut out = String::with_capacity(x.len().saturating_add(y.len()));
                out.push_str(x);
                out.push_str(y);
                return Ok(Cell::Text(out.into()));
            }
            (Cell::Date(x), Cell::Date(y)) if compares => return Ok(Cell::Logical(ordered(x.cmp(y)))),
            _ => {}
        }
        if let (Some(x), Some(y)) = (a.double(), b.double()) {
            let out = match op {
                BinOp::Add => x + y,
                BinOp::Sub => x - y,
                BinOp::Mul => x * y,
                BinOp::Div => x / y,
                _ if compares => {
                    // NaN is equal to nothing, below and above nothing
                    let o = x.partial_cmp(&y);
                    return Ok(Cell::Logical(o.map_or(op == BinOp::Ne, ordered)));
                }
                _ => return Err(Slow),
            };
            return Ok(Cell::Double(out));
        }
        let (a, b) = (a.value(), b.value());
        self.general(|i| i.binary(op, a, b))
    }
}

/// `c` with its text borrowed.
fn borrowed<'c>(c: &'c Cell<'static>) -> Cell<'c> {
    match c {
        Cell::Text(t) => Cell::Text(Cow::Borrowed(&**t)),
        c => c.clone(),
    }
}

/// A worker's block of one column.
struct Part {
    cells: Builder,
    /// The rows no cell holds, and the steps counted before each is put in its place: left to the
    /// evaluator, or the value a worker made.
    odd: Vec<(usize, u64, Option<Plain>)>,
    steps: u64,
}

/// What a worker makes of row `row`.
pub(crate) type Kernel<'k> = &'k (dyn for<'w> Fn(&mut Worker<'w>, usize) -> Result<Cell<'k>, Stop> + Sync);

/// The evaluator's value of a row, its steps counted.
pub(crate) type ByRow<'r> = &'r mut dyn FnMut(&mut Interp, usize) -> Res<Value>;

impl Interp {
    /// The columns of `t` for its steps to run on; `None` when they take the evaluator row by row:
    /// a table of fewer than `min` rows held as values, one whose rows are not as wide as its
    /// columns, or [`SourceOptions::by_rows`].
    fn cols_from<'t>(&self, t: &'t Table, min: usize) -> Option<&'t Cols> {
        if self.by_rows || t.cube.is_some() || t.rows.len() >= NONE as usize {
            return None;
        }
        match t.rows.held_cols() {
            None if t.rows.len() < min => None,
            _ => t.rows.cols(t.columns.len()),
        }
    }

    /// [`Self::cols_from`] when the table is large enough to be worth making columns for (any
    /// row in tests, whose tables are small).
    pub(crate) fn cols<'t>(&self, t: &'t Table) -> Option<&'t Cols> {
        self.cols_from(t, if cfg!(test) { 1 } else { 256 })
    }

    /// The columns of `t`, however few its rows.
    pub(crate) fn all_cols<'t>(&self, t: &'t Table) -> Option<&'t Cols> {
        self.cols_from(t, 0)
    }

    /// Whether the evaluation is past its deadline or cancelled, as a worker asks it.
    pub(crate) fn stopped(&self) -> impl Fn() -> bool + Sync + use<> {
        let (deadline, cancel) = (self.deadline, self.cancel.clone());
        move || {
            deadline.is_some_and(|d| std::time::Instant::now() > d)
                || cancel.as_ref().is_some_and(super::reuse::Cancel::is_raised)
        }
    }

    /// The steps counted so far.
    pub(crate) fn steps(&self) -> u64 {
        self.steps
    }

    /// Whether [`Self::each_column`] runs the function `f` of a cell on the workers.
    pub(crate) fn runs_by_blocks(&mut self, f: &Value) -> bool {
        compile(self, f, Input::Cell).is_some() || Carried::of(self, f).is_some()
    }

    /// A step that makes several columns one after the other, where the evaluator goes row by row,
    /// was stopped by `e` (never a cell's own error), which may be another row's than the
    /// evaluator's. It does the step again to say which, from the `before` steps counted; unless
    /// a budget is spent, which stops it the same wherever it is.
    pub(crate) fn back_to_rows(&mut self, before: u64, e: Flow) -> Res<()> {
        self.check_stop()?;
        if self.steps > self.limits.max_steps {
            return Err(e);
        }
        self.steps = before;
        Ok(())
    }

    /// `kernel` over `rows`, `size` of them at a time, on the pool; `None` when a worker failed.
    fn run_blocks(&mut self, rows: Range<usize>, size: usize, kernel: Kernel<'_>) -> Res<Option<Vec<Part>>> {
        let (culture, limits) = (&self.culture, self.limits);
        let stopped = self.stopped();
        let parts = pool::map(rows.len().div_ceil(size.max(1)), |block| {
            let from = rows.start.saturating_add(block.saturating_mul(size));
            let to = from.saturating_add(size).min(rows.end);
            let mut w = Worker {
                culture,
                limits,
                interp: None,
                own: None,
                names: None,
                other: None,
                steps: 0,
                buf: String::new(),
            };
            let mut p = Part {
                cells: Builder::with_capacity(to.saturating_sub(from)),
                odd: Vec::new(),
                steps: 0,
            };
            if stopped() {
                // the caller stops there too
                return p;
            }
            for row in from..to {
                let before = w.steps;
                let other = match kernel(&mut w, row) {
                    Ok(c) if p.cells.push(&c) => continue,
                    Err(Stop::Other) => w.other.take(),
                    _ => None,
                };
                if other.is_none() {
                    w.steps = before;
                }
                p.odd.push((row, w.steps, other));
                p.cells.push_odd(0);
            }
            p.steps = w.steps;
            p
        });
        // past the deadline or cancelled, blocks were left out
        self.check_stop()?;
        Ok(parts)
    }

    /// Appends `parts` to `out`: the rows left to the evaluator in row order, the steps of the
    /// others counted between them as the evaluator counts them.
    fn join_blocks(&mut self, parts: Vec<Part>, out: &mut Joined, slow: ByRow<'_>) -> Res<()> {
        let mut names = None;
        for p in parts {
            let mut counted = 0;
            let mut left = Vec::with_capacity(p.odd.len());
            for (row, steps, made) in p.odd {
                self.tick(steps.saturating_sub(counted))?;
                counted = steps;
                left.push(match made {
                    Some(v) => v.value_after(&mut names),
                    None => slow(self, row)?,
                });
            }
            self.tick(p.steps.saturating_sub(counted))?;
            out.append(p.cells, &mut left.into_iter());
        }
        Ok(())
    }

    /// A column of `rows` rows made by `kernel` on the workers, and by `slow` where it gives up.
    pub(crate) fn column_by_blocks(
        &mut self,
        rows: usize,
        kernel: Kernel<'_>,
        slow: ByRow<'_>,
    ) -> Res<Cells> {
        let mut out = Joined::with_capacity(rows);
        match self.run_blocks(0..rows, BLOCK, kernel)? {
            Some(parts) => self.join_blocks(parts, &mut out, slow)?,
            None => {
                for row in 0..rows {
                    out.push(&slow(self, row)?);
                }
            }
        }
        Ok(out.finish())
    }

    /// How the workers run `f` over `rows` rows of `cols`; `None`: the evaluator runs it.
    fn way(&mut self, f: &Value, input: Input<'_>, cols: &[&Col], rows: usize) -> Option<Way> {
        if let Some(each) = compile(self, f, input) {
            return Some(Way::Compiled(each));
        }
        if rows < CARRIED_MIN {
            return None;
        }
        let used = match input {
            Input::Cell => None,
            Input::Row(t) => fields_read(f, t),
        }
        .unwrap_or_else(|| vec![true; cols.len()]);
        // the tables of a join stay with the evaluator
        if cols.iter().zip(&used).any(|(c, u)| *u && c.is_nested()) {
            return None;
        }
        Carried::of(self, f).map(|c| Way::Carried(Box::new(c), used))
    }

    /// The rows `rows` by a compiled function.
    fn run_compiled(
        &mut self,
        rows: Range<usize>,
        each: &Each,
        input: Input<'_>,
        views: &[Option<View<'_>>],
        keep: bool,
    ) -> Res<Option<Vec<Part>>> {
        let cell = matches!(input, Input::Cell);
        // what the evaluator counts beside the expression: the row, and calling the function
        let kernel = |w: &mut Worker<'_>, row: usize| {
            w.steps += 2;
            if cell && is_odd(views.first(), row) {
                return Err(Slow);
            }
            let mut row = Row {
                cols: views,
                at: row,
                locals: &each.locals,
                done: Vec::new(),
            };
            kept(w.eval(&each.node, &mut row)?, keep)
        };
        self.run_blocks(rows, BLOCK, &kernel)
    }

    /// The rows `rows` by a function carried to the workers, which reads the columns `views` has.
    fn run_carried(
        &mut self,
        rows: Range<usize>,
        f: &Carried,
        input: Input<'_>,
        views: &[Option<View<'_>>],
        keep: bool,
    ) -> Res<Option<Vec<Part>>> {
        let names: Option<Vec<&str>> = match input {
            Input::Cell => None,
            Input::Row(t) => Some(t.columns.iter().map(|c| &*c.name).collect()),
        };
        let kernel = |w: &mut Worker<'_>, row: usize| {
            w.steps += 1;
            if views.iter().any(|v| v.is_some() && is_odd(Some(v), row)) {
                return Err(Slow);
            }
            let mut values = views
                .iter()
                .map(|v| v.and_then(|v| v.cell(row)).map_or(Value::Null, |c| c.value()));
            let arg = match &names {
                None => values.next().unwrap_or(Value::Null),
                Some(names) => {
                    let values = values.collect();
                    w.record(names, values)
                }
            };
            match w.carried(f, vec![arg]) {
                // a condition of no such value: the evaluator's error
                Err(Stop::Other) if keep => Err(Slow),
                c => kept(c?, keep),
            }
        };
        self.run_blocks(rows, CARRIED_BLOCK, &kernel)
    }

    /// `f` called with the list of the cells of `views` in each of `rows` rows, on the workers and by
    /// `slow` for the others; `None` when the evaluator calls it.
    pub(crate) fn called_on_lists(
        &mut self,
        f: &Value,
        views: &[View<'_>],
        rows: usize,
        slow: ByRow<'_>,
    ) -> Res<Option<Cells>> {
        if rows < CARRIED_MIN {
            return Ok(None);
        }
        let Some(carried) = Carried::of(self, f).filter(|c| !c.pending) else {
            return Ok(None);
        };
        let kernel = |w: &mut Worker<'_>, row: usize| {
            w.steps += 1;
            let cells = views.iter().map(|v| v.cell(row).map(|c| c.value()));
            let list = cells.collect::<Option<Vec<_>>>().ok_or(Slow)?;
            w.carried(&carried, vec![Value::list(list)])
        };
        let Some(parts) = self.run_blocks(0..rows, CARRIED_BLOCK, &kernel)? else {
            return Ok(None);
        };
        let mut out = Joined::with_capacity(rows);
        self.join_blocks(parts, &mut out, slow)?;
        Ok(Some(out.finish()))
    }

    /// The values of `f` over the `rows` rows of `input`, whose columns are `cols` (`Input::Cell`:
    /// the one column), as a column: by blocks where `f` compiles, by `slow` (the evaluator's work
    /// for one row, its steps counted) for the other rows. `keep`: a filter's condition, whose
    /// values must be true, false or null.
    pub(crate) fn each_column(
        &mut self,
        f: &Value,
        input: Input<'_>,
        cols: &[&Col],
        rows: usize,
        keep: bool,
        slow: ByRow<'_>,
    ) -> Res<Cells> {
        let mut out = Joined::with_capacity(rows);
        let mut at = 0;
        while at < rows {
            let Some(way) = self.way(f, input, cols, rows.saturating_sub(at)) else {
                break;
            };
            let pending = match &way {
                Way::Compiled(e) => e.pending,
                Way::Carried(c, _) => c.pending,
            };
            // the evaluator's first row evaluates the names it reads: the others find them done
            if pending && at == 0 {
                let v = slow(self, 0)?;
                out.push(&v);
                at = 1;
                continue;
            }
            let end = if pending {
                rows.min(at.saturating_add(FIRST))
            } else {
                rows
            };
            let used = match &way {
                Way::Compiled(each) => {
                    // a cell that is an error stays as it is, whether the function reads it or not
                    let mut used = vec![matches!(input, Input::Cell); cols.len()];
                    std::iter::once(&each.node)
                        .chain(&each.locals)
                        .for_each(|n| reads(n, &mut used));
                    used
                }
                Way::Carried(_, used) => used.clone(),
            };
            ready(cols.iter().zip(&used).filter(|(_, u)| **u).map(|(c, _)| *c));
            let flat: Vec<Option<Cow<'_, Cells>>> = cols
                .iter()
                .zip(&used)
                .map(|(c, u)| if *u { c.cells() } else { None })
                .collect();
            let views: Vec<Option<View<'_>>> = flat.iter().map(|c| c.as_ref().map(|c| c.view())).collect();
            let made = match &way {
                Way::Compiled(each) => self.run_compiled(at..end, each, input, &views, keep)?,
                Way::Carried(f, _) => self.run_carried(at..end, f, input, &views, keep)?,
            };
            let Some(parts) = made else {
                break;
            };
            // mostly the evaluator's work: it does the rest alone
            let left: usize = parts
                .iter()
                .map(|p| p.odd.iter().filter(|(.., made)| made.is_none()).count())
                .sum();
            let mostly_slow = left.saturating_mul(2) > end.saturating_sub(at);
            self.join_blocks(parts, &mut out, slow)?;
            at = end;
            if mostly_slow {
                break;
            }
        }
        for row in at..rows {
            out.push(&slow(self, row)?);
        }
        Ok(out.finish())
    }
}

/// How the workers run a function.
enum Way {
    Compiled(Each),
    /// By an evaluator of theirs, and the columns it may read.
    Carried(Box<Carried>, Vec<bool>),
}

/// Whether `row` of a column has no cell.
fn is_odd(v: Option<&Option<View<'_>>>, row: usize) -> bool {
    v.copied().flatten().is_none_or(|v| v.tag(row) == tag::ODD)
}

/// `c`, which a filter's condition (`keep`) may be: true, false or null.
fn kept(c: Cell<'_>, keep: bool) -> Result<Cell<'_>, Stop> {
    match c {
        Cell::Logical(_) | Cell::Null => Ok(c),
        _ if keep => Err(Slow),
        c => Ok(c),
    }
}

/// Marks the columns `n` reads.
fn reads(n: &Node, used: &mut [bool]) {
    match n {
        Node::Read(c, _) => {
            if let Some(u) = used.get_mut(*c) {
                *u = true;
            }
        }
        // a binding is marked with the others
        Node::Blank(..) => used.fill(true),
        Node::Const(_) | Node::Made(..) | Node::Slow | Node::Missing | Node::Local(_) | Node::Record(_) => {}
        Node::If(p) => p.iter().for_each(|n| reads(n, used)),
        Node::Unary(_, x) | Node::Let(x) | Node::Among(_, x) | Node::Typed(x, ..) => reads(x, used),
        Node::Part(x, ..) | Node::Apply(_, x) => reads(x, used),
        Node::Binary(_, p) | Node::Try(p) | Node::Item(p, _) => p.iter().for_each(|n| reads(n, used)),
        Node::Call(_, args, _) | Node::List(args) => args.iter().for_each(|n| reads(n, used)),
    }
}

/// The columns of `t` whose value the row function `f` may read; `None`: any.
///
/// A row left to the evaluator is given to `f` as a record; a field `f` cannot read is null in it,
/// so that the texts of the others are not copied for nothing.
pub(crate) fn fields_read(f: &Value, t: &Table) -> Option<Vec<bool>> {
    let Value::Function(func) = f else { return None };
    let Func::Closure { params, body, .. } = &**func else {
        return None;
    };
    let [p] = params.as_slice() else { return None };
    let mut used = vec![false; t.columns.len()];
    fields_of(body, &p.name, t, &mut used).then_some(used)
}

/// Marks the fields `e` reads of the record named `param`; `false` when it may use the record
/// otherwise. A name bound again inside `e` is taken for the parameter: more is marked, never less.
fn fields_of(e: &Expr, param: &str, t: &Table, used: &mut [bool]) -> bool {
    let mut all = |xs: Vec<&Expr>| xs.into_iter().all(|x| fields_of(x, param, t, used));
    match e {
        Expr::Field(of, name, opt) if matches!(&**of, Expr::Ident(p) if **p == *param) => {
            match t.index(name).and_then(|i| used.get_mut(i)) {
                Some(u) => {
                    *u = true;
                    true
                }
                // the error of a missing field holds the whole record
                None => *opt,
            }
        }
        Expr::Ident(name) | Expr::Inclusive(name) => **name != *param && !name.starts_with('#'),
        Expr::Const(_) | Expr::NotImplemented | Expr::StepCycle => true,
        Expr::If(a, b, c) => all(vec![&**a, &**b, &**c]),
        Expr::Unary(_, x) | Expr::Error(x) | Expr::Field(x, _, _) | Expr::Project(x, _, _) => all(vec![&**x]),
        Expr::HidesOwnName(x) | Expr::Is(x, _) | Expr::As(x, _) => all(vec![&**x]),
        Expr::Binary(_, a, b) | Expr::Item(a, b, _) => all(vec![&**a, &**b]),
        Expr::Try(x, Handler::Otherwise(o)) => all(vec![&**x, &**o]),
        Expr::Let(bindings, body) => {
            all(bindings.iter().map(|(_, x)| &**x).collect()) && fields_of(body, param, t, used)
        }
        Expr::Call(f, args) => all(std::iter::once(&**f).chain(args).collect()),
        Expr::List(items) => items.iter().all(|i| match i {
            ListItem::One(x) => all(vec![x]),
            ListItem::Range(a, b) => all(vec![a, b]),
        }),
        _ => false,
    }
}

/// Row `row` of `t` as the record a row function is given, only the fields `used` marks read.
pub(crate) fn row_of(t: &Table, names: &Rc<Vec<Rc<str>>>, used: Option<&[bool]>, row: usize) -> Value {
    Value::Record(Rc::new(Record {
        names: Rc::clone(names),
        view_error: false,
        ty: None,
        values: t.rows.row_of(row, used).into(),
    }))
}
