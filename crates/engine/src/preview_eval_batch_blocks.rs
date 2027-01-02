//! An expression of values computed some rows at a time (`docs/dev/engine.md`, "Texts and dates made in a
//! question"): each operation gives the values
//! of a block of rows before the next one reads them. Numbers are arrays of numbers; a text is the place it is stored
//! at, or a piece of it; texts that are made are written one after the other, not each in memory of its own.
//!
//! Role: evaluate dax-expression row

use std::borrow::Cow;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use bicraft_scan::pool::Looking as _;
use bicraft_vertipaq::CellValue;

use super::super::super::Fail;
use super::super::super::store::{ColData, Decoded, DerivedSet};
use super::super::pieces::{self, Moment};
use super::super::stack::walk;
use super::super::text::{self, week_part};
use super::super::textof::Finder;
use super::super::tuples::BLANK;
use super::super::{V, date_part, dax_error, num, text_of, truth, whole};
use super::cols::{Args, Codes, Column, Data, Errors, Wrong, caught, of_measure, whole_as_is};
use super::func::{Kernel, Known, count, endless, nearest};
use super::text::Op;
use crate::preview::limit;

/// Rows of a block: what is computed of them stays in a core's own cache.
pub(super) const BLOCK: usize = limit(1 << 10, 8);

/// A value: a text is the stored one, or a piece of it, as long as it can be.
#[derive(Clone)]
enum Item<'t> {
    Text(Cow<'t, str>),
    /// Any other value.
    Is(V),
}

/// A value read from a block.
enum Got<'a> {
    Text(&'a str),
    Is(V),
}

impl<'a> Got<'a> {
    fn is_blank(&self) -> bool {
        matches!(self, Got::Is(V::Blank))
    }

    fn text(self) -> Cow<'a, str> {
        match self {
            Got::Text(t) => Cow::Borrowed(t),
            Got::Is(V::Blank) => Cow::Borrowed(""),
            Got::Is(v) => Cow::Owned(text_of(&v)),
        }
    }

    fn into_v(self) -> V {
        match self {
            Got::Text(t) => V::Text(t.to_string()),
            Got::Is(v) => v,
        }
    }

    /// Whether `IFERROR` does not keep it.
    fn is_endless(&self) -> bool {
        matches!(self, Got::Is(v) if endless(v))
    }
}

/// The values of a block, by place; those of rows that were not asked for mean nothing.
enum Of<'t> {
    /// The same in each.
    One(Item<'t>),
    /// Numbers, or dates (`true`); [`BLANK`]: a blank.
    Nums(bool, Vec<f64>),
    /// Whole numbers, some of which a double may not hold; the rows that are blank.
    Wholes(Vec<i64>, Vec<bool>),
    Flags(Vec<bool>),
    /// Stored texts, or pieces of them, where they are; `None`: a blank.
    Texts(Vec<Option<&'t str>>),
    /// Pieces of texts that are all ASCII and stored one after the other: where each starts and ends;
    /// [`NO_TEXT`]: a blank.
    Slices(&'t str, Vec<(u32, u32)>),
    /// Texts made, one after the other: where each starts and ends; [`NO_TEXT`]: a blank.
    Written(String, Vec<(u32, u32)>),
    Items(Vec<Item<'t>>),
}

const NO_TEXT: (u32, u32) = (u32::MAX, 0);

/// The values of a block, and the numbers of the errors of those that have none (empty: every row has a value).
pub(super) struct Cells<'t> {
    of: Of<'t>,
    err: Vec<u32>,
}

/// The errors met in a block, numbered from 1. They are not looked for among one another: most go away with the
/// block, dropped by what reads them.
#[derive(Default)]
pub(super) struct Wrongs(RefCell<Vec<Wrong>>);

impl Wrongs {
    fn note(&self, e: Wrong) -> u32 {
        let mut all = self.0.borrow_mut();
        // (rows that share an error follow one another)
        if !all.last().is_some_and(|l| Arc::ptr_eq(l, &e)) {
            all.push(e);
        }
        u32::try_from(all.len()).unwrap_or(u32::MAX)
    }

    fn fail(&self, f: Fail) -> u32 {
        self.note(Wrong::new(f))
    }

    /// The number of an expression that has no such part: none is made so.
    fn odd(&self) -> u32 {
        self.fail(Fail::Unsupported("an expression without one of its parts".into()))
    }

    fn get(&self, k: u32) -> Option<Wrong> {
        self.0.borrow().get((k as usize).checked_sub(1)?).cloned()
    }

    /// Whether `IFERROR` catches error `k`.
    fn caught(&self, k: u32) -> bool {
        self.get(k).is_some_and(|e| caught(&e))
    }
}

fn is_blank(x: f64) -> bool {
    x.to_bits() == BLANK
}

impl<'t> Cells<'t> {
    /// The text of row `p` where it is stored, or a piece of it, when its texts are such; a blank is empty.
    #[inline]
    fn stored(&self, p: usize) -> Option<&'t str> {
        match &self.of {
            Of::Texts(v) => Some(v.get(p).copied().flatten().unwrap_or_default()),
            Of::Slices(all, at) => {
                let (a, b) = at.get(p).copied()?;
                Some(all.get(a as usize..b as usize).unwrap_or_default())
            }
            _ => None,
        }
    }
}

impl Cells<'_> {
    #[inline]
    fn mark(&self, p: usize) -> u32 {
        self.err.get(p).copied().unwrap_or(0)
    }

    #[inline]
    fn get(&self, p: usize) -> Got<'_> {
        match &self.of {
            Of::One(Item::Text(t)) => Got::Text(t),
            Of::One(Item::Is(v)) => Got::Is(v.clone()),
            Of::Nums(date, v) => Got::Is(match v.get(p) {
                Some(x) if is_blank(*x) => V::Blank,
                Some(x) if *date => V::Date(*x),
                Some(x) => V::Num(*x),
                None => V::Blank,
            }),
            Of::Wholes(v, blank) => Got::Is(match v.get(p) {
                Some(n) if blank.get(p) != Some(&true) => V::whole(*n),
                _ => V::Blank,
            }),
            Of::Flags(v) => Got::Is(v.get(p).map_or(V::Blank, |b| V::Bool(*b))),
            Of::Texts(v) => match v.get(p) {
                Some(Some(t)) => Got::Text(t),
                _ => Got::Is(V::Blank),
            },
            Of::Slices(all, at) => match at.get(p).and_then(|(a, b)| all.get(*a as usize..*b as usize)) {
                Some(t) => Got::Text(t),
                None => Got::Is(V::Blank),
            },
            Of::Written(all, at) => match at.get(p).and_then(|(a, b)| all.get(*a as usize..*b as usize)) {
                Some(t) => Got::Text(t),
                None => Got::Is(V::Blank),
            },
            Of::Items(v) => match v.get(p) {
                Some(Item::Text(t)) => Got::Text(t),
                Some(Item::Is(v)) => Got::Is(v.clone()),
                None => Got::Is(V::Blank),
            },
        }
    }

    /// The number of row `p`, when it is one that is no date and no blank.
    #[inline]
    fn number(&self, p: usize) -> Option<f64> {
        match &self.of {
            Of::Nums(false, v) => v.get(p).copied().filter(|x| !is_blank(*x)),
            Of::Wholes(v, blank) => {
                let n = v
                    .get(p)
                    .filter(|n| whole::is_small(**n) && blank.get(p) != Some(&true));
                n.map(|n| *n as f64)
            }
            Of::One(Item::Is(V::Num(x))) => Some(*x),
            _ => None,
        }
    }

    /// The number of characters row `p` gives, or a position.
    fn count(&self, p: usize, to: &Wrongs) -> Result<i64, u32> {
        match self.mark(p) {
            0 => {}
            e => return Err(e),
        }
        match self.number(p) {
            Some(x) if x.abs() <= 1.0e9 => Ok(x as i64),
            _ => count(&self.get(p).into_v()).map_err(|e| to.note(e)),
        }
    }

    /// [`Self::count`] of `LEFT`, `RIGHT` and `MID`.
    fn nearest(&self, p: usize, to: &Wrongs) -> Result<i64, u32> {
        match self.mark(p) {
            0 => {}
            e => return Err(e),
        }
        match self.number(p) {
            Some(x) if x.abs() <= 1.0e9 => Ok(pieces::nearest(x) as i64),
            _ => nearest(&self.get(p).into_v()).map_err(|e| to.note(e)),
        }
    }

    fn truth(&self, p: usize, to: &Wrongs) -> Result<bool, u32> {
        match self.mark(p) {
            0 => {}
            e => return Err(e),
        }
        match &self.of {
            Of::Flags(v) => Ok(v.get(p) == Some(&true)),
            _ => truth(&self.get(p).into_v()).map_err(|f| to.fail(f)),
        }
    }

    /// Gives the rows `0..n` in turn to `keep`, their errors those of `all`.
    pub(super) fn each(
        &self,
        n: usize,
        all: &Wrongs,
        mut keep: impl FnMut(Cell<'_>) -> Option<()>,
    ) -> Option<()> {
        for p in (0..n).looking() {
            keep(match self.mark(p) {
                0 => match self.get(p) {
                    Got::Text(t) => Cell::Text(t),
                    Got::Is(v) => Cell::Is(v),
                },
                e => Cell::Err(all.get(e)?),
            })?;
        }
        Some(())
    }

    /// Whether its texts are stored ones, or pieces of them: at one place there is one text.
    pub(super) fn stays(&self) -> bool {
        matches!(
            self.of,
            Of::Texts(_) | Of::Slices(..) | Of::One(Item::Text(Cow::Borrowed(_)))
        )
    }

    /// Where its texts are, when they are pieces of one and none is an error.
    pub(super) fn slices(&self) -> Option<(&str, &[(u32, u32)])> {
        match &self.of {
            Of::Slices(all, at) if self.err.is_empty() => Some((all, at)),
            _ => None,
        }
    }

    /// Its truths, when it holds nothing else and no error.
    pub(super) fn truths(&self) -> Option<&[bool]> {
        match &self.of {
            Of::Flags(v) if self.err.is_empty() => Some(v),
            _ => None,
        }
    }

    /// Its numbers as they are held, and whether they are dates, when it holds nothing else and no error.
    pub(super) fn numbers(&self) -> Option<(bool, &[f64])> {
        match &self.of {
            Of::Nums(date, v) if self.err.is_empty() => Some((*date, v)),
            _ => None,
        }
    }
}

/// What a function of one text gave of the last short texts of a block: short ones often come again, and are then
/// neither read nor told wrong twice.
struct Met<'a> {
    of: &'a Cells<'a>,
    slots: Vec<Option<(&'a str, Result<V, u32>)>>,
    found: usize,
    lost: usize,
}

impl<'a> Met<'a> {
    /// The bytes of a text that is kept, at most.
    const SHORT: usize = 16;
    /// The texts kept, a power of two.
    const SLOTS: usize = 256;

    /// `None`: not one of `args` alone differs between the rows, or it holds no texts.
    fn of(args: &'a [Rc<Cells<'a>>]) -> Option<Met<'a>> {
        let mut differ = args
            .iter()
            .filter(|c| !matches!(c.of, Of::One(_)) || !c.err.is_empty());
        let (of, None) = (differ.next()?, differ.next()) else {
            return None;
        };
        matches!(of.of, Of::Texts(_) | Of::Slices(..) | Of::Written(..)).then(|| Met {
            of,
            slots: vec![None; Met::SLOTS],
            found: 0,
            lost: 0,
        })
    }

    /// The text of row `p`, when it may be kept; `None` too once few came again.
    #[inline]
    fn text(&self, p: usize) -> Option<&'a str> {
        let rare = self.lost > Met::SLOTS && self.found < self.lost;
        match self.of.get(p) {
            Got::Text(t) if !rare && t.len() <= Met::SHORT && self.of.mark(p) == 0 => Some(t),
            _ => None,
        }
    }

    #[inline]
    fn slot(t: &str) -> usize {
        let mixed = t.bytes().fold(t.len() as u32, |h, b| {
            (h ^ u32::from(b)).wrapping_mul(0x9E37_79B1).rotate_left(7)
        });
        mixed as usize & Met::SLOTS.wrapping_sub(1)
    }

    #[inline]
    fn told(&mut self, t: &str) -> Option<Result<V, u32>> {
        match self.slots.get(Met::slot(t)) {
            Some(Some((of, told))) if *of == t => {
                self.found = self.found.saturating_add(1);
                Some(told.clone())
            }
            _ => {
                self.lost = self.lost.saturating_add(1);
                None
            }
        }
    }

    fn keep(&mut self, t: &'a str, told: &Result<V, u32>) {
        if let Some(slot) = self.slots.get_mut(Met::slot(t)) {
            *slot = Some((t, told.clone()));
        }
    }
}

/// What [`Cells::each`] gives of a row.
pub(super) enum Cell<'a> {
    Text(&'a str),
    Is(V),
    Err(Wrong),
}

/// The values of a block being made, blank where nothing is set.
struct Build<'t> {
    n: usize,
    of: Option<Of<'t>>,
    /// A blank was set: truths have none.
    blank: bool,
    err: Vec<u32>,
}

impl<'t> Build<'t> {
    fn new(n: usize) -> Build<'t> {
        Build {
            n,
            of: None,
            blank: false,
            err: Vec::new(),
        }
    }

    fn done(self) -> Rc<Cells<'t>> {
        Rc::new(Cells {
            of: self.of.unwrap_or(Of::One(Item::Is(V::Blank))),
            err: self.err,
        })
    }

    fn fail(&mut self, p: usize, e: u32) {
        self.err.resize(self.n, 0);
        if let Some(m) = self.err.get_mut(p) {
            *m = e;
        }
    }

    /// Holds the values one by one from now on.
    fn loosen(&mut self) {
        if matches!(self.of, Some(Of::Items(_))) {
            return;
        }
        let was = Cells {
            of: self.of.take().unwrap_or(Of::One(Item::Is(V::Blank))),
            err: Vec::new(),
        };
        let own = |p: usize| match (&was.of, was.get(p)) {
            (Of::Texts(_) | Of::Slices(..), Got::Text(_)) => match was.stored(p) {
                Some(t) => Item::Text(Cow::Borrowed(t)),
                None => Item::Is(V::Blank),
            },
            (_, Got::Text(t)) => Item::Text(Cow::Owned(t.to_string())),
            (_, Got::Is(v)) => Item::Is(v),
        };
        self.of = Some(Of::Items((0..self.n).map(own).collect()));
    }

    fn item(&mut self, p: usize, v: Item<'t>) {
        self.loosen();
        if let Some(Of::Items(all)) = &mut self.of
            && let Some(slot) = all.get_mut(p)
        {
            *slot = v;
        }
    }

    /// A whole number that a double may not hold.
    fn whole(&mut self, p: usize, n: i64) {
        let held = match self.of.take() {
            None => Some(Of::Wholes(vec![0; self.n], vec![true; self.n])),
            // (the numbers before it, when each is a whole one)
            Some(Of::Nums(false, v)) => {
                let as_whole = |x: &f64| match is_blank(*x) {
                    true => Some(0),
                    false => whole_as_is(*x),
                };
                Some(match v.iter().map(as_whole).collect() {
                    Some(all) => Of::Wholes(all, v.iter().map(|x| is_blank(*x)).collect()),
                    None => Of::Nums(false, v),
                })
            }
            other => other,
        };
        self.of = held;
        match &mut self.of {
            Some(Of::Wholes(v, blank)) => {
                if let (Some(slot), Some(b)) = (v.get_mut(p), blank.get_mut(p)) {
                    (*slot, *b) = (n, false);
                }
            }
            _ => self.item(p, Item::Is(V::whole(n))),
        }
    }

    #[inline]
    fn double(&mut self, p: usize, date: bool, x: f64) {
        if self.of.is_none() {
            self.of = Some(Of::Nums(date, vec![f64::from_bits(BLANK); self.n]));
        }
        match &mut self.of {
            Some(Of::Nums(d, v)) if *d == date && !is_blank(x) => {
                if let Some(slot) = v.get_mut(p) {
                    *slot = x;
                }
            }
            Some(Of::Wholes(..)) if !date && let Some(n) = whole_as_is(x) => self.whole(p, n),
            _ => self.item(p, Item::Is(if date { V::Date(x) } else { V::Num(x) })),
        }
    }

    #[inline]
    fn flag(&mut self, p: usize, b: bool) {
        if self.of.is_none() && !self.blank {
            self.of = Some(Of::Flags(vec![false; self.n]));
        }
        match &mut self.of {
            Some(Of::Flags(v)) => {
                if let Some(slot) = v.get_mut(p) {
                    *slot = b;
                }
            }
            _ => self.item(p, Item::Is(V::Bool(b))),
        }
    }

    /// A stored text, or a piece of one.
    #[inline]
    fn place(&mut self, p: usize, t: &'t str) {
        if self.of.is_none() {
            self.of = Some(Of::Texts(vec![None; self.n]));
        }
        match &mut self.of {
            Some(Of::Texts(v)) => {
                if let Some(slot) = v.get_mut(p) {
                    *slot = Some(t);
                }
            }
            Some(Of::Written(..)) => self.write(p, &[t]),
            _ => self.item(p, Item::Text(Cow::Borrowed(t))),
        }
    }

    /// A text made of `parts`.
    fn write(&mut self, p: usize, parts: &[&str]) {
        if self.of.is_none() {
            self.of = Some(Of::Written(String::new(), vec![NO_TEXT; self.n]));
        }
        if let Some(Of::Texts(v)) = &self.of {
            // (the pieces before it, copied beside it)
            let mut all = String::new();
            let mut at = Vec::with_capacity(self.n);
            let mut fits = true;
            for t in v {
                at.push(match t {
                    None => NO_TEXT,
                    Some(t) => {
                        let from = u32::try_from(all.len());
                        all.push_str(t);
                        match (from, u32::try_from(all.len())) {
                            (Ok(a), Ok(b)) => (a, b),
                            _ => {
                                fits = false;
                                NO_TEXT
                            }
                        }
                    }
                });
            }
            if fits {
                self.of = Some(Of::Written(all, at));
            }
        }
        if let Some(Of::Written(all, at)) = &mut self.of {
            let from = u32::try_from(all.len());
            parts.iter().for_each(|t| all.push_str(t));
            if let (Ok(a), Ok(b), Some(slot)) = (from, u32::try_from(all.len()), at.get_mut(p)) {
                *slot = (a, b);
                return;
            }
        }
        self.item(p, Item::Text(Cow::Owned(parts.concat())));
    }

    /// `t` in capital (small) letters.
    fn cased(&mut self, p: usize, upper: bool, t: &str) {
        self.write(p, &[]);
        let Some(Of::Written(all, at)) = &mut self.of else {
            return self.item(p, Item::Text(Cow::Owned(pieces::cased(upper, t))));
        };
        pieces::push_cased(upper, t, all);
        match (at.get_mut(p), u32::try_from(all.len())) {
            (Some((_, end)), Ok(len)) => *end = len,
            _ => self.item(p, Item::Text(Cow::Owned(pieces::cased(upper, t)))),
        }
    }

    fn cow(&mut self, p: usize, t: Cow<'t, str>) {
        match t {
            Cow::Borrowed(t) => self.place(p, t),
            Cow::Owned(t) => self.write(p, &[&t]),
        }
    }

    fn v(&mut self, p: usize, v: V) {
        match v {
            V::Num(x) => self.double(p, false, x),
            V::Date(x) => self.double(p, true, x),
            V::Whole(n) => self.whole(p, n),
            V::Bool(b) => self.flag(p, b),
            V::Text(t) => self.write(p, &[&t]),
            V::Blank => match &self.of {
                // (what is held one by one after truths holds one for each row not met yet)
                Some(Of::Flags(_) | Of::Items(_)) => self.item(p, Item::Is(V::Blank)),
                _ => self.blank = true,
            },
            v => self.item(p, Item::Is(v)),
        }
    }

    fn told(&mut self, p: usize, v: Result<V, u32>) {
        match v {
            Ok(v) => self.v(p, v),
            Err(e) => self.fail(p, e),
        }
    }

    /// The value of row `p` of `c`, or its mark.
    fn copy(&mut self, p: usize, c: &Cells<'t>) {
        match (c.mark(p), &c.of) {
            (e @ 1.., _) => self.fail(p, e),
            (_, Of::Nums(date, v)) => match v.get(p) {
                Some(x) if !is_blank(*x) => self.double(p, *date, *x),
                _ => self.v(p, V::Blank),
            },
            (_, Of::Texts(v)) => match v.get(p) {
                Some(Some(t)) => self.place(p, t),
                _ => self.v(p, V::Blank),
            },
            (_, Of::Slices(_, at)) => match c.stored(p) {
                Some(t) if at.get(p) != Some(&NO_TEXT) => self.place(p, t),
                _ => self.v(p, V::Blank),
            },
            (_, Of::One(Item::Text(Cow::Borrowed(t)))) => self.place(p, t),
            _ => match c.get(p) {
                Got::Text(t) => self.write(p, &[t]),
                Got::Is(v) => self.v(p, v),
            },
        }
    }
}

/// A part of an expression.
pub(super) enum Node {
    /// The value of a leaf.
    Leaf(usize),
    Const(V),
    /// A variable, by its place among those around it.
    Name(usize),
    /// A part that the expression has several times ([`shared`]).
    Shared(usize),
    /// `VAR`: each computed in turn, whether the last one reads it or not.
    Names(Vec<Node>, Box<Node>),
    Op(Op, Vec<Node>),
    /// `SEARCH`, `FIND`, `CONTAINSSTRING` or `CONTAINSSTRINGEXACT` of a text that is always the same.
    Prepared(Op, Box<Finder>, Vec<Node>),
    Fun(Kernel, Vec<Node>),
    Cmp(&'static str, Kernel, Box<[Node; 2]>),
    If(Box<[Node; 3]>),
    Both(bool, Box<[Node; 2]>),
    First(Vec<Node>),
    Caught(Box<Node>, Box<Node>),
    Fails(Box<Node>),
    /// `ISBLANK`, which asks for no value.
    Blank(Box<Node>),
    /// The value of a measure, whose name an error may tell.
    Named(Arc<str>, Box<Node>),
}

impl Node {
    pub(super) fn op(op: Op, args: Vec<Node>) -> Node {
        let (at, fold) = match op {
            Op::Find(fold) => (0, fold),
            Op::Holds(fold) => (1, fold),
            _ => return Node::Op(op, args),
        };
        let find = match args.get(at) {
            Some(Node::Const(v)) => Finder::new(&text_of(v), fold),
            _ => None,
        };
        match find {
            Some(find) => Node::Prepared(op, Box::new(find), args),
            None => Node::Op(op, args),
        }
    }

    /// What it is made of.
    pub(super) fn made_of(&mut self) -> Vec<&mut Node> {
        match self {
            Node::Leaf(_) | Node::Const(_) | Node::Name(_) | Node::Shared(_) => Vec::new(),
            Node::Op(_, all) | Node::Prepared(_, _, all) | Node::Fun(_, all) | Node::First(all) => {
                all.iter_mut().collect()
            }
            Node::Names(all, last) => all.iter_mut().chain([last.as_mut()]).collect(),
            Node::Cmp(_, _, two) | Node::Both(_, two) => two.iter_mut().collect(),
            Node::If(all) => all.iter_mut().collect(),
            Node::Caught(a, b) => vec![a, b],
            Node::Fails(a) | Node::Blank(a) | Node::Named(_, a) => vec![a],
        }
    }

    /// Adds the leaves it reads to `leaves`; `false`: it reads a variable defined around it.
    pub(super) fn leaves(&mut self, around: usize, leaves: &mut Vec<usize>) -> bool {
        match self {
            Node::Leaf(k) => {
                leaves.push(*k);
                true
            }
            Node::Name(k) => *k >= around,
            _ => self.made_of().into_iter().all(|n| n.leaves(around, leaves)),
        }
    }

    /// Reads the leaf `to(k)` where it read `k`.
    pub(super) fn renumber(&mut self, to: &dyn Fn(usize) -> usize) {
        match self {
            Node::Leaf(k) => *k = to(*k),
            _ => self.made_of().into_iter().for_each(|n| n.renumber(to)),
        }
    }

    /// Notes in `most`, a place for each leaf, how many characters from its start are read of its text: the most of them,
    /// or `None` where any of them may be.
    fn read(&self, most: &mut [Option<usize>]) {
        let of = |v: &Node| match v {
            Node::Const(v) => nearest(v).ok().and_then(|n| usize::try_from(n).ok()),
            _ => None,
        };
        let mut note = |k: usize, n: Option<usize>| {
            if let Some(m) = most.get_mut(k) {
                *m = m.zip(n).map(|(m, n)| m.max(n));
            }
        };
        match self {
            Node::Leaf(k) => note(*k, None),
            // (what is shared is asked by itself)
            Node::Const(_) | Node::Name(_) | Node::Shared(_) => {}
            Node::Op(op, args) => match (op, args.as_slice()) {
                (Op::Left, [Node::Leaf(k)]) => note(*k, Some(1)),
                (Op::Left, [Node::Leaf(k), n]) if of(n).is_some() => note(*k, of(n)),
                (Op::Mid, [Node::Leaf(k), from, n]) => {
                    note(*k, of(from).zip(of(n)).and_then(|(a, b)| a.checked_add(b)));
                    from.read(most);
                    n.read(most);
                }
                _ => args.iter().for_each(|a| a.read(most)),
            },
            Node::Prepared(_, _, args) | Node::Fun(_, args) | Node::First(args) => {
                args.iter().for_each(|a| a.read(most))
            }
            Node::Names(all, last) => all.iter().chain([last.as_ref()]).for_each(|a| a.read(most)),
            Node::Cmp(_, _, two) | Node::Both(_, two) => two.iter().for_each(|a| a.read(most)),
            Node::If(all) => all.iter().for_each(|a| a.read(most)),
            Node::Caught(a, b) => {
                a.read(most);
                b.read(most);
            }
            Node::Fails(a) | Node::Blank(a) | Node::Named(_, a) => a.read(most),
        }
    }
}

/// The most characters from its start that `nodes` read of the text of each of `leaves` leaves; `None`: any of them may be. In
/// one walk for all the leaves: measures one in another are thousands of both.
pub(super) fn characters_read<'n>(
    nodes: impl Iterator<Item = &'n Node>,
    leaves: usize,
) -> Vec<Option<usize>> {
    let mut most = vec![Some(0); leaves];
    nodes.for_each(|n| n.read(&mut most));
    most
}

impl Node {
    /// Whether nothing of the text of leaf `k` is read but some first characters, how many being told by its values
    /// alone: those it takes from its start, or up to a text looked for in it.
    pub(super) fn starts(&self, k: usize) -> bool {
        let own = |n: &Node| matches!(n, Node::Leaf(l) if *l == k);
        let all = |all: &[Node]| all.iter().all(|n| n.starts(k));
        // (a text whose start is there is there: not one that `*` ends)
        let plain = |n: &Node| match n {
            Node::Const(V::Text(t)) => t.is_ascii() && !t.is_empty() && !t.contains(['*', '?', '~']),
            _ => false,
        };
        match self {
            Node::Leaf(_) => !own(self),
            Node::Const(_) | Node::Name(_) | Node::Shared(_) => true,
            Node::Op(Op::Left | Op::Mid, args) if args.first().is_some_and(own) => {
                args.get(1..).is_some_and(all)
            }
            Node::Prepared(Op::Find(_), _, args) if args.get(1).is_some_and(own) => {
                args.first().is_some_and(plain) && args.get(2..).is_some_and(all)
            }
            Node::Op(_, args) | Node::Prepared(_, _, args) | Node::Fun(_, args) | Node::First(args) => {
                all(args)
            }
            Node::Names(bound, last) => all(bound) && last.starts(k),
            Node::Cmp(_, _, two) | Node::Both(_, two) => all(two.as_slice()),
            Node::If(three) => all(three.as_slice()),
            Node::Caught(a, b) => a.starts(k) && b.starts(k),
            Node::Fails(a) | Node::Blank(a) | Node::Named(_, a) => a.starts(k),
        }
    }
}

/// Takes out of `node` the functions of leaves and constants alone that it has several times: each is computed once
/// for a block, whoever reads it.
pub(super) fn shared(node: &mut Node) -> Vec<Node> {
    /// What tells such a part; `None`: it reads something else.
    fn told(n: &Node, out: &mut String) -> Option<()> {
        match n {
            Node::Leaf(k) => out.push_str(&format!("#{k}")),
            Node::Const(v) => out.push_str(&format!("{v:?}")),
            Node::Op(op, args) | Node::Prepared(op, _, args) => {
                out.push_str(&format!("{op:?}("));
                for a in args {
                    told(a, out)?;
                    out.push(',');
                }
                out.push(')');
            }
            _ => return None,
        }
        Some(())
    }
    fn walk(n: &mut Node, f: &mut dyn FnMut(&mut Node) -> bool) {
        if f(n) {
            return;
        }
        n.made_of().into_iter().for_each(|n| walk(n, f));
    }
    let name = |n: &Node| {
        let mut out = String::new();
        let op = matches!(n, Node::Op(..) | Node::Prepared(..));
        (op && told(n, &mut out).is_some()).then_some(out)
    };
    let mut met: HashMap<String, (usize, Option<usize>)> = HashMap::new();
    walk(node, &mut |n| {
        // (the largest part: those inside one that comes again come with it)
        let Some(name) = name(n) else { return false };
        let times = met.entry(name).or_insert((0, None));
        times.0 = times.0.saturating_add(1);
        true
    });
    let mut parts = Vec::new();
    walk(node, &mut |n| {
        let Some((times, at)) = name(n).and_then(|name| met.get_mut(&name)) else {
            return false;
        };
        if *times < 2 {
            return true;
        }
        let k = *at.get_or_insert(parts.len());
        let own = std::mem::replace(n, Node::Shared(k));
        if k == parts.len() {
            parts.push(own);
        }
        true
    });
    parts
}

/// Where the values of a leaf are, by row or by the values computed.
pub(super) struct Leaf {
    /// The place of each one's value; `None`: its own.
    pub(super) at: Option<Codes>,
    /// The column of a table whose code says it in each row, unpacked a block at a time.
    pub(super) by: Option<InRows>,
    pub(super) of: Source,
    pub(super) err: Option<Errors>,
}

/// The codes of a column in the rows of its table, and the code each leads to, where they lead to another column.
pub(super) struct InRows {
    pub(super) data: Arc<ColData>,
    pub(super) through: Option<Codes>,
}

impl InRows {
    /// Those of the `n` rows from `from` on.
    fn codes(&self, from: usize, n: usize) -> Vec<u32> {
        let mut held = Vec::new();
        let mut codes = self.data.codes.col().block(from, n, &mut held).to_vec();
        if let Some(to) = &self.through {
            for c in &mut codes {
                *c = to.get(*c as usize).copied().unwrap_or(0);
            }
        }
        codes
    }
}

pub(super) enum Source {
    /// The texts of a model's column, where they are.
    Texts(Arc<ColData>),
    /// Its numbers, or dates (`true`), as doubles: read a block at a time, and the codes of its blanks.
    Numbers(Arc<ColData>, bool, Vec<usize>),
    Column(Column),
    /// Whole numbers held one a row: the ids of their rows, none below the first of the numbers, then `base + step × id`.
    Even(Arc<ColData>, Arc<DerivedSet>),
}

/// The whole numbers of a column one a row, as [`Source::Even`] holds them: their ids, the first that is one, what the
/// id 0 stands for and the step between two.
pub(super) fn even<'d>(
    d: &'d ColData,
    held: &'d DerivedSet,
) -> Option<(&'d bicraft_scan::Packed, u32, i64, i64)> {
    if let Some((ids, base, step)) = d.codes.affine() {
        return Some((ids, bicraft_vertipaq::FIRST_DATA_ID, base, step));
    }
    match held.by_value.get()?.as_ref()?.summed() {
        (ids, bicraft_scan::IdValues::Affine { first, base, step }) => Some((ids, first, base, step)),
        _ => None,
    }
}

/// An expression whose leaves are read, for some rows of a task.
pub(super) struct Block<'t> {
    pub(super) leaves: &'t [Leaf],
    pub(super) known: &'t Known,
    /// The texts of each leaf that were decoded for the task, and the first of them.
    pub(super) decoded: &'t [Option<Decoded>],
    pub(super) first: usize,
    /// The first row of the block, and how many there are.
    pub(super) from: usize,
    pub(super) n: usize,
    /// The parts that the expression has several times, and their values in this block once one was read.
    pub(super) parts: &'t [Node],
    pub(super) held: RefCell<Vec<Option<Rc<Cells<'t>>>>>,
    /// The texts decoded are the first so many characters alone ([`Node::starts`]), and whether one was read past them.
    pub(super) cut: Option<usize>,
    pub(super) short: std::cell::Cell<bool>,
    pub(super) wrongs: Wrongs,
}

/// The rows of a block asked for; `None`: all.
type Asked<'s> = Option<&'s [u32]>;

type Names<'t> = Vec<Rc<Cells<'t>>>;

impl<'t> Block<'t> {
    #[inline]
    fn each(&self, asked: Asked<'_>, mut f: impl FnMut(usize)) {
        match asked {
            None => (0..self.n).for_each(f),
            Some(rows) => rows.iter().for_each(|p| f(*p as usize)),
        }
    }

    fn leaf(&self, k: usize, asked: Asked<'_>) -> Rc<Cells<'t>> {
        let mut out = Build::new(self.n);
        let Some(leaf) = self.leaves.get(k) else {
            self.each(asked, |p| out.fail(p, self.wrongs.odd()));
            return out.done();
        };
        if let (Source::Column(c), None) = (&leaf.of, &leaf.err)
            && let (Data::Const(v), None) = (&c.data, &c.err)
        {
            return constant(v);
        }
        if let (Source::Numbers(d, date, blanks), None, None) = (&leaf.of, &leaf.at, &leaf.err) {
            let mut all = vec![0.0; self.n];
            if d.values.numbers(self.from, &mut all) {
                for k in blanks {
                    if let Some(x) = k.checked_sub(self.from).and_then(|k| all.get_mut(k)) {
                        *x = f64::from_bits(BLANK);
                    }
                }
                out.of = Some(Of::Nums(*date, all));
                return out.done();
            }
        }
        if let (Source::Even(d, held), None) = (&leaf.of, &leaf.err)
            && let Some((ids, first, base, step)) = even(d, held)
        {
            let mut own = vec![0u32; self.n];
            ids.fill_ids(self.from, &mut own);
            let value = |id: &u32| match *id < first {
                true => f64::from_bits(BLANK),
                // (each is one a double holds: who reads them so has seen it)
                false => base.wrapping_add(step.wrapping_mul(i64::from(*id))) as f64,
            };
            out.of = Some(Of::Nums(false, own.iter().map(value).collect()));
            return out.done();
        }
        let by = leaf.by.as_ref().map(|by| by.codes(self.from, self.n));
        let decoded = self.decoded.get(k).and_then(Option::as_ref);
        if let (Some(all), None, None, None) = (decoded, &leaf.at, &leaf.err, &by)
            && let Some((all, at)) = self
                .from
                .checked_sub(self.first)
                .and_then(|from| all.slices(from, self.n, NO_TEXT))
        {
            out.of = Some(Of::Slices(all, at));
            return out.done();
        }
        self.each(asked, |p| {
            let i = self.from.saturating_add(p);
            if let Some(e) = leaf.err.as_ref().and_then(|e| e.get(i)) {
                return out.fail(p, self.wrongs.note(Arc::clone(e)));
            }
            let at = match (&leaf.at, &by) {
                (_, Some(by)) => by.get(p).map_or(usize::MAX, |k| *k as usize),
                (None, None) => i,
                (Some(at), None) => at.get(i).map_or(usize::MAX, |k| *k as usize),
            };
            match &leaf.of {
                Source::Texts(d) => {
                    let held = match decoded {
                        Some(all) => at.checked_sub(self.first).and_then(|at| all.text(at)),
                        None => d.values.text_in_place(at),
                    };
                    match held {
                        Some(t) => out.place(p, t),
                        None if decoded.is_some() => out.v(p, V::Blank),
                        None => match d.values.cell(at) {
                            Cow::Borrowed(CellValue::Text(t)) => out.place(p, t),
                            Cow::Owned(CellValue::Text(t)) => out.write(p, &[&t]),
                            v => out.v(p, V::of_cell(&v)),
                        },
                    }
                }
                Source::Numbers(d, ..) | Source::Even(d, _) => out.v(p, V::of_cell(&d.values.cell(at))),
                Source::Column(c) => match (c.err.as_ref().and_then(|e| e.get(at)), &c.data) {
                    (Some(e), _) => out.fail(p, self.wrongs.note(Arc::clone(e))),
                    (_, Data::Nums(date, v, blank)) => match v.get(at) {
                        Some(x) if blank.as_ref().is_none_or(|b| b.get(at) != Some(&true)) => {
                            out.double(p, *date, *x);
                        }
                        _ => out.v(p, V::Blank),
                    },
                    _ => match c.get(at) {
                        Cow::Borrowed(V::Text(t)) => out.place(p, t),
                        v => out.v(p, v.into_owned()),
                    },
                },
            }
        });
        out.done()
    }

    /// The pieces that `LEFT` or `MID` takes of the pieces `at` of a text that is ASCII, the other arguments among `all`;
    /// `None`: these are not all plain numbers.
    fn sliced(&self, op: Op, at: &[(u32, u32)], all: &[Rc<Cells<'t>>]) -> Option<Vec<(u32, u32)>> {
        let plain = |x: f64| (0.0..1.0e9).contains(&x);
        // (a number, or one for each row)
        let of = |k: usize| -> Option<(u32, &[f64])> {
            let c = all.get(k)?;
            match &c.of {
                _ if !c.err.is_empty() => None,
                Of::One(Item::Is(V::Num(x))) if plain(*x) => Some((pieces::nearest(*x) as u32, &[])),
                Of::Nums(false, v) if v.len() >= at.len() && v.iter().all(|x| plain(*x)) => Some((0, v)),
                _ => None,
            }
        };
        let (from, n) = match op {
            Op::Left if all.len() == 1 => ((1, &[][..]), (1, &[][..])),
            Op::Left => ((1, &[][..]), of(1)?),
            _ => (of(1)?, of(2)?),
        };
        // (a start before the first character is an error)
        if from.0 == 0 && from.1.iter().any(|x| pieces::nearest(*x) < 1.0) || from.0 == 0 && from.1.is_empty()
        {
            return None;
        }
        let cut = self.cut.and_then(|c| u32::try_from(c).ok()).unwrap_or(u32::MAX);
        let mut short = false;
        let mut one = |(a, b): (u32, u32), from: u32, n: u32| {
            if (a, b) == NO_TEXT {
                return NO_TEXT;
            }
            let start = a.saturating_add(from.saturating_sub(1));
            let end = start.saturating_add(n);
            short |= end > b && b.wrapping_sub(a) >= cut;
            (start.min(b), end.min(b))
        };
        let made = match (from.1, n.1) {
            ([], []) => at.iter().map(|x| one(*x, from.0, n.0)).collect(),
            (v, []) => (at.iter().zip(v))
                .map(|(x, from)| one(*x, pieces::nearest(*from) as u32, n.0))
                .collect(),
            (from_, n_) => (at.iter().enumerate())
                .map(|(i, x)| {
                    let k = |v: &[f64], or: u32| v.get(i).map_or(or, |x| pieces::nearest(*x) as u32);
                    one(*x, k(from_, from.0), k(n_, n.0))
                })
                .collect(),
        };
        if short {
            self.short.set(true);
        }
        Some(made)
    }

    /// Where the one character `find` (`Some`: or its other case) is first in each of the pieces `at` of a text that is
    /// ASCII, from 1; one that has none is among `lost`.
    fn found(
        &self,
        (text, at): (&str, &[(u32, u32)]),
        find: (u8, Option<u8>),
        lost: &mut Vec<u32>,
    ) -> Vec<f64> {
        let cut = self.cut.and_then(|c| u32::try_from(c).ok()).unwrap_or(u32::MAX);
        let (one, other) = (find.0, find.1.unwrap_or(find.0));
        let mut out = Vec::with_capacity(at.len());
        for (p, (a, b)) in at.iter().enumerate() {
            let own = text.as_bytes().get(*a as usize..*b as usize).unwrap_or(&[]);
            match own.iter().position(|c| *c == one || *c == other) {
                Some(k) => out.push(k as f64 + 1.0),
                None => {
                    // (one that is not in the start of a text may be after it)
                    if b.wrapping_sub(*a) >= cut && (*a, *b) != NO_TEXT {
                        self.short.set(true);
                    }
                    lost.push(p as u32);
                    out.push(f64::from_bits(BLANK));
                }
            }
        }
        out
    }

    /// Whether the characters of `t` up to `to` are those of the text it stands for: it may be the start alone.
    #[inline]
    fn has(&self, t: &str, to: usize) -> bool {
        let whole = to <= t.len() || self.cut.is_none_or(|cut| t.len() < cut);
        if !whole {
            self.short.set(true);
        }
        whole
    }

    /// The value of `n` in each of the rows `asked`.
    pub(super) fn cells(&self, n: &'t Node, asked: Asked<'_>, names: &mut Names<'t>) -> Rc<Cells<'t>> {
        walk(|| self.cells_of(n, asked, names))
    }

    fn cells_of(&self, n: &'t Node, asked: Asked<'_>, names: &mut Names<'t>) -> Rc<Cells<'t>> {
        let mut out = Build::new(self.n);
        match n {
            Node::Leaf(k) => return self.leaf(*k, asked),
            Node::Const(v) => return constant(v),
            Node::Shared(k) => {
                if let Some(Some(c)) = self.held.borrow().get(*k) {
                    return Rc::clone(c);
                }
                let Some(n) = self.parts.get(*k) else {
                    self.each(asked, |p| out.fail(p, self.wrongs.odd()));
                    return out.done();
                };
                // (for every row: another reader may ask for others)
                let c = self.cells(n, None, &mut Vec::new());
                let mut held = self.held.borrow_mut();
                held.resize(self.parts.len(), None);
                if let Some(slot) = held.get_mut(*k) {
                    *slot = Some(Rc::clone(&c));
                }
                return c;
            }
            Node::Name(k) => match names.get(*k) {
                Some(c) => return Rc::clone(c),
                None => self.each(asked, |p| out.fail(p, self.wrongs.odd())),
            },
            Node::Names(all, last) => {
                let around = names.len();
                for n in all {
                    let c = self.cells(n, asked, names);
                    names.push(c);
                }
                let c = self.cells(last, asked, names);
                let failing: Vec<Rc<Cells<'t>>> =
                    names.drain(around..).filter(|c| !c.err.is_empty()).collect();
                if failing.is_empty() {
                    return c;
                }
                self.each(asked, |p| {
                    match failing.iter().map(|c| c.mark(p)).find(|e| *e != 0) {
                        Some(e) => out.fail(p, e),
                        None => out.copy(p, &c),
                    }
                });
            }
            Node::Op(op, args) => self.function(*op, args, asked, names, &mut out),
            Node::Prepared(op, find, args) => {
                let at = if matches!(op, Op::Holds(_)) { 0 } else { 1 };
                let within = self.argument(args, at, asked, names);
                let start = args.get(2).map(|n| self.cells(n, asked, names));
                let mut lost: Vec<u32> = Vec::new();
                let first = match args.get(2) {
                    None => true,
                    Some(n) => matches!(n, Node::Const(V::Num(x)) if *x == 1.0),
                };
                if let (Some((text, at)), Some(one), None, true, Op::Find(_)) =
                    (within.slices(), find.one(), asked, first, op)
                {
                    let made = self.found((text, at), one, &mut lost);
                    out.of = Some(Of::Nums(false, made));
                    self.otherwise(*op, &lost, args.get(3), names, &mut out);
                    return out.done();
                }
                self.each(asked, |p| {
                    if let e @ 1.. = within.mark(p) {
                        return out.fail(p, e);
                    }
                    let from = match &start {
                        _ if at == 0 => Ok(1),
                        None => Ok(1),
                        Some(c) => c.count(p, &self.wrongs),
                    };
                    let from = match from {
                        Ok(n) => n.checked_sub(1).and_then(|n| usize::try_from(n).ok()),
                        Err(e) => return out.fail(p, e),
                    };
                    let found = match within.get(p) {
                        Got::Text(t) => {
                            let found = from.and_then(|from| find.position(t, from));
                            // (one that is not in the start of a text may be after it)
                            if found.is_none() {
                                self.has(t, usize::MAX);
                            }
                            found
                        }
                        v => from.and_then(|from| find.position(&v.text(), from)),
                    };
                    match found {
                        _ if at == 0 => out.flag(p, found.is_some()),
                        Some(k) => out.double(p, false, k.saturating_add(1) as f64),
                        None => lost.push(p as u32),
                    }
                });
                self.otherwise(*op, &lost, args.get(3), names, &mut out);
            }
            Node::Fun(f, args) => {
                let args: Vec<Rc<Cells<'t>>> = args.iter().map(|n| self.cells(n, asked, names)).collect();
                // (of truths alone there are two values)
                if let ([one], None) = (args.as_slice(), asked)
                    && let Some(truths) = one.truths()
                {
                    let of = |b: bool| f(&Args::of(&[Ok(Cow::Owned(V::Bool(b)))]));
                    if let (Ok(V::Bool(no)), Ok(V::Bool(yes))) = (of(false), of(true)) {
                        out.of = Some(Of::Flags(
                            truths.iter().map(|b| if *b { yes } else { no }).collect(),
                        ));
                        return out.done();
                    }
                }
                let mut given: Vec<Result<Cow<'_, V>, Wrong>> = Vec::with_capacity(args.len());
                let mut met = Met::of(&args);
                self.each(asked, |p| {
                    let text = met.as_ref().and_then(|m| m.text(p));
                    if let Some(told) = met.as_mut().zip(text).and_then(|(m, t)| m.told(t)) {
                        return out.told(p, told);
                    }
                    given.clear();
                    given.extend(args.iter().map(|c| self.read(c, p)));
                    let told = f(&Args::of(&given)).map_err(|e| self.wrongs.note(e));
                    if let Some((m, t)) = met.as_mut().zip(text) {
                        m.keep(t, &told);
                    }
                    out.told(p, told);
                });
            }
            Node::Cmp(op, f, sides) => {
                let [a, b] = sides.as_ref();
                let (a, b) = (self.cells(a, asked, names), self.cells(b, asked, names));
                if asked.is_none()
                    && let Some(of) = plain(op, &a, &b, self.n)
                {
                    out.of = Some(of);
                    return out.done();
                }
                let how = Quick::of(op);
                self.each(asked, |p| {
                    let e = a.mark(p).max(if a.mark(p) == 0 { b.mark(p) } else { 0 });
                    if e != 0 {
                        return out.fail(p, e);
                    }
                    if let (Some(x), Some(y)) = (a.number(p), b.number(p)) {
                        match how {
                            Quick::Holds(f) => return out.flag(p, f(x, y)),
                            Quick::Makes(f) => {
                                let r = f(x, y);
                                if r.abs() < 1.0e15 {
                                    return out.double(p, false, r);
                                }
                            }
                            Quick::Not => {}
                        }
                    }
                    let (x, y) = match (a.get(p), b.get(p)) {
                        (Got::Text(x), Got::Text(y)) => match self.compared(op, x, y) {
                            Some(b) => return out.flag(p, b),
                            None => (V::Text(x.to_string()), V::Text(y.to_string())),
                        },
                        (x, y) => (x.into_v(), y.into_v()),
                    };
                    let told = f(&Args::of(&[Ok(Cow::Owned(x)), Ok(Cow::Owned(y))]));
                    out.told(p, told.map_err(|e| self.wrongs.note(e)));
                });
            }
            Node::If(all) => {
                let [c, a, b] = all.as_ref();
                let c = self.cells(c, asked, names);
                let (mut yes, mut no) = (Vec::new(), Vec::new());
                self.each(asked, |p| match c.truth(p, &self.wrongs) {
                    Ok(true) => yes.push(p as u32),
                    Ok(false) => no.push(p as u32),
                    Err(e) => out.fail(p, e),
                });
                // (one side alone, for every row: its values are the result)
                if out.err.is_empty() && (yes.is_empty() || no.is_empty()) {
                    return self.cells(if no.is_empty() { a } else { b }, asked, names);
                }
                self.into(a, &yes, names, &mut out);
                self.into(b, &no, names, &mut out);
            }
            Node::Both(and, two) => {
                let [a, b] = two.as_ref();
                let a = self.cells(a, asked, names);
                let mut left = Vec::new();
                self.each(asked, |p| match a.truth(p, &self.wrongs) {
                    Ok(t) if t == *and => left.push(p as u32),
                    Ok(t) => out.flag(p, t),
                    Err(e) => out.fail(p, e),
                });
                if !left.is_empty() {
                    let b = self.cells(b, Some(&left), names);
                    for p in left {
                        match b.truth(p as usize, &self.wrongs) {
                            Ok(t) => out.flag(p as usize, t),
                            Err(e) => out.fail(p as usize, e),
                        }
                    }
                }
            }
            Node::First(all) => {
                let mut left: Option<Vec<u32>> = asked.map(<[u32]>::to_vec);
                for (k, n) in all.iter().enumerate() {
                    if left.as_ref().is_some_and(Vec::is_empty) {
                        break;
                    }
                    let c = self.cells(n, left.as_deref(), names);
                    let last = k.saturating_add(1) == all.len();
                    let mut next = Vec::new();
                    self.each(left.as_deref(), |p| match c.mark(p) == 0 && c.get(p).is_blank() {
                        true if last => out.v(p, V::Blank),
                        true => next.push(p as u32),
                        false => out.copy(p, &c),
                    });
                    left = Some(next);
                }
            }
            Node::Caught(a, b) => {
                let a = self.cells(a, asked, names);
                let mut left = Vec::new();
                self.each(asked, |p| match a.mark(p) {
                    0 if !a.get(p).is_endless() => out.copy(p, &a),
                    e if e != 0 && !self.wrongs.caught(e) => out.fail(p, e),
                    _ => left.push(p as u32),
                });
                self.into(b, &left, names, &mut out);
            }
            Node::Blank(a) => {
                if let (Node::Leaf(k), None) = (a.as_ref(), asked)
                    && let Some(leaf) = self.leaves.get(*k)
                    && let (Source::Texts(d), None, None, None) = (&leaf.of, &leaf.at, &leaf.by, &leaf.err)
                {
                    let blank = |p: usize| d.values.is_blank(self.from.saturating_add(p));
                    out.of = Some(Of::Flags((0..self.n).map(blank).collect()));
                    return out.done();
                }
                let a = self.cells(a, asked, names);
                self.each(asked, |p| match a.mark(p) {
                    0 => out.flag(p, a.get(p).is_blank()),
                    e => out.fail(p, e),
                });
            }
            Node::Fails(a) => {
                let a = self.cells(a, asked, names);
                self.each(asked, |p| match a.mark(p) {
                    0 => out.flag(p, a.get(p).is_endless()),
                    e if self.wrongs.caught(e) => out.flag(p, true),
                    e => out.fail(p, e),
                });
            }
            Node::Named(name, a) => {
                let a = self.cells(a, asked, names);
                if a.err.is_empty() {
                    return a;
                }
                let named = |e: u32| match self.wrongs.get(e) {
                    Some(w) => self.wrongs.fail(of_measure(&w, name)),
                    None => e,
                };
                self.each(asked, |p| match a.mark(p) {
                    0 => out.copy(p, &a),
                    e => out.fail(p, named(e)),
                });
            }
        }
        out.done()
    }

    /// The value of row `p` of `c`, or its error.
    fn read(&self, c: &Cells<'_>, p: usize) -> Result<Cow<'static, V>, Wrong> {
        match c.mark(p) {
            0 => Ok(Cow::Owned(c.get(p).into_v())),
            e => match self.wrongs.get(e) {
                Some(e) => Err(e),
                None => Ok(Cow::Owned(V::Blank)),
            },
        }
    }

    /// The values of `n` in the rows `rows`, put in `out`: branches in branches are not gathered level by level.
    fn into(&self, n: &'t Node, rows: &[u32], names: &mut Names<'t>, out: &mut Build<'t>) {
        if rows.is_empty() {
            return;
        }
        match n {
            Node::If(all) => {
                let [c, a, b] = all.as_ref();
                let c = self.cells(c, Some(rows), names);
                let (mut yes, mut no) = (Vec::new(), Vec::new());
                for p in rows {
                    match c.truth(*p as usize, &self.wrongs) {
                        Ok(true) => yes.push(*p),
                        Ok(false) => no.push(*p),
                        Err(e) => out.fail(*p as usize, e),
                    }
                }
                self.into(a, &yes, names, out);
                self.into(b, &no, names, out);
            }
            Node::Const(V::Text(t)) => rows.iter().for_each(|p| out.place(*p as usize, t)),
            n => {
                let c = self.cells(n, Some(rows), names);
                rows.iter().for_each(|p| out.copy(*p as usize, &c));
            }
        }
    }

    /// What `SEARCH` or `FIND` gives of the rows `lost`, whose text does not hold the one looked for.
    fn otherwise(
        &self,
        op: Op,
        lost: &[u32],
        n: Option<&'t Node>,
        names: &mut Names<'t>,
        out: &mut Build<'t>,
    ) {
        match n {
            _ if lost.is_empty() => {}
            Some(n) => self.into(n, lost, names, out),
            None => {
                let e = self.wrongs.fail(Fail::dax(match op {
                    Op::Find(true) => "SEARCH(): the text was not found",
                    _ => "FIND(): the text was not found",
                }));
                lost.iter().for_each(|p| out.fail(*p as usize, e));
            }
        }
    }

    fn argument(&self, args: &'t [Node], k: usize, asked: Asked<'_>, names: &mut Names<'t>) -> Rc<Cells<'t>> {
        match args.get(k) {
            Some(n) => self.cells(n, asked, names),
            None => constant(&V::Blank),
        }
    }

    /// Whether `a op b`, of two texts; `None`: their language or their column says it.
    fn compared(&self, op: &str, a: &str, b: &str) -> Option<bool> {
        if !matches!(op, "<" | "<=" | ">" | ">=") {
            if !matches!(op, "=" | "==" | "<>") {
                return None;
            }
            if a == b {
                return Some(op != "<>");
            }
            // (where a column stores texts as one but for the case of ASCII letters, that is what is equal among
            // plain ones, stored or not)
            let plain = bicraft_locale::collation::is_plain_ascii;
            return (self.known.keys.by_bytes() == Some(true) && plain(a) && plain(b))
                .then(|| a.eq_ignore_ascii_case(b) != (op == "<>"));
        }
        Some(holds(op, self.known.lang.compare_without_case(a, b)))
    }

    /// A function of texts or of the parts of a date.
    fn function(
        &self,
        op: Op,
        args: &'t [Node],
        asked: Asked<'_>,
        names: &mut Names<'t>,
        out: &mut Build<'t>,
    ) {
        let all: Vec<Rc<Cells<'t>>> = match op {
            // (its last argument is read where the text is not found)
            Op::Find(_) => args.iter().take(3).map(|n| self.cells(n, asked, names)).collect(),
            _ => args.iter().map(|n| self.cells(n, asked, names)).collect(),
        };
        let Some(first) = all.first() else {
            return self.each(asked, |p| out.fail(p, self.wrongs.odd()));
        };
        if let (Op::Left | Op::Mid, None, Of::Slices(text, at), true) =
            (op, asked, &first.of, first.err.is_empty())
            && let Some(at) = self.sliced(op, at, &all)
        {
            out.of = Some(Of::Slices(text, at));
            return;
        }
        if let (Op::Moment(_, part), None, Of::Nums(_, v), true) =
            (op, asked, &first.of, first.err.is_empty())
            && let Some(all) = part.of_all(v, BLANK)
        {
            out.of = Some(Of::Nums(false, all));
            return;
        }
        if let (Op::Week("WEEKDAY"), None, Of::Nums(_, v), true) =
            (op, asked, &first.of, first.err.is_empty())
            && let Some(all) = weekdays(v, all.get(1).map(|c| &c.of))
        {
            out.of = Some(Of::Nums(false, all));
            return;
        }
        let failed = |f: Fail| self.wrongs.fail(f);
        let number = |p: usize, k: usize, or: i64| all.get(k).map_or(Ok(or), |c| c.count(p, &self.wrongs));
        let mut lost: Vec<u32> = Vec::new();
        self.each(asked, |p| {
            if let e @ 1.. = first.mark(p) {
                return out.fail(p, e);
            }
            // (a blank text gives a blank, whatever the other arguments are)
            if op.keeps_blanks() && first.get(p).is_blank() {
                return out.v(p, V::Blank);
            }
            let made = match op {
                Op::Left | Op::Mid
                    if let Some(t) = first.stored(p)
                        && let Some((from, to)) = span(op, &all, p) =>
                {
                    self.has(t, to);
                    return out.cow(p, pieces::part(Cow::Borrowed(t), from, to));
                }
                Op::Moment(name, part) => {
                    let x = match &first.of {
                        Of::Nums(dates, v) => v.get(p).map(|x| (*dates, *x)),
                        _ => None,
                    };
                    let of = |(date, x)| if date { part.from(x) } else { part.of_number(x) };
                    if let Some(n) = x.and_then(of) {
                        return out.double(p, false, n);
                    }
                    let v = first.get(p).into_v();
                    return out.told(p, moment(name, part, &v).map_err(failed));
                }
                Op::Case(upper) => {
                    return match first.get(p) {
                        Got::Text(t) => out.cased(p, upper, t),
                        v => out.cased(p, upper, &v.text()),
                    };
                }
                Op::Week(name) => week(name, first.get(p).into_v(), || number(p, 1, 1), &self.wrongs),
                Op::Len => Ok(V::Num(pieces::length(&first.get(p).text()) as f64)),
                Op::Exact => match all.get(1) {
                    Some(b) if b.mark(p) == 0 => Ok(V::Bool(first.get(p).text() == b.get(p).text())),
                    b => Err(b.map_or_else(|| self.wrongs.odd(), |b| b.mark(p))),
                },
                Op::Format => {
                    let (Some(f), Some(culture)) = (all.get(1), self.known.culture) else {
                        return out.fail(p, self.wrongs.odd());
                    };
                    if let e @ 1.. = f.mark(p) {
                        return out.fail(p, e);
                    }
                    let f = f.get(p).text();
                    return match text::format_value(&first.get(p).into_v(), &f, culture) {
                        Some(t) if t.len() <= text::MAX_TEXT => out.write(p, &[&t]),
                        Some(_) => out.fail(p, failed(pieces::too_long())),
                        None => {
                            let why = format!("FORMAT() with the format string \"{f}\"");
                            out.fail(p, failed(Fail::Unsupported(why)));
                        }
                    };
                }
                Op::Join => {
                    let Some(b) = all.get(1) else {
                        return out.fail(p, self.wrongs.odd());
                    };
                    if let e @ 1.. = b.mark(p) {
                        return out.fail(p, e);
                    }
                    let (a, b) = (first.get(p), b.get(p));
                    if a.is_blank() && b.is_blank() {
                        return out.v(p, V::Blank);
                    }
                    let (a, b) = (a.text(), b.text());
                    return match a.len().saturating_add(b.len()) > text::MAX_TEXT {
                        true => out.fail(p, failed(pieces::too_long())),
                        false => out.write(p, &[&a, &b]),
                    };
                }
                Op::Find(fold) | Op::Holds(fold) => {
                    let Some(second) = all.get(1) else {
                        return out.fail(p, self.wrongs.odd());
                    };
                    if let e @ 1.. = second.mark(p) {
                        return out.fail(p, e);
                    }
                    let holds = matches!(op, Op::Holds(_));
                    let (a, b) = (
                        text::units(&first.get(p).text()),
                        text::units(&second.get(p).text()),
                    );
                    let (find, within) = if holds { (b, a) } else { (a, b) };
                    let start = if holds { Ok(1) } else { number(p, 2, 1) };
                    let from = match start {
                        Ok(n) => n.checked_sub(1).and_then(|n| usize::try_from(n).ok()),
                        Err(e) => return out.fail(p, e),
                    };
                    let mut work = |_| Ok(());
                    let found = match from {
                        None => Ok(None),
                        Some(from) if fold => text::wild_position(&within, &find, from, true, &mut work),
                        Some(from) => text::position(&within, &find, from, &mut work),
                    };
                    match found.map_err(failed) {
                        Err(e) => return out.fail(p, e),
                        Ok(found) if holds => return out.flag(p, found.is_some()),
                        Ok(Some(at)) => return out.double(p, false, at.saturating_add(1) as f64),
                        Ok(None) => {
                            lost.push(p as u32);
                            return;
                        }
                    }
                }
                // the functions that give a text: a piece of a stored one stays where it is
                _ => {
                    if let Some(t) = first.stored(p) {
                        self.has(t, usize::MAX);
                        return match cut(op, Cow::Borrowed(t), &all, p, &self.wrongs) {
                            Ok(t) => out.cow(p, t),
                            Err(e) => out.fail(p, e),
                        };
                    }
                    return match cut(op, first.get(p).text(), &all, p, &self.wrongs) {
                        Ok(t) => out.write(p, &[&t]),
                        Err(e) => out.fail(p, e),
                    };
                }
            };
            out.told(p, made);
        });
        if let Op::Find(_) = op {
            self.otherwise(op, &lost, args.get(3), names, out);
        }
    }
}

/// The same value in each row.
fn constant(v: &V) -> Rc<Cells<'_>> {
    Rc::new(Cells {
        of: Of::One(match v {
            V::Text(t) => Item::Text(Cow::Borrowed(t)),
            v => Item::Is(v.clone()),
        }),
        err: Vec::new(),
    })
}

/// `a op b` in each of `n` rows where every value is a plain number, none a blank; `None`: it is told row by row.
fn plain<'t>(op: &str, a: &Cells<'_>, b: &Cells<'_>, n: usize) -> Option<Of<'t>> {
    /// Numbers by row, or (`true`) an array of the one there is in every row.
    type Side<'a> = (&'a [f64], bool);
    fn numbers<'a>(c: &'a Cells<'_>) -> Option<Side<'a>> {
        match &c.of {
            _ if !c.err.is_empty() => None,
            Of::One(Item::Is(V::Num(x))) => Some((std::slice::from_ref(x), true)),
            Of::Nums(false, v) => Some((v, false)),
            _ => None,
        }
    }
    #[inline(always)]
    fn each<T: Copy + Default>(
        ((a, one_a), (b, one_b)): (Side<'_>, Side<'_>),
        n: usize,
        f: impl Fn(f64, f64) -> T,
    ) -> Option<Vec<T>> {
        let mut out = vec![T::default(); n];
        let first = |v: &[f64]| v.first().copied().unwrap_or(0.0);
        match (one_a, one_b) {
            (false, true) => {
                let y = first(b);
                out.iter_mut().zip(a).for_each(|(o, x)| *o = f(*x, y));
            }
            (true, false) => {
                let x = first(a);
                out.iter_mut().zip(b).for_each(|(o, y)| *o = f(x, *y));
            }
            (false, false) => {
                out.iter_mut()
                    .zip(a.iter().zip(b))
                    .for_each(|(o, (x, y))| *o = f(*x, *y));
            }
            (true, true) => return None,
        }
        Some(out)
    }
    let both = (numbers(a)?, numbers(b)?);
    let fits = |(v, one): Side<'_>| one || v.len() >= n;
    if !fits(both.0) || !fits(both.1) {
        return None;
    }
    // (a blank is a NaN, and what is no number is told row by row as well)
    let known = |v: &[f64]| v.iter().fold(true, |all, x| all & !x.is_nan());
    if !known(both.0.0) || !known(both.1.0) {
        return None;
    }
    let held = |v: Vec<f64>| {
        let small = v.iter().fold(true, |all, x| all & (x.abs() < 1.0e15));
        small.then_some(Of::Nums(false, v))
    };
    bicraft_scan::wide(
        #[inline(always)]
        || match op {
            "=" | "==" => each(both, n, |x, y| x == y).map(Of::Flags),
            "<>" => each(both, n, |x, y| x != y).map(Of::Flags),
            "<" => each(both, n, |x, y| x < y).map(Of::Flags),
            "<=" => each(both, n, |x, y| x <= y).map(Of::Flags),
            ">" => each(both, n, |x, y| x > y).map(Of::Flags),
            ">=" => each(both, n, |x, y| x >= y).map(Of::Flags),
            "+" => each(both, n, |x, y| x + y).and_then(held),
            "-" => each(both, n, |x, y| x - y).and_then(held),
            "*" => each(both, n, |x, y| x * y).and_then(held),
            _ => None,
        },
    )
}

/// What an operator does with two plain numbers.
#[derive(Clone, Copy)]
enum Quick {
    Holds(fn(f64, f64) -> bool),
    Makes(fn(f64, f64) -> f64),
    /// The plan's own function says it.
    Not,
}

impl Quick {
    /// (nothing holds with what is no number but that it differs, as `compare_vals` says)
    fn of(op: &str) -> Quick {
        match op {
            "=" | "==" => Quick::Holds(|x, y| x == y),
            "<>" => Quick::Holds(|x, y| x != y),
            "<" => Quick::Holds(|x, y| x < y),
            "<=" => Quick::Holds(|x, y| x <= y),
            ">" => Quick::Holds(|x, y| x > y),
            ">=" => Quick::Holds(|x, y| x >= y),
            "+" => Quick::Makes(|x, y| x + y),
            "-" => Quick::Makes(|x, y| x - y),
            "*" => Quick::Makes(|x, y| x * y),
            _ => Quick::Not,
        }
    }
}

/// Whether a comparison holds of two values in the order `o`.
fn holds(op: &str, o: Ordering) -> bool {
    match op {
        "=" | "==" => o.is_eq(),
        "<>" => o.is_ne(),
        "<" => o.is_lt(),
        "<=" => o.is_le(),
        ">" => o.is_gt(),
        _ => o.is_ge(),
    }
}

/// A part of the moment or the date `v`, any value.
fn moment(name: &'static str, part: Moment, v: &V) -> Result<V, Fail> {
    match part {
        Moment::Hour | Moment::Minute | Moment::Second => text::time_part(name, v),
        _ => date_part(name, v),
    }
}

/// `WEEKDAY` or `WEEKNUM` of `v`.
fn week(name: &'static str, v: V, kind: impl FnOnce() -> Result<i64, u32>, to: &Wrongs) -> Result<V, u32> {
    let Some(x) = num(&v).map_err(|f| to.fail(f))? else {
        return Ok(V::Blank);
    };
    if !x.is_finite() || x.abs() > 3.0e6 {
        return dax_error("date out of range").map_err(|f| to.fail(f));
    }
    week_part(name, x.floor() as i64, kind()?).map_err(|f| to.fail(f))
}

/// `WEEKDAY` of each of the numbers `v`, blanks among them, by the return type `kind`; `None`: it is not one number, or
/// some value is an error.
fn weekdays(v: &[f64], kind: Option<&Of<'_>>) -> Option<Vec<f64>> {
    let kind = match kind {
        None => 1,
        Some(Of::One(Item::Is(V::Num(x)))) if x.fract() == 0.0 && x.abs() < 100.0 => *x as i64,
        Some(_) => return None,
    };
    // (that of seven days in a row says it of any)
    let mut week = [0.0; 7];
    for (day, slot) in week.iter_mut().enumerate() {
        let Ok(V::Num(x)) = week_part("WEEKDAY", day as i64, kind) else {
            return None;
        };
        *slot = x;
    }
    let of = |x: &f64| match is_blank(*x) {
        true => Some(*x),
        false if x.abs() <= 3.0e6 => week.get((x.floor() as i64).rem_euclid(7) as usize).copied(),
        false => None,
    };
    v.iter().map(of).collect()
}

/// The characters `LEFT` or `MID` takes in row `p`, where plain numbers say it; `None`: [`cut`] says what it is.
#[inline]
fn span(op: Op, all: &[Rc<Cells<'_>>], p: usize) -> Option<(usize, usize)> {
    let number = |k: usize| -> Option<usize> {
        let c = all.get(k)?;
        let x = c
            .number(p)
            .filter(|x| (0.0..1.0e9).contains(x) && c.err.is_empty())?;
        Some(pieces::nearest(x) as usize)
    };
    match op {
        Op::Left if all.len() == 1 => Some((0, 1)),
        Op::Left => Some((0, number(1)?)),
        _ => {
            let from = number(1)?.checked_sub(1)?;
            Some((from, from.saturating_add(number(2)?)))
        }
    }
}

/// The text that `op` makes of `t`, its first argument in row `p`.
fn cut<'x>(
    op: Op,
    t: Cow<'x, str>,
    all: &[Rc<Cells<'_>>],
    p: usize,
    to: &Wrongs,
) -> Result<Cow<'x, str>, u32> {
    let failed = |f: Fail| to.fail(f);
    let number = |k: usize, or: i64| all.get(k).map_or(Ok(or), |c| c.count(p, to));
    let near = |k: usize, or: i64| all.get(k).map_or(Ok(or), |c| c.nearest(p, to));
    let words = |k: usize| match all.get(k) {
        None => Err(to.odd()),
        Some(c) => match c.mark(p) {
            0 => Ok(c.get(p).text()),
            e => Err(e),
        },
    };
    Ok(match op {
        Op::Left => pieces::left(t, near(1, 1)?).map_err(failed)?,
        Op::Right => pieces::right(t, near(1, 1)?).map_err(failed)?,
        Op::Mid => pieces::mid(t, near(1, 1)?, near(2, 0)?).map_err(failed)?,
        Op::Trim => pieces::trimmed(t),
        Op::Substitute => {
            let (old, new) = (words(1)?, words(2)?);
            match all.get(3) {
                _ if old.is_empty() => t,
                None => pieces::substituted(t, &old, &new).map_err(failed)?,
                Some(k) => pieces::substituted_at(t, &old, &new, k.count(p, to)?).map_err(failed)?,
            }
        }
        Op::Replace => {
            let (start, n, new) = (number(1, 1)?, number(2, 0)?, words(3)?);
            Cow::Owned(pieces::replaced(&t, start, n, &new).map_err(failed)?)
        }
        Op::Rept => Cow::Owned(pieces::repeated(&t, number(1, 0)?).map_err(failed)?),
        _ => return Err(to.odd()),
    })
}
