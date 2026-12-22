//! Row functions compiled once and run over blocks of rows on the scan pool (G248;
//! docs/formats/data-sources.md, *Steps by blocks*).
//!
//! Role: evaluate m-expression (fast-path)
//!
//! A function of a row (`each [Amount] * [Qty]`) or of a cell (`each Text.Trim(_)`, `Text.Upper`)
//! made of field reads, literals, scalar names already evaluated, operators, `if`, `let`,
//! `try … otherwise`, `is`, `as`, `List.Contains` of a known list and the pure library functions of
//! [`PURE`] becomes a [`Node`] tree, which the workers run over the table's columns ([`Cells`]).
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

use super::{BinOp, Env, Expr, Func, Interp, Slot, UnOp, Value, cmp_text, kind_conforms, lib};
use crate::SourceOptions;
use crate::m::ast::{Bindings, Handler, ListItem, TypeExpr};
use crate::m::cols::{Builder, Cell, Cells, Col, Cols, Joined, NONE, View, tag};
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
    "Number.From",
    "Number.IntegerDivide",
    "Number.IsEven",
    "Number.IsNaN",
    "Number.IsOdd",
    "Number.Mod",
    "Number.Power",
    "Number.Round",
    "Number.RoundAwayFromZero",
    "Number.RoundDown",
    "Number.RoundTowardZero",
    "Number.RoundUp",
    "Number.Sign",
    "Number.Sqrt",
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
    "Time.Hour",
    "Time.Minute",
    "Time.Second",
];

/// Why a worker has no value of an expression.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Stop {
    /// The row is left to the evaluator.
    Slow,
    /// The evaluator raises an error here: a `try` around it catches it, or the row is left to the
    /// evaluator, whose error it is.
    Raised,
}

use Stop::{Raised, Slow};

/// A compiled expression. Each node counts the steps the evaluator counts for it.
enum Node {
    /// The cell of an input column, and the steps of reading it.
    Read(usize, u64),
    Const(Cell<'static>),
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
    /// `try … otherwise …`
    Try(Box<[Node; 2]>),
    /// `List.Contains` of the list.
    Among(Box<Among>, Box<Node>),
    /// `is` (`false`) or `as` (`true`) of a type.
    Typed(Box<Node>, Type, bool),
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
}

impl<'a> Compiler<'a> {
    /// `e` compiled; `None` when some part of it has no compiled form.
    fn node(&mut self, e: &'a Expr) -> Option<Node> {
        self.depth += 1;
        self.reaches(self.depth)?;
        let n = self.inner(e);
        self.depth -= 1;
        n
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
                _ => return None,
            },
            Expr::If(c, t, f) => Node::If(Box::new([self.node(c)?, self.node(t)?, self.node(f)?])),
            Expr::Unary(op, x) => Node::Unary(*op, Box::new(self.node(x)?)),
            Expr::Binary(op, a, b) => Node::Binary(*op, Box::new([self.node(a)?, self.node(b)?])),
            Expr::Call(f, args) => {
                let Expr::Ident(name) = &**f else { return None };
                if let [list, x] = args.as_slice()
                    && self.library(name).is_some_and(|b| b.name == "List.Contains")
                {
                    return self.among(list, x);
                }
                let b = self.library(name).and_then(|b| pure(self.interp, b.name))?;
                let args = args.iter().map(|a| self.node(a)).collect::<Option<Vec<_>>>()?;
                if args.len() < b.min || args.len() > b.max {
                    Node::Slow
                } else {
                    Node::Call(b, args, true)
                }
            }
            Expr::Let(bindings, body) => {
                let outer = self.scope.len();
                self.bind(bindings);
                let body = self.node(body);
                self.scope.truncate(outer);
                Node::Let(Box::new(body?))
            }
            Expr::Try(x, Handler::Otherwise(o)) => Node::Try(Box::new([self.node(x)?, self.node(o)?])),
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
        let b = self.scope.get_mut(i)?;
        match b.state {
            Bound::Done(place, deeper) => {
                self.reaches(self.depth.saturating_add(deeper))?;
                return Some(Node::Local(place));
            }
            Bound::Busy => return None,
            Bound::Unread => b.state = Bound::Busy,
        }
        let (expr, end) = (b.expr, b.end);
        // the names of the `let`s inside its own are not its expression's
        let inside = self.scope.split_off(end);
        let around = std::mem::replace(&mut self.deepest, self.depth);
        let made = self.node(expr);
        let deeper = self.deepest.saturating_sub(self.depth);
        self.deepest = self.deepest.max(around);
        self.scope.extend(inside);
        self.locals.push(made?);
        let place = self.locals.len().saturating_sub(1);
        self.scope.get_mut(i)?.state = Bound::Done(place, deeper);
        Some(Node::Local(place))
    }

    /// `List.Contains(list, x)`: `list` is made of literals, or a name whose value is a list already
    /// evaluated.
    fn among(&mut self, list: &'a Expr, x: &'a Expr) -> Option<Node> {
        let list = match list {
            Expr::Ident(name) if !self.is_ours(name) => match self.known(name)? {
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

    /// What `name`, which the function does not bind, is bound to; `None`: nothing.
    fn known(&self, name: &str) -> Option<Known> {
        let bound = match Interp::bound(self.env, name, false) {
            Ok(b) => Some(b),
            Err(true) => return Some(Known::Other),
            Err(false) => self.interp.globals.clone().and_then(|g| {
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

    /// A name the function does not bind: a scalar step, query or parameter already evaluated, or
    /// a constant of the library.
    fn name(&mut self, name: &str) -> Option<Node> {
        let v = match self.known(name) {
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

    /// The library function `name` is, when nothing in scope has that name.
    fn library(&self, name: &str) -> Option<&'static lib::Builtin> {
        library(self.interp, self.env, name).filter(|_| !self.is_ours(name))
    }
}

/// What a name bound outside the function is.
enum Known {
    Value(Value),
    /// Not evaluated yet.
    Pending,
    /// What only the evaluator reads.
    Other,
}

/// Whether nothing in `env` nor among the queries has the name `name`.
fn unbound(interp: &Interp, env: &Env, name: &str) -> bool {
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

fn pure(interp: &Interp, name: &str) -> Option<&'static lib::Builtin> {
    PURE.binary_search(&name).ok().and_then(|_| interp.builtin(name))
}

/// `f` compiled; `None` when it has no compiled form.
fn compile(interp: &mut Interp, f: &Value, input: Input<'_>) -> Option<Each> {
    let Value::Function(func) = f else { return None };
    match (&**func, input) {
        (Func::Builtin(b), Input::Cell) => {
            let b = pure(interp, b.name).filter(|b| b.min <= 1 && b.max >= 1)?;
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
        let i = self.interp();
        let before = i.steps;
        let v = f(i);
        let steps = i.steps.saturating_sub(before);
        self.steps = self.steps.saturating_add(steps);
        match v {
            Ok(v) => Cell::of(&v).map(Cell::into_owned).ok_or(Slow),
            Err(Flow::Err(_)) => Err(Raised),
            Err(Flow::Fatal(_)) => Err(Slow),
        }
    }

    fn eval<'c>(&mut self, n: &'c Node, row: &mut Row<'c, '_>) -> Result<Cell<'c>, Stop> {
        self.steps += match n {
            Node::Read(_, steps) => *steps,
            // the call and the name, or none of them
            Node::Call(_, _, named) => u64::from(*named) * 2,
            Node::Among(list, _) => list.steps.saturating_add(2),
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
            Node::Const(c) => Ok(borrowed(c)),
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
                let mut vals = Vec::with_capacity(b.max);
                for a in args {
                    vals.push(self.eval(a, row)?.value());
                }
                vals.resize(b.max, Value::Null);
                self.steps += u64::from(*named);
                self.general(|i| {
                    lib::check_args(b, &vals)?;
                    (b.f)(i, &vals)
                })
            }
            Node::Let(body) => self.eval(body, row),
            Node::Local(i) => {
                if let Some(Some(done)) = row.done.get(*i) {
                    return done.clone();
                }
                let made = self.eval(row.locals.get(*i).ok_or(Slow)?, row);
                row.done.resize_with(row.locals.len(), || None);
                if let Some(d) = row.done.get_mut(*i) {
                    *d = Some(made.clone());
                }
                made
            }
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
    /// The rows left to the evaluator, and the steps counted before each.
    slow: Vec<(usize, u64)>,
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

    /// The steps counted so far.
    pub(crate) fn steps(&self) -> u64 {
        self.steps
    }

    /// Whether [`Self::each_column`] runs the function `f` of a cell on the workers.
    pub(crate) fn runs_by_blocks(&mut self, f: &Value) -> bool {
        compile(self, f, Input::Cell).is_some()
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

    /// `kernel` over `rows`, on the pool; `None` when a worker failed.
    fn run_blocks(&mut self, rows: Range<usize>, kernel: Kernel<'_>) -> Res<Option<Vec<Part>>> {
        let (culture, limits) = (&self.culture, self.limits);
        let (deadline, cancel) = (self.deadline, self.cancel.as_ref());
        let parts = pool::map(rows.len().div_ceil(BLOCK), |block| {
            let from = rows.start.saturating_add(block.saturating_mul(BLOCK));
            let to = from.saturating_add(BLOCK).min(rows.end);
            let mut w = Worker {
                culture,
                limits,
                interp: None,
                steps: 0,
                buf: String::new(),
            };
            let mut p = Part {
                cells: Builder::with_capacity(to.saturating_sub(from)),
                slow: Vec::new(),
                steps: 0,
            };
            if deadline.is_some_and(|d| std::time::Instant::now() > d)
                || cancel.is_some_and(super::reuse::Cancel::is_raised)
            {
                // the caller stops there too
                return p;
            }
            for row in from..to {
                let before = w.steps;
                if !kernel(&mut w, row).is_ok_and(|c| p.cells.push(&c)) {
                    w.steps = before;
                    p.slow.push((row, before));
                    p.cells.push_odd(0);
                }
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
        for p in parts {
            let mut counted = 0;
            let mut left = Vec::with_capacity(p.slow.len());
            for &(row, steps) in &p.slow {
                self.tick(steps.saturating_sub(counted))?;
                counted = steps;
                left.push(slow(self, row)?);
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
        match self.run_blocks(0..rows, kernel)? {
            Some(parts) => self.join_blocks(parts, &mut out, slow)?,
            None => {
                for row in 0..rows {
                    out.push(&slow(self, row)?);
                }
            }
        }
        Ok(out.finish())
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
            let Some(each) = compile(self, f, input) else {
                break;
            };
            // the evaluator's first row evaluates the names it reads: the others find them done
            if each.pending && at == 0 {
                let v = slow(self, 0)?;
                out.push(&v);
                at = 1;
                continue;
            }
            let end = if each.pending {
                rows.min(at.saturating_add(FIRST))
            } else {
                rows
            };
            // a cell that is an error stays as it is, whether the function reads it or not
            let cell = matches!(input, Input::Cell);
            let mut used = vec![cell; cols.len()];
            std::iter::once(&each.node)
                .chain(&each.locals)
                .for_each(|n| reads(n, &mut used));
            let flat: Vec<Option<Cow<'_, Cells>>> = cols
                .iter()
                .zip(&used)
                .map(|(c, u)| if *u { c.cells() } else { None })
                .collect();
            let views: Vec<Option<View<'_>>> = flat.iter().map(|c| c.as_ref().map(|c| c.view())).collect();
            // what the evaluator counts beside the expression: the row, and calling the function
            let kernel = |w: &mut Worker<'_>, row: usize| {
                w.steps += 2;
                if cell
                    && views
                        .first()
                        .copied()
                        .flatten()
                        .is_none_or(|c| c.tag(row) == tag::ODD)
                {
                    return Err(Slow);
                }
                let mut row = Row {
                    cols: &views,
                    at: row,
                    locals: &each.locals,
                    done: Vec::new(),
                };
                match w.eval(&each.node, &mut row)? {
                    c @ (Cell::Logical(_) | Cell::Null) => Ok(c),
                    _ if keep => Err(Slow),
                    c => Ok(c),
                }
            };
            let Some(parts) = self.run_blocks(at..end, &kernel)? else {
                break;
            };
            // mostly the evaluator's work: it does the rest alone
            let left: usize = parts.iter().map(|p| p.slow.len()).sum();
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

/// Marks the columns `n` reads.
fn reads(n: &Node, used: &mut [bool]) {
    match n {
        Node::Read(c, _) => {
            if let Some(u) = used.get_mut(*c) {
                *u = true;
            }
        }
        // a binding is marked with the others
        Node::Const(_) | Node::Slow | Node::Missing | Node::Local(_) => {}
        Node::If(p) => p.iter().for_each(|n| reads(n, used)),
        Node::Unary(_, x) | Node::Let(x) | Node::Among(_, x) | Node::Typed(x, ..) => reads(x, used),
        Node::Binary(_, p) | Node::Try(p) => p.iter().for_each(|n| reads(n, used)),
        Node::Call(_, args, _) => args.iter().for_each(|n| reads(n, used)),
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
        Expr::Field(of, name, _) if matches!(&**of, Expr::Ident(p) if **p == *param) => {
            if let Some(u) = t.index(name).and_then(|i| used.get_mut(i)) {
                *u = true;
            }
            true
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
        values: t.rows.row_of(row, used),
    }))
}
