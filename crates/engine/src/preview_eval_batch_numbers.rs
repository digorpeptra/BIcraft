//! Expressions of numbers in the plan by blocks (`docs/dev/engine.md`, "Columns and exact sums"): arithmetic,
//! comparisons, conditions and
//! branches of columns of decimal numbers, each operation over a whole block of an array at a time. A block in which one
//! of them meets something else (a number a double may not hold, a kind of its own beside a blank) is computed the
//! general way instead, so an answer never depends on which of the two ran.
//!
//! Role: evaluate column value (fast-path)

use std::borrow::Cow;
use std::sync::Arc;

use bicraft_scan::pool;

use super::super::V;
use super::super::tuples::BLANK;
use super::blocks::{BLOCK, Leaf, Node, Source};
use super::cols::{Args, Codes, Data};
use super::func::Kernel;

/// Most operations of an expression computed so.
const MOST: usize = 64;

/// What a register holds, one for each row of a block.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Of {
    Nums,
    Truths,
}

enum Step {
    /// The numbers of a leaf, blanks among them.
    Leaf(usize),
    /// The truths of a leaf.
    Truth(usize),
    /// `+`, `-` or `*`, and the function that says what a blank beside a number gives.
    Makes(char, Kernel, usize, usize),
    /// A comparison of two registers of numbers, a blank as zero.
    Holds(&'static str, usize, usize),
    /// `&&` (`true`) or `||`.
    Both(bool, usize, usize),
    /// One of two numbers by a truth.
    Chosen(usize, usize, usize),
}

/// An expression of numbers, as operations one after the other, each into a register of its own.
pub(super) struct Program {
    /// The operation, and the place of its result among the registers of its kind.
    steps: Vec<(Step, usize)>,
    constants: Vec<(usize, f64)>,
    /// The numbers of the leaves that have blanks, which stand among them.
    with_blanks: Vec<(usize, Vec<f64>)>,
    nums: usize,
    truths: usize,
    last: (Of, usize),
}

/// The registers of a task.
pub(super) struct Registers {
    nums: Vec<Vec<f64>>,
    truths: Vec<Vec<bool>>,
}

/// The values of a block.
pub(super) enum Values<'r> {
    Nums(&'r [f64]),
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

#[inline]
fn is_blank(x: f64) -> bool {
    x.to_bits() == BLANK
}

impl Program {
    /// `node` over `leaves`, when every part of it is an operation of decimal numbers. `parts`: those it has several
    /// times.
    pub(super) fn of(node: &Node, leaves: &[Leaf], parts: &[Node]) -> Option<Program> {
        let mut p = Program {
            steps: Vec::new(),
            constants: Vec::new(),
            with_blanks: Vec::new(),
            nums: 0,
            truths: 0,
            last: (Of::Nums, 0),
        };
        let mut met = Met {
            leaves: vec![None; leaves.len()],
            parts: vec![None; parts.len()],
        };
        p.last = p.add(node, (leaves, parts), &mut Vec::new(), &mut met)?;
        // (a leaf or a constant alone is read sooner as it is)
        let works = |s: &(Step, usize)| !matches!(s.0, Step::Leaf(_) | Step::Truth(_));
        p.steps.iter().any(works).then_some(p)
    }

    fn number(&mut self) -> usize {
        self.nums = self.nums.saturating_add(1);
        self.nums.saturating_sub(1)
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
                            let of = |i: usize| match (v.get(i), blank.get(i)) {
                                (_, Some(true)) | (None, _) => BLANK_NUMBER,
                                (Some(x), _) => *x,
                            };
                            self.with_blanks.push((*k, pool::table(v.len(), of)));
                        }
                        (Of::Nums, to)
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
                let ((Of::Nums, a), (Of::Nums, b)) = (a, b) else {
                    return None;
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
            Node::If(all) => {
                let [c, a, b] = all.as_ref();
                let c = self.add(c, of, names, met)?;
                let a = self.add(a, of, names, met)?;
                let b = self.add(b, of, names, met)?;
                let ((Of::Truths, c), (Of::Nums, a), (Of::Nums, b)) = (c, a, b) else {
                    return None;
                };
                let to = self.number();
                self.steps.push((Step::Chosen(c, a, b), to));
                Some((Of::Nums, to))
            }
            _ => None,
        }
    }

    fn constant(&mut self, v: &V) -> Option<(Of, usize)> {
        let x = match v {
            V::Num(x) if x.is_finite() => *x,
            V::Blank => BLANK_NUMBER,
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
        Registers {
            nums,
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
                Step::Chosen(c, a, b) => {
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
            (Of::Truths, r) => Some(Values::Truths(held.truths.get(r)?.get(..n)?)),
        }
    }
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
