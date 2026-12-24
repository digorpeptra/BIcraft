//! Row expressions evaluated by blocks of rows on the worker pool (`docs/storage-engine.md`, "Row
//! expressions by blocks"): the body of `SUMX(Sales, Sales[Qty] * (Sales[Price] -
//! RELATED(Product[Cost])))`, the condition of `FILTER(Sales, Sales[Amount] * Sales[Qty] >
//! MAX(…))`, when they read too many different values to be evaluated once per combination.
//!
//! Role: evaluate dax-expression row (fast-path)
//!
//! The expression becomes a [`Program`]: a list of operations, each over the values the earlier
//! ones left for a block of rows. What it computes is the evaluator's own, value by value:
//!
//! - the operators are the evaluator's functions ([`arith`], [`divide`], [`cmp`]…) on the same
//!   values, with a direct form for two numbers only where it is the same operation;
//! - a column is a table of its values by code; a part that reads one column and holds something
//!   else (a text function, `YEAR`) is evaluated by the evaluator once per value of the column; a
//!   part that reads no row (`MAX('Date'[Date])`) once;
//! - an error is a value ([`P::Err`]) that a branch not taken drops, as the evaluator never meets
//!   it there. A row whose result is one gives up: the general path runs, and reports it or not
//!   as before.
//!
//! Texts are not among the values: an expression that yields one, or anything not listed in
//! [`Engine::lower_form`], is left to the general path. So are whole numbers a double may not hold
//! (`V::Whole`): a column that has one, a result or a sum that may be one.
//!
//! **Iterators** ([`Engine::iterate_blocks`], [`Engine::grouped_blocks`]). The values are computed
//! on the pool, the sums made by one thread, in the order of the rows of each cell: a sum of
//! doubles has the bits the evaluator's has, on any number of threads. So this only takes over
//! from the evaluation row by row; where the evaluator weighs each combination of values by its
//! rows ([`Engine::weighted`]) that order stays.

use std::cmp::Ordering;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering as Atomic};

use bicraft_dax::ast::Expr;
use bicraft_locale::collation::TextOrder;
use bicraft_scan as scan;

use super::super::once::Bound;
use super::super::pred::{Cmp, cmp};
use super::super::{
    Bind, abs_int_sign, arith, currency, divide, least_or_greatest, negate, round, timed_out, truth, whole,
};
use super::iterx::KPart;
use super::{
    Acc, Agg, ColData, ColId, Combos, Engine, Entry, EntryKey, Env, FCtx, Fail, NONE, PredSet, Scope, Tab,
    TabId, V, folds, internal, rel_key,
};

/// Rows of a block.
const BLOCK: usize = 1024;

/// Rows of a task.
const CHUNK: usize = 1 << 16;

/// Tasks whose values are held at once, waiting to be added in order.
const WINDOW: usize = 32;

/// Fewest rows evaluated this way.
#[cfg(not(test))]
const MIN_ROWS: usize = 4096;
#[cfg(test)]
const MIN_ROWS: usize = 64;

/// Combinations of values up to which the evaluator evaluates an iterator's body once for each.
const MAX_COMBOS: usize = 1 << 22;

/// Most values of a column a part of the expression is evaluated for by the evaluator.
const MAX_PART_VALUES: usize = 1 << 16;

/// Most operations of a program.
const MAX_OPS: usize = 256;

/// Most cells computed together.
const MAX_CELLS: usize = 1 << 20;

/// Largest Currency value (in units) a double holds with its fourth decimal: up to it, a value
/// converted to a double and back is itself.
const SMALL: u64 = 1 << 52;

/// A value of an expression in a row.
#[derive(Debug, Clone, Copy, PartialEq)]
enum P {
    Blank,
    Num(f64),
    Cur(i64),
    Date(f64),
    Bool(bool),
    /// Its evaluation fails.
    Err,
}

impl P {
    /// `None`: a text, or a whole number a double may not hold.
    fn of(v: &V) -> Option<P> {
        Some(match v {
            V::Blank => P::Blank,
            V::Num(x) => P::Num(*x),
            V::Cur(n) => P::Cur(*n),
            V::Date(x) => P::Date(*x),
            V::Bool(b) => P::Bool(*b),
            V::Text(_) | V::Whole(_) => return None,
        })
    }

    /// `None`: an error.
    fn v(self) -> Option<V> {
        Some(match self {
            P::Blank => V::Blank,
            P::Num(x) => V::Num(x),
            P::Cur(n) => V::Cur(n),
            P::Date(x) => V::Date(x),
            P::Bool(b) => V::Bool(b),
            P::Err => return None,
        })
    }

    fn from(r: Result<V, Fail>) -> P {
        r.ok().and_then(|v| P::of(&v)).unwrap_or(P::Err)
    }

    /// `f` of its value.
    fn map(self, f: impl Fn(&V) -> Result<V, Fail>) -> P {
        self.v().map_or(P::Err, |v| P::from(f(&v)))
    }

    /// `f` of both values.
    fn with(self, o: P, f: impl Fn(&V, &V) -> Result<V, Fail>) -> P {
        match (self.v(), o.v()) {
            (Some(a), Some(b)) => P::from(f(&a, &b)),
            _ => P::Err,
        }
    }

    /// As a condition; `None`: an error.
    fn truth(self) -> Option<bool> {
        match self {
            P::Bool(b) => Some(b),
            P::Blank => Some(false),
            p => truth(&p.v()?).ok(),
        }
    }

    /// The number a comparison takes it for; `None`: another kind, or an error.
    fn number(self) -> Option<f64> {
        match self {
            P::Blank => Some(0.0),
            P::Num(x) | P::Date(x) => Some(x),
            P::Cur(n) => Some(currency::to_f64(n)),
            P::Bool(_) | P::Err => None,
        }
    }
}

/// The result `r` of two numbers, unless it may be a whole number a double does not hold.
fn number(x: f64, y: f64, r: f64) -> P {
    if whole::is_past(r) && whole::of_f64(x).is_some() && whole::of_f64(y).is_some() {
        return P::Err;
    }
    P::Num(r)
}

fn small(n: i64) -> bool {
    n.unsigned_abs() < SMALL
}

#[derive(Debug, Clone, Copy)]
enum Ar {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
}

impl Ar {
    fn of(op: &str) -> Option<Ar> {
        Some(match op {
            "+" => Ar::Add,
            "-" => Ar::Sub,
            "*" => Ar::Mul,
            "/" => Ar::Div,
            "^" => Ar::Pow,
            _ => return None,
        })
    }
}

fn add(a: P, b: P) -> P {
    match (a, b) {
        (P::Num(x), P::Num(y)) => number(x, y, x + y),
        (P::Cur(x), P::Cur(y)) if small(x) && small(y) => P::Cur(x.saturating_add(y)),
        _ => a.with(b, |a, b| arith("+", a, b, |_| None)),
    }
}

fn sub(a: P, b: P) -> P {
    match (a, b) {
        (P::Num(x), P::Num(y)) => number(x, y, x - y),
        (P::Cur(x), P::Cur(y)) if small(x) && small(y) => P::Cur(x.saturating_sub(y)),
        _ => a.with(b, |a, b| arith("-", a, b, |_| None)),
    }
}

fn mul(a: P, b: P) -> P {
    match (a, b) {
        (P::Num(x), P::Num(y)) => number(x, y, x * y),
        (P::Cur(n), P::Num(y)) | (P::Num(y), P::Cur(n)) if small(n) => {
            currency::from_scaled(n as f64 * y).map_or(P::Err, P::Cur)
        }
        _ => a.with(b, |a, b| arith("*", a, b, |_| None)),
    }
}

fn div(a: P, b: P) -> P {
    match (a, b) {
        (P::Num(x), P::Num(y)) => P::Num(x / y),
        _ => a.with(b, |a, b| arith("/", a, b, |_| None)),
    }
}

fn pow(a: P, b: P) -> P {
    a.with(b, |a, b| arith("^", a, b, |_| None))
}

fn compare(lang: TextOrder, op: Cmp, a: P, b: P) -> P {
    if !matches!(op, Cmp::StrictEq)
        && let (Some(x), Some(y)) = (a.number(), b.number())
    {
        let o = x.partial_cmp(&y).unwrap_or(Ordering::Equal);
        return P::Bool(match op {
            Cmp::Eq | Cmp::StrictEq => o == Ordering::Equal,
            Cmp::Ne => o != Ordering::Equal,
            Cmp::Lt => o == Ordering::Less,
            Cmp::Le => o != Ordering::Greater,
            Cmp::Gt => o == Ordering::Greater,
            Cmp::Ge => o != Ordering::Less,
        });
    }
    a.with(b, |a, b| cmp(lang, op, a, b).map(V::Bool))
}

/// An operation over the results of earlier ones (their places in the program).
#[derive(Debug, Clone, Copy)]
enum Op {
    /// The values of a [`Leaf`].
    Leaf(usize),
    Const(P),
    Arith(Ar, usize, usize),
    Cmp(Cmp, usize, usize),
    /// `&&` and `||`: the right side counts in the rows that reach it.
    And(usize, usize),
    Or(usize, usize),
    /// `AND` and `OR`: both sides count.
    BothAnd(usize, usize),
    BothOr(usize, usize),
    Not(usize),
    Neg(usize),
    If(usize, usize, usize),
    /// `DIVIDE(a, b, alternate)`.
    Divide(usize, usize, usize),
    IsBlank(usize),
    /// The first when it is not blank, else the second.
    Coalesce(usize, usize),
    /// `ABS`, `INT` or `SIGN`.
    Whole(&'static str, usize),
    Round(usize, usize),
    /// `MIN` (`true`) or `MAX` of two values.
    Extreme(bool, usize, usize),
    /// Whether a case of `SWITCH` (the second) is its value (the first).
    Case(usize, usize),
    /// The second, once the first (a variable) is evaluated.
    After(usize, usize),
}

/// A column read: its place in [`Program::cols`] and the value of each of its codes.
struct Leaf {
    col: usize,
    vals: Table,
}

/// A value by code. A column of numbers (Currency) or blanks takes half the memory, which is read
/// at random: its values' bits, a blank as [`BLANK_BITS`].
enum Table {
    Nums(Vec<u64>),
    Curs(Vec<i64>),
    Any(Vec<P>),
}

/// A NaN no computation gives, and a Currency amount no column holds.
const BLANK_BITS: u64 = 0x7FF4_B1A2_0000_0001;
const BLANK_UNITS: i64 = i64::MIN;

impl Table {
    fn of(vals: Vec<P>) -> Table {
        let nums = vals.iter().map(|p| match p {
            P::Blank => Some(BLANK_BITS),
            P::Num(x) => Some(x.to_bits()).filter(|b| *b != BLANK_BITS),
            _ => None,
        });
        if let Some(v) = nums.collect() {
            return Table::Nums(v);
        }
        let curs = vals.iter().map(|p| match p {
            P::Blank => Some(BLANK_UNITS),
            P::Cur(n) => Some(*n).filter(|n| *n != BLANK_UNITS),
            _ => None,
        });
        match curs.collect() {
            Some(v) => Table::Curs(v),
            None => Table::Any(vals),
        }
    }

    fn read(&self, codes: &[u32], out: &mut Vec<P>) {
        match self {
            Table::Nums(v) => out.extend(codes.iter().map(|c| match v.get(*c as usize) {
                None | Some(&BLANK_BITS) => P::Blank,
                Some(b) => P::Num(f64::from_bits(*b)),
            })),
            Table::Curs(v) => out.extend(codes.iter().map(|c| match v.get(*c as usize) {
                None | Some(&BLANK_UNITS) => P::Blank,
                Some(n) => P::Cur(*n),
            })),
            Table::Any(v) => {
                out.extend(
                    codes
                        .iter()
                        .map(|c| v.get(*c as usize).copied().unwrap_or(P::Blank)),
                );
            }
        }
    }
}

/// A row expression as operations over blocks of rows; the last one gives its value.
pub(in crate::preview::general) struct Program {
    cols: Vec<Arc<ColData>>,
    leaves: Vec<Leaf>,
    ops: Vec<Op>,
    lang: TextOrder,
    /// It holds a value read in the filter context, not only literals, variables and columns.
    pub(in crate::preview::general) contextual: bool,
}

/// What a worker reuses from block to block.
#[derive(Default)]
struct Work {
    unpacked: Vec<u32>,
    /// The codes of the block's rows, by column.
    codes: Vec<Vec<u32>>,
    /// The results of the operations.
    regs: Vec<Vec<P>>,
}

impl Program {
    /// Its values in `k` rows whose codes `read` gives, by column.
    fn run<'w>(
        &self,
        k: usize,
        w: &'w mut Work,
        read: impl Fn(&ColData, &mut Vec<u32>, &mut Vec<u32>),
    ) -> &'w [P] {
        w.codes.resize_with(self.cols.len(), Vec::new);
        w.regs.resize_with(self.ops.len(), Vec::new);
        for (d, codes) in self.cols.iter().zip(&mut w.codes) {
            codes.clear();
            read(d, &mut w.unpacked, codes);
        }
        for (i, op) in self.ops.iter().enumerate() {
            let Some((done, [out, ..])) = w.regs.split_at_mut_checked(i) else {
                return &[];
            };
            out.clear();
            self.step(*op, k, &w.codes, done, out);
        }
        w.regs.last().map_or(&[], Vec::as_slice)
    }

    fn step(&self, op: Op, k: usize, codes: &[Vec<u32>], done: &[Vec<P>], out: &mut Vec<P>) {
        let at = |i: usize| done.get(i).map_or(&[][..], Vec::as_slice);
        fn one(a: &[P], out: &mut Vec<P>, f: impl Fn(P) -> P) {
            out.extend(a.iter().map(|x| f(*x)));
        }
        fn two(a: &[P], b: &[P], out: &mut Vec<P>, f: impl Fn(P, P) -> P) {
            out.extend(a.iter().zip(b).map(|(x, y)| f(*x, *y)));
        }
        let logic = |t: Option<bool>| t.map_or(P::Err, P::Bool);
        match op {
            Op::Leaf(l) => {
                let Some(l) = self.leaves.get(l) else { return };
                l.vals.read(codes.get(l.col).map_or(&[][..], Vec::as_slice), out);
            }
            Op::Const(p) => out.resize(k, p),
            Op::Arith(op, a, b) => {
                let (a, b) = (at(a), at(b));
                match op {
                    Ar::Add => two(a, b, out, add),
                    Ar::Sub => two(a, b, out, sub),
                    Ar::Mul => two(a, b, out, mul),
                    Ar::Div => two(a, b, out, div),
                    Ar::Pow => two(a, b, out, pow),
                }
            }
            Op::Cmp(op, a, b) => two(at(a), at(b), out, |x, y| compare(self.lang, op, x, y)),
            Op::And(a, b) => two(at(a), at(b), out, |x, y| match x.truth() {
                Some(true) => logic(y.truth()),
                x => logic(x),
            }),
            Op::Or(a, b) => two(at(a), at(b), out, |x, y| match x.truth() {
                Some(false) => logic(y.truth()),
                x => logic(x),
            }),
            Op::BothAnd(a, b) => two(at(a), at(b), out, |x, y| {
                logic(x.truth().zip(y.truth()).map(|(x, y)| x && y))
            }),
            Op::BothOr(a, b) => two(at(a), at(b), out, |x, y| {
                logic(x.truth().zip(y.truth()).map(|(x, y)| x || y))
            }),
            Op::Not(a) => one(at(a), out, |x| logic(x.truth().map(|x| !x))),
            Op::Neg(a) => one(at(a), out, |x| x.map(negate)),
            Op::If(c, a, b) => {
                let sides = at(a).iter().zip(at(b));
                out.extend(at(c).iter().zip(sides).map(|(c, (a, b))| match c.truth() {
                    Some(true) => *a,
                    Some(false) => *b,
                    None => P::Err,
                }));
            }
            Op::Divide(a, b, alt) => {
                let sides = at(a).iter().zip(at(b));
                out.extend(sides.zip(at(alt)).map(|((a, b), alt)| match (*a, *b) {
                    (P::Num(x), P::Num(y)) if y != 0.0 => P::Num(x / y),
                    (a, b) => match a.v().zip(b.v()).map(|(a, b)| divide(&a, &b)) {
                        Some(Ok(Some(v))) => P::of(&v).unwrap_or(P::Err),
                        Some(Ok(None)) => *alt,
                        _ => P::Err,
                    },
                }));
            }
            Op::IsBlank(a) => one(at(a), out, |x| match x {
                P::Err => P::Err,
                x => P::Bool(x == P::Blank),
            }),
            Op::Coalesce(a, b) => two(at(a), at(b), out, |x, y| if x == P::Blank { y } else { x }),
            Op::Whole(f, a) => one(at(a), out, |x| x.map(|v| abs_int_sign(f, v))),
            Op::Round(a, d) => two(at(a), at(d), out, |x, d| x.with(d, round)),
            Op::Extreme(least, a, b) => two(at(a), at(b), out, |x, y| {
                x.with(y, |x, y| least_or_greatest(least, x, y, None))
            }),
            Op::Case(v, w) => two(at(v), at(w), out, |v, w| match (v, w) {
                (P::Err, _) | (_, P::Err) => P::Err,
                (P::Blank, w) => P::Bool(w == P::Blank),
                (_, P::Blank) => P::Bool(false),
                (v, w) => compare(self.lang, Cmp::Eq, v, w),
            }),
            Op::After(a, b) => two(at(a), at(b), out, |a, b| if a == P::Err { P::Err } else { b }),
        }
    }

    /// Its values in the rows `from + pick` of `picks`.
    fn block<'w>(&self, from: usize, picks: &[u32], w: &'w mut Work) -> &'w [P] {
        let len = picks.last().map_or(0, |p| (*p as usize).saturating_add(1));
        self.run(picks.len(), w, |d, unpacked, codes| {
            let col = d.codes.col();
            let all = col.block(from, len, unpacked);
            if picks.len() == len {
                codes.extend_from_slice(all);
            } else {
                codes.extend(picks.iter().map(|p| all.get(*p as usize).copied().unwrap_or(0)));
            }
        })
    }

    /// Whether it holds in each of `n` rows, among those of `of`; `None`: it fails in one.
    fn holds(&self, n: usize, of: Option<&[bool]>) -> Option<Vec<bool>> {
        let mut out = vec![false; n];
        let failed = AtomicBool::new(false);
        let done = scan::pool::each(out.chunks_mut(CHUNK).collect(), |i, out: &mut [bool]| {
            let mut w = Work::default();
            let mut picks = Vec::with_capacity(BLOCK);
            let first = i.saturating_mul(CHUNK);
            for (j, out) in out.chunks_mut(BLOCK).enumerate() {
                let from = first.saturating_add(j.saturating_mul(BLOCK));
                picked(of, from, out.len(), &mut picks);
                for (p, v) in picks.iter().zip(self.block(from, &picks, &mut w)) {
                    match (v.truth(), out.get_mut(*p as usize)) {
                        (Some(t), Some(o)) => *o = t,
                        _ => failed.store(true, Atomic::Relaxed),
                    }
                }
            }
        });
        (done && !failed.load(Atomic::Relaxed)).then_some(out)
    }

    /// Its values in `rows`; `None`: it fails in one.
    pub(in crate::preview::general) fn values(&self, rows: &[u32]) -> Option<Vec<V>> {
        let of = |rows: &[u32]| -> Option<Vec<V>> {
            let mut w = Work::default();
            let mut out = Vec::with_capacity(rows.len());
            for rows in rows.chunks(BLOCK) {
                let vals = self.run(rows.len(), &mut w, |d, _, codes| {
                    let col = d.codes.col();
                    codes.extend(rows.iter().map(|r| col.get(*r as usize)));
                });
                for v in vals {
                    out.push(v.v()?);
                }
            }
            Some(out)
        };
        let tasks: Vec<&[u32]> = rows.chunks(CHUNK / 4).collect();
        let parts = scan::pool::map(tasks.len(), |i| tasks.get(i).and_then(|r| of(r)))?;
        let mut out = Vec::with_capacity(rows.len());
        for p in parts {
            out.append(&mut p?);
        }
        Some(out)
    }

    /// Its constants, for a cache key: what a program of the same text can differ by.
    pub(in crate::preview::general) fn hash_constants(&self, h: &mut impl Hasher) {
        for op in &self.ops {
            if let Op::Const(p) = op {
                match p {
                    P::Blank => 0u8.hash(h),
                    P::Num(x) => (1u8, x.to_bits()).hash(h),
                    P::Cur(n) => (2u8, n).hash(h),
                    P::Date(x) => (3u8, x.to_bits()).hash(h),
                    P::Bool(b) => (4u8, b).hash(h),
                    P::Err => 5u8.hash(h),
                }
            }
        }
    }
}

/// The places in `from..from + len` of the rows `of` holds (all without it).
fn picked(of: Option<&[bool]>, from: usize, len: usize, picks: &mut Vec<u32>) {
    picks.clear();
    let places = 0..u32::try_from(len).unwrap_or(0);
    match of {
        None => picks.extend(places),
        Some(m) => {
            let m = m.get(from..).unwrap_or_default();
            picks.extend(places.zip(m).filter(|(_, k)| **k).map(|(p, _)| p));
        }
    }
}

/// The values of a cell added so far, as `iterate_agg` adds them.
#[derive(Clone)]
struct Cell {
    count: u64,
    sum: f64,
    /// The sum of their magnitudes, and whether every value may be a whole number.
    size: f64,
    whole: bool,
    /// The sum of the Currency values, in units, and whether every value is one.
    units: i128,
    cur: bool,
    best: P,
}

impl Cell {
    const NEW: Cell = Cell {
        count: 0,
        sum: 0.0,
        size: 0.0,
        whole: true,
        units: 0,
        cur: true,
        best: P::Blank,
    };

    fn add(&mut self, p: P) {
        self.count = self.count.saturating_add(1);
        match p {
            P::Cur(n) => {
                self.sum += currency::to_f64(n);
                self.units = self.units.saturating_add(i128::from(n));
            }
            _ => {
                let x = p.number().unwrap_or(0.0);
                self.sum += x;
                self.size += x.abs();
                self.whole &= whole::of_f64(x).is_some();
                self.cur = false;
            }
        }
    }

    /// Keeps the smallest (largest) value, the first of equal ones.
    fn keep(&mut self, p: P, least: bool) {
        self.count = self.count.saturating_add(1);
        let better = match (p.number(), self.best.number()) {
            _ if self.best == P::Blank => true,
            // (NaN comes before the other numbers)
            (Some(x), Some(b)) => {
                let o = x
                    .partial_cmp(&b)
                    .unwrap_or(Ordering::Equal)
                    .then_with(|| b.is_nan().cmp(&x.is_nan()));
                o == if least { Ordering::Less } else { Ordering::Greater }
            }
            _ => false,
        };
        if better {
            self.best = p;
        }
    }

    /// `None`: a Currency result too large, or a sum of whole numbers a double may not hold.
    fn value(&self, agg: Agg) -> Option<V> {
        let n = self.count;
        Some(match agg {
            _ if n == 0 => V::Blank,
            Agg::Count => V::Num(n as f64),
            Agg::Min | Agg::Max => self.best.v()?,
            Agg::Avg if self.cur => V::Cur(currency::div_round(self.units, i128::from(n))?),
            _ if self.cur => V::Cur(i64::try_from(self.units).ok()?),
            _ if self.whole && whole::is_past(self.size) => return None,
            Agg::Avg => V::Num(self.sum / n as f64),
            _ => V::Num(self.sum),
        })
    }
}

/// The aggregation iterator `f` is.
fn iterator_agg(f: &str) -> Option<Agg> {
    Some(match f {
        "SUMX" => Agg::Sum,
        "AVERAGEX" => Agg::Avg,
        "COUNTX" | "COUNTAX" => Agg::Count,
        "MINX" => Agg::Min,
        "MAXX" => Agg::Max,
        _ => return None,
    })
}

/// Whether an evaluation error ends the evaluation (time, work, a cancellation) rather than being
/// the value of an expression.
fn stops(f: &Fail) -> bool {
    matches!(f, Fail::Unsupported(r) if timed_out(r) || r.ends_with(crate::CANCELLED) || r.ends_with(super::super::WORK_CAP))
}

/// The variables an expression defines, innermost last: their place in the program, or `None` when
/// the scope holds their value.
type Names = Vec<(String, Option<usize>)>;

impl Engine<'_, '_> {
    /// The expression `e` over the rows of `t` in the scope `s` as a [`Program`]; `None`: it is not
    /// one of those evaluated so.
    pub(in crate::preview::general) fn block_program(
        &mut self,
        e: &Expr,
        t: TabId,
        s: &Scope,
    ) -> Result<Option<Program>, Fail> {
        if off() || self.store.is_none() {
            return Ok(None);
        }
        let mut p = Program {
            cols: Vec::new(),
            leaves: Vec::new(),
            ops: Vec::new(),
            lang: self.lang,
            contextual: false,
        };
        Ok(self.lower(e, t, s, &mut Names::new(), &mut p, 0)?.map(|_| p))
    }

    /// Adds `e` to the program `p`: the place of its value.
    fn lower(
        &mut self,
        e: &Expr,
        t: TabId,
        s: &Scope,
        names: &mut Names,
        p: &mut Program,
        depth: usize,
    ) -> Result<Option<usize>, Fail> {
        if depth > 64 || p.ops.len() > MAX_OPS {
            return Ok(None);
        }
        if let Expr::Name { name, .. } = e {
            let lower = name.to_lowercase();
            if let Some((_, Some(at))) = names.iter().rev().find(|(n, _)| *n == lower) {
                let at = *at;
                // (the last operation is the value)
                return Ok(push(p, Op::After(at, at)));
            }
        }
        if self.reads_no_row(e, s.env, &Bound::default(), 0) {
            let v = match self.scalar(e, s) {
                Ok(v) => P::of(&v),
                Err(f) if stops(&f) => return Err(f),
                Err(_) => Some(P::Err),
            };
            p.contextual |=
                !self.row_deps(s.fc, e, t, s.env, &mut Vec::new(), 0)? || self.is_part(e, s.fc, s.env);
            return Ok(v.and_then(|v| push(p, Op::Const(v))));
        }
        if let Some(c) = self.own_column(e, t) {
            let d = self.col(c)?;
            let vals: Option<Vec<P>> = d.values.iter().map(|v| P::of(&V::of_cell(v))).collect();
            return Ok(vals.and_then(|vals| leaf(p, d, vals)));
        }
        let before = p.ops.len();
        if let Some(at) = self.lower_form(e, t, s, names, p, depth.saturating_add(1))? {
            return Ok(Some(at));
        }
        p.ops.truncate(before);
        self.lower_by_value(e, t, s, p)
    }

    /// [`Engine::lower`] of the operators and functions evaluated by blocks.
    fn lower_form(
        &mut self,
        e: &Expr,
        t: TabId,
        s: &Scope,
        names: &mut Names,
        p: &mut Program,
        d: usize,
    ) -> Result<Option<usize>, Fail> {
        // the place of an operand's value, or `None` for the whole
        macro_rules! at {
            ($e:expr) => {
                match self.lower($e, t, s, names, p, d)? {
                    Some(at) => at,
                    None => return Ok(None),
                }
            };
        }
        let op = match e {
            Expr::Unary { op, operand, .. } => {
                let a = at!(operand);
                match op.to_ascii_uppercase().as_str() {
                    "-" => Op::Neg(a),
                    "+" => Op::After(a, a),
                    "NOT" => Op::Not(a),
                    _ => return Ok(None),
                }
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let of: fn(usize, usize) -> Op = match op.as_str() {
                    "&&" => Op::And,
                    "||" => Op::Or,
                    _ => {
                        if Ar::of(op).is_none() && Cmp::of(op).is_none() {
                            return Ok(None);
                        }
                        let (a, b) = (at!(lhs), at!(rhs));
                        return Ok(match (Ar::of(op), Cmp::of(op)) {
                            (Some(op), _) => push(p, Op::Arith(op, a, b)),
                            (_, Some(op)) => push(p, Op::Cmp(op, a, b)),
                            _ => None,
                        });
                    }
                };
                let (a, b) = (at!(lhs), at!(rhs));
                of(a, b)
            }
            Expr::Var { bindings, body, .. } => return self.lower_var(bindings, body, t, s, names, p, d),
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                let blank = Op::Const(P::Blank);
                match (up.as_str(), args.as_slice()) {
                    ("RELATED", _) => return self.lower_related(e, args, t, s, p),
                    ("IF" | "IF.EAGER", [Some(c), Some(a), rest @ ..]) => {
                        let (c, a) = (at!(c), at!(a));
                        let b = match rest {
                            [Some(b)] => at!(b),
                            [] | [None] => match push(p, blank) {
                                Some(b) => b,
                                None => return Ok(None),
                            },
                            _ => return Ok(None),
                        };
                        Op::If(c, a, b)
                    }
                    ("DIVIDE", [Some(a), Some(b), rest @ ..]) => {
                        let (a, b) = (at!(a), at!(b));
                        let alt = match rest {
                            [Some(alt)] => at!(alt),
                            [] | [None] => match push(p, blank) {
                                Some(alt) => alt,
                                None => return Ok(None),
                            },
                            _ => return Ok(None),
                        };
                        Op::Divide(a, b, alt)
                    }
                    ("AND", [Some(a), Some(b)]) => Op::BothAnd(at!(a), at!(b)),
                    ("OR", [Some(a), Some(b)]) => Op::BothOr(at!(a), at!(b)),
                    ("NOT", [Some(a)]) => Op::Not(at!(a)),
                    ("ISBLANK", [Some(a)]) => Op::IsBlank(at!(a)),
                    ("ABS", [Some(a)]) => Op::Whole("ABS", at!(a)),
                    ("INT", [Some(a)]) => Op::Whole("INT", at!(a)),
                    ("SIGN", [Some(a)]) => Op::Whole("SIGN", at!(a)),
                    ("ROUND", [Some(a), Some(digits)]) => Op::Round(at!(a), at!(digits)),
                    ("MIN", [Some(a), Some(b)]) => Op::Extreme(true, at!(a), at!(b)),
                    ("MAX", [Some(a), Some(b)]) => Op::Extreme(false, at!(a), at!(b)),
                    ("COALESCE", [Some(first), rest @ ..]) => {
                        let mut a = at!(first);
                        for b in rest {
                            let Some(b) = b else { return Ok(None) };
                            let b = at!(b);
                            let Some(next) = push(p, Op::Coalesce(a, b)) else {
                                return Ok(None);
                            };
                            a = next;
                        }
                        Op::After(a, a)
                    }
                    ("SWITCH", [Some(v), rest @ ..]) => {
                        let v = at!(v);
                        let mut cases = Vec::new();
                        let mut otherwise = blank;
                        for pair in rest.chunks(2) {
                            match pair {
                                [Some(w), Some(r)] => cases.push((at!(w), at!(r))),
                                [Some(x)] => {
                                    let x = at!(x);
                                    otherwise = Op::After(x, x);
                                }
                                _ => return Ok(None),
                            }
                        }
                        let Some(mut r) = push(p, otherwise) else {
                            return Ok(None);
                        };
                        for (w, of) in cases.into_iter().rev() {
                            let next = push(p, Op::Case(v, w)).and_then(|c| push(p, Op::If(c, of, r)));
                            let Some(next) = next else {
                                return Ok(None);
                            };
                            r = next;
                        }
                        Op::After(v, r)
                    }
                    _ => return Ok(None),
                }
            }
            _ => return Ok(None),
        };
        Ok(push(p, op))
    }

    /// `VAR … RETURN body`: each variable evaluated once per row, in order, whether the body reads
    /// it or not.
    #[allow(clippy::too_many_arguments)]
    fn lower_var(
        &mut self,
        bindings: &[bicraft_dax::ast::Binding],
        body: &Expr,
        t: TabId,
        s: &Scope,
        names: &mut Names,
        p: &mut Program,
        d: usize,
    ) -> Result<Option<usize>, Fail> {
        let mut env: Env = s.env.clone();
        let outer = names.len();
        let mut evaluated = Vec::new();
        for b in bindings {
            let inner = Scope { env: &env, ..*s };
            if self.is_table_expr(&b.value, &env) {
                names.truncate(outer);
                return Ok(None);
            }
            let Some(at) = self.lower(&b.value, t, &inner, names, p, d)? else {
                names.truncate(outer);
                return Ok(None);
            };
            evaluated.push(at);
            let name = b.name.to_lowercase();
            // (its name in the scope holds nothing the evaluator could read instead)
            env.push((name.clone(), Bind::T(Tab::rows_of(t, Vec::new()))));
            names.push((name, Some(at)));
        }
        let inner = Scope { env: &env, ..*s };
        let body = self.lower(body, t, &inner, names, p, d);
        names.truncate(outer);
        let Some(mut at) = body? else {
            return Ok(None);
        };
        for b in evaluated {
            match push(p, Op::After(b, at)) {
                Some(next) => at = next,
                None => return Ok(None),
            }
        }
        Ok(Some(at))
    }

    /// `RELATED(D[c])` through the lookup from the foreign key of `t` to the codes of `c`; `None`:
    /// from its values by key.
    fn lower_related(
        &mut self,
        e: &Expr,
        args: &[Option<Expr>],
        t: TabId,
        s: &Scope,
        p: &mut Program,
    ) -> Result<Option<usize>, Fail> {
        let [
            Some(Expr::Column {
                table: Some(tn),
                name,
                variation: None,
                ..
            }),
        ] = args
        else {
            return Ok(None);
        };
        let mut fk = Vec::new();
        let Some(g) = self.col_id(tn, name).filter(|_| s.fc.rels.is_empty()) else {
            return Ok(None);
        };
        if self.col_table(g)? == t || !self.row_deps(s.fc, e, t, s.env, &mut fk, 0)? {
            return Ok(None);
        }
        let Some(l) = self.group_lut(s.fc, t, g)?.filter(|l| fk == [l.col]) else {
            return Ok(None);
        };
        let Some(map) = &l.map else {
            return Ok(None);
        };
        let d = self.col(g)?;
        let vals: Option<Vec<P>> = d.values.iter().map(|v| P::of(&V::of_cell(v))).collect();
        let Some(vals) = vals else {
            return Ok(None);
        };
        let of = |c: &u32| vals.get(*c as usize).copied().unwrap_or(P::Blank);
        let by_key = map.iter().map(of).collect();
        let key = self.col(l.col)?;
        Ok(leaf(p, key, by_key))
    }

    /// Any part that reads one column of few values: evaluated by the evaluator on a row of each.
    fn lower_by_value(
        &mut self,
        e: &Expr,
        t: TabId,
        s: &Scope,
        p: &mut Program,
    ) -> Result<Option<usize>, Fail> {
        // a column alone here holds texts
        if matches!(e, Expr::Column { .. } | Expr::Name { .. }) {
            return Ok(None);
        }
        let mut deps = Vec::new();
        if !self.row_deps(s.fc, e, t, s.env, &mut deps, 0)? {
            return Ok(None);
        }
        let [c] = deps.as_slice() else {
            return Ok(None);
        };
        let d = self.col(*c)?;
        if d.values.len() > MAX_PART_VALUES {
            return Ok(None);
        }
        let Some(first) = d.first_rows() else {
            return Ok(None);
        };
        let held: Vec<(usize, u32)> = first
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, r)| *r != NONE)
            .collect();
        let rows = Tab::rows_of(t, held.iter().map(|(_, r)| *r).collect());
        let mut texts = false;
        let vals = self.each_with(&rows, s, |eng, inner| {
            if texts {
                return Ok(P::Err);
            }
            match eng.scalar(e, inner) {
                Ok(v) => Ok(P::of(&v).unwrap_or_else(|| {
                    texts = true;
                    P::Err
                })),
                Err(f) if stops(&f) => Err(f),
                Err(_) => Ok(P::Err),
            }
        })?;
        if texts {
            return Ok(None);
        }
        let mut by_code = vec![P::Blank; d.values.len()];
        for ((code, _), v) in held.iter().zip(vals) {
            if let Some(slot) = by_code.get_mut(*code) {
                *slot = v;
            }
        }
        Ok(leaf(p, d, by_code))
    }

    /// `body` in each row of `rows`, rows of a model table: by blocks when it can be, else by the
    /// evaluator. The same values either way.
    pub(super) fn each_row(&mut self, rows: &Tab, body: &Expr, s: &Scope) -> Result<Vec<V>, Fail> {
        if let Tab::Rows {
            table,
            rows: held,
            ext: None,
        } = rows
            && let Some(v) = self.values_by_blocks(*table, held, body, s)?
        {
            return Ok(v);
        }
        self.each_with(rows, s, |eng, inner| eng.scalar(body, inner))
    }

    fn values_by_blocks(
        &mut self,
        t: TabId,
        rows: &[u32],
        e: &Expr,
        s: &Scope,
    ) -> Result<Option<Vec<V>>, Fail> {
        let n = self.rows(t)?;
        if rows.len() < MIN_ROWS || rows.iter().any(|r| *r as usize >= n) {
            return Ok(None);
        }
        let Some(p) = self.block_program(e, t, s)? else {
            return Ok(None);
        };
        self.tick(rows.len())?;
        let v = p.values(rows);
        if v.is_some() {
            hit(0);
        }
        Ok(v)
    }

    /// The rows of `t` where the condition `p` holds, among those of `of` (one more slot, never
    /// kept: the virtual blank row); `None`: it fails in one.
    pub(in crate::preview::general) fn rows_by_blocks(
        &mut self,
        t: TabId,
        p: &Program,
        of: Option<&[bool]>,
    ) -> Result<Option<Vec<bool>>, Fail> {
        let n = self.rows(t)?;
        self.tick(n)?;
        let m = p.holds(n, of).map(|mut m| {
            m.push(false);
            m
        });
        if m.is_some() {
            hit(0);
        }
        self.tick(0)?;
        Ok(m)
    }

    /// Whether the evaluator adds the values of `body` over `t` row after row: it reads something
    /// it cannot count the values of, or too many combinations of them.
    fn row_after_row(&mut self, body: &Expr, t: TabId, s: &Scope) -> Result<bool, Fail> {
        let mut deps = Vec::new();
        if !self.row_deps(s.fc, body, t, s.env, &mut deps, 0)? {
            return Ok(true);
        }
        let mut groups = 1usize;
        for (_, d, l) in self.body_parts(s.fc, t, body, s.env, &deps)? {
            groups = groups.saturating_mul(l.map_or(d.values.len(), |l| l.card).max(1));
        }
        Ok(groups > MAX_COMBOS)
    }

    /// The table `src` iterates (`T`, or `FILTER(T, p)`), and what `f(src, body)` evaluates in its
    /// rows; `None`: another path.
    fn block_iterator(
        &mut self,
        src: &Expr,
        body: &Expr,
        s: &Scope,
    ) -> Result<Option<(TabId, Program, Option<Program>)>, Fail> {
        if off() || self.store.is_none() {
            return Ok(None);
        }
        let (name, pred) = match src {
            Expr::Name { name, .. } => (name, None),
            Expr::Call {
                name: fname, args, ..
            } if fname.eq_ignore_ascii_case("FILTER") => match args.as_slice() {
                [Some(Expr::Name { name, .. }), Some(p)] => (name, Some(p)),
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        if s.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
            return Ok(None);
        }
        let Some(t) = self.table_id(name) else {
            return Ok(None);
        };
        if self.rows(t)? < MIN_ROWS || !self.row_after_row(body, t, s)? {
            return Ok(None);
        }
        let Some(of) = self.block_program(body, t, s)? else {
            return Ok(None);
        };
        let kept = match pred {
            None => None,
            Some(pe) => match self.block_program(pe, t, s)? {
                Some(k) => Some(k),
                None => return Ok(None),
            },
        };
        Ok(Some((t, of, kept)))
    }

    /// `f(src, body)` in the filter context of `s`, whose rows the evaluator would add one by one:
    /// read from the values of every cell that differs from it by the codes of the grouping
    /// columns, computed once. `None`: the general path.
    pub(super) fn iterate_blocks(
        &mut self,
        f: &str,
        src: &Expr,
        body: &Expr,
        s: &Scope,
    ) -> Result<Option<V>, Fail> {
        let Some(agg) = iterator_agg(f) else {
            return Ok(None);
        };
        let Some((t, of, kept)) = self.block_iterator(src, body, s)? else {
            return Ok(None);
        };
        let (keys, mut base) = self.split_filters(s.fc, t, 0)?;
        // cells of one code of each column: the rows of several would be added in another order
        let contextual = of.contextual || kept.as_ref().is_some_and(|k| k.contextual);
        let mut own = Vec::with_capacity(keys.len());
        for k in keys {
            if contextual || k.1.len() > 1 {
                base.extend(k.3);
            } else {
                own.push(k);
            }
        }
        while !folds(&own)
            || own
                .iter()
                .try_fold(1usize, |a, (_, _, l, _)| a.checked_mul(l.card.max(1)))
                .is_none_or(|n| n > MAX_CELLS)
        {
            if !self.drop_largest(&mut own, &mut base) {
                return Ok(None);
            }
        }
        let sets: Vec<Vec<u32>> = own.iter().map(|(_, set, _, _)| set.clone()).collect();
        let cells: Vec<KPart> = own.into_iter().map(|(g, _, l, _)| (g, l)).collect();
        let Some(col) = self.value_cols(t).first().copied() else {
            return Ok(None);
        };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (f, super::super::factrows::cond_text(body, s.env)).hash(&mut h);
        super::super::factrows::cond_text(src, s.env).hash(&mut h);
        of.hash_constants(&mut h);
        if let Some(k) = &kept {
            k.hash_constants(&mut h);
        }
        let mut fps = Vec::with_capacity(base.len());
        for f in &base {
            fps.push(self.filter_fp(f)?);
        }
        fps.sort_unstable();
        let key = EntryKey {
            agg,
            col,
            groups: cells.iter().map(|(g, _)| *g).collect(),
            base: fps,
            rels: rel_key(s.fc),
            wanted: self.wanted_fps(&cells),
            // (no term is a constant alone: the key is this expression's)
            terms: vec![(h.finish() as i64, true, Vec::new())],
        };
        if self.store_mut()?.refused.contains(&key) {
            return Ok(None);
        }
        let base_fc = FCtx {
            filters: base,
            rels: s.fc.rels.clone(),
            applied: s.fc.applied,
            memo: Default::default(),
        };
        let e = self.cached_entry(key, |eng| {
            let p = eng.pred(&base_fc, t)?;
            let vals = eng.cells_by_blocks(agg, t, &of, kept.as_ref(), p, &cells)?;
            Ok(vals.map(|vals| Entry {
                cards: cells.iter().map(|(_, l)| l.card).collect(),
                acc: Acc::Values(vals),
            }))
        })?;
        let Some(e) = e else {
            return Ok(None);
        };
        self.tick(1)?;
        let d = self.col(col)?;
        match e.groups_of(&sets).as_slice() {
            [] => Ok(Some(V::Blank)),
            [g] => self.value_of(agg, col, &d, &e, *g).map(Some),
            _ => internal(),
        }
    }

    /// `f(src, body)` for every combination of the grouping `groups` in `fc`, when the evaluator
    /// would add the rows of each cell one by one; `None`: another path.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn grouped_blocks(
        &mut self,
        f: &str,
        src: &Expr,
        body: &Expr,
        s: &Scope,
        fc: &FCtx,
        groups: &[ColId],
        combos: &Combos,
    ) -> Result<Option<Vec<V>>, Fail> {
        let Some(agg) = iterator_agg(f) else {
            return Ok(None);
        };
        let sc = Scope { fc, rc: &[], ..*s };
        let Some((t, of, kept)) = self.block_iterator(src, body, &sc)? else {
            return Ok(None);
        };
        // (a value read in the filter context: another in each cell)
        if of.contextual || kept.as_ref().is_some_and(|k| k.contextual) {
            return Ok(None);
        }
        let Some(st) = self.cells_over(t, fc, groups)? else {
            return Ok(None);
        };
        let p = self.pred(&st.rows.context(fc), t)?;
        let Some(vals) = self.cells_by_blocks(agg, t, &of, kept.as_ref(), p, &st.cell_parts)? else {
            return Ok(None);
        };
        self.tick(combos.len())?;
        let of = |combo: &[u32]| st.cells.of_combo(combo).and_then(|c| vals.get(c).cloned());
        Ok(Some(combos.iter().map(|c| of(c).unwrap_or(V::Blank)).collect()))
    }

    /// The aggregation of the values of `of` over the rows `p` selects and `kept` keeps, for each
    /// combination of the codes of `cells`: the values by blocks on the pool, added in the order
    /// of the rows. `None`: an error in a row, or a boolean, which the evaluator refuses.
    fn cells_by_blocks(
        &mut self,
        agg: Agg,
        t: TabId,
        of: &Program,
        kept: Option<&Program>,
        p: Option<PredSet>,
        cells: &[KPart],
    ) -> Result<Option<Vec<V>>, Fail> {
        let n = self.rows(t)?;
        let count = cells
            .iter()
            .try_fold(1usize, |a, (_, l)| a.checked_mul(l.card.max(1)))
            .filter(|c| *c <= MAX_CELLS);
        let Some(count) = count else {
            return Ok(None);
        };
        self.trace_scanned(n);
        let what = move || format!("the values of an expression over {n} rows");
        let held = std::mem::size_of::<(u32, P)>().saturating_mul(CHUNK.saturating_mul(WINDOW).min(n));
        let _held = self.charge_bytes(
            &what,
            held.saturating_add(n.saturating_mul(2))
                .saturating_add(count.saturating_mul(std::mem::size_of::<Cell>())),
        )?;
        let mut mask = match &p {
            Some(p) => Some(self.materialize(p)?),
            None => None,
        };
        if let Some(k) = kept {
            mask = match self.rows_by_blocks(t, k, mask.as_deref())? {
                Some(m) => Some(m),
                None => return Ok(None),
            };
        }
        let mut keys = Vec::with_capacity(cells.len());
        for (_, l) in cells {
            keys.push((self.col(l.col)?, Arc::clone(l)));
        }
        // the cell and the value of each row of a task that has one
        let values = |task: usize| -> Option<Vec<(u32, P)>> {
            let first = task.saturating_mul(CHUNK);
            let end = first.saturating_add(CHUNK).min(n);
            let mut out = Vec::with_capacity(end.saturating_sub(first));
            let mut w = Work::default();
            let mut unpacked = Vec::new();
            let mut picks = Vec::with_capacity(BLOCK);
            let mut cell = Vec::with_capacity(BLOCK);
            for from in (first..end).step_by(BLOCK) {
                picked(
                    mask.as_deref(),
                    from,
                    BLOCK.min(end.saturating_sub(from)),
                    &mut picks,
                );
                let Some(last) = picks.last() else { continue };
                let len = (*last as usize).saturating_add(1);
                cell.clear();
                cell.resize(picks.len(), 0u32);
                for (d, l) in &keys {
                    let col = d.codes.col();
                    let codes = col.block(from, len, &mut unpacked);
                    let card = u32::try_from(l.card.max(1)).ok()?;
                    for (c, p) in cell.iter_mut().zip(&picks) {
                        let code = codes.get(*p as usize).copied().unwrap_or(0);
                        let code = match &l.map {
                            Some(m) => m.get(code as usize).copied().unwrap_or(0),
                            None => code,
                        };
                        *c = c.saturating_mul(card).saturating_add(code);
                    }
                }
                for (c, v) in cell.iter().zip(of.block(from, &picks, &mut w)) {
                    match v {
                        P::Blank => {}
                        P::Err | P::Bool(_) => return None,
                        v => out.push((*c, *v)),
                    }
                }
            }
            Some(out)
        };
        let mut sums = vec![Cell::NEW; count];
        let tasks = n.div_ceil(CHUNK);
        for from in (0..tasks).step_by(WINDOW) {
            let len = WINDOW.min(tasks.saturating_sub(from));
            self.tick(len.saturating_mul(CHUNK))?;
            let Some(parts) = scan::pool::map(len, |i| values(from.saturating_add(i))) else {
                return internal();
            };
            for part in parts {
                let Some(part) = part else {
                    return Ok(None);
                };
                for (c, v) in part {
                    if let Some(cell) = sums.get_mut(c as usize) {
                        match agg {
                            Agg::Min | Agg::Max => cell.keep(v, agg == Agg::Min),
                            _ => cell.add(v),
                        }
                    }
                }
            }
        }
        let vals: Option<Vec<V>> = sums.iter().map(|c| c.value(agg)).collect();
        if vals.is_some() {
            hit(1);
        }
        Ok(vals)
    }
}

/// Which of `n` rows hold one of the combinations `kept` of the codes of `datas` (one more slot,
/// never kept: the virtual blank row).
pub(in crate::preview::general) fn rows_of_combos(
    n: usize,
    datas: &[Arc<ColData>],
    kept: &[Vec<u32>],
) -> Option<Vec<bool>> {
    let cards: Vec<usize> = datas.iter().map(|d| d.values.len().max(1)).collect();
    let id = |codes: &mut dyn Iterator<Item = u32>| {
        codes.zip(&cards).fold(0usize, |id, (c, card)| {
            id.saturating_mul(*card).saturating_add(c as usize)
        })
    };
    let all = cards.iter().try_fold(1usize, |a, c| a.checked_mul(*c))?;
    let mut table = vec![false; all];
    for k in kept {
        *table.get_mut(id(&mut k.iter().copied()))? = true;
    }
    let mut out = vec![false; n];
    let done = scan::pool::each(out.chunks_mut(CHUNK).collect(), |i, out: &mut [bool]| {
        let mut unpacked = Vec::new();
        let mut ids = Vec::with_capacity(BLOCK);
        for (j, out) in out.chunks_mut(BLOCK).enumerate() {
            let from = i.saturating_mul(CHUNK).saturating_add(j.saturating_mul(BLOCK));
            ids.clear();
            ids.resize(out.len(), 0usize);
            for (d, card) in datas.iter().zip(&cards) {
                let col = d.codes.col();
                for (id, c) in ids.iter_mut().zip(col.block(from, out.len(), &mut unpacked)) {
                    *id = id.saturating_mul(*card).saturating_add(*c as usize);
                }
            }
            for (o, id) in out.iter_mut().zip(&ids) {
                *o = table.get(*id).copied().unwrap_or(false);
            }
        }
    });
    out.push(false);
    done.then_some(out)
}

/// Adds an operation; `None`: too many.
fn push(p: &mut Program, op: Op) -> Option<usize> {
    let at = p.ops.len();
    if at >= MAX_OPS {
        return None;
    }
    p.ops.push(op);
    Some(at)
}

/// Adds the operation that reads `vals`, one per code of the column `d`.
fn leaf(p: &mut Program, d: Arc<ColData>, vals: Vec<P>) -> Option<usize> {
    let col = match p.cols.iter().position(|c| Arc::ptr_eq(c, &d)) {
        Some(i) => i,
        None => {
            p.cols.push(d);
            p.cols.len().saturating_sub(1)
        }
    };
    let at = p.leaves.len();
    p.leaves.push(Leaf {
        col,
        vals: Table::of(vals),
    });
    push(p, Op::Leaf(at))
}

#[cfg(test)]
thread_local! {
    /// (row lists and conditions, iterators) evaluated by blocks, for the tests.
    static HITS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// One more condition (`0`) or iterator (`1`) evaluated by blocks.
#[cfg(test)]
fn hit(path: usize) {
    HITS.with(|h| {
        let (a, b) = h.get();
        h.set(if path == 0 { (a + 1, b) } else { (a, b + 1) });
    });
}

#[cfg(not(test))]
fn hit(_path: usize) {}

#[cfg(test)]
thread_local! {
    /// The path turned off (the general one everywhere), for the tests.
    static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Turns the path off (`true`) or on, on this thread (tests).
#[cfg(test)]
pub(in crate::preview::general) fn set_blocks_off(off: bool) {
    OFF.with(|o| o.set(off));
}

fn off() -> bool {
    #[cfg(test)]
    {
        OFF.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        false
    }
}

/// Conditions and iterators evaluated by blocks so far on this thread.
#[cfg(test)]
pub(in crate::preview::general) fn blocks_hits() -> (usize, usize) {
    HITS.with(std::cell::Cell::get)
}
