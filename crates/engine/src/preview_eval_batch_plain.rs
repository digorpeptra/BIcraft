//! Arithmetic, comparisons and branches of the numbers of one group (`docs/dev/engine.md`, "Every group in one
//! reading"), where each of them
//! is a decimal number far from what a double may not hold: asked once for each of millions of groups, on whatever thread met it. Anything else
//! (a blank, an amount, a division by zero) gives no answer here, and the group is computed the general way.
//!
//! Role: evaluate number (fast-path)

use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use super::super::func::{Kernel, is_division};
use super::*;

/// Results past it may be whole numbers that a double does not hold: they are the general way's.
const FAR: f64 = 1.0e15;

/// An expression of the numbers of a group, each told by its place.
pub(super) enum Plain {
    Const(f64),
    Leaf(usize),
    Makes(Made, Box<[Plain; 2]>),
    Holds(Than, Box<[Plain; 2]>),
    Both(bool, Box<[Plain; 2]>),
    If(Box<[Plain; 3]>),
    /// One that several read.
    Of(Arc<Plain>),
}

#[derive(Clone, Copy)]
pub(super) enum Made {
    Sum,
    Difference,
    Product,
    Quotient,
}

#[derive(Clone, Copy)]
pub(super) enum Than {
    Same,
    Other,
    Less,
    LessOrSame,
    More,
    MoreOrSame,
}

/// What one gives.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Got {
    Number(f64),
    Truth(bool),
}

impl Plain {
    pub(super) fn constant(v: &V) -> Option<Plain> {
        match v {
            V::Num(x) if x.abs() < FAR => Some(Plain::Const(*x)),
            _ => None,
        }
    }

    /// `a op b`, an operator or a comparison.
    pub(super) fn of_two(op: &str, a: Plain, b: Plain) -> Option<Plain> {
        let than = match op {
            "+" => return Some(Plain::Makes(Made::Sum, Box::new([a, b]))),
            "-" => return Some(Plain::Makes(Made::Difference, Box::new([a, b]))),
            "*" => return Some(Plain::Makes(Made::Product, Box::new([a, b]))),
            "/" => return Some(Plain::Makes(Made::Quotient, Box::new([a, b]))),
            "=" => Than::Same,
            "<>" => Than::Other,
            "<" => Than::Less,
            "<=" => Than::LessOrSame,
            ">" => Than::More,
            ">=" => Than::MoreOrSame,
            _ => return None,
        };
        Some(Plain::Holds(than, Box::new([a, b])))
    }

    /// How many times it takes each of `count` leaves, where it adds them and takes them from one another alone; `None`: another
    /// expression.
    pub(super) fn times(&self, count: usize) -> Option<Vec<f64>> {
        let constant = |x: &Plain| match x {
            Plain::Const(k) => Some(*k),
            _ => None,
        };
        match self {
            Plain::Of(x) => x.times(count),
            Plain::Leaf(i) => {
                let mut times = vec![0.0; count];
                *times.get_mut(*i)? = 1.0;
                Some(times)
            }
            Plain::Makes(Made::Product, xs) => {
                let [a, b] = xs.as_ref();
                let (k, of) = match (constant(a), constant(b)) {
                    (Some(k), None) => (k, b),
                    (None, Some(k)) => (k, a),
                    _ => return None,
                };
                Some(of.times(count)?.into_iter().map(|x| x * k).collect())
            }
            Plain::Makes(how @ (Made::Sum | Made::Difference), xs) => {
                let [a, b] = xs.as_ref();
                let sign = if matches!(how, Made::Sum) { 1.0 } else { -1.0 };
                let sides = a.times(count)?.into_iter().zip(b.times(count)?);
                Some(sides.map(|(a, b)| a + sign * b).collect())
            }
            _ => None,
        }
    }

    /// The function `k` of `of`; `None`: it is none of those here.
    pub(super) fn of_function(k: &Kernel, of: Vec<Plain>) -> Option<Plain> {
        let of: [Plain; 2] = of.try_into().ok()?;
        is_division(k).then(|| Plain::Makes(Made::Quotient, Box::new(of)))
    }

    /// The expression `x`, whose columns `leaf` tells the places of. `None`: it is made of something else.
    pub(super) fn of(x: &X, leaf: &dyn Fn(&X) -> Option<usize>, depth: usize) -> Option<Plain> {
        let d = depth.checked_add(1).filter(|d| *d < 32)?;
        if let Some(i) = leaf(x) {
            return Some(Plain::Leaf(i));
        }
        let of = |x: &X| Plain::of(x, leaf, d);
        match x {
            X::Const(v) => Plain::constant(v),
            X::Named(_, x) => of(x),
            X::Cmp(op, _, xs) => {
                let [a, b] = xs.as_ref();
                Plain::of_two(op, of(a)?, of(b)?)
            }
            X::Both(and, xs) => {
                let [a, b] = xs.as_ref();
                Some(Plain::Both(*and, Box::new([of(a)?, of(b)?])))
            }
            X::If(xs) => {
                let [c, a, b] = xs.as_ref();
                Some(Plain::If(Box::new([of(c)?, of(a)?, of(b)?])))
            }
            X::Fun(k, xs) => Plain::of_function(k, xs.iter().map(of).collect::<Option<_>>()?),
            _ => None,
        }
    }

    /// What it gives of the numbers `of`, none for what is not one; `None`: the general way is to be asked.
    pub(super) fn get(&self, of: &impl Fn(usize) -> Option<f64>) -> Option<Got> {
        let number = |x: &Plain| match x.get(of)? {
            Got::Number(x) => Some(x),
            Got::Truth(_) => None,
        };
        let truth = |x: &Plain| match x.get(of)? {
            Got::Truth(x) => Some(x),
            Got::Number(_) => None,
        };
        Some(match self {
            Plain::Of(x) => return x.get(of),
            Plain::Const(x) => Got::Number(*x),
            Plain::Leaf(i) => Got::Number(of(*i)?),
            Plain::Makes(how, xs) => {
                let [a, b] = xs.as_ref();
                let (a, b) = (number(a)?, number(b)?);
                let made = match how {
                    Made::Sum => a + b,
                    Made::Difference => a - b,
                    Made::Product => a * b,
                    Made::Quotient if b == 0.0 => return None,
                    Made::Quotient => a / b,
                };
                // (nor what is no number)
                Got::Number(Some(made).filter(|x| x.abs() < FAR)?)
            }
            Plain::Holds(than, xs) => {
                let [a, b] = xs.as_ref();
                let (a, b) = (number(a)?, number(b)?);
                Got::Truth(match than {
                    Than::Same => a == b,
                    Than::Other => a != b,
                    Than::Less => a < b,
                    Than::LessOrSame => a <= b,
                    Than::More => a > b,
                    Than::MoreOrSame => a >= b,
                })
            }
            // (both sides are read: one that has no answer is the general way's to leave unread)
            Plain::Both(and, xs) => {
                let [a, b] = xs.as_ref();
                let (a, b) = (truth(a)?, truth(b)?);
                Got::Truth(if *and { a && b } else { a || b })
            }
            Plain::If(xs) => {
                let [c, a, b] = xs.as_ref();
                Got::Number(number(if truth(c)? { a } else { b })?)
            }
        })
    }
}

/// What an expression gives of many groups: a NaN, or [`UNTOLD`], for each that the general way is to be asked of.
enum Many<'c> {
    One(f64),
    Numbers(Cow<'c, [f64]>),
    Truths(Vec<u8>),
}

/// Neither false (0) nor true (1).
const UNTOLD: u8 = 2;

/// `f` of two operands, each a column or one number for all.
fn each<R: Copy>(a: &Many<'_>, b: &Many<'_>, n: usize, f: impl Fn(f64, f64) -> R) -> Option<Vec<R>> {
    Some(match (a, b) {
        (Many::Numbers(a), Many::Numbers(b)) => a.iter().zip(b.iter()).map(|(a, b)| f(*a, *b)).collect(),
        (Many::Numbers(a), Many::One(b)) => a.iter().map(|a| f(*a, *b)).collect(),
        (Many::One(a), Many::Numbers(b)) => b.iter().map(|b| f(*a, *b)).collect(),
        (Many::One(a), Many::One(b)) => vec![f(*a, *b); n],
        _ => return None,
    })
}

/// A result, where it is not far.
#[inline(always)]
fn near(x: f64) -> f64 {
    if x.abs() < FAR { x } else { f64::NAN }
}

impl Plain {
    /// [`Plain::get`] of `n` groups, whose numbers are the columns `of`, a NaN for one that is missing. `None`: no operation of
    /// numbers and truths as they should be.
    fn many<'c>(&self, of: &[&'c [f64]], n: usize) -> Option<Many<'c>> {
        let judged = |a: &Many<'_>, b: &Many<'_>, f: fn(f64, f64) -> bool| {
            each(a, b, n, move |a, b| match a.is_nan() | b.is_nan() {
                true => UNTOLD,
                false => u8::from(f(a, b)),
            })
        };
        Some(match self {
            Plain::Of(x) => return x.many(of, n),
            Plain::Const(x) => Many::One(*x),
            Plain::Leaf(i) => Many::Numbers(Cow::Borrowed(of.get(*i)?.get(..n)?)),
            Plain::Makes(how, xs) => {
                let [a, b] = xs.as_ref();
                let (a, b) = (a.many(of, n)?, b.many(of, n)?);
                Many::Numbers(Cow::Owned(match how {
                    Made::Sum => each(&a, &b, n, |a, b| near(a + b)),
                    Made::Difference => each(&a, &b, n, |a, b| near(a - b)),
                    Made::Product => each(&a, &b, n, |a, b| near(a * b)),
                    Made::Quotient => each(&a, &b, n, |a, b| near(a / if b == 0.0 { f64::NAN } else { b })),
                }?))
            }
            Plain::Holds(than, xs) => {
                let [a, b] = xs.as_ref();
                let (a, b) = (a.many(of, n)?, b.many(of, n)?);
                Many::Truths(match than {
                    Than::Same => judged(&a, &b, |a, b| a == b),
                    Than::Other => judged(&a, &b, |a, b| a != b),
                    Than::Less => judged(&a, &b, |a, b| a < b),
                    Than::LessOrSame => judged(&a, &b, |a, b| a <= b),
                    Than::More => judged(&a, &b, |a, b| a > b),
                    Than::MoreOrSame => judged(&a, &b, |a, b| a >= b),
                }?)
            }
            Plain::Both(and, xs) => {
                let [a, b] = xs.as_ref();
                let (Many::Truths(mut a), Many::Truths(b)) = (a.many(of, n)?, b.many(of, n)?) else {
                    return None;
                };
                for (a, b) in a.iter_mut().zip(&b) {
                    let both = if *and { *a & *b } else { *a | *b };
                    *a = if (*a | *b) >= UNTOLD { UNTOLD } else { both };
                }
                Many::Truths(a)
            }
            Plain::If(xs) => {
                let [c, a, b] = xs.as_ref();
                let Many::Truths(c) = c.many(of, n)? else {
                    return None;
                };
                let (a, b) = (a.many(of, n)?, b.many(of, n)?);
                let sides = each(&a, &b, n, |a, b| (a, b))?;
                let chosen = c.iter().zip(&sides).map(|(c, (a, b))| match c {
                    0 => *b,
                    1 => *a,
                    _ => f64::NAN,
                });
                Many::Numbers(Cow::Owned(chosen.collect()))
            }
        })
    }

    /// Whether it holds of each of `n` groups: 0, 1 or [`UNTOLD`].
    fn truths(&self, of: &[&[f64]], n: usize) -> Option<Vec<u8>> {
        match self.many(of, n)? {
            Many::Truths(v) => Some(v),
            _ => None,
        }
    }
}

/// What `body` gives of the groups that `tests` keep, of `n` whose numbers are the columns `of` (a NaN: missing), and the groups that the
/// general way is to be asked of. `None`: all of them.
pub(super) fn of_many(
    tests: &[Plain],
    body: &Plain,
    of: &[&[f64]],
    n: usize,
) -> Option<(Vec<f64>, Vec<u32>)> {
    let mut keep = vec![1u8; n];
    for t in tests {
        for (a, b) in keep.iter_mut().zip(&t.truths(of, n)?) {
            *a = if (*a | *b) >= UNTOLD { UNTOLD } else { *a & *b };
        }
    }
    let made = match body.many(of, n)? {
        Many::One(x) => Cow::Owned(vec![x; n]),
        Many::Numbers(v) => v,
        Many::Truths(_) => return None,
    };
    let (mut out, mut to) = (vec![0f64; n], 0usize);
    let mut left = Vec::new();
    // (written whether it is kept or not: nothing is guessed)
    for (g, (x, keep)) in (0u32..).zip(made.iter().zip(&keep)) {
        if *keep == UNTOLD || (*keep == 1 && x.is_nan()) {
            left.push(g);
            continue;
        }
        if let Some(slot) = out.get_mut(to) {
            *slot = *x;
        }
        to = to.wrapping_add(usize::from(*keep));
    }
    out.truncate(to);
    Some((out, left))
}

/// Conditions on the cells of a grouping, by the values of which each says whether a cell may be left out.
pub(super) struct Sieve {
    /// The grouping, by where it is.
    of: usize,
    tests: Vec<Plain>,
}

impl Sieve {
    /// Of the conditions `tests` on the rows `own` of the grouping `c`, those that its values alone say, where no value may be an
    /// error. `None`: there is none.
    pub(super) fn of(c: &super::super::plan::Cells, own: Rows, tests: &[X]) -> Option<Sieve> {
        let sums = |x: &X| matches!(super::pages::named(x), X::Agg(..));
        if !c.alone() || !c.values.iter().all(sums) {
            return None;
        }
        let leaf = |x: &X| match x {
            X::Row(r, i) if *r == own => i.checked_sub(c.groups.len()),
            _ => None,
        };
        let tests: Vec<Plain> = tests.iter().filter_map(|x| Plain::of(x, &leaf, 0)).collect();
        (!tests.is_empty()).then_some(Sieve {
            of: std::ptr::from_ref(c).addr(),
            tests,
        })
    }

    /// Whether it is of the grouping `c`.
    pub(super) fn is_of(&self, c: &super::super::plan::Cells) -> bool {
        self.of == std::ptr::from_ref(c).addr()
    }

    /// Which of `n` cells may be kept, of the columns `of` of values, a NaN for what is no plain number.
    pub(super) fn keeps(&self, of: &[&[f64]], n: usize) -> Vec<bool> {
        let mut keep = vec![true; n];
        for t in self.tests.iter().filter_map(|t| t.truths(of, n)) {
            keep.iter_mut().zip(&t).for_each(|(k, t)| *k &= *t != 0);
        }
        keep
    }

    /// Whether a cell of the values `of` is surely left out.
    pub(super) fn drops(&self, of: &impl Fn(usize) -> Option<f64>) -> bool {
        self.tests.iter().any(|t| t.get(of) == Some(Got::Truth(false)))
    }
}

/// The cells that may be among the first ones of a grouping by one of its values, told as they are made: those that enough others
/// are already before are left out.
pub(super) struct Leading {
    /// Each value, of the aggregations it is made of.
    values: Vec<Plain>,
    /// The one that orders them, and whether from the largest.
    by: usize,
    desc: bool,
    /// How many are asked for, and the best numbers met so far, some more than these.
    take: usize,
    best: Mutex<Vec<f64>>,
    /// The bits of the number that as many cells are at, or past.
    bound: AtomicU64,
}

/// The first cells asked for of a grouping.
#[derive(Clone, Copy)]
pub(super) struct Led {
    /// The value that orders them, by its place, and whether from the largest.
    pub(super) by: usize,
    pub(super) desc: bool,
    pub(super) take: usize,
}

/// Most first cells looked for so: past them what is left out is little beside what is kept.
const MOST_LEADING: usize = 1 << 14;

impl Leading {
    /// The first ones `led` of a grouping by its `values`, whose aggregations `leaf` tells the places of. `None`: one of them may be an error
    /// that would have to be told, or is made of something else than numbers.
    pub(super) fn of(
        values: &[X],
        Led { by, desc, take }: Led,
        leaf: &dyn Fn(&X) -> Option<usize>,
    ) -> Option<Leading> {
        if by >= values.len() || !(1..=MOST_LEADING).contains(&take) {
            return None;
        }
        let values = values.iter().map(|x| Plain::of(x, leaf, 0));
        Some(Leading {
            values: values.collect::<Option<_>>()?,
            by,
            desc,
            take,
            best: Mutex::default(),
            bound: AtomicU64::new(f64::NEG_INFINITY.to_bits()),
        })
    }

    /// Which of `n` more cells may be among the first, by the columns `of` of their aggregations: a NaN for one that is missing, or that
    /// only the value made of it alone may read (`alone` has these).
    pub(super) fn keeps(&self, of: &[&[f64]], alone: &[&[f64]], n: usize) -> Vec<bool> {
        let all = || vec![true; n];
        // (a cell without a plain number for each value is the general way's to judge)
        let mut plain = vec![true; n];
        let mut own = Vec::new();
        for (i, x) in self.values.iter().enumerate() {
            let of = if matches!(x, Plain::Leaf(_)) { alone } else { of };
            let made = match x.many(of, n) {
                Some(Many::Numbers(v)) => v.into_owned(),
                Some(Many::One(x)) => vec![x; n],
                _ => return all(),
            };
            plain.iter_mut().zip(&made).for_each(|(p, x)| *p &= !x.is_nan());
            if i == self.by {
                own = made;
            }
        }
        // (the first ones have the largest numbers)
        if !self.desc {
            own.iter_mut().for_each(|x| *x = -*x);
        }
        let bound = f64::from_bits(self.bound.load(Ordering::Relaxed));
        let told = own
            .iter()
            .zip(&plain)
            .filter(|(x, plain)| **plain && **x >= bound);
        let mut more: Vec<f64> = told.map(|(x, _)| *x).collect();
        self.cut(&mut more);
        let bound = {
            let mut best = self.best.lock().unwrap_or_else(PoisonError::into_inner);
            best.append(&mut more);
            if let Some(last) = self.cut(&mut best) {
                self.bound.store(last.to_bits(), Ordering::Relaxed);
            }
            f64::from_bits(self.bound.load(Ordering::Relaxed))
        };
        // (numbers that DAX may take for the same tie with the last one)
        let least = bound - bound.abs() * 1e-12;
        let kept = own
            .iter()
            .zip(&plain)
            .map(|(x, plain)| !*plain || bound.is_infinite() || *x >= least);
        kept.collect()
    }

    /// Leaves the largest of `of`, as many as asked for; the last of them, when there are so many.
    fn cut(&self, of: &mut Vec<f64>) -> Option<f64> {
        let last = self.take.checked_sub(1).filter(|i| *i < of.len())?;
        let (_, x, _) = of.select_nth_unstable_by(last, |a, b| b.total_cmp(a));
        let x = *x;
        of.truncate(self.take);
        Some(x)
    }
}

/// The numbers of a group as [`Plain`] reads them.
pub(super) type Shared = Option<Arc<Plain>>;
