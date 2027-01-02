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

mod loops;

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use bicraft_scan::pool;

use loops::{Filter, Loop, Within};

use super::carried::{Carried, DEEPER, Got, Own, Plain, reads_nothing_else};
use super::{BinOp, Env, Expr, Func, Interp, Slot, UnOp, Value, cmp_text, kind_conforms, lib};
use crate::SourceOptions;
use crate::m::ast::{Bindings, Handler, ListItem, TypeExpr};
use crate::m::cols::{Builder, Cell, Cells, Col, Cols, Hits, Joined, NONE, Rows, View, ready, tag};
use crate::m::convert::CultureInfo;
use crate::m::fields::{Fields, Making};
use crate::m::value::{Flow, Kind, Record, Res, Table};

/// Rows of a block: what a worker takes at a time, and between two looks at the deadline (tiny in
/// tests, so that small tables have many).
#[cfg(not(test))]
pub(crate) const BLOCK: usize = 1 << 14;
#[cfg(test)]
pub(crate) const BLOCK: usize = 7;
/// Most rows run before a name not evaluated yet is looked at again, and how many are the first time: a
/// row that reads it is the evaluator's, and the next ones may find it done.
const FIRST: usize = 4 * BLOCK;
const FIRST_LOOK: usize = FIRST / 256 + 1;
/// Rows of a block of a function carried to the workers ([`Carried`]), each of which takes the
/// evaluator's time.
pub(crate) const CARRIED_BLOCK: usize = if cfg!(test) { BLOCK } else { 1 << 10 };
/// Fewest rows a function is carried for.
pub(crate) const CARRIED_MIN: usize = if cfg!(test) { 1 } else { 1 << 10 };

/// The steps of a call of `Record.Field` beside those of the name: the call, its function, calling it, and the row.
const PICKED: u64 = 4;

/// The library functions run by the workers: a scalar of scalars, that reads nothing but its
/// arguments, the culture and the limits.
const PURE: &[&str] = &[
    "#date",
    "#datetime",
    "#duration",
    "#time",
    "Character.FromNumber",
    "Character.ToNumber",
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
    "DateTime.ToText",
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
    "Text.Insert",
    "Text.Length",
    "Text.Lower",
    "Text.Middle",
    "Text.PadEnd",
    "Text.PadStart",
    "Text.PositionOf",
    "Text.Proper",
    "Text.Range",
    "Text.Remove",
    "Text.RemoveRange",
    "Text.Repeat",
    "Text.Replace",
    "Text.ReplaceRange",
    "Text.Reverse",
    "Text.Select",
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
    "List.Accumulate",
    "List.AllTrue",
    "List.AnyTrue",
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
    "List.Select",
    "List.Skip",
    "List.Transform",
    "Text.Split",
    "Text.SplitAny",
    "Text.ToList",
];

/// The library functions of a table run by the workers, on rows of a table of the query.
const OF_TABLE: &[&str] = &["Table.IsEmpty", "Table.RowCount"];

/// The library functions that give a cell to literals alone: they read the clock, which one evaluation
/// reads once.
const OF_LITERALS: &[&str] = &["DateTime.FixedLocalNow", "DateTime.LocalNow"];

/// The library's splitters, of literals.
const SPLITTERS: &[&str] = &[
    "Splitter.SplitTextByAnyDelimiter",
    "Splitter.SplitTextByCharacterTransition",
    "Splitter.SplitTextByDelimiter",
    "Splitter.SplitTextByEachDelimiter",
    "Splitter.SplitTextByLengths",
    "Splitter.SplitTextByPositions",
    "Splitter.SplitTextByRanges",
    "Splitter.SplitTextByRepeatedLengths",
    "Splitter.SplitTextByWhitespace",
];

/// Most expressions of a row function compiled, those of the functions it calls included.
const MOST_NODES: usize = 2_000;
/// Most items of a list each worker makes again for each block.
const MOST_HELD: usize = 1_000;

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
    /// A list, a record or a function that is the same for every row: an argument. The steps of its
    /// expression.
    Held(Held, u64),
    /// The list a binding is, evaluated where a row first reads it ([`Row::lists`]): an argument too.
    Several(usize),
    /// The function held, called with a value: a list.
    Invoke(Box<Node>, Box<Node>),
    /// A function of the query: its arguments, bindings each of a type if any, then its body.
    Apply(Vec<(usize, Option<Type>)>, Box<Node>),
    /// `List.Contains` of the list, or `List.PositionOf` (`true`).
    Among(Box<Among>, Box<Node>, bool),
    /// The field of the row that this names, among its columns; with a default, which a row without that field has
    /// (`Record.Field`, `Record.FieldOrDefault`).
    Pick(HashMap<Box<str>, usize>, Box<Node>, Option<Box<Node>>),
    /// `x{i}` of a list of the query; `true`: optional.
    Nth(Vec<Cell<'static>>, Box<Node>, bool),
    /// `is` (`false`) or `as` (`true`) of a type.
    Typed(Box<Node>, Type, bool),
    /// A list gone through for the row.
    Loop(Box<Loop>),
    /// The item of a [`Loop`], given to a function of the library.
    Turn(usize),
    /// `Text.Contains` and its like, of two arguments; `true`: whatever the case.
    Within(Within, &'static lib::Builtin, Box<[Node; 2]>, bool),
    /// The rows of a table of the query a condition keeps: what a field or an item is taken of.
    Filter(Box<Filter>),
    /// The field of a table or a record that is no cell; `true`: optional.
    Field(Box<Node>, Box<str>, bool),
}

/// A value each worker makes once.
enum Held {
    Plain(Plain),
    /// What the library function gives of the literals.
    Made(&'static lib::Builtin, Vec<Cell<'static>>),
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
    /// A list.
    List,
}

/// What `is` and `as` look at of a type, and the steps of naming it.
#[derive(Clone, Copy)]
struct Type {
    kind: Kind,
    nullable: bool,
    steps: u64,
}

/// The list of a `List.Contains` or a `List.PositionOf`: where each value is first.
struct Among {
    texts: HashMap<Box<str>, u32>,
    /// By kind and bits: equal values have the same.
    others: HashMap<(u8, u64), u32>,
    len: u64,
    /// The steps of the list itself.
    steps: u64,
}

/// The kind and bits of a value that is no text; `None` for the number equal to none.
fn scalar_key(c: &Cell<'_>) -> Option<(u8, u64)> {
    let bits = match c {
        Cell::Null | Cell::Text(_) => 0,
        Cell::Logical(b) => u64::from(*b),
        Cell::Date(x) | Cell::DateTime(x) | Cell::Time(x) | Cell::Duration(x) | Cell::Utc(x) => *x as u64,
        Cell::Double(_) | Cell::Decimal(..) => match c.double()? {
            x if x.is_nan() => return None,
            0.0 => 0,
            x => x.to_bits(),
        },
    };
    Some((c.kind() as u8, bits))
}

impl Among {
    /// `None` when a value of the list is one only the evaluator compares.
    fn of<'v>(values: impl Iterator<Item = &'v Value>, steps: u64) -> Option<Self> {
        let mut out = Self {
            texts: HashMap::new(),
            others: HashMap::new(),
            len: 0,
            steps,
        };
        for v in values {
            let at = u32::try_from(out.len).ok()?;
            out.len = out.len.saturating_add(1);
            match Cell::of(v)? {
                Cell::Text(t) if out.texts.contains_key(&*t) => {}
                Cell::Text(t) => {
                    out.texts.insert(t.into(), at);
                }
                c => {
                    if let Some(key) = scalar_key(&c) {
                        out.others.entry(key).or_insert(at);
                    }
                }
            }
        }
        Some(out)
    }

    /// Where the first value equal to `c` is, as `=` compares them.
    fn place(&self, c: &Cell<'_>) -> Option<u32> {
        match c {
            Cell::Text(t) => self.texts.get(&**t).copied(),
            c => self.others.get(&scalar_key(c)?).copied(),
        }
    }

    /// Whether a value of the list is equal to `c`.
    fn has(&self, c: &Cell<'_>) -> bool {
        self.place(c).is_some()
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
    /// The function each of them is evaluated for, by its number: the row's (0) or one called for the items of a
    /// list ([`loops`]); that being compiled, and how many there are.
    owners: Vec<u32>,
    level: u32,
    levels: u32,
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
    /// The function it is evaluated for ([`Compiler::owners`]).
    level: u32,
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

/// The fields of a record or a list, their places, and the steps of what is around them.
type Parts = (Option<Rc<Vec<Rc<str>>>>, Vec<Option<usize>>, u64);

impl<'a> Compiler<'a> {
    fn new(interp: &'a mut Interp, env: &'a Env, param: &'a str, input: Input<'a>) -> Self {
        Self {
            interp,
            env,
            param,
            input,
            pending: false,
            depth: 0,
            deepest: 0,
            scope: Vec::new(),
            locals: Vec::new(),
            owners: Vec::new(),
            level: 0,
            levels: 0,
            shapes: Vec::new(),
            nodes: 0,
        }
    }

    /// One more binding, `n`; its place.
    fn local_of(&mut self, n: Node) -> usize {
        self.locals.push(n);
        self.owners.push(self.level);
        self.locals.len().saturating_sub(1)
    }

    /// The function's body `e`, when it gives a record or a list written there ([`Fielded`]).
    fn fields(&mut self, e: &'a Expr) -> Option<Parts> {
        match e {
            // its names stay bound: the record is the function's last expression
            Expr::Let(bindings, body) => self.deeper(|me| {
                me.bind(bindings);
                let (names, at, steps) = me.fields(body)?;
                Some((names, at, steps.saturating_add(1)))
            }),
            Expr::Record(_) | Expr::Try(_, Handler::None) => match self.record(e)?.1 {
                Shape::Record(fields) => {
                    let (names, at): (Vec<_>, Vec<_>) = fields.into_iter().map(|(n, p)| (n, Some(p))).unzip();
                    Some((Some(Rc::new(names)), at, 1))
                }
                Shape::Tried(place) => {
                    let names = vec![Rc::from("HasError"), Rc::from("Value")];
                    Some((Some(Rc::new(names)), vec![None, Some(place)], 1))
                }
                Shape::List => None,
            },
            Expr::List(items) => self.deeper(|me| {
                let mut at = Vec::with_capacity(items.len());
                for i in items {
                    let ListItem::One(x) = i else { return None };
                    let x = me.node(x)?;
                    at.push(Some(me.local_of(x)));
                }
                Some((None, at, 1))
            }),
            Expr::Call(f, args) => match (&**f, args.as_slice()) {
                (Expr::Ident(f), [of, changes]) if self.library(f)?.name == "Record.TransformFields" => {
                    self.deeper(|me| me.changed(of, changes))
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// `Record.TransformFields(of, changes)` of the row or of a record written there, and of a list written there of
    /// names and functions: each field is a binding, a changed one what its function gives of it.
    fn changed(&mut self, of: &'a Expr, changes: &'a Expr) -> Option<Parts> {
        let (names, mut at): (Vec<Rc<str>>, Vec<usize>) = match (of, self.input) {
            (Expr::Ident(row), Input::Row(t)) if self.is_param(row) => {
                let names = t.columns.iter().map(|c| Rc::clone(&c.name)).collect();
                let of = |i| self.local_of(Node::Read(i, 0));
                (names, (0..t.columns.len()).map(of).collect())
            }
            (Expr::Record(_), _) => match self.record(of)?.1 {
                Shape::Record(fields) => fields.into_iter().unzip(),
                _ => return None,
            },
            _ => return None,
        };
        // the call, its function, calling it, the record and the list
        let mut steps = 5u64;
        let Expr::List(items) = changes else { return None };
        let one = |i: &'a ListItem| match i {
            ListItem::One(x) => Some(x),
            ListItem::Range(..) => None,
        };
        let items = items.iter().map(one).collect::<Option<Vec<_>>>()?;
        let pairs = match items.as_slice() {
            [Expr::Const(_), _] => vec![items],
            lists => {
                steps = steps.saturating_add(lists.len() as u64);
                let pair = |x: &&'a Expr| match x {
                    Expr::List(pair) => pair.iter().map(one).collect::<Option<Vec<_>>>(),
                    _ => None,
                };
                lists.iter().map(pair).collect::<Option<Vec<_>>>()?
            }
        };
        self.reaches(self.depth.saturating_add(DEEPER))?;
        for pair in pairs {
            let [Expr::Const(Value::Text(name)), f] = pair.as_slice() else {
                return None;
            };
            let place = at.get_mut(names.iter().position(|n| n == name)?)?;
            let node = match f {
                Expr::Func(params, body) => {
                    let [p] = params.as_slice() else { return None };
                    if p.ty.is_some() {
                        return None;
                    }
                    let end = self.scope.len();
                    self.scope.push(Binding {
                        name: &p.name,
                        expr: body,
                        end,
                        state: Bound::Done(*place, 0),
                        level: self.level,
                    });
                    let body = self.node(body);
                    self.scope.truncate(end);
                    // (the node counts the name, the function and calling it)
                    Node::Apply(vec![(*place, None)], Box::new(body?))
                }
                Expr::Ident(f) => {
                    let b = self.library(f)?;
                    if !(is_pure(b.name) && b.min <= 1 && b.max >= 1) {
                        return None;
                    }
                    // the name, the function and calling it
                    steps = steps.saturating_add(3);
                    Node::Call(b, vec![Node::Turn(*place)], false)
                }
                _ => return None,
            };
            *place = self.local_of(node);
        }
        Some((Some(Rc::new(names)), at.into_iter().map(Some).collect(), steps))
    }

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
        if self.is_same(e) {
            return self.deeper(|me| me.held(e));
        }
        if self.is_of_rows(e) {
            return self.of_rows(e);
        }
        match e {
            Expr::Ident(name) => match self.scope.iter().rposition(|b| *b.name == **name) {
                Some(i) if self.is_several(i) => self.deeper(|me| me.place(i).map(Node::Several)),
                _ => self.node(e),
            },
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
                // a splitter of literals
                Expr::Call(by, of) => match (&**by, args.as_slice()) {
                    (Expr::Ident(name), [x])
                        if self.library(name).is_some_and(|b| SPLITTERS.contains(&b.name)) =>
                    {
                        self.deeper(|me| {
                            let by = me.deeper(|me| me.splitter(name, f, of))?;
                            Some(Node::Invoke(Box::new(by), Box::new(me.node(x)?)))
                        })
                    }
                    _ => None,
                },
                _ => self.node(e),
            },
            _ => self.node(e),
        }
    }

    /// Whether `e` is an argument that is the same for every row, and no cell: a list or a record of
    /// literals, a function that reads nothing of the row, a list of the query.
    fn is_same(&self, e: &Expr) -> bool {
        let literal = |e: &Expr| matches!(e, Expr::Const(_));
        match e {
            Expr::List(items) => items.iter().all(|i| match i {
                ListItem::One(x) => literal(x),
                ListItem::Range(a, b) => literal(a) && literal(b),
            }),
            Expr::Record(fields) => !fields.is_empty() && fields.iter().all(|(_, x)| literal(x)),
            Expr::Func(..) => !e.reads_name(&|n| self.is_ours(n)),
            Expr::Ident(name) if !self.is_ours(name) => {
                self.is_list(e) || self.library(name).is_some_and(|b| reads_nothing_else(b.name))
            }
            _ => false,
        }
    }

    /// The value of `e` ([`Self::is_same`]), as the workers take it.
    fn held(&mut self, e: &Expr) -> Option<Node> {
        // calling a function goes deeper than naming it
        self.reaches(self.depth.saturating_add(DEEPER))?;
        let before = self.interp.steps;
        let v = self.interp.eval(e, self.env);
        let steps = self.interp.steps.saturating_sub(before);
        self.interp.steps = before;
        let v = v.ok()?;
        let long = matches!(&v, Value::List(l) if l.len() > MOST_HELD);
        let held = Plain::of(self.interp, &v).filter(|_| !long)?;
        Some(Node::Held(Held::Plain(held), steps))
    }

    /// The splitter `call`, the library function `name` of `args`, when they are literals.
    fn splitter(&mut self, name: &str, call: &Expr, args: &'a [Expr]) -> Option<Node> {
        let b = self.library(name)?;
        let mut literals = Vec::with_capacity(args.len());
        for a in args {
            let Node::Const(c) = self.node(a)? else {
                return None;
            };
            literals.push(c);
        }
        let before = self.interp.steps;
        let v = self.interp.eval(call, self.env);
        let steps = self.interp.steps.saturating_sub(before);
        self.interp.steps = before;
        matches!(v, Ok(Value::Function(_))).then_some(Node::Held(Held::Made(b, literals), steps))
    }

    /// Whether the binding at place `i` of the scope is a list.
    fn is_several(&self, i: usize) -> bool {
        let Some(b) = self.scope.get(i) else { return false };
        match b.state {
            Bound::Done(place, _) => self
                .shapes
                .iter()
                .any(|(p, s)| *p == place && matches!(s, Shape::List)),
            Bound::Unread => self.gives_list(b.expr),
            Bound::Busy | Bound::Error => false,
        }
    }

    /// Whether `e` can only give a list.
    fn gives_list(&self, e: &Expr) -> bool {
        match e {
            Expr::List(_) => true,
            Expr::Call(f, _) => match &**f {
                Expr::Ident(name) => self.library(name).is_some_and(|b| listed(TO_LIST, b.name)),
                Expr::Call(by, _) => matches!(&**by, Expr::Ident(name)
                    if self.library(name).is_some_and(|b| SPLITTERS.contains(&b.name))),
                _ => false,
            },
            _ => false,
        }
    }

    /// The library function `name` called with `args`.
    fn call(&mut self, name: &str, args: &'a [Expr]) -> Option<Node> {
        let b = self.library(name)?;
        if let Some(n) = self.within_any_case(b, args) {
            return Some(n);
        }
        if let Some(n) = self.looped(b, args) {
            return Some(n);
        }
        let literals = listed(OF_LITERALS, b.name);
        let args = if literals {
            args.iter().map(|a| self.node(a)).collect::<Option<Vec<_>>>()?
        } else if [PURE, OF_LIST, TO_LIST].iter().any(|names| listed(names, b.name))
            || (listed(OF_TABLE, b.name) && args.first().is_some_and(|a| self.is_of_rows(a)))
        {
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
            None => Some(match (Within::of(b.name), <[Node; 2]>::try_from(args)) {
                (Some(how), Ok(args)) => Node::Within(how, b, Box::new(args), false),
                (_, Ok(args)) => Node::Call(b, args.into(), true),
                (_, Err(args)) => Node::Call(b, args, true),
            }),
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

    /// The field of the row that `args` name ([`Node::Pick`]); `None`: of another record.
    fn picked(&mut self, b: &lib::Builtin, args: &'a [Expr]) -> Option<Node> {
        let Input::Row(t) = self.input else { return None };
        let (of, name, default) = match (b.name, args) {
            ("Record.Field", [of, name]) => (of, name, None),
            ("Record.FieldOrDefault", [of, name, default]) => (of, name, Some(default)),
            _ => return None,
        };
        if !matches!(of, Expr::Ident(row) if self.is_param(row)) {
            return None;
        }
        let name = self.node(name)?;
        let default = match default {
            Some(d) => Some(self.node(d)?),
            None => None,
        };
        let steps = match &name {
            Node::Const(_) => 1,
            Node::Made(_, steps) => *steps,
            _ => 0,
        };
        // the same name for every row: a column
        if let (Node::Const(Cell::Text(n)) | Node::Made(Cell::Text(n), _), None) = (&name, &default) {
            return Some(match t.index(n) {
                Some(i) => Node::Read(i, steps.saturating_add(PICKED)),
                None => Node::Slow,
            });
        }
        let columns = t.columns.iter().enumerate();
        let columns = columns.map(|(i, c)| (Box::from(&*c.name), i)).collect();
        Some(Node::Pick(columns, Box::new(name), default.map(Box::new)))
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
            given.push((self.local_of(a), ty));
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
                    level: self.level,
                })
                .collect(),
            locals: std::mem::take(&mut self.locals),
            owners: std::mem::take(&mut self.owners),
            level: self.level,
            levels: self.levels,
            shapes: std::mem::take(&mut self.shapes),
            nodes: self.nodes,
        };
        let made = inside.node(body);
        (self.pending, self.deepest, self.nodes) = (inside.pending, inside.deepest, inside.nodes);
        self.levels = inside.levels;
        (self.locals, self.owners, self.shapes) = (inside.locals, inside.owners, inside.shapes);
        Some(Node::Apply(given, Box::new(made?)))
    }

    /// `e` when it is a record written there or a `try` without a handler, and what its bindings are.
    fn record(&mut self, e: &'a Expr) -> Option<(Node, Shape)> {
        self.deeper(|me| match e {
            Expr::Try(x, Handler::None) => {
                let x = me.node(x)?;
                let place = me.local_of(x);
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

    /// The field `name` of the record `of`, a name the function does not bind: a row of the function around
    /// it, a record of parameters.
    fn outside(&mut self, of: &str, name: &str, opt: bool) -> Option<Node> {
        let r = match self.plain(of)? {
            Known::Value(Value::Record(r)) => r,
            Known::Pending => {
                self.pending = true;
                return Some(Node::Slow);
            }
            _ => return None,
        };
        Some(match r.get(name) {
            // the field and the name
            Some(v) => Node::Made(Cell::of(v)?.into_owned(), 2),
            None if opt => Node::Missing,
            None => Node::Slow,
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
            Expr::Ident(n) if !self.is_ours(n) => return self.outside(n, name, opt),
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
            Shape::List => return None,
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
        if self.is_cell_of_rows(e) {
            return self.of_rows(e);
        }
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
            Expr::Item(x, i, opt) if self.is_list(x) => {
                let Expr::Ident(name) = &**x else { return None };
                let Known::Value(Value::List(l)) = self.plain(name)? else {
                    return None;
                };
                self.has_room(l.len())?;
                let cells = l.iter().map(|v| Cell::of(v).map(Cell::into_owned));
                Node::Nth(cells.collect::<Option<_>>()?, Box::new(self.node(i)?), *opt)
            }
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
                    && let place = b.name == "List.PositionOf"
                    && (place || b.name == "List.Contains")
                    && let Some(n) = self.among(list, x, place)
                {
                    return Some(n);
                }
                if let Some(n) = self.picked(b, args) {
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
                        level: self.level,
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
        let level = self.level;
        self.scope.extend(bindings.iter().map(|(name, expr)| Binding {
            name,
            expr,
            end,
            state: Bound::Unread,
            level,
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
        // it is evaluated once for the function that binds it
        let here = std::mem::replace(&mut self.level, b.level);
        // the names of the `let`s inside its own are not its expression's
        let inside = self.scope.split_off(end);
        let around = std::mem::replace(&mut self.deepest, self.depth);
        let (made, shape) = match expr {
            Expr::Record(_) | Expr::Try(_, Handler::None) => match self.record(expr) {
                Some((node, shape)) => (Some(node), Some(shape)),
                None => (None, None),
            },
            _ if self.gives_list(expr) => (self.arg(expr), Some(Shape::List)),
            _ => (self.node(expr), None),
        };
        let deeper = self.deepest.saturating_sub(self.depth);
        self.deepest = self.deepest.max(around);
        self.scope.extend(inside);
        let place = made.map(|made| self.local_of(made));
        self.level = here;
        let place = place?;
        self.scope.get_mut(i)?.state = Bound::Done(place, deeper);
        self.shapes.extend(shape.map(|s| (place, s)));
        Some(place)
    }

    /// `List.Contains(list, x)`: `list` is made of literals, or a name whose value is a list already
    /// evaluated.
    fn among(&mut self, list: &'a Expr, x: &'a Expr, place: bool) -> Option<Node> {
        let list = match list {
            // a column of a table of the query
            Expr::Field(of, name, _) => {
                let Expr::Ident(of) = &**of else { return None };
                if self.is_ours(of) {
                    return None;
                }
                let t = match self.plain(of)? {
                    Known::Value(Value::Table(t)) => t,
                    Known::Value(Value::Lazy(l)) => Rc::clone(l.read()?),
                    Known::Pending => {
                        self.pending = true;
                        return Some(Node::Slow);
                    }
                    _ => return None,
                };
                let (c, rows) = (t.index(name)?, t.rows.len());
                self.reaches(self.depth.saturating_add(2))?;
                self.has_room(rows.saturating_mul(2))?;
                // the field, the table's name, and its rows
                let values: Vec<Value> = (0..rows).map(|row| t.rows.value(row, c)).collect();
                Among::of(values.iter(), (rows as u64).saturating_add(2))?
            }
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
        Some(Node::Among(Box::new(list), Box::new(self.node(x)?), place))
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

    /// `None` when `n` values more do not fit in the memory given: the evaluator, which copies none, goes on.
    fn has_room(&self, n: usize) -> Option<()> {
        self.interp
            .check_room(n.saturating_mul(size_of::<Cell<'static>>()))
            .ok()
    }

    /// Whether `e` is the name of a list of the query, already evaluated.
    fn is_list(&self, e: &Expr) -> bool {
        matches!(e, Expr::Ident(n) if !self.is_ours(n)
            && matches!(self.plain(n), Some(Known::Value(Value::List(_)))))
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
        // a kept step table is taken out by the first row that reads it
        Some(Slot::Pending(_) | Slot::Kept(_)) => Known::Pending,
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

/// Whether the library function `name` gives a value of values, and reads nothing but them, the culture and the limits.
pub(crate) fn is_pure(name: &str) -> bool {
    listed(PURE, name)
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
            let mut c = Compiler::new(interp, env, &p.name, input);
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

/// A function that writes a record or a list there, compiled: what its row's value is made of.
struct Fielded {
    each: Each,
    /// The record's fields; `None`: a list.
    names: Option<Rc<Vec<Rc<str>>>>,
    /// The binding of each, among [`Each::locals`]; `None`: whether a `try` raised an error, which it did not.
    at: Vec<Option<usize>>,
    /// The steps of the expressions around them.
    steps: u64,
    /// The function has no compiled form: the workers call it, and take the records it gives apart.
    called: bool,
}

impl Fielded {
    /// A function that gave the record `v`.
    fn like(v: &Value) -> Option<Self> {
        let Value::Record(r) = v else { return None };
        (r.ty.is_none() && !r.view_error && !r.names.is_empty()).then(|| Self {
            each: Each {
                node: Node::Const(Cell::Null),
                locals: Vec::new(),
                pending: false,
            },
            names: Some(Rc::clone(&r.names)),
            at: vec![None; r.names.len()],
            steps: 0,
            called: true,
        })
    }
}

/// [`compile`] of a function that gives a record or a list written there (after a `let`, or that of a
/// `try`); `None`: of any other.
fn compile_fields(interp: &mut Interp, f: &Value, input: Input<'_>) -> Option<Fielded> {
    let Value::Function(func) = f else { return None };
    let Func::Closure { params, body, env } = &**func else {
        return None;
    };
    let [p] = params.as_slice() else { return None };
    if p.ty.is_some() {
        return None;
    }
    let mut c = Compiler::new(interp, env, &p.name, input);
    let (names, at, steps) = c.fields(body)?;
    Some(Fielded {
        each: Each {
            node: Node::Const(Cell::Null),
            locals: c.locals,
            pending: c.pending,
        },
        names,
        at,
        steps,
        called: false,
    })
}

/// Whether the workers write the records `f` gives of the rows of `t` field by field.
#[cfg(test)]
pub(in crate::m) fn gives_fields(interp: &mut Interp, f: &Value, t: &Table) -> bool {
    compile_fields(interp, f, Input::Row(t)).is_some()
}

/// The row a compiled function is run on.
struct Row<'c, 'r> {
    cols: &'r [Option<View<'c>>],
    at: usize,
    locals: &'c [Node],
    /// The bindings that are lists, read so far.
    lists: Vec<(usize, Result<Value, Stop>)>,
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
    /// The right tables of the joins the rows hold, once one was read.
    tables: Vec<Value>,
    /// The values of the [`Held`] read so far, by where they are.
    held: Vec<(*const Held, Value)>,
    /// Those of the tables the rows look up ([`Filter`]).
    shared: Vec<(*const Plain, Value)>,
    /// The names of the table's columns, once a row was made a record.
    names: Option<Rc<Vec<Rc<str>>>>,
    /// The value of a row that has no cell ([`Stop::Other`]).
    other: Option<Plain>,
    /// The evaluator's steps counted for the current block.
    pub steps: u64,
    /// Text a conversion rewrites.
    pub buf: String,
}

impl<'a> Worker<'a> {
    fn new(culture: &'a CultureInfo, limits: crate::Limits) -> Self {
        Self {
            culture,
            limits,
            interp: None,
            own: None,
            tables: Vec::new(),
            held: Vec::new(),
            shared: Vec::new(),
            names: None,
            other: None,
            steps: 0,
            buf: String::new(),
        }
    }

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

    /// `f` called with row `row` of `of`: a record, or the cell.
    fn row_by(&mut self, f: &Carried, of: &Reading<'_>, row: usize) -> Result<Cell<'static>, Stop> {
        self.steps += 1;
        if of.views.iter().any(|v| v.is_some() && is_odd(Some(v), row)) {
            return Err(Slow);
        }
        let value = |v: &Option<View<'_>>| v.and_then(|v| v.cell(row)).map_or(Value::Null, |c| c.value());
        let mut values: Vec<Value> = of.views.iter().map(value).collect();
        for (place, (i, right, hits)) in of.joined.iter().enumerate() {
            if self.tables.len() <= place {
                self.tables.push(right.value());
            }
            let (Some(Value::Table(right)), Some(v)) = (self.tables.get(place), values.get_mut(*i)) else {
                return Err(Slow);
            };
            *v = Value::table(rows_of(right, hits.of(row)));
        }
        let arg = match &of.names {
            None => values.pop().ok_or(Slow)?,
            Some(names) => self.record(names, values),
        };
        self.carried(f, vec![arg])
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
            Node::Held(held, steps) => {
                self.steps = self.steps.saturating_add(*steps);
                self.held(held)
            }
            Node::Several(i) => {
                self.steps = self.steps.saturating_add(1);
                if let Some((_, v)) = row.lists.iter().find(|(p, _)| p == i) {
                    return v.clone();
                }
                let v = self.arg(row.locals.get(*i).ok_or(Slow)?, row);
                row.lists.push((*i, v.clone()));
                v
            }
            Node::Invoke(by, x) => {
                self.steps = self.steps.saturating_add(1);
                let by = self.arg(by, row)?;
                let x = self.eval(x, row)?.value();
                self.any(|i| i.call(&by, vec![x]))
            }
            Node::Filter(f) => {
                // (its expression)
                self.steps = self.steps.saturating_add(1);
                self.filtered(f, row)
            }
            Node::Field(of, name, opt) => {
                self.steps = self.steps.saturating_add(1);
                if let Some(v) = self.column_kept(of, name, row)? {
                    return Ok(v);
                }
                let of = self.arg(of, row)?;
                self.any(|i| i.field(&of, name, *opt))
            }
            Node::Item(parts, opt) => {
                self.steps = self.steps.saturating_add(1);
                let [x, i] = &**parts;
                let x = self.arg(x, row)?;
                let i = self.eval(i, row)?.value();
                self.any(|interp| interp.item(&x, &i, *opt))
            }
            n => self.eval(n, row).map(|c| c.value()),
        }
    }

    /// The value of `p`, made the first time.
    fn shared(&mut self, p: &Plain) -> Value {
        let at: *const Plain = p;
        if let Some((_, v)) = self.shared.iter().find(|(q, _)| std::ptr::eq(*q, at)) {
            return v.clone();
        }
        let v = p.value();
        self.shared.push((at, v.clone()));
        v
    }

    /// The value of `held`, made the first time.
    fn held(&mut self, held: &Held) -> Result<Value, Stop> {
        let at: *const Held = held;
        if let Some((_, v)) = self.held.iter().find(|(p, _)| std::ptr::eq(*p, at)) {
            return Ok(v.clone());
        }
        let v = match held {
            Held::Plain(p) => p.value(),
            Held::Made(b, literals) => {
                let mut vals: Vec<Value> = literals.iter().map(Cell::value).collect();
                vals.resize(b.max, Value::Null);
                // the steps of making it are counted with those of its expression
                (b.f)(self.interp(), &vals).map_err(|_| Slow)?
            }
        };
        self.held.push((at, v.clone()));
        Ok(v)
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
            Node::Among(list, ..) => list.steps.saturating_add(2),
            // the item, and the name of its list
            Node::Nth(..) => 2,
            Node::Pick(..) => PICKED,
            Node::Made(_, steps) => *steps,
            Node::Blank(list, _) => list.steps,
            // counted by what evaluates them
            Node::Loop(_) | Node::Within(..) | Node::Turn(_) => 0,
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
            Node::Local(i) | Node::Turn(i) => self.binding(*i, row),
            Node::Try(parts) => {
                let [x, otherwise] = &**parts;
                match self.eval(x, row) {
                    Err(Raised) => self.eval(otherwise, row),
                    r => r,
                }
            }
            Node::Among(list, x, place) => {
                let x = self.eval(x, row)?;
                // calling the function, and the values it goes through
                self.steps = self.steps.saturating_add(1).saturating_add(list.len);
                let at = list.place(&x);
                Ok(match place {
                    true => Cell::Double(at.map_or(-1.0, f64::from)),
                    false => Cell::Logical(at.is_some()),
                })
            }
            Node::Pick(columns, name, default) => {
                let name = self.eval(name, row)?;
                let default = match default {
                    Some(d) => Some(self.eval(d, row)?),
                    None => None,
                };
                let Cell::Text(name) = name else {
                    return Err(Raised);
                };
                match (columns.get(&*name), default) {
                    (Some(c), _) => {
                        let c = row.cols.get(*c).copied().flatten();
                        c.and_then(|c| c.cell(row.at)).ok_or(Slow)
                    }
                    (None, Some(default)) => Ok(default),
                    (None, None) => Err(Raised),
                }
            }
            Node::Nth(list, i, opt) => {
                let i = self.eval(i, row)?.double().ok_or(Raised)?;
                if i.fract() != 0.0 || i.is_nan() || i < 0.0 {
                    return Err(Raised);
                }
                match list.get(i as usize) {
                    Some(c) => Ok(borrowed(c)),
                    None if *opt => Ok(Cell::Null),
                    None => Err(Raised),
                }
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
            Node::Within(how, b, args, any) => self.within(*how, b, (args, *any), row),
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
            Node::Loop(l) => self.looping(l, row),
            Node::Field(of, name, opt) => {
                let of = self.arg(of, row)?;
                self.general(|i| i.field(&of, name, *opt))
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

    /// The columns of `t` for a condition run here on a worker, over enough rows to be worth compiling.
    pub(crate) fn cols_here<'t>(&self, t: &'t Table) -> Option<&'t Cols> {
        let few = if cfg!(test) { 5 } else { 48 };
        if !self.is_worker() || t.cube.is_some() || t.rows.len() < few || t.rows.len() >= NONE as usize {
            return None;
        }
        t.rows.cols(t.columns.len())
    }

    /// The steps counted so far.
    pub(crate) fn steps(&self) -> u64 {
        self.steps
    }

    /// Whether [`Self::each_column`] runs the function `f` of a cell on the workers.
    pub(crate) fn runs_by_blocks(&mut self, f: &Value) -> bool {
        compile(self, f, Input::Cell).is_some() || Carried::of(self, f).is_some()
    }

    /// [`Self::runs_by_blocks`] of a function of a row of `t`.
    pub(crate) fn runs_on_rows(&mut self, f: &Value, t: &Table) -> bool {
        compile(self, f, Input::Row(t)).is_some() || Carried::of(self, f).is_some()
    }

    /// Takes back `n` steps, of rows counted once more than the evaluator does.
    pub(crate) fn uncount(&mut self, n: usize) {
        self.steps = self.steps.saturating_sub(n as u64);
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
        let one = |block: usize| {
            let from = rows.start.saturating_add(block.saturating_mul(size));
            let to = from.saturating_add(size).min(rows.end);
            let mut w = Worker::new(culture, limits);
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
        };
        let blocks = rows.len().div_ceil(size.max(1));
        let parts = if self.worker {
            Some((0..blocks).map(one).collect())
        } else {
            pool::map(blocks, one)
        };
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
        // the tables of a join, each made of the rows it matches
        let mut tables = Vec::new();
        for (i, c) in cols.iter().enumerate() {
            if used.get(i) == Some(&true) && c.is_nested() {
                let n = c.nested()?;
                tables.push((i, Plain::of(self, &Value::Table(Rc::clone(&n.right)))?));
            }
        }
        Carried::of(self, f).map(|c| Way::Carried(Box::new(c), used, tables))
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
                lists: Vec::new(),
                done: Vec::new(),
            };
            kept(w.eval(&each.node, &mut row)?, keep)
        };
        self.run_blocks(rows, BLOCK, &kernel)
    }

    /// The rows `rows` by a function carried to the workers.
    fn run_carried(
        &mut self,
        rows: Range<usize>,
        f: &Carried,
        of: &Reading<'_>,
        keep: bool,
    ) -> Res<Option<Vec<Part>>> {
        let kernel = |w: &mut Worker<'_>, row: usize| {
            match w.row_by(f, of, row) {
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
        let want = if keep { Want::Condition } else { Want::Values(None) };
        self.each_wanted(want, f, input, cols, rows, slow)
    }

    /// [`Self::each_column`], for what `want` says.
    pub(crate) fn each_wanted(
        &mut self,
        want: Want,
        f: &Value,
        input: Input<'_>,
        cols: &[&Col],
        rows: usize,
        slow: ByRow<'_>,
    ) -> Res<Cells> {
        let outer = std::mem::replace(&mut self.in_rows, true);
        let made = self.each_of_column(want, f, input, cols, rows, slow);
        self.in_rows = outer;
        made
    }

    fn each_of_column(
        &mut self,
        want: Want,
        f: &Value,
        input: Input<'_>,
        cols: &[&Col],
        rows: usize,
        slow: ByRow<'_>,
    ) -> Res<Cells> {
        let keep = matches!(want, Want::Condition);
        let first = match want {
            Want::Condition => None,
            Want::Values(first) => first,
        };
        let mut out = Joined::with_capacity(rows);
        let mut at = usize::from(first.is_some());
        out.extend(first.iter());
        let mut look = FIRST_LOOK;
        while at < rows {
            let Some(way) = self.way(f, input, cols, rows.saturating_sub(at)) else {
                break;
            };
            let pending = match &way {
                Way::Compiled(e) => e.pending,
                Way::Carried(c, ..) => c.pending,
            };
            // the evaluator's first row evaluates the names it reads: the others find them done
            if pending && at == 0 {
                let v = slow(self, 0)?;
                out.push(&v);
                at = 1;
                continue;
            }
            let end = if pending {
                let few = look;
                look = look.saturating_mul(4).min(FIRST);
                rows.min(at.saturating_add(few))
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
                Way::Carried(_, used, _) => used.clone(),
            };
            ready(cols.iter().zip(&used).filter(|(_, u)| **u).map(|(c, _)| *c));
            let flat = used_cells(cols, &used);
            let views: Vec<Option<View<'_>>> = flat.iter().map(|c| c.as_ref().map(|c| c.view())).collect();
            let made = match &way {
                Way::Compiled(each) => self.run_compiled(at..end, each, input, &views, keep)?,
                Way::Carried(f, _, tables) => {
                    let joined = |(i, right): &(usize, Plain)| {
                        let hits = cols.get(*i)?.nested()?.all_hits();
                        Some((*i, right.clone(), hits))
                    };
                    let of = Reading {
                        names: names_of(input),
                        views: &views,
                        joined: tables.iter().filter_map(joined).collect(),
                    };
                    self.run_carried(at..end, f, &of, keep)?
                }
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
            // the rows that read a name not evaluated yet say nothing of the next ones
            if mostly_slow && !pending {
                break;
            }
        }
        for row in at..rows {
            out.push(&slow(self, row)?);
        }
        Ok(out.finish())
    }
}

/// What the values of a function of the rows are for.
pub(crate) enum Want {
    /// A filter's condition: true, false or null.
    Condition,
    /// A column; the value of its first row, when it was made already.
    Values(Option<Value>),
}

/// What [`Interp::each_fields`] made of a function's rows.
pub(crate) enum ByField {
    Made(Fields),
    /// The function gives no record nor list the workers can write as columns; the value of the first row,
    /// when the evaluator made it to find out.
    Not(Option<Value>),
}

/// A worker's block of the rows of a [`Fielded`]: a builder a field, and the rows left to the evaluator
/// with the steps counted before each.
struct FieldPart {
    fields: Vec<Builder>,
    left: Vec<(usize, u64, Option<Plain>)>,
    steps: u64,
}

impl Interp {
    /// The records or lists `f` gives of the `rows` rows of `input` ([`Self::each_column`]), a column for
    /// each of their fields.
    pub(crate) fn each_fields(
        &mut self,
        f: &Value,
        input: Input<'_>,
        cols: &[&Col],
        rows: usize,
        slow: ByRow<'_>,
    ) -> Res<ByField> {
        if self.worker || self.by_rows {
            return Ok(ByField::Not(None));
        }
        let outer = std::mem::replace(&mut self.in_rows, true);
        let made = self.fields_of_rows(f, input, cols, rows, slow);
        self.in_rows = outer;
        made
    }

    fn fields_of_rows(
        &mut self,
        f: &Value,
        input: Input<'_>,
        cols: &[&Col],
        rows: usize,
        slow: ByRow<'_>,
    ) -> Res<ByField> {
        // where the usual way goes on from: the value of the first row, which may have evaluated names
        let (mut before, mut first) = (self.steps, None);
        let mut at = 0;
        let mut by = match compile_fields(self, f, input) {
            Some(by) => by,
            None if rows < CARRIED_MIN || compile(self, f, input).is_some() => return Ok(ByField::Not(None)),
            // the first row says whether the function gives records
            None => {
                let v = slow(self, 0)?;
                (before, first, at) = (self.steps, Some(v), 1);
                match first.as_ref().and_then(Fielded::like) {
                    Some(by) if Carried::of(self, f).is_some_and(|c| !c.pending) => by,
                    _ => return Ok(ByField::Not(first)),
                }
            }
        };
        let mut out = Making::new(by.names.clone(), by.at.len(), rows);
        let mut look = FIRST_LOOK;
        // a value of another form: the usual way
        macro_rules! or_all {
            ($made:expr) => {
                if $made.is_none() {
                    self.steps = before;
                    return Ok(ByField::Not(first));
                }
            };
        }
        if let Some(v) = &first {
            or_all!(out.push(v));
        }
        while at < rows {
            if by.each.pending {
                // the evaluator's first row evaluates the names it reads: the others find them done
                let v = slow(self, at)?;
                at += 1;
                if at == 1 {
                    (before, first) = (self.steps, Some(v.clone()));
                }
                match compile_fields(self, f, input) {
                    Some(again) => {
                        or_all!(out.push(&v));
                        // read by some rows only, they may be so for a while
                        let stays = again.each.pending;
                        by = again;
                        if !stays {
                            continue;
                        }
                    }
                    None if at == 1 => return Ok(ByField::Not(first)),
                    None => {
                        or_all!(out.push(&v));
                        break;
                    }
                }
            }
            // the first ones alone: they say whether most rows raise errors
            let starts = at <= 1;
            let pending = by.each.pending;
            let end = if pending {
                let few = look;
                look = look.saturating_mul(4).min(FIRST);
                rows.min(at.saturating_add(few))
            } else if starts {
                rows.min(at.saturating_add(FIRST))
            } else {
                rows
            };
            let mut used = vec![matches!(input, Input::Cell); cols.len()];
            by.each.locals.iter().for_each(|n| reads(n, &mut used));
            // a row that raises an error is written by the function itself, on the worker too: it reads more
            // than its compiled form does
            let reads_all = match input {
                Input::Cell => None,
                Input::Row(t) => fields_read(f, t),
            }
            .unwrap_or_else(|| vec![true; cols.len()]);
            let nested = |used: &[bool]| cols.iter().zip(used).any(|(c, u)| *u && c.is_nested());
            let mut carried = None;
            if rows >= CARRIED_MIN && !nested(&reads_all) {
                carried = Carried::of(self, f).filter(|c| !c.pending);
            }
            if carried.is_some() {
                used.iter_mut().zip(reads_all).for_each(|(u, r)| *u = *u || r);
            }
            if by.called && carried.is_none() {
                self.steps = before;
                return Ok(ByField::Not(first));
            }
            ready(cols.iter().zip(&used).filter(|(_, u)| **u).map(|(c, _)| *c));
            let flat = used_cells(cols, &used);
            let views: Vec<Option<View<'_>>> = flat.iter().map(|c| c.as_ref().map(|c| c.view())).collect();
            let Some(parts) = self.run_fields(at..end, (&by, carried.as_ref()), input, &views)? else {
                break;
            };
            let left: usize = parts.iter().map(|p| p.left.len()).sum();
            if starts && !pending && left.saturating_mul(2) > end.saturating_sub(at) {
                // records of errors, each made as a value: nothing is gained by taking them apart
                self.steps = before;
                return Ok(ByField::Not(first));
            }
            let mut slow_rows = 0usize;
            let mut names = None;
            for (from, p) in (at..end).step_by(BLOCK).zip(parts) {
                let mut counted = 0;
                let (mut places, mut left) = (Vec::new(), Vec::new());
                for (row, steps, made) in p.left {
                    self.tick(steps.saturating_sub(counted))?;
                    counted = steps;
                    left.push(match made {
                        Some(v) => v.value_after(&mut names),
                        None => {
                            slow_rows = slow_rows.saturating_add(1);
                            slow(self, row)?
                        }
                    });
                    places.push(row.saturating_sub(from));
                }
                self.tick(p.steps.saturating_sub(counted))?;
                let len = BLOCK.min(end.saturating_sub(from));
                or_all!(out.append(len, p.fields, &places, &left));
            }
            let mostly_slow = slow_rows.saturating_mul(2) > end.saturating_sub(at);
            at = end;
            if mostly_slow && !pending {
                break;
            }
        }
        for row in at..rows {
            let v = slow(self, row)?;
            or_all!(out.push(&v));
        }
        Ok(ByField::Made(out.finish()))
    }

    /// The rows `rows` of `by`, a block at a time on the pool; `None` when a worker failed.
    fn run_fields(
        &mut self,
        rows: Range<usize>,
        (by, carried): (&Fielded, Option<&Carried>),
        input: Input<'_>,
        views: &[Option<View<'_>>],
    ) -> Res<Option<Vec<FieldPart>>> {
        let (culture, limits) = (&self.culture, self.limits);
        let stopped = self.stopped();
        let cell = matches!(input, Input::Cell);
        let (fields, locals, steps, called) = (&by.at, &by.each.locals, by.steps, by.called);
        let all: Vec<&str> = match &by.names {
            Some(names) if called => names.iter().map(|n| &**n).collect(),
            _ => Vec::new(),
        };
        let of = Reading {
            names: names_of(input),
            views,
            joined: Vec::new(),
        };
        let parts = pool::map(rows.len().div_ceil(BLOCK), |block| {
            let from = rows.start.saturating_add(block.saturating_mul(BLOCK));
            let to = from.saturating_add(BLOCK).min(rows.end);
            let mut w = Worker::new(culture, limits);
            let mut p = FieldPart {
                fields: fields.iter().map(|_| Builder::with_capacity(BLOCK)).collect(),
                left: Vec::new(),
                steps: 0,
            };
            if stopped() {
                return p;
            }
            for at in from..to {
                let before = w.steps;
                // the row, and calling the function
                w.steps = before.saturating_add(steps).saturating_add(2);
                let mut row = Row {
                    cols: views,
                    at,
                    locals,
                    lists: Vec::new(),
                    done: Vec::new(),
                };
                // every field is evaluated before one is written: a row left has none
                let whole = !called
                    && !(cell && is_odd(views.first(), at))
                    && fields
                        .iter()
                        .flatten()
                        .all(|&place| w.binding(place, &mut row).is_ok());
                let whole = whole
                    && fields.iter().zip(&mut p.fields).all(|(place, out)| {
                        let c = match place {
                            Some(place) => w.binding(*place, &mut row),
                            None => Ok(Cell::Logical(false)),
                        };
                        out.push(&c.unwrap_or(Cell::Null))
                    });
                if whole {
                    continue;
                }
                w.steps = before;
                let made = match carried.map(|f| w.row_by(f, &of, at)) {
                    Some(Ok(c)) => Some(Plain::Cell(c)),
                    Some(Err(Stop::Other)) => w.other.take(),
                    _ => None,
                };
                if called
                    && let Some(cells) = made.as_ref().and_then(|v| v.fields(&all))
                    && cells.zip(&mut p.fields).all(|(c, out)| out.push(c))
                {
                    continue;
                }
                if made.is_none() {
                    w.steps = before;
                }
                p.left.push((at, w.steps, made));
                let len = at.saturating_sub(from);
                for out in &mut p.fields {
                    out.truncate(len);
                    out.push_odd(0);
                }
            }
            p.steps = w.steps;
            p
        });
        self.check_stop()?;
        Ok(parts)
    }
}

/// What the workers give a carried function.
struct Reading<'a> {
    /// The names of the row's fields; `None`: it is given the cell.
    names: Option<Vec<&'a str>>,
    /// The columns it may read.
    views: &'a [Option<View<'a>>],
    /// The columns of a join's tables it may read: the right table, and the rows each row matches.
    joined: Vec<(usize, Plain, Hits<'a>)>,
}

/// The rows `rows` of `t`, whose cells are read where they are.
fn rows_of(t: &Table, rows: &[u32]) -> Table {
    let pick = Rc::new(rows.to_vec());
    let cols = t.rows.held_cols().map_or(&[][..], |c| c.as_slice());
    let cols = cols
        .iter()
        .map(|c| Rc::new(Col::Pick(Rc::clone(c), Rc::clone(&pick))));
    Table {
        columns: t.columns.clone(),
        rows: Rows::of_cols(rows.len(), cols.collect()),
        keys: Vec::new(),
        partition: None,
        cube: None,
    }
}

/// The names of the columns of a row; `None`: a cell.
fn names_of<'t>(input: Input<'t>) -> Option<Vec<&'t str>> {
    match input {
        Input::Cell => None,
        Input::Row(t) => Some(t.columns.iter().map(|c| &*c.name).collect()),
    }
}

/// The cells of the columns `used` marks.
fn used_cells<'c>(cols: &[&'c Col], used: &[bool]) -> Vec<Option<Cow<'c, Cells>>> {
    cols.iter()
        .zip(used)
        .map(|(c, u)| if *u { c.cells() } else { None })
        .collect()
}

/// How the workers run a function.
enum Way {
    Compiled(Each),
    /// By an evaluator of theirs, and the columns it may read.
    /// Then the columns of a join's tables among them, and the table their rows are of.
    Carried(Box<Carried>, Vec<bool>, Vec<(usize, Plain)>),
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
        // any of them
        Node::Pick(_, name, default) => {
            used.fill(true);
            reads(name, used);
            default.iter().for_each(|d| reads(d, used));
        }
        Node::Const(_) | Node::Made(..) | Node::Slow | Node::Missing | Node::Local(_) | Node::Record(_) => {}
        Node::Held(..) | Node::Several(_) | Node::Turn(_) => {}
        Node::If(p) => p.iter().for_each(|n| reads(n, used)),
        Node::Unary(_, x) | Node::Let(x) | Node::Among(_, x, _) | Node::Typed(x, ..) => reads(x, used),
        Node::Nth(_, x, _) => reads(x, used),
        Node::Part(x, ..) | Node::Apply(_, x) => reads(x, used),
        Node::Invoke(f, x) => [f, x].iter().for_each(|n| reads(n, used)),
        Node::Binary(_, p) | Node::Try(p) | Node::Item(p, _) => p.iter().for_each(|n| reads(n, used)),
        Node::Call(_, args, _) | Node::List(args) => args.iter().for_each(|n| reads(n, used)),
        Node::Within(_, _, p, _) => p.iter().for_each(|n| reads(n, used)),
        Node::Loop(l) => l.nodes().for_each(|n| reads(n, used)),
        Node::Filter(f) => f.nodes().for_each(|n| reads(n, used)),
        Node::Field(x, ..) => reads(x, used),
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
pub(crate) fn fields_of(e: &Expr, param: &str, t: &Table, used: &mut [bool]) -> bool {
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
        Expr::Ident(name) | Expr::Inclusive(name) => {
            let made = |n: &str| {
                matches!(
                    n,
                    "#date" | "#datetime" | "#datetimezone" | "#duration" | "#time" | "#infinity" | "#nan"
                )
            };
            **name != *param && (!name.starts_with('#') || made(name))
        }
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
