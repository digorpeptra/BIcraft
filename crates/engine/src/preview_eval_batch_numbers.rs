//! Expressions of numbers in the plan by blocks (`docs/dev/engine.md`, "Columns and exact sums"): arithmetic,
//! comparisons, conditions and
//! branches of columns of decimal numbers and of amounts, each operation over a whole block of an array at a time. A block in which one
//! of them meets something else (a number a double may not hold, a kind of its own beside a blank) is computed the
//! general way instead, so an answer never depends on which of the two ran.
//!
//! Role: evaluate column value (fast-path)

use std::borrow::Cow;
use std::sync::Arc;

use bicraft_scan::pool;

use super::super::super::currency;
use super::super::super::whole::Round;
use super::super::V;
use super::super::storage::blocks::vectors::{places, units_to};
use super::super::tuples::BLANK;
use super::blocks::{BLOCK, Leaf, Node, Source};
use super::cols::{Args, Codes, Data};
use super::func::{Kernel, Known, is_one, is_rounding};

/// Most operations of an expression computed so.
const MOST: usize = 64;

/// What a register holds, one for each row of a block.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Of {
    Nums,
    /// Amounts, in units.
    Units,
    Truths,
}

enum Step {
    /// The numbers of a leaf, blanks among them.
    Leaf(usize),
    /// The truths of a leaf.
    Truth(usize),
    /// The amounts of a leaf.
    Units(usize),
    /// An amount times a number, and two amounts one with the other: a number (`*`) or an amount (`+`, `-`).
    Scaled(usize, usize),
    Multiplied(usize, usize),
    Added(bool, usize, usize),
    /// `ROUND` to so many decimals, or (`None`) `INT`, of numbers and of amounts.
    Places(Option<i32>, usize),
    UnitsTo(Option<i32>, usize),
    /// Amounts as the numbers they are compared as, blanks as such.
    Worth(usize),
    /// `+`, `-` or `*`, and the function that says what a blank beside a number gives.
    Makes(char, Kernel, usize, usize),
    /// A comparison of two registers of numbers, a blank as zero.
    Holds(&'static str, usize, usize),
    /// `&&` (`true`) or `||`.
    Both(bool, usize, usize),
    /// One of two numbers, or of two amounts (`true`), by a truth.
    Chosen(usize, usize, usize, bool),
}

/// An expression of numbers, as operations one after the other, each into a register of its own.
pub(super) struct Program {
    /// The operation, and the place of its result among the registers of its kind.
    steps: Vec<(Step, usize)>,
    constants: Vec<(usize, f64)>,
    /// The numbers of the leaves that have blanks, which stand among them.
    with_blanks: Vec<(usize, Vec<f64>)>,
    amounts: Vec<(usize, i64)>,
    units_with_blanks: Vec<(usize, Vec<i64>)>,
    nums: usize,
    units: usize,
    /// `INT`.
    int: Kernel,
    truths: usize,
    /// Something read is blank in every row: a number or an amount, its type alone says which.
    untyped: bool,
    last: (Of, usize),
}

/// The registers of a task.
pub(super) struct Registers {
    nums: Vec<Vec<f64>>,
    units: Vec<Vec<i64>>,
    truths: Vec<Vec<bool>>,
}

/// The values of a block.
pub(super) enum Values<'r> {
    Nums(&'r [f64]),
    /// Amounts, [`NO_UNITS`] for a blank.
    Units(&'r [i64]),
    Truths(&'r [bool]),
}

/// The blocks computed so, and those left (workers compute them: a count for each thread would miss theirs).
#[cfg(test)]
static WHOLE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
static LEFT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
pub(super) fn number_blocks() -> usize {
    WHOLE.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(test)]
pub(super) fn number_blocks_left() -> usize {
    LEFT.load(std::sync::atomic::Ordering::Relaxed)
}

const BLANK_NUMBER: f64 = f64::from_bits(BLANK);

/// What stands for a blank among amounts: none that is computed here.
pub(super) const NO_UNITS: i64 = i64::MIN;

/// Amounts computed here are under so many units: a double holds them, and what two of them add up to.
const FAR: i64 = currency::EXACT / 2;

#[inline]
fn is_blank(x: f64) -> bool {
    x.to_bits() == BLANK
}

impl Program {
    /// `node` over `leaves`, when every part of it is an operation of decimal numbers. `parts`: those it has several
    /// times.
    pub(super) fn of(node: &Node, leaves: &[Leaf], parts: &[Node], known: &Known) -> Option<Program> {
        let mut p = Program {
            int: Arc::clone(&known.int),
            steps: Vec::new(),
            constants: Vec::new(),
            with_blanks: Vec::new(),
            amounts: Vec::new(),
            units_with_blanks: Vec::new(),
            nums: 0,
            units: 0,
            truths: 0,
            untyped: false,
            last: (Of::Nums, 0),
        };
        let mut met = Met {
            leaves: vec![None; leaves.len()],
            parts: vec![None; parts.len()],
        };
        p.last = p.add(node, (leaves, parts), &mut Vec::new(), &mut met)?;
        // (what it makes of amounts is one of them, or a number)
        if p.untyped && p.units > 0 {
            return None;
        }
        // (a leaf or a constant alone is read sooner as it is)
        let works = |s: &(Step, usize)| !matches!(s.0, Step::Leaf(_) | Step::Truth(_) | Step::Units(_));
        p.steps.iter().any(works).then_some(p)
    }

    fn number(&mut self) -> usize {
        self.nums = self.nums.saturating_add(1);
        self.nums.saturating_sub(1)
    }

    fn unit(&mut self) -> usize {
        self.units = self.units.saturating_add(1);
        self.units.saturating_sub(1)
    }

    /// The register `r` as numbers to compare; `None`: truths.
    fn worth(&mut self, r: (Of, usize)) -> Option<usize> {
        match r {
            (Of::Nums, r) => Some(r),
            (Of::Units, r) => {
                let to = self.number();
                self.steps.push((Step::Worth(r), to));
                Some(to)
            }
            (Of::Truths, _) => None,
        }
    }

    fn truth(&mut self, step: Step) -> (Of, usize) {
        let to = self.truths;
        self.truths = self.truths.saturating_add(1);
        self.steps.push((step, to));
        (Of::Truths, to)
    }

    fn add(
        &mut self,
        node: &Node,
        (leaves, parts): (&[Leaf], &[Node]),
        names: &mut Vec<(Of, usize)>,
        met: &mut Met,
    ) -> Option<(Of, usize)> {
        if self.steps.len() >= MOST {
            return None;
        }
        let of = (leaves, parts);
        match node {
            Node::Leaf(k) => {
                if let Some(Some(r)) = met.leaves.get(*k) {
                    return Some(*r);
                }
                let leaf = leaves.get(*k)?;
                let Source::Column(c) = &leaf.of else { return None };
                if leaf.err.is_some() || c.err.is_some() {
                    return None;
                }
                let r = match &c.data {
                    Data::Nums(false, v, blank) => {
                        let to = self.number();
                        self.steps.push((Step::Leaf(*k), to));
                        // (one place read for each row, not two)
                        if let Some(blank) = blank {
                            self.untyped |= !blank.contains(&false);
                            let of = |i: usize| match (v.get(i), blank.get(i)) {
                                (_, Some(true)) | (None, _) => BLANK_NUMBER,
                                (Some(x), _) => *x,
                            };
                            self.with_blanks.push((*k, pool::table(v.len(), of)));
                        }
                        (Of::Nums, to)
                    }
                    Data::Units(v, blank) => {
                        let is_blank = |i: usize| blank.as_ref().is_some_and(|b| b.get(i) == Some(&true));
                        // (the amount that stands for a blank here)
                        if v.contains(&NO_UNITS)
                            && v.iter().enumerate().any(|(i, n)| *n == NO_UNITS && !is_blank(i))
                        {
                            return None;
                        }
                        let to = self.unit();
                        self.steps.push((Step::Units(*k), to));
                        if let Some(blank) = blank {
                            let of = |i: usize| match (v.get(i), blank.get(i)) {
                                (_, Some(true)) | (None, _) => NO_UNITS,
                                (Some(n), _) => *n,
                            };
                            self.units_with_blanks.push((*k, pool::table(v.len(), of)));
                        }
                        (Of::Units, to)
                    }
                    Data::Flags(_) => self.truth(Step::Truth(*k)),
                    Data::Const(v) => self.constant(v)?,
                    _ => return None,
                };
                *met.leaves.get_mut(*k)? = Some(r);
                Some(r)
            }
            Node::Const(v) => self.constant(v),
            Node::Name(k) => names.get(*k).copied(),
            Node::Shared(k) => {
                if let Some(Some(r)) = met.parts.get(*k) {
                    return Some(*r);
                }
                let r = self.add(parts.get(*k)?, of, &mut Vec::new(), met)?;
                *met.parts.get_mut(*k)? = Some(r);
                Some(r)
            }
            Node::Names(all, last) => {
                let around = names.len();
                for n in all {
                    let r = self.add(n, of, names, met)?;
                    names.push(r);
                }
                let r = self.add(last, of, names, met);
                names.truncate(around);
                r
            }
            Node::Named(_, a) => self.add(a, of, names, met),
            Node::Cmp(op, f, sides) => {
                let [a, b] = sides.as_ref();
                let a = self.add(a, of, names, met)?;
                let b = self.add(b, of, names, met)?;
                let calculates = matches!(*op, "+" | "-" | "*");
                let (a, b) = match (a, b) {
                    (a, b) if !calculates => (self.worth(a)?, self.worth(b)?),
                    ((Of::Nums, a), (Of::Nums, b)) => (a, b),
                    ((Of::Units, a), (Of::Units, b)) if *op == "*" => {
                        let to = self.number();
                        self.steps.push((Step::Multiplied(a, b), to));
                        return Some((Of::Nums, to));
                    }
                    ((Of::Units, a), (Of::Units, b)) => {
                        let to = self.unit();
                        self.steps.push((Step::Added(*op == "-", a, b), to));
                        return Some((Of::Units, to));
                    }
                    ((Of::Units, a), (Of::Nums, x)) | ((Of::Nums, x), (Of::Units, a)) if *op == "*" => {
                        let to = self.unit();
                        self.steps.push((Step::Scaled(a, x), to));
                        return Some((Of::Units, to));
                    }
                    // (an amount and a number make one or the other, by the types of their expressions)
                    _ => return None,
                };
                match *op {
                    "+" | "-" | "*" => {
                        let to = self.number();
                        let op = op.chars().next()?;
                        self.steps.push((Step::Makes(op, Arc::clone(f), a, b), to));
                        Some((Of::Nums, to))
                    }
                    "=" | "<>" | "<" | "<=" | ">" | ">=" => Some(self.truth(Step::Holds(op, a, b))),
                    _ => None,
                }
            }
            Node::Both(and, two) => {
                let [a, b] = two.as_ref();
                let a = self.add(a, of, names, met)?;
                let b = self.add(b, of, names, met)?;
                let ((Of::Truths, a), (Of::Truths, b)) = (a, b) else {
                    return None;
                };
                Some(self.truth(Step::Both(*and, a, b)))
            }
            Node::Fun(k, xs) => {
                let (x, digits) = match xs.as_slice() {
                    [x] if is_one(k, &self.int) => (x, None),
                    [x, Node::Const(d)] if is_rounding(k) => {
                        let d = match d {
                            V::Blank => 0.0,
                            V::Num(d) => *d,
                            _ => return None,
                        };
                        (x, Some(d.clamp(-400.0, 400.0).trunc() as i32))
                    }
                    _ => return None,
                };
                match self.add(x, of, names, met)? {
                    (Of::Nums, a) => {
                        let to = self.number();
                        self.steps.push((Step::Places(digits, a), to));
                        Some((Of::Nums, to))
                    }
                    (Of::Units, a) => {
                        let to = self.unit();
                        self.steps.push((Step::UnitsTo(digits, a), to));
                        Some((Of::Units, to))
                    }
                    (Of::Truths, _) => None,
                }
            }
            Node::If(all) => {
                let [c, a, b] = all.as_ref();
                let c = self.add(c, of, names, met)?;
                let a = self.add(a, of, names, met)?;
                let b = self.add(b, of, names, met)?;
                let (Of::Truths, c) = c else { return None };
                let (of, a, b) = match (a, b) {
                    ((Of::Nums, a), (Of::Nums, b)) => (Of::Nums, a, b),
                    ((Of::Units, a), (Of::Units, b)) => (Of::Units, a, b),
                    _ => return None,
                };
                let to = if of == Of::Units {
                    self.unit()
                } else {
                    self.number()
                };
                self.steps.push((Step::Chosen(c, a, b, of == Of::Units), to));
                Some((of, to))
            }
            _ => None,
        }
    }

    fn constant(&mut self, v: &V) -> Option<(Of, usize)> {
        let x = match v {
            V::Num(x) if x.is_finite() => *x,
            V::Blank => {
                self.untyped = true;
                BLANK_NUMBER
            }
            V::Cur(n) if n.unsigned_abs() < FAR.unsigned_abs() => {
                let to = self.unit();
                self.amounts.push((to, *n));
                return Some((Of::Units, to));
            }
            _ => return None,
        };
        let to = self.number();
        self.constants.push((to, x));
        Some((Of::Nums, to))
    }

    pub(super) fn registers(&self) -> Registers {
        let mut nums = vec![vec![0f64; BLOCK]; self.nums];
        for (to, x) in &self.constants {
            if let Some(r) = nums.get_mut(*to) {
                r.fill(*x);
            }
        }
        let mut units = vec![vec![0i64; BLOCK]; self.units];
        for (to, n) in &self.amounts {
            if let Some(r) = units.get_mut(*to) {
                r.fill(*n);
            }
        }
        Registers {
            nums,
            units,
            truths: vec![vec![false; BLOCK]; self.truths],
        }
    }

    /// The values of the rows `from..from + n`, at most a block; `None`: the block is to be computed the general way.
    pub(super) fn run<'r>(
        &self,
        leaves: &[Leaf],
        rows: (usize, usize),
        held: &'r mut Registers,
    ) -> Option<Values<'r>> {
        let made = self.computed(leaves, rows, held);
        #[cfg(test)]
        if made.is_some() { &WHOLE } else { &LEFT }.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        made
    }

    fn computed<'r>(
        &self,
        leaves: &[Leaf],
        (from, n): (usize, usize),
        held: &'r mut Registers,
    ) -> Option<Values<'r>> {
        for (step, to) in &self.steps {
            match step {
                Step::Leaf(k) => {
                    let leaf = leaves.get(*k)?;
                    let Source::Column(c) = &leaf.of else { return None };
                    let own = self.with_blanks.iter().find(|(of, _)| of == k);
                    let v = match (own, &c.data) {
                        (Some((_, v)), _) => v,
                        (None, Data::Nums(false, v, _)) => v.as_ref(),
                        _ => return None,
                    };
                    let out = held.nums.get_mut(*to)?.get_mut(..n)?;
                    read(v, leaf.at.as_ref(), from, BLANK_NUMBER, out)?;
                }
                Step::Truth(k) => {
                    let leaf = leaves.get(*k)?;
                    let Source::Column(c) = &leaf.of else { return None };
                    let Data::Flags(v) = &c.data else { return None };
                    let out = held.truths.get_mut(*to)?.get_mut(..n)?;
                    read(v, leaf.at.as_ref(), from, false, out)?;
                }
                Step::Units(k) => {
                    let leaf = leaves.get(*k)?;
                    let Source::Column(c) = &leaf.of else { return None };
                    let own = self.units_with_blanks.iter().find(|(of, _)| of == k);
                    let v = match (own, &c.data) {
                        (Some((_, v)), _) => v,
                        (None, Data::Units(v, _)) => v.as_ref(),
                        _ => return None,
                    };
                    let out = held.units.get_mut(*to)?.get_mut(..n)?;
                    read(v, leaf.at.as_ref(), from, NO_UNITS, out)?;
                    near(out)?;
                }
                Step::Scaled(a, x) => {
                    let (before, rest) = held.units.split_at_mut_checked(*to)?;
                    let (a, x) = (before.get(*a)?.get(..n)?, held.nums.get(*x)?.get(..n)?);
                    let out = rest.first_mut()?.get_mut(..n)?;
                    let mut far = true;
                    for ((o, n), x) in out.iter_mut().zip(a).zip(x) {
                        let y = *n as f64 * *x;
                        let none = (*n == NO_UNITS) | is_blank(*x);
                        // (false for what is no number)
                        far &= none | (y.abs() < FAR as f64);
                        // (half away from zero, as `currency::times`: below 2^52 the whole part and the rest are exact)
                        let whole = y as i64;
                        let rest = y - whole as f64;
                        let made = whole
                            .wrapping_add(i64::from(rest >= 0.5))
                            .wrapping_sub(i64::from(rest <= -0.5));
                        *o = if none { NO_UNITS } else { made };
                    }
                    far.then_some(())?;
                }
                Step::Multiplied(a, b) => {
                    let (a, b) = (held.units.get(*a)?.get(..n)?, held.units.get(*b)?.get(..n)?);
                    let out = held.nums.get_mut(*to)?.get_mut(..n)?;
                    for ((o, a), b) in out.iter_mut().zip(a).zip(b) {
                        let none = (*a == NO_UNITS) | (*b == NO_UNITS);
                        *o = if none {
                            BLANK_NUMBER
                        } else {
                            currency::to_f64(*a) * currency::to_f64(*b)
                        };
                    }
                }
                Step::Added(less, a, b) => {
                    let (before, rest) = held.units.split_at_mut_checked(*to)?;
                    let (a, b) = (before.get(*a)?.get(..n)?, before.get(*b)?.get(..n)?);
                    let out = rest.first_mut()?.get_mut(..n)?;
                    let sign = if *less { -1 } else { 1 };
                    for ((o, a), b) in out.iter_mut().zip(a).zip(b) {
                        let zero = |n: i64| if n == NO_UNITS { 0 } else { n };
                        let none = (*a == NO_UNITS) & (*b == NO_UNITS);
                        *o = if none {
                            NO_UNITS
                        } else {
                            zero(*a) + sign * zero(*b)
                        };
                    }
                    near(out)?;
                }
                Step::Places(digits, a) => {
                    let (before, rest) = held.nums.split_at_mut_checked(*to)?;
                    let a = before.get(*a)?.get(..n)?;
                    let out = rest.first_mut()?;
                    match digits {
                        Some(d) => places(a, *d, Round::Half, out),
                        None => {
                            out.clear();
                            out.extend(a.iter().map(|x| x.floor()));
                        }
                    }
                    let mut far = true;
                    for (o, a) in out.iter_mut().zip(a) {
                        *o = if is_blank(*a) { *a } else { *o };
                        far &= (o.abs() < 1.0e15) | is_blank(*a);
                    }
                    out.resize(BLOCK, 0.0);
                    far.then_some(())?;
                }
                Step::UnitsTo(digits, a) => {
                    let (before, rest) = held.units.split_at_mut_checked(*to)?;
                    let a = before.get(*a)?.get(..n)?;
                    let out = rest.first_mut()?.get_mut(..n)?;
                    let scale = currency::SCALE as i64;
                    let unit = match digits {
                        None => scale,
                        Some(d) => match u32::try_from(4i32.saturating_sub(*d)) {
                            Ok(places) if places <= 15 => 10i64.pow(places),
                            Ok(_) => return None,
                            Err(_) => 1,
                        },
                    };
                    for (o, a) in out.iter_mut().zip(a) {
                        let made = match digits {
                            None => a.wrapping_sub(a.rem_euclid(unit)),
                            Some(_) => units_to(*a, unit, Round::Half),
                        };
                        *o = if *a == NO_UNITS { NO_UNITS } else { made };
                    }
                    near(out)?;
                }
                Step::Worth(a) => {
                    let a = held.units.get(*a)?.get(..n)?;
                    let out = held.nums.get_mut(*to)?.get_mut(..n)?;
                    for (o, a) in out.iter_mut().zip(a) {
                        *o = if *a == NO_UNITS {
                            BLANK_NUMBER
                        } else {
                            currency::to_f64(*a)
                        };
                    }
                }
                Step::Makes(op, f, a, b) => {
                    let (before, rest) = held.nums.split_at_mut_checked(*to)?;
                    let (a, b) = (before.get(*a)?.get(..n)?, before.get(*b)?.get(..n)?);
                    makes(*op, f, (a, b), rest.first_mut()?.get_mut(..n)?)?;
                }
                Step::Holds(op, a, b) => {
                    let (a, b) = (held.nums.get(*a)?.get(..n)?, held.nums.get(*b)?.get(..n)?);
                    let out = held.truths.get_mut(*to)?.get_mut(..n)?;
                    match *op {
                        "=" => compare(a, b, out, |x, y| x == y),
                        "<>" => compare(a, b, out, |x, y| x != y),
                        "<" => compare(a, b, out, |x, y| x < y),
                        "<=" => compare(a, b, out, |x, y| x <= y),
                        ">" => compare(a, b, out, |x, y| x > y),
                        _ => compare(a, b, out, |x, y| x >= y),
                    }?;
                }
                Step::Both(and, a, b) => {
                    let (before, rest) = held.truths.split_at_mut_checked(*to)?;
                    let (a, b) = (before.get(*a)?.get(..n)?, before.get(*b)?.get(..n)?);
                    let out = rest.first_mut()?.get_mut(..n)?;
                    for ((o, a), b) in out.iter_mut().zip(a).zip(b) {
                        *o = if *and { *a & *b } else { *a | *b };
                    }
                }
                Step::Chosen(c, a, b, true) => {
                    let (before, rest) = held.units.split_at_mut_checked(*to)?;
                    let (a, b) = (before.get(*a)?.get(..n)?, before.get(*b)?.get(..n)?);
                    let c = held.truths.get(*c)?.get(..n)?;
                    let out = rest.first_mut()?.get_mut(..n)?;
                    for (((o, c), a), b) in out.iter_mut().zip(c).zip(a).zip(b) {
                        *o = if *c { *a } else { *b };
                    }
                }
                Step::Chosen(c, a, b, false) => {
                    let (before, rest) = held.nums.split_at_mut_checked(*to)?;
                    let (a, b) = (before.get(*a)?.get(..n)?, before.get(*b)?.get(..n)?);
                    let c = held.truths.get(*c)?.get(..n)?;
                    let out = rest.first_mut()?.get_mut(..n)?;
                    for (((o, c), a), b) in out.iter_mut().zip(c).zip(a).zip(b) {
                        *o = if *c { *a } else { *b };
                    }
                }
            }
        }
        match self.last {
            (Of::Nums, r) => Some(Values::Nums(held.nums.get(r)?.get(..n)?)),
            (Of::Units, r) => Some(Values::Units(held.units.get(r)?.get(..n)?)),
            (Of::Truths, r) => Some(Values::Truths(held.truths.get(r)?.get(..n)?)),
        }
    }
}

/// `None`: an amount among `units` is not far from what a double holds.
fn near(units: &[i64]) -> Option<()> {
    let small = |n: i64| (n == NO_UNITS) | ((n < FAR) & (n > -FAR));
    units.iter().fold(true, |all, n| all & small(*n)).then_some(())
}

/// What was already given a register.
struct Met {
    leaves: Vec<Option<(Of, usize)>>,
    parts: Vec<Option<(Of, usize)>>,
}

/// The values `v` of the rows from `from` on, by the place of each one's; `none`: there is none.
fn read<V: Copy>(v: &[V], at: Option<&Codes>, from: usize, none: V, out: &mut [V]) -> Option<()> {
    let rows = from..from.checked_add(out.len())?;
    match at {
        None => out.copy_from_slice(v.get(rows)?),
        Some(at) => {
            for (o, k) in out.iter_mut().zip(at.get(rows)?) {
                *o = v.get(*k as usize).copied().unwrap_or(none);
            }
        }
    }
    Some(())
}

/// `a op b` in each row. `None`: a result is not far from what a double holds, or is of another kind.
fn makes(op: char, f: &Kernel, (a, b): (&[f64], &[f64]), out: &mut [f64]) -> Option<()> {
    let each = |out: &mut [f64], f: fn(f64, f64) -> f64| {
        let mut far = true;
        for ((o, x), y) in out.iter_mut().zip(a).zip(b) {
            *o = f(*x, *y);
            // (false for what is no number, as a blank is)
            far &= o.abs() < 1.0e15;
        }
        far
    };
    let far = match op {
        '+' => each(out, |x, y| x + y),
        '-' => each(out, |x, y| x - y),
        _ => each(out, |x, y| x * y),
    };
    if far {
        return Some(());
    }
    for ((o, x), y) in out.iter_mut().zip(a).zip(b) {
        if o.abs() < 1.0e15 {
            continue;
        }
        if !is_blank(*x) && !is_blank(*y) {
            return None;
        }
        let value = |x: f64| match is_blank(x) {
            true => V::Blank,
            false => V::Num(x),
        };
        *o = match f(&Args::of(&[Ok(Cow::Owned(value(*x))), Ok(Cow::Owned(value(*y)))])).ok()? {
            V::Blank => BLANK_NUMBER,
            V::Num(x) if x.is_finite() => x,
            _ => return None,
        };
    }
    Some(())
}

/// Whether `f` holds in each row, a blank as zero. `None`: a value is no number.
fn compare(a: &[f64], b: &[f64], out: &mut [bool], f: impl Fn(f64, f64) -> bool) -> Option<()> {
    let mut odd = false;
    for ((o, x), y) in out.iter_mut().zip(a).zip(b) {
        *o = f(*x, *y);
        odd |= x.is_nan() | y.is_nan();
    }
    if !odd {
        return Some(());
    }
    let zero = |x: f64| if is_blank(x) { 0.0 } else { x };
    for ((o, x), y) in out.iter_mut().zip(a).zip(b) {
        let (x, y) = (zero(*x), zero(*y));
        if x.is_nan() || y.is_nan() {
            return None;
        }
        *o = f(x, y);
    }
    Some(())
}
