//! Row functions that go through a list or a table of the query for each row (G1074; docs/formats/data-sources.md,
//! *Steps by blocks*): keywords looked for in a text, its pieces in proper case, rows of a table between two dates.
//!
//! Role: evaluate m-expression (fast-path)
//!
//! `List.AnyTrue(List.Transform(Words, each Text.Contains(r[Note], _)))` and the other ways to write it are a
//! [`Loop`]: the inner function's body is compiled with the outer one's, its parameter a binding given another value
//! at each turn. `Table.SelectRows(Rates, each [From] <= r[Day] and [To] >= r[Day])` is a [`Filter`]: each side of a
//! comparison that does not read the table's row is evaluated once for the outer row, then compared with the column.
//! As elsewhere, a turn that gives anything but a plain result leaves the outer row to the evaluator, and the steps
//! counted are the evaluator's.

use std::borrow::Cow;
use std::rc::Rc;
use std::sync::Arc;

use super::{BinOp, Binding, Bound, Compiler, Known, Node, Row, Stop, Worker, borrowed, cmp_text, lib};
use crate::m::ast::Expr;
use crate::m::cols::{Cell, Col, Flat, tag};
use crate::m::eval::Value;
use crate::m::eval::carried::Plain;
use crate::m::value::Table;
use Stop::{Raised, Slow};

/// Most items of a list gone through for each row.
const MOST_ITEMS: usize = 1_000;
/// From how many rows on an equality first is left to the index of its column (`lib::lookup`).
const INDEXED: usize = if cfg!(test) { 20 } else { 500 };

/// What is made of the results of the turns.
#[derive(Clone, Copy, PartialEq)]
enum How {
    /// `List.AnyTrue` (`true`) or `List.AllTrue` of a `List.Transform`: every item has its turn.
    True(bool),
    /// `List.MatchesAny` (`true`) or `List.MatchesAll`: until one decides.
    Matches(bool),
    /// Of a `List.Select`: its first item or another value, its last one, how many, whether there is none.
    First,
    Last,
    Count,
    Empty,
    /// `Text.Combine` of a `List.Transform`: its texts one after the other.
    Joined,
}

/// What a [`Loop`] goes through.
enum Items {
    /// A list of the query.
    Held(Vec<Cell<'static>>),
    /// `Text.Split` of a text by another.
    Pieces(Box<Node>, Box<str>),
}

/// See the module.
pub(super) struct Loop {
    items: Items,
    how: How,
    /// What [`How::Joined`] puts between two texts.
    between: Box<str>,
    /// The binding that is the item, and those the turn makes again.
    item: usize,
    own: Vec<usize>,
    body: Node,
    /// The second argument of `List.First` and `List.Last`.
    other: Option<Node>,
    /// The steps counted once for the row: the calls, the names, the list and the function.
    steps: u64,
}

impl Loop {
    /// The expressions evaluated for the outer row.
    pub(super) fn nodes(&self) -> impl Iterator<Item = &Node> {
        let of = match &self.items {
            Items::Pieces(text, _) => Some(&**text),
            Items::Held(_) => None,
        };
        std::iter::once(&self.body).chain(&self.other).chain(of)
    }
}

impl Filter {
    /// The expressions evaluated for the outer row.
    pub(super) fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.terms.iter().map(|t| &t.other)
    }
}

/// How a text is looked for in another.
#[derive(Clone, Copy)]
pub(super) enum Within {
    Contains,
    Starts,
    Ends,
}

impl Within {
    /// The function `name`, of two arguments.
    pub(super) fn of(name: &str) -> Option<Self> {
        Some(match name {
            "Text.Contains" => Within::Contains,
            "Text.StartsWith" => Within::Starts,
            "Text.EndsWith" => Within::Ends,
            _ => return None,
        })
    }

    fn is(self, text: &str, part: &str) -> bool {
        match self {
            Within::Contains => text.contains(part),
            Within::Starts => text.starts_with(part),
            Within::Ends => text.ends_with(part),
        }
    }

    /// [`Self::is`] whatever the case of the letters, as `Comparer.OrdinalIgnoreCase` compares them.
    fn is_any_case(self, text: &str, part: &str) -> bool {
        if !text.is_ascii() || !part.is_ascii() {
            return self.is(&text.to_uppercase(), &part.to_uppercase());
        }
        let (text, part) = (text.as_bytes(), part.as_bytes());
        let n = part.len();
        let same = |t: Option<&[u8]>| t.is_some_and(|t| t.eq_ignore_ascii_case(part));
        match self {
            Within::Contains => n == 0 || text.windows(n).any(|t| same(Some(t))),
            Within::Starts => same(text.get(..n)),
            Within::Ends => same(text.len().checked_sub(n).and_then(|at| text.get(at..))),
        }
    }
}

/// The comparer [`Within::is_any_case`] is.
const ANY_CASE: &str = "Comparer.OrdinalIgnoreCase";

/// See the module.
pub(super) struct Filter {
    /// The table, and the steps of its expression.
    table: Plain,
    steps: u64,
    rows: usize,
    /// A row is kept when each holds.
    terms: Vec<Term>,
}

/// A comparison of a column of the table with a value of the outer row.
struct Term {
    op: BinOp,
    column: Arc<Flat>,
    other: Node,
}

impl<'a> Compiler<'a> {
    /// The call of `b` with `args` when it goes through a list of the query by a function written there.
    pub(super) fn looped(&mut self, b: &'static lib::Builtin, args: &'a [Expr]) -> Option<Node> {
        let (how, list, f, other, steps) = match (b.name, args) {
            // the call and its name, and calling it
            ("List.MatchesAny" | "List.MatchesAll", [list, f]) => {
                (How::Matches(b.name == "List.MatchesAny"), list, f, None, 3)
            }
            (_, [Expr::Call(inner, of), other @ ..]) => {
                let Expr::Ident(inner) = &**inner else { return None };
                let [list, f] = of.as_slice() else { return None };
                let how = match (b.name, self.library(inner)?.name, other) {
                    ("List.AnyTrue", "List.Transform", []) => How::True(true),
                    ("List.AllTrue", "List.Transform", []) => How::True(false),
                    ("List.First", "List.Select", [] | [_]) => How::First,
                    ("List.Last", "List.Select", []) => How::Last,
                    ("List.Count", "List.Select", []) => How::Count,
                    ("List.IsEmpty", "List.Select", []) => How::Empty,
                    ("Text.Combine", "List.Transform", [] | [Expr::Const(Value::Text(_))]) => How::Joined,
                    _ => return None,
                };
                (how, list, f, other.first(), 6)
            }
            _ => return None,
        };
        if !(self.is_same(list) || how == How::Joined) {
            return None;
        }
        let (items, listed) = self.items(list)?;
        self.reaches(self.depth.saturating_add(super::DEEPER))?;
        // the item is a binding of a scope of its own
        let (scope, around) = (self.scope.len(), self.level);
        self.levels += 1;
        let level = self.levels;
        self.level = level;
        let item = self.local_of(Node::Slow);
        let body = match f {
            Expr::Func(params, body) if matches!(params.as_slice(), [p] if p.ty.is_none()) => {
                self.scope.extend(params.iter().map(|p| Binding {
                    name: &p.name,
                    expr: body,
                    end: scope,
                    state: Bound::Done(item, 0),
                    level,
                }));
                self.node(body)
            }
            // a function of the library by its name
            Expr::Ident(name) => self
                .library(name)
                .filter(|b| super::listed(super::PURE, b.name) && b.min <= 1 && b.max >= 1)
                .map(|b| Node::Call(b, vec![Node::Turn(item)], false)),
            _ => None,
        };
        self.scope.truncate(scope);
        self.level = around;
        let body = body?;
        let own = (0..)
            .zip(&self.owners)
            .filter(|(i, l)| **l == level && *i != item);
        let own = own.map(|(i, _)| i).collect();
        let mut between = Box::from("");
        if let (How::Joined, Some(Expr::Const(Value::Text(t)))) = (how, other) {
            between = Box::from(&**t);
        }
        let other = match other {
            Some(e) => Some(self.node(e)?),
            None => None,
        };
        Some(Node::Loop(Box::new(Loop {
            items,
            how,
            between,
            item,
            own,
            body,
            other,
            // the function is an expression too
            steps: listed.saturating_add(steps).saturating_add(1),
        })))
    }

    /// What `list` gives a turn each, and the steps of it that do not depend on the row.
    fn items(&mut self, list: &'a Expr) -> Option<(Items, u64)> {
        if self.is_same(list) {
            let held = self.deeper(|me| me.held(list))?;
            let Node::Held(super::Held::Plain(Plain::List(held)), steps) = held else {
                return None;
            };
            let cell = |v: Plain| match v {
                Plain::Cell(c) => Some(c),
                _ => None,
            };
            let few = held.len() <= MOST_ITEMS;
            let items = held.into_iter().map(cell).collect::<Option<Vec<_>>>()?;
            return few.then_some((Items::Held(items), steps));
        }
        let Expr::Call(f, args) = list else { return None };
        let (Expr::Ident(f), [text, Expr::Const(Value::Text(by))]) = (&**f, args.as_slice()) else {
            return None;
        };
        if self.library(f)?.name != "Text.Split" || by.is_empty() {
            return None;
        }
        let text = self.deeper(|me| me.node(text))?;
        // the call and its name, the separator, and calling it
        Some((Items::Pieces(Box::new(text), Box::from(&**by)), 4))
    }

    /// The call of the function `b`, one of [`Within`], with `args`, whose third one ignores the case.
    pub(super) fn within_any_case(&mut self, b: &'static lib::Builtin, args: &'a [Expr]) -> Option<Node> {
        let how = Within::of(b.name)?;
        let [text, part, Expr::Ident(by)] = args else {
            return None;
        };
        if **by != *ANY_CASE || self.is_ours(by) || !super::unbound(self.interp, self.env, by) {
            return None;
        }
        let args = Box::new([self.node(text)?, self.node(part)?]);
        Some(Node::Within(how, b, args, true))
    }

    /// Whether `e` is made of the rows a condition keeps of a table: fields and items of them.
    pub(super) fn is_of_rows(&self, e: &Expr) -> bool {
        match e {
            Expr::Field(x, ..) | Expr::Item(x, ..) => self.is_of_rows(x),
            Expr::Call(f, args) => {
                matches!((&**f, args.as_slice()), (Expr::Ident(n), [Expr::Ident(_), Expr::Func(..)])
                    if self.library(n).is_some_and(|b| b.name == "Table.SelectRows"))
            }
            _ => false,
        }
    }

    /// [`Self::is_of_rows`] of an expression that gives a cell: a field of a row, or an item of a column.
    pub(super) fn is_cell_of_rows(&self, e: &Expr) -> bool {
        let once = |t: &Expr| matches!(t, Expr::Call(..));
        let cell = match e {
            Expr::Field(x, ..) => matches!(&**x, Expr::Item(t, ..) if once(t)),
            Expr::Item(x, ..) => matches!(&**x, Expr::Field(t, ..) if once(t)),
            _ => false,
        };
        cell && self.is_of_rows(e)
    }

    /// `e` compiled, one of [`Self::is_of_rows`].
    pub(super) fn of_rows(&mut self, e: &'a Expr) -> Option<Node> {
        self.deeper(|me| match e {
            Expr::Field(x, name, opt) => {
                let of = me.of_rows(x)?;
                Some(Node::Field(Box::new(of), Box::from(&**name), *opt))
            }
            Expr::Item(x, i, opt) => Some(Node::Item(Box::new([me.of_rows(x)?, me.node(i)?]), *opt)),
            Expr::Call(_, args) => {
                let [Expr::Ident(table), Expr::Func(params, body)] = args.as_slice() else {
                    return None;
                };
                let [p] = params.as_slice() else { return None };
                if p.ty.is_some() || me.is_ours(table) {
                    return None;
                }
                me.filter(table, &p.name, body)
            }
            _ => None,
        })
    }

    fn filter(&mut self, table: &str, row: &str, condition: &'a Expr) -> Option<Node> {
        let t = match self.plain(table)? {
            Known::Value(Value::Table(t)) => t,
            Known::Pending => {
                self.pending = true;
                return Some(Node::Slow);
            }
            _ => return None,
        };
        let cols = t.rows.cols(t.columns.len())?;
        // what is read of the rows kept is a cell too
        let plain = |c: &Col| c.kept_cells().is_some_and(|c| c.odd().is_empty());
        if !cols.iter().all(|c| plain(c)) {
            return None;
        }
        self.reaches(self.depth.saturating_add(super::DEEPER))?;
        let mut parts = Vec::new();
        let mut e = condition;
        while let Expr::Binary(BinOp::And, a, b) = e {
            parts.push(&**b);
            e = a;
        }
        parts.push(e);
        parts.reverse();
        let mut terms = Vec::with_capacity(parts.len());
        for part in parts {
            let Expr::Binary(op, a, b) = part else { return None };
            let field = |x: &Expr| match x {
                Expr::Field(of, name, _) if matches!(&**of, Expr::Ident(n) if **n == *row) => t.index(name),
                _ => None,
            };
            let (op, column, other) = match (field(a), field(b)) {
                (Some(c), None) => (*op, c, &**b),
                (None, Some(c)) => (turned(*op)?, c, &**a),
                _ => return None,
            };
            turned(op)?;
            if other.reads_name(&|n| *n == *row)
                || (terms.is_empty() && op == BinOp::Eq && t.rows.len() >= INDEXED)
            {
                return None;
            }
            terms.push(Term {
                op,
                column: Arc::clone(cols.get(column)?.kept_cells()?.flat()),
                other: self.node(other)?,
            });
        }
        let rows = t.rows.len();
        Some(Node::Filter(Box::new(Filter {
            table: Plain::of(self.interp, &Value::Table(t))?,
            // the call's name, that of the table and the function; calling it
            steps: 4,
            rows,
            terms,
        })))
    }
}

/// `op` with its sides exchanged; `None` when it compares nothing.
fn turned(op: BinOp) -> Option<BinOp> {
    Some(match op {
        BinOp::Eq => BinOp::Eq,
        BinOp::Ne => BinOp::Ne,
        BinOp::Lt => BinOp::Gt,
        BinOp::Le => BinOp::Ge,
        BinOp::Gt => BinOp::Lt,
        BinOp::Ge => BinOp::Le,
        _ => return None,
    })
}

/// Whether `a op b` holds; `None` inside: it is null. `None`: the evaluator compares them.
fn holds(op: BinOp, a: &Cell<'_>, b: &Cell<'_>) -> Option<Option<bool>> {
    use std::cmp::Ordering;
    let of = |o: Ordering| match op {
        BinOp::Lt => o.is_lt(),
        BinOp::Le => o.is_le(),
        BinOp::Gt => o.is_gt(),
        _ => o.is_ge(),
    };
    if matches!(op, BinOp::Eq | BinOp::Ne) {
        return Some(Some(a.equals(b) == (op == BinOp::Eq)));
    }
    Some(match (a, b) {
        (Cell::Null, _) | (_, Cell::Null) => None,
        (Cell::Text(a), Cell::Text(b)) => Some(of(cmp_text(a, b, false))),
        (Cell::Date(a), Cell::Date(b)) | (Cell::DateTime(a), Cell::DateTime(b)) => Some(of(a.cmp(b))),
        (a, b) => match (a.double(), b.double()) {
            // a NaN is below and above nothing
            (Some(a), Some(b)) => Some(a.partial_cmp(&b).is_some_and(of)),
            _ => return None,
        },
    })
}

impl Term {
    /// Puts in `left` the rows a comparison with `other` keeps, when the column has dates, doubles or
    /// texts alone and `other` is one; `false`: nothing done.
    fn first(&self, other: &Cell<'_>, rows: usize, left: &mut Vec<(u32, bool)>) -> bool {
        fn kept(rows: usize, left: &mut Vec<(u32, bool)>, is: impl Fn(usize) -> bool) {
            let rows = (0u32..).zip(0..rows).filter(|(_, at)| is(*at));
            left.extend(rows.map(|(row, _)| (row, true)));
        }
        fn by<T: PartialOrd>(
            op: BinOp,
            rows: usize,
            left: &mut Vec<(u32, bool)>,
            at: impl Fn(usize) -> T,
            x: T,
        ) {
            match op {
                BinOp::Lt => kept(rows, left, |i| at(i) < x),
                BinOp::Le => kept(rows, left, |i| at(i) <= x),
                BinOp::Gt => kept(rows, left, |i| at(i) > x),
                BinOp::Ge => kept(rows, left, |i| at(i) >= x),
                BinOp::Eq => kept(rows, left, |i| at(i) == x),
                _ => kept(rows, left, |i| at(i) != x),
            }
        }
        let v = self.column.view();
        match (v.every(), other) {
            (Some(tag::DATE), Cell::Date(x)) | (Some(tag::DATETIME), Cell::DateTime(x)) => {
                by(self.op, rows, left, |i| v.bits(i) as i64, *x);
            }
            (Some(tag::DOUBLE), Cell::Double(x)) => {
                by(self.op, rows, left, |i| f64::from_bits(v.bits(i)), *x);
            }
            (Some(tag::TEXT), Cell::Text(x)) if matches!(self.op, BinOp::Eq | BinOp::Ne) => {
                kept(rows, left, |i| (v.text(i) == &**x) == (self.op == BinOp::Eq));
            }
            _ => return false,
        }
        true
    }
}

/// What the turns of a [`Loop`] gave so far.
#[derive(Default)]
struct SoFar<'c> {
    turns: u64,
    /// The items kept, true or put in the text.
    count: u64,
    /// The first of them, or the last one.
    found: Option<Cell<'c>>,
    text: String,
    raised: bool,
}

/// The steps of comparing: the operator, the field and the row's name.
const COMPARING: u64 = 3;

impl<'a> Worker<'a> {
    /// The value of `l` for the row.
    pub(super) fn looping<'c>(&mut self, l: &'c Loop, row: &mut Row<'c, '_>) -> Result<Cell<'c>, Stop> {
        self.steps = self.steps.saturating_add(l.steps);
        let mut so_far = SoFar::default();
        match &l.items {
            Items::Held(items) => {
                for item in items {
                    if self.turn(l, row, borrowed(item), &mut so_far)? {
                        return Ok(Cell::Logical(l.how == How::Matches(true)));
                    }
                }
            }
            Items::Pieces(text, by) => match self.eval(text, row)? {
                Cell::Text(Cow::Borrowed(text)) => {
                    for piece in text.split(&**by) {
                        self.turn(l, row, Cell::Text(Cow::Borrowed(piece)), &mut so_far)?;
                    }
                }
                Cell::Text(Cow::Owned(text)) => {
                    for piece in text.split(&**by) {
                        self.turn(l, row, Cell::Text(Cow::Owned(piece.to_string())), &mut so_far)?;
                    }
                }
                _ => return Err(Raised),
            },
        }
        let other = match &l.other {
            Some(n) => self.eval(n, row)?,
            None => Cell::Null,
        };
        if so_far.raised {
            return Err(Raised);
        }
        Ok(match l.how {
            How::True(true) | How::Matches(true) => Cell::Logical(so_far.count > 0),
            How::True(false) | How::Matches(false) => Cell::Logical(so_far.count == so_far.turns),
            How::First | How::Last => so_far.found.unwrap_or(other),
            How::Count => Cell::Double(so_far.count as f64),
            How::Empty => Cell::Logical(so_far.count == 0),
            How::Joined => Cell::Text(Cow::Owned(so_far.text)),
        })
    }

    /// The turn of `item`; `true`: it decides the result.
    fn turn<'c>(
        &mut self,
        l: &'c Loop,
        row: &mut Row<'c, '_>,
        item: Cell<'c>,
        so_far: &mut SoFar<'c>,
    ) -> Result<bool, Stop> {
        if row.done.len() < row.locals.len() {
            row.done.resize_with(row.locals.len(), || None);
        }
        for i in &l.own {
            if let Some(d) = row.done.get_mut(*i) {
                *d = None;
            }
        }
        if !row.lists.is_empty() {
            row.lists.retain(|(i, _)| !l.own.contains(i));
        }
        if let Some(d) = row.done.get_mut(l.item) {
            *d = Some(Ok(item.clone()));
        }
        // the turn, and calling the function
        self.steps = self.steps.saturating_add(2);
        so_far.turns += 1;
        let made = self.eval(&l.body, row);
        // an error is an item of a list, which stops what reads it once it is whole
        let listed = matches!(l.how, How::True(_) | How::Joined);
        let is = match (made, l.how) {
            (Err(Raised), _) if listed => {
                so_far.raised = true;
                return Ok(false);
            }
            (Err(e), _) => return Err(e),
            (Ok(Cell::Text(t)), How::Joined) => {
                if so_far.count > 0 {
                    so_far.text.push_str(&l.between);
                }
                so_far.text.push_str(&t);
                // (the evaluator refuses a text too long)
                if so_far.text.len() > self.limits.max_cell_bytes {
                    return Err(Slow);
                }
                true
            }
            (Ok(Cell::Null), _) => false,
            (Ok(_), How::Joined) => {
                so_far.raised = true;
                return Ok(false);
            }
            (Ok(Cell::Logical(is)), _) => is,
            // any other value is not true; a list selected by one is refused
            (Ok(_), How::True(_) | How::Matches(_)) => false,
            (Ok(_), _) => return Err(Raised),
        };
        if is {
            so_far.count += 1;
            if l.how == How::Last || (l.how == How::First && so_far.found.is_none()) {
                so_far.found = Some(item);
            }
        }
        Ok(matches!(l.how, How::Matches(any) if any == is))
    }

    /// Whether a text is in another, or how it begins or ends; the function `b` of other values.
    pub(super) fn within<'c>(
        &mut self,
        how: Within,
        b: &'static lib::Builtin,
        ([text, part], any_case): (&'c [Node; 2], bool),
        row: &mut Row<'c, '_>,
    ) -> Result<Cell<'c>, Stop> {
        // the call and its name
        self.steps = self.steps.saturating_add(2);
        let text = self.eval(text, row)?;
        let part = self.eval(part, row)?;
        // calling it, and the comparer's name
        self.steps = self.steps.saturating_add(1).saturating_add(u64::from(any_case));
        if let (Cell::Text(text), Cell::Text(part)) = (&text, &part) {
            return Ok(Cell::Logical(match any_case {
                true => how.is_any_case(text, part),
                false => how.is(text, part),
            }));
        }
        let mut vals = vec![text.value(), part.value()];
        self.general(|i| {
            if any_case {
                vals.extend(lib::constant(ANY_CASE, i));
            }
            vals.resize(b.max, Value::Null);
            lib::check_args(b, &vals)?;
            (b.f)(i, &vals)
        })
    }

    /// The rows `f` keeps, as a table.
    pub(super) fn filtered<'c>(&mut self, f: &'c Filter, row: &mut Row<'c, '_>) -> Result<Value, Stop> {
        let (t, rows) = self.kept_rows(f, row)?;
        Ok(Value::table(lib::table::sub_table(&t, &rows)))
    }

    /// The column `name` of the rows `of` keeps, the others not read; `None`: `of` is no filter, or has no such
    /// column.
    pub(super) fn column_kept<'c>(
        &mut self,
        of: &'c Node,
        name: &str,
        row: &mut Row<'c, '_>,
    ) -> Result<Option<Value>, Stop> {
        let Node::Filter(f) = of else { return Ok(None) };
        let Value::Table(t) = self.shared(&f.table) else {
            return Ok(None);
        };
        let Some(c) = t.index(name) else { return Ok(None) };
        // (the expression of the filter)
        self.steps = self.steps.saturating_add(1);
        let (t, rows) = self.kept_rows(f, row)?;
        self.steps = self.steps.saturating_add(rows.len() as u64);
        let values = rows.iter().map(|r| t.rows.value(*r, c)).collect();
        Ok(Some(Value::list(values)))
    }

    /// The rows `f` keeps of its table.
    fn kept_rows<'c>(
        &mut self,
        f: &'c Filter,
        row: &mut Row<'c, '_>,
    ) -> Result<(Rc<Table>, Vec<usize>), Stop> {
        // the rows none of the terms so far refuses, and whether they all hold
        let mut left: Vec<(u32, bool)> = Vec::new();
        let ands = f.terms.len().saturating_sub(1) as u64;
        let mut steps = f.steps;
        steps = steps.saturating_add((f.rows as u64).saturating_mul(ands.saturating_add(2)));
        for (i, term) in f.terms.iter().enumerate() {
            let reached = if i == 0 { f.rows } else { left.len() };
            if reached == 0 {
                break;
            }
            // the first time a name of a `let` is read, its expression is evaluated too
            let before = self.steps;
            self.eval(&term.other, row).map_err(|_| Slow)?;
            let first = self.steps;
            let other = self.eval(&term.other, row).map_err(|_| Slow)?;
            let again = self.steps.saturating_sub(first);
            self.steps = before;
            let reached = reached as u64;
            let each = again.saturating_add(COMPARING).saturating_mul(reached);
            let first = first.saturating_sub(before).saturating_sub(again);
            steps = steps.saturating_add(each).saturating_add(first);
            let v = term.column.view();
            let is = |row: u32| holds(term.op, &v.cell(row as usize).unwrap_or(Cell::Null), &other);
            if i == 0 && term.first(&other, f.rows, &mut left) {
                continue;
            }
            if i == 0 {
                for row in 0..u32::try_from(f.rows).map_err(|_| Slow)? {
                    match is(row).ok_or(Slow)? {
                        Some(false) => {}
                        is => left.push((row, is.is_some())),
                    }
                }
                continue;
            }
            let mut kept = Vec::with_capacity(left.len());
            for (row, all) in left {
                match is(row).ok_or(Slow)? {
                    Some(false) => {}
                    is => kept.push((row, all && is.is_some())),
                }
            }
            left = kept;
        }
        self.steps = self.steps.saturating_add(steps);
        let rows: Vec<usize> = left
            .iter()
            .filter(|(_, all)| *all)
            .map(|(r, _)| *r as usize)
            .collect();
        match self.shared(&f.table) {
            Value::Table(t) => Ok((t, rows)),
            _ => Err(Slow),
        }
    }
}
