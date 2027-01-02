//! An expression that reads one column, or two (`UPPER(T[c])`, the piece of a text between two marks, `HOUR` of a
//! moment), for the worker threads: [`OfOne`] is computed from the value where it is stored, and a piece of a
//! text is a piece of the stored one, not a text of its own.
//!
//! What it gives is what the evaluator gives: its functions of values are the evaluator's own, texts are cut
//! where [`TextOf`](super::textof::TextOf) cuts them, and whatever is not sure to be the same (an error, a date
//! written as a text, a comparison of a stored text, a whole number a double may not hold) is no value here:
//! the evaluator is asked for that one.
//!
//! Role: evaluate text expression (fast-path)

use std::borrow::Cow;

use bicraft_dax::ast::Expr;
use bicraft_locale::Locale;
use bicraft_locale::collation::{TextOrder, is_plain_ascii};
use bicraft_vertipaq::CellValue;

use super::super::Fail;
use super::once::Bound;
use super::pieces::{Moment, cased, length, nearest, part, push_cased, substituted, trimmed};
use super::pred::{Cmp, cmp};
use super::storage::blocks::{One, Two, of_one, of_two, stops};
use super::text::{MAX_TEXT, format_value, value_of, week_part};
use super::textof::Finder;
use super::{Bind, Engine, Env, Scope, Tab, V, abs_int_sign, divide, num, round, text_of, truth, whole};

/// Deepest nesting of an expression computed so.
const MAX_DEPTH: usize = 48;

/// Most variables of one.
const MAX_NAMES: usize = 32;

/// A value on its way: a text is the stored one, or a piece of it, as long as it can be.
#[derive(Debug, Clone)]
pub(super) enum Item<'t> {
    Blank,
    Num(f64),
    Cur(i64),
    Date(f64),
    Bool(bool),
    Text(Cow<'t, str>),
}

impl<'t> Item<'t> {
    /// `None`: a whole number a double may not hold.
    fn of(v: V) -> Option<Item<'t>> {
        Some(match v {
            V::Blank => Item::Blank,
            V::Num(x) => Item::Num(x),
            V::Cur(n) => Item::Cur(n),
            V::Date(x) => Item::Date(x),
            V::Bool(b) => Item::Bool(b),
            V::Text(t) => Item::Text(Cow::Owned(t)),
            V::Whole(_) | V::Large(_) => return None,
        })
    }

    /// A text where it is stored.
    pub(super) fn stored(t: &'t str) -> Item<'t> {
        Item::Text(Cow::Borrowed(t))
    }

    /// The number `x`, or the date.
    #[inline]
    pub(super) fn double(x: f64, date: bool) -> Item<'t> {
        if date { Item::Date(x) } else { Item::Num(x) }
    }

    pub(super) fn of_cell(v: &'t CellValue) -> Option<Item<'t>> {
        match v {
            CellValue::Text(t) => Some(Item::Text(Cow::Borrowed(t))),
            v => Item::of(V::of_cell(v)),
        }
    }

    pub(super) fn v(&self) -> V {
        match self {
            Item::Blank => V::Blank,
            Item::Num(x) => V::Num(*x),
            Item::Cur(n) => V::Cur(*n),
            Item::Date(x) => V::Date(*x),
            Item::Bool(b) => V::Bool(*b),
            Item::Text(t) => V::Text(t.to_string()),
        }
    }

    /// The value as a text; `None`: a date, written in the language of the evaluation, which a worker does
    /// not know.
    fn text(self) -> Option<Cow<'t, str>> {
        match self {
            Item::Text(t) => Some(t),
            Item::Date(_) => None,
            v => Some(Cow::Owned(text_of(&v.v()))),
        }
    }

    pub(super) fn truth(&self) -> Option<bool> {
        match self {
            Item::Text(_) => None,
            v => truth(&v.v()).ok(),
        }
    }

    /// The number of characters it gives, or a position.
    fn count(&self) -> Option<i64> {
        whole_part(self.asked()?)
    }

    /// The number it gives where one of characters, or a position, is asked for.
    fn asked(&self) -> Option<f64> {
        Some(match self {
            Item::Num(x) => *x,
            Item::Blank => 0.0,
            Item::Text(_) => return None,
            v => num(&v.v()).ok()?.unwrap_or(0.0),
        })
    }
}

/// The whole part of a number of characters, or of a position.
#[inline]
fn whole_part(x: f64) -> Option<i64> {
    // (none is past what the evaluator takes; the cast drops the fraction)
    (x.abs() <= 1.0e9).then_some(x as i64)
}

/// An operation; those it is made of are computed first, but for the branch not taken.
#[derive(Debug)]
enum Node {
    /// The value of the column, or of the second one (`true`).
    Cell(bool),
    Const(V),
    /// A variable, by its place.
    Name(usize),
    /// `VAR`: each computed in turn, whether the last one reads it or not.
    Names(Vec<Node>, Box<Node>),
    Left(Box<Node>, Box<Node>),
    Right(Box<Node>, Box<Node>),
    Mid(Box<Node>, Box<Node>, Box<Node>),
    Len(Box<Node>),
    /// `UPPER` (`true`) or `LOWER`.
    Case(bool, Box<Node>),
    Trim(Box<Node>),
    /// `SUBSTITUTE` of every instance of a text that is not empty.
    Replace(Box<Node>, String, String),
    /// `SEARCH` or `FIND`: what is looked for, in what, from where, and the value of a text without it.
    Find(Box<Finder>, Box<Node>, Box<Node>, Option<Box<Node>>),
    /// `CONTAINSSTRING` or `CONTAINSSTRINGEXACT`.
    Holds(Box<Finder>, Box<Node>),
    Join(Box<Node>, Box<Node>),
    Value(&'static Locale, Box<Node>),
    /// `+`, `-`, `*` or `/` of two numbers.
    Sum(char, Box<Node>, Box<Node>),
    Compare(Cmp, Box<Node>, Box<Node>),
    /// `&&` (`true`) or `||`.
    Both(bool, Box<Node>, Box<Node>),
    Not(Box<Node>),
    IsBlank(Box<Node>),
    If(Box<Node>, Box<Node>, Box<Node>),
    /// `SWITCH`: the value, each case and what it gives, and what is given otherwise.
    Switch(Box<Node>, Vec<(Node, Node)>, Box<Node>),
    /// `DIVIDE(a, b, alternate)`.
    Divide(Box<Node>, Box<Node>, Box<Node>),
    /// `FORMAT` by a constant.
    Format(String, &'static Locale, Box<Node>),
    /// `WEEKDAY` or `WEEKNUM`.
    Week(&'static str, Box<Node>, Box<Node>),
    Part(Moment, Box<Node>),
    One(&'static str, One, Box<Node>),
    Two(&'static str, Two, Box<Node>, Box<Node>),
}

/// An expression of the value of one column, or of two.
#[derive(Debug)]
pub(super) struct OfOne {
    root: Node,
    lang: TextOrder,
}

/// The variables computed so far, the first few without an allocation: there is a list for each value.
struct Known<'t> {
    few: [Item<'t>; 3],
    more: Vec<Item<'t>>,
    len: usize,
}

impl<'t> Known<'t> {
    #[inline]
    fn new() -> Known<'t> {
        Known {
            few: [Item::Blank, Item::Blank, Item::Blank],
            more: Vec::new(),
            len: 0,
        }
    }

    #[inline]
    fn get(&self, at: usize) -> Option<&Item<'t>> {
        if at >= self.len {
            return None;
        }
        match self.few.get(at) {
            Some(v) => Some(v),
            None => self.more.get(at - self.few.len()),
        }
    }

    #[inline]
    fn push(&mut self, v: Item<'t>) {
        match self.few.get_mut(self.len) {
            Some(slot) => *slot = v,
            None => self.more.push(v),
        }
        self.len += 1;
    }

    #[inline]
    fn truncate(&mut self, len: usize) {
        self.more.truncate(len.saturating_sub(self.few.len()));
        self.len = len.min(self.len);
    }
}

/// Whether `n` is a stored text as it is.
fn stored(n: &Node, cells: &Cells<'_>) -> bool {
    matches!(
        (n, cells),
        (Node::Cell(false), [Item::Text(_), _]) | (Node::Cell(true), [_, Item::Text(_)])
    )
}

/// The values of the columns an expression reads in a row: the second one's a blank where it reads one alone.
type Cells<'t> = [Item<'t>; 2];

impl OfOne {
    /// Gives `keep` its value for the value `v` of the column; `None`: the evaluator is to be asked. `room`: a
    /// text a thread uses again.
    pub(super) fn of<'t, R>(
        &self,
        v: Item<'t>,
        room: &mut String,
        keep: impl FnOnce(Item<'_>) -> R,
    ) -> Option<R> {
        self.of_both(v, Item::Blank, room, keep)
    }

    /// [`OfOne::of`] of the values of two columns.
    pub(super) fn of_both<'t, R>(
        &self,
        a: Item<'t>,
        b: Item<'t>,
        room: &mut String,
        keep: impl FnOnce(Item<'_>) -> R,
    ) -> Option<R> {
        let cells = [a, b];
        let mut names = Known::new();
        // (a text made last is written in the room there is, not in one of its own)
        match &self.root {
            Node::Case(upper, a) => match self.value(a, &cells, &mut names)? {
                Item::Blank => Some(keep(Item::Blank)),
                v => {
                    room.clear();
                    push_cased(*upper, &v.text()?, room);
                    Some(keep(Item::Text(Cow::Borrowed(room))))
                }
            },
            Node::Join(a, b) => {
                let (a, b) = (
                    self.value(a, &cells, &mut names)?,
                    self.value(b, &cells, &mut names)?,
                );
                if matches!((&a, &b), (Item::Blank, Item::Blank)) {
                    return Some(keep(Item::Blank));
                }
                room.clear();
                room.push_str(&a.text()?);
                room.push_str(&b.text()?);
                (room.len() <= MAX_TEXT).then(|| keep(Item::Text(Cow::Borrowed(room))))
            }
            // (a blank is no number: it is told below)
            root @ (Node::Part(..) | Node::Sum(..)) if !matches!(cells, [Item::Blank, _]) => {
                self.number(root, &cells, &mut names).map(|x| keep(Item::Num(x)))
            }
            root => self.value(root, &cells, &mut names).map(keep),
        }
    }

    /// [`OfOne::value`] as a number of characters or a position; the usual ones are made of others without a value on the
    /// way.
    #[inline]
    fn count<'t>(&self, n: &Node, cells: &Cells<'t>, names: &mut Known<'t>) -> Option<i64> {
        match n {
            Node::Const(V::Num(x)) => whole_part(*x),
            Node::Sum(..) | Node::Find(_, _, _, None) => whole_part(self.number(n, cells, names)?),
            n => self.value(n, cells, names)?.count(),
        }
    }

    /// [`OfOne::count`] of `LEFT`, `RIGHT` and `MID`, to the nearest whole number.
    #[inline]
    fn nearest<'t>(&self, n: &Node, cells: &Cells<'t>, names: &mut Known<'t>) -> Option<i64> {
        let x = match n {
            Node::Const(V::Num(x)) => *x,
            Node::Sum(..) | Node::Find(_, _, _, None) => self.number(n, cells, names)?,
            n => self.value(n, cells, names)?.asked()?,
        };
        (x.abs() <= 1.0e9).then_some(nearest(x) as i64)
    }

    /// [`OfOne::value`] of an operation that gives numbers alone; `None`: another value, or the evaluator is to be
    /// asked.
    fn number<'t>(&self, n: &Node, cells: &Cells<'t>, names: &mut Known<'t>) -> Option<f64> {
        match n {
            Node::Const(V::Num(x)) => Some(*x),
            Node::Name(at) => match names.get(*at)? {
                Item::Num(x) => Some(*x),
                _ => None,
            },
            Node::Sum(op, a, b) => {
                let (a, b) = (self.number(a, cells, names)?, self.number(b, cells, names)?);
                let x = match op {
                    '+' => a + b,
                    '-' => a - b,
                    // (by zero: the evaluator says what it is)
                    '/' => a / b,
                    _ => a * b,
                };
                (x.is_finite() && !whole::is_past(x)).then_some(x)
            }
            Node::Find(find, within, start, other) => {
                let start = self.count(start, cells, names)?;
                let from = start.checked_sub(1).and_then(|s| usize::try_from(s).ok());
                let at = match (within.as_ref(), cells) {
                    (Node::Cell(false), [Item::Text(t), _]) => from.and_then(|s| find.position(t, s)),
                    (n, _) => {
                        let within = self.value(n, cells, names)?.text()?;
                        from.and_then(|s| find.position(&within, s))
                    }
                };
                match (at, other) {
                    (Some(at), _) => Some(at.saturating_add(1) as f64),
                    (None, Some(other)) => self.number(other, cells, names),
                    (None, None) => None,
                }
            }
            Node::Part(part, a) => match (a.as_ref(), cells) {
                (Node::Cell(false), [Item::Date(x), _]) => part.from(*x),
                (Node::Cell(false), [Item::Num(x), _]) => part.of_number(*x),
                (a, _) => match self.value(a, cells, names)? {
                    Item::Date(x) => part.from(x),
                    Item::Num(x) => part.of_number(x),
                    _ => None,
                },
            },
            n => match self.value(n, cells, names)? {
                Item::Num(x) => Some(x),
                _ => None,
            },
        }
    }

    fn value<'t>(&self, n: &Node, cells: &Cells<'t>, names: &mut Known<'t>) -> Option<Item<'t>> {
        // the text a function reads: blank gives blank
        macro_rules! text {
            ($n:expr) => {
                match self.value($n, cells, names)? {
                    Item::Blank => return Some(Item::Blank),
                    v => v.text()?,
                }
            };
        }
        macro_rules! count {
            ($n:expr) => {
                usize::try_from(self.nearest($n, cells, names)?).ok()?
            };
        }
        Some(match n {
            Node::Cell(second) => {
                let [a, b] = cells;
                if *second { b.clone() } else { a.clone() }
            }
            Node::Const(v) => Item::of(v.clone())?,
            Node::Name(at) => names.get(*at)?.clone(),
            Node::Names(all, last) => {
                let outer = names.len;
                for n in all {
                    let v = self.value(n, cells, names)?;
                    names.push(v);
                }
                let v = self.value(last, cells, names);
                names.truncate(outer);
                v?
            }
            Node::Left(t, n) => {
                let t = text!(t);
                Item::Text(part(t, 0, count!(n)))
            }
            Node::Right(t, n) => {
                let t = text!(t);
                let (len, n) = (length(&t), count!(n));
                Item::Text(part(t, len.saturating_sub(n), len))
            }
            Node::Mid(t, from, n) => {
                let t = text!(t);
                let from = count!(from).checked_sub(1)?;
                Item::Text(part(t, from, from.saturating_add(count!(n))))
            }
            Node::Len(t) => Item::Num(length(&text!(t)) as f64),
            Node::Case(upper, t) => Item::Text(Cow::Owned(cased(*upper, &text!(t)))),
            Node::Trim(t) => Item::Text(trimmed(text!(t))),
            Node::Replace(t, old, new) => Item::Text(substituted(text!(t), old, new).ok()?),
            // (the value of a text without it may be no number)
            Node::Find(find, within, start, Some(other)) => {
                let within = self.value(within, cells, names)?.text()?;
                let start = self.count(start, cells, names)?;
                let from = start.checked_sub(1).and_then(|s| usize::try_from(s).ok());
                match from.and_then(|s| find.position(&within, s)) {
                    Some(at) => Item::Num(at.saturating_add(1) as f64),
                    None => self.value(other, cells, names)?,
                }
            }
            Node::Find(..) | Node::Sum(..) => Item::Num(self.number(n, cells, names)?),
            Node::Holds(find, within) => {
                let within = self.value(within, cells, names)?.text()?;
                Item::Bool(find.position(&within, 0).is_some())
            }
            Node::Join(a, b) => {
                let (a, b) = (self.value(a, cells, names)?, self.value(b, cells, names)?);
                if matches!((&a, &b), (Item::Blank, Item::Blank)) {
                    return Some(Item::Blank);
                }
                let joined = a.text()?.into_owned() + &b.text()?;
                (joined.len() <= MAX_TEXT).then_some(Item::Text(Cow::Owned(joined)))?
            }
            Node::Value(loc, a) => match self.value(a, cells, names)? {
                Item::Blank => Item::Blank,
                // (a text it cannot read is an error)
                v @ Item::Text(_) => Item::of(value_of(&v.v(), loc).ok()?)?,
                v => Item::of(value_of(&v.v(), Locale::en_us()).ok()?)?,
            },
            Node::Switch(v, cases, other) => {
                if stored(v, cells) || cases.iter().any(|(w, _)| stored(w, cells)) {
                    return None;
                }
                let v = self.value(v, cells, names)?;
                for (w, then) in cases {
                    let w = self.value(w, cells, names)?;
                    let same = match (&v, &w) {
                        (Item::Blank, Item::Blank) => true,
                        (Item::Blank, _) | (_, Item::Blank) => false,
                        (v, w) => cmp(self.lang, Cmp::Eq, &v.v(), &w.v()).ok()?,
                    };
                    if same {
                        return self.value(then, cells, names);
                    }
                }
                self.value(other, cells, names)?
            }
            Node::Divide(a, b, other) => {
                let (a, b) = (self.value(a, cells, names)?, self.value(b, cells, names)?);
                if matches!(a, Item::Text(_)) || matches!(b, Item::Text(_)) {
                    return None;
                }
                match divide(&a.v(), &b.v()).ok()? {
                    Some(v) => Item::of(v)?,
                    None => self.value(other, cells, names)?,
                }
            }
            Node::Format(f, loc, a) => {
                let t = format_value(&self.value(a, cells, names)?.v(), f, loc)?;
                (t.len() <= MAX_TEXT).then_some(Item::Text(Cow::Owned(t)))?
            }
            Node::Week(name, a, kind) => match self.value(a, cells, names)? {
                Item::Blank => Item::Blank,
                Item::Text(_) => return None,
                v => {
                    let x = num(&v.v()).ok()??;
                    let kind = self.count(kind, cells, names)?;
                    let day = (x.is_finite() && x.abs() <= 3.0e6).then(|| x.floor() as i64)?;
                    Item::of(week_part(name, day, kind).ok()?)?
                }
            },
            Node::Compare(op, a, b) => {
                // (a constant matches a stored text in the way its column stores it)
                if stored(a, cells) || stored(b, cells) {
                    return None;
                }
                let (a, b) = (self.value(a, cells, names)?, self.value(b, cells, names)?);
                if let (Item::Text(a), Item::Text(b)) = (&a, &b)
                    && a == b
                {
                    return Some(Item::Bool(matches!(
                        op,
                        Cmp::Eq | Cmp::StrictEq | Cmp::Le | Cmp::Ge
                    )));
                }
                // (plain texts are equal when they are but for the case of their letters)
                if let (Item::Text(x), Item::Text(y), Cmp::Eq | Cmp::StrictEq | Cmp::Ne) = (&a, &b, op)
                    && is_plain_ascii(x)
                    && is_plain_ascii(y)
                {
                    return Some(Item::Bool(x.eq_ignore_ascii_case(y) != matches!(op, Cmp::Ne)));
                }
                Item::Bool(cmp(self.lang, *op, &a.v(), &b.v()).ok()?)
            }
            Node::Both(and, a, b) => {
                let a = self.value(a, cells, names)?.truth()?;
                match a == *and {
                    true => Item::Bool(self.value(b, cells, names)?.truth()?),
                    false => Item::Bool(a),
                }
            }
            Node::Not(a) => Item::Bool(!self.value(a, cells, names)?.truth()?),
            Node::IsBlank(a) => Item::Bool(matches!(self.value(a, cells, names)?, Item::Blank)),
            Node::If(c, a, b) => match self.value(c, cells, names)?.truth()? {
                true => self.value(a, cells, names)?,
                false => self.value(b, cells, names)?,
            },
            Node::Part(part, a) => match self.value(a, cells, names)? {
                Item::Blank => Item::Blank,
                Item::Text(_) => return None,
                Item::Date(x) => Item::Num(part.from(x)?),
                Item::Num(x) => Item::Num(part.of_number(x)?),
                v => Item::Num(part.of_number(num(&v.v()).ok()??)?),
            },
            Node::One(name, f, a) => match self.value(a, cells, names)? {
                Item::Text(_) => return None,
                v => Item::of(f(name, &v.v()).ok()?)?,
            },
            Node::Two(name, f, a, b) => match (self.value(a, cells, names)?, self.value(b, cells, names)?) {
                (Item::Text(_), _) | (_, Item::Text(_)) => return None,
                (a, b) => Item::of(f(name, &a.v(), &b.v()).ok()?)?,
            },
        })
    }
}

/// Whether an expression is one of the columns read, and the second one.
pub(super) type Reads<'r, 'c, 'a> = &'r mut dyn FnMut(&mut Engine<'c, 'a>, &Expr) -> Option<bool>;

/// The variables around a part of the expression, innermost last.
struct Names {
    known: Vec<String>,
    env: Env,
}

impl<'c, 'a> Engine<'c, 'a> {
    /// `e` as an expression of the values of one column, or of two, which `reads` tells; `None`: it is not one
    /// computed so.
    pub(super) fn of_one_column(
        &mut self,
        e: &Expr,
        s: &Scope,
        reads: Reads<'_, 'c, 'a>,
    ) -> Result<Option<OfOne>, Fail> {
        let mut names = Names {
            known: Vec::new(),
            env: s.env.clone(),
        };
        let root = self.of_one_node(e, s, reads, &mut names, 0)?;
        Ok(root.map(|root| OfOne {
            root,
            lang: self.lang,
        }))
    }

    fn of_one_node(
        &mut self,
        e: &Expr,
        s: &Scope,
        reads: Reads<'_, 'c, 'a>,
        names: &mut Names,
        depth: usize,
    ) -> Result<Option<Node>, Fail> {
        if depth > MAX_DEPTH || names.known.len() > MAX_NAMES {
            return Ok(None);
        }
        let d = depth.saturating_add(1);
        if let Expr::Name { name, .. } = e {
            let lower = name.to_lowercase();
            if let Some(at) = names.known.iter().rposition(|n| *n == lower) {
                return Ok(Some(Node::Name(at)));
            }
        }
        if self.reads_no_row(e, &names.env, &Bound::default(), 0) {
            let env = names.env.clone();
            return match self.value_once(e, &Scope { env: &env, ..*s }) {
                Ok(v) => Ok(Some(Node::Const(v))),
                Err(f) if stops(&f) => Err(f),
                Err(_) => Ok(None),
            };
        }
        if let Some(second) = reads(self, e) {
            return Ok(Some(Node::Cell(second)));
        }
        macro_rules! at {
            ($e:expr) => {
                match self.of_one_node($e, s, reads, names, d)? {
                    Some(n) => Box::new(n),
                    None => return Ok(None),
                }
            };
        }
        // a constant argument, as a text
        macro_rules! fixed {
            ($e:expr) => {
                match self.of_one_node($e, s, reads, names, d)? {
                    Some(Node::Const(V::Date(_))) => return Ok(None),
                    Some(Node::Const(v)) => text_of(&v),
                    _ => return Ok(None),
                }
            };
        }
        let one = || Box::new(Node::Const(V::Num(1.0)));
        Ok(Some(match e {
            Expr::Var { bindings, body, .. } => {
                let (known, held) = (names.known.len(), names.env.len());
                let mut all = Vec::with_capacity(bindings.len());
                let mut last = None;
                let mut whole = true;
                for b in bindings {
                    let table = self.is_table_expr(&b.value, &names.env);
                    let n = match table {
                        true => None,
                        false => self.of_one_node(&b.value, s, reads, names, d)?,
                    };
                    let Some(n) = n else {
                        whole = false;
                        break;
                    };
                    all.push(n);
                    let name = b.name.to_lowercase();
                    // (its name in the scope holds nothing the evaluator could read instead)
                    names
                        .env
                        .push((name.clone(), Bind::T(Tab::rows_of(0, Vec::new()))));
                    names.known.push(name);
                }
                if whole {
                    last = self.of_one_node(body, s, reads, names, d)?;
                }
                names.known.truncate(known);
                names.env.truncate(held);
                match last {
                    Some(last) => Node::Names(all, Box::new(last)),
                    None => return Ok(None),
                }
            }
            Expr::Unary { op, operand, .. } if op.eq_ignore_ascii_case("NOT") => Node::Not(at!(operand)),
            Expr::Binary { op, lhs, rhs, .. } => match (op.as_str(), Cmp::of(op)) {
                ("&", _) => Node::Join(at!(lhs), at!(rhs)),
                ("&&", _) => Node::Both(true, at!(lhs), at!(rhs)),
                ("||", _) => Node::Both(false, at!(lhs), at!(rhs)),
                ("+", _) => Node::Sum('+', at!(lhs), at!(rhs)),
                ("-", _) => Node::Sum('-', at!(lhs), at!(rhs)),
                ("*", _) => Node::Sum('*', at!(lhs), at!(rhs)),
                ("/", _) => Node::Sum('/', at!(lhs), at!(rhs)),
                (_, Some(op)) => Node::Compare(op, at!(lhs), at!(rhs)),
                _ => return Ok(None),
            },
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                match (up.as_str(), args.as_slice()) {
                    ("LEFT", [Some(t)]) => Node::Left(at!(t), one()),
                    ("LEFT", [Some(t), Some(n)]) => Node::Left(at!(t), at!(n)),
                    ("RIGHT", [Some(t)]) => Node::Right(at!(t), one()),
                    ("RIGHT", [Some(t), Some(n)]) => Node::Right(at!(t), at!(n)),
                    ("MID", [Some(t), Some(from), Some(n)]) => Node::Mid(at!(t), at!(from), at!(n)),
                    ("LEN", [Some(t)]) => Node::Len(at!(t)),
                    ("UPPER" | "LOWER", [Some(t)]) => Node::Case(up == "UPPER", at!(t)),
                    ("TRIM", [Some(t)]) => Node::Trim(at!(t)),
                    ("SUBSTITUTE", [Some(t), Some(old), Some(new)]) => {
                        let (t, old, new) = (at!(t), fixed!(old), fixed!(new));
                        match old.is_empty() {
                            true => return Ok(None),
                            false => Node::Replace(t, old, new),
                        }
                    }
                    ("SEARCH" | "FIND", [Some(find), Some(within), rest @ ..]) if rest.len() <= 2 => {
                        let Some(find) = Finder::new(&fixed!(find), up == "SEARCH") else {
                            return Ok(None);
                        };
                        let within = at!(within);
                        let start = match rest.first().and_then(Option::as_ref) {
                            Some(start) => at!(start),
                            None => one(),
                        };
                        let other = match rest.get(1).and_then(Option::as_ref) {
                            Some(other) => Some(at!(other)),
                            None => None,
                        };
                        Node::Find(Box::new(find), within, start, other)
                    }
                    ("CONTAINSSTRING" | "CONTAINSSTRINGEXACT", [Some(within), Some(find)]) => {
                        let within = at!(within);
                        let Some(find) = Finder::new(&fixed!(find), up == "CONTAINSSTRING") else {
                            return Ok(None);
                        };
                        Node::Holds(Box::new(find), within)
                    }
                    ("CONCATENATE", [Some(a), Some(b)]) => Node::Join(at!(a), at!(b)),
                    ("VALUE", [Some(a)]) => match self.culture(None) {
                        Ok(loc) => Node::Value(loc, at!(a)),
                        Err(_) => return Ok(None),
                    },
                    ("NOT", [Some(a)]) => Node::Not(at!(a)),
                    ("ISBLANK", [Some(a)]) => Node::IsBlank(at!(a)),
                    ("IF", [Some(c), Some(a)]) => Node::If(at!(c), at!(a), Box::new(Node::Const(V::Blank))),
                    ("IF", [Some(c), Some(a), Some(b)]) => Node::If(at!(c), at!(a), at!(b)),
                    ("SWITCH", [Some(v), rest @ ..]) if rest.len() >= 2 => {
                        let v = at!(v);
                        let mut cases = Vec::with_capacity(rest.len() / 2);
                        let mut other = Box::new(Node::Const(V::Blank));
                        for pair in rest.chunks(2) {
                            match pair {
                                [Some(w), Some(then)] => cases.push((*at!(w), *at!(then))),
                                [Some(x)] => other = at!(x),
                                _ => return Ok(None),
                            }
                        }
                        Node::Switch(v, cases, other)
                    }
                    ("DIVIDE", [Some(a), Some(b)]) => {
                        Node::Divide(at!(a), at!(b), Box::new(Node::Const(V::Blank)))
                    }
                    ("DIVIDE", [Some(a), Some(b), Some(other)]) => Node::Divide(at!(a), at!(b), at!(other)),
                    ("FORMAT", [Some(a), Some(f)]) => match self.culture(None) {
                        Ok(loc) => Node::Format(fixed!(f), loc, at!(a)),
                        Err(_) => return Ok(None),
                    },
                    ("WEEKDAY", [Some(a)]) => Node::Week("WEEKDAY", at!(a), one()),
                    ("WEEKDAY", [Some(a), Some(kind)]) => Node::Week("WEEKDAY", at!(a), at!(kind)),
                    ("WEEKNUM", [Some(a)]) => Node::Week("WEEKNUM", at!(a), one()),
                    ("WEEKNUM", [Some(a), Some(kind)]) => Node::Week("WEEKNUM", at!(a), at!(kind)),
                    ("ABS", [Some(a)]) => Node::One("ABS", abs_int_sign, at!(a)),
                    ("INT", [Some(a)]) => Node::One("INT", abs_int_sign, at!(a)),
                    ("SIGN", [Some(a)]) => Node::One("SIGN", abs_int_sign, at!(a)),
                    ("ROUND", [Some(a), Some(n)]) => {
                        Node::Two("ROUND", |_, a, n| round(a, n), at!(a), at!(n))
                    }
                    (_, [Some(a)]) => match (Moment::of(&up), of_one(&up)) {
                        (Some(part), _) => Node::Part(part, at!(a)),
                        (None, Some((name, f))) => Node::One(name, f, at!(a)),
                        _ => return Ok(None),
                    },
                    // (`MOD` of whole numbers past a double's is told by the types of its sides)
                    (_, [Some(a), Some(b)]) if up != "MOD" => match of_two(&up) {
                        Some((name, f)) => Node::Two(name, f, at!(a), at!(b)),
                        None => return Ok(None),
                    },
                    _ => return Ok(None),
                }
            }
            _ => return Ok(None),
        }))
    }
}
