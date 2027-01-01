//! Row expressions computed on vectors of one type, inside the grouped scan (`docs/dev/engine.md`,
//! "Expressions computed by blocks"): the usual bodies and conditions of an iterator, `IF`, `SWITCH`,
//! `DIVIDE`, comparisons, logic and arithmetic on whole numbers, Currency and doubles; the functions of these and of dates
//! are in `preview_eval_vectors_functions.rs`.
//!
//! Role: evaluate dax-expression vector (fast-path)
//!
//! A [`Program`] holds a tagged value for each row. Here its operations are given a type once
//! ([`Typed::of`]) and run over plain arrays of doubles, of Currency units or of flags, with one byte a
//! row for what is blank or failed. The results are the program's, value by value:
//!
//! - every value has a known largest magnitude, from those of the columns: an operation that could pass
//!   what its array holds exactly is not typed, or looks at its results and gives up;
//! - an operation, or a mix of types, that is not listed here is not typed either.
//!
//! Whatever is not typed, or gives up, is the program's to compute ([`super`]).
//!
//! **Adding.** Every sum is exact until its one rounding, so the order of the rows, the threads and the cells asked
//! together change nothing: Currency and whole numbers are added in 64 bits, amounts beside whole numbers
//! (`IF(c, amount, 0)`) in units, doubles as [`scan::CellSums`] does. Each thread adds the rows it reads.

use bicraft_env::seams::Seam;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering as Atomic};
use std::sync::{Arc, Mutex};

use bicraft_scan as scan;
use bicraft_vertipaq::FIRST_DATA_ID;

use super::super::super::currency::{self, Kind};
use super::super::super::pred::Cmp;
use super::super::super::{mean, whole};
use super::super::iterx::KPart;
use super::super::{Agg, Engine, Fail, PredSet, V, internal};
use super::held::{Held, Within};
use super::{Ar, BLANK_BITS, BLANK_UNITS, BLOCK, Iterated, Op, P, Program, Source, Table, Way};
use crate::preview::seam;
use crate::preview::store::{ColData, Flat};

#[path = "preview_eval_vectors_functions.rs"]
mod functions;
use functions::Fun;
pub(in crate::preview::general) use functions::{places, units_to};

/// Most rows of a task, and tasks run before the clock is looked at.
const TASK: usize = 1 << 16;
const WAVE: usize = 64;
/// Fewest rows of a task.
const LEAST: Seam = Seam::new("vectors::LEAST", 1 << 14).among(&[1, 8, 17, 64, 1_000, 1_024, 1 << 14]);

/// Rows of a task of a table of `rows` rows.
fn task_rows(rows: usize) -> usize {
    (rows / WAVE).next_power_of_two().clamp(LEAST.get(), TASK)
}

/// Rows of the cheapest scan that cost as much as one here ([`scan::threads_for`] counts those).
const COST: Seam = Seam::new("vectors::COST", 16);

/// Cells up to which each thread adds in [`LANES`] places in turn: rows that follow each other are often
/// of one cell, and a sum waits for the one before.
const FEW_CELLS: usize = 256;
const LANES: usize = 4;

/// A block whose rows kept are fewer than one in this many reads only them.
const SPARSE: Seam = Seam::new("vectors::SPARSE", 4);

/// Values of a column that are near when they are read by code: past them they are computed from the ids,
/// when they can be.
const NEAR_VALUES: Seam = seam("vectors::NEAR_VALUES", 1 << 12, 1 << 3);

/// Magnitudes, in units, up to which an amount times or over a number is rounded from a double as
/// [`currency::times`] does, and up to which units stay in 64 bits.
const ROUNDED: f64 = (1u64 << 51) as f64;
const HELD: f64 = (1u64 << 62) as f64;

/// What a row's value is, beside the value itself (0 when it is blank or failed).
const BLANK: u8 = 1;
const FAILED: u8 = 2;
/// A whole number among amounts, in units as they are.
const NUMBER: u8 = 4;

/// A blank among the values of a [`Flat`], and what none of them is.
const NO_NUM: u64 = BLANK_BITS;
const NO_CUR: u64 = BLANK_UNITS.cast_unsigned();
const OTHER_NUM: u64 = NO_NUM + 1;
const OTHER_CUR: u64 = NO_CUR + 1;

/// The type of a register.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kd {
    /// Blank in every row.
    Null,
    Num,
    Date,
    Cur,
    /// Amounts, and whole numbers in units ([`NUMBER`]).
    Mix,
    /// Whole numbers that a double may not hold, as such.
    Long,
    Bool,
}

/// What is known of a register before any row is read.
#[derive(Debug, Clone, Copy)]
struct Ty {
    kd: Kd,
    /// Every value is a whole number.
    whole: bool,
    /// The largest magnitude (units for amounts).
    most: f64,
    /// Some row may be blank or failed.
    st: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Rel {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

/// An operation over the registers of earlier ones.
#[derive(Debug)]
enum Do {
    /// The values of a column by its codes: its place in [`Typed::cols`].
    Nums(usize, Arc<Flat>),
    Curs(usize, Arc<Flat>),
    /// The numbers of the rows ([`Table::Rows`]).
    Rows(usize, Arc<scan::RealValues>),
    /// The values of a column whose stored ids say them: `a + b` times the id, doubles or (`true`) units.
    Line(usize, (i64, i64), bool),
    /// Amounts as doubles, by the same ids.
    Amounts(usize, (i64, i64)),
    /// The numbers of the rows ([`Table::Held`]) by their ids, where those of [`Do::Line`] may not be exact.
    Held(usize, (i64, i64)),
    /// A comparison of numbers in the order of their ids; `true`: some may be those of a blank.
    Within(usize, Within, bool),
    /// Conditions by code: 1 where it holds.
    Flags(usize, Vec<u8>),
    Num(f64),
    Cur(i64),
    Flag(bool),
    Null,
    /// Doubles. `true`: a result may be past the whole numbers a double holds.
    Add(usize, usize, bool),
    Sub(usize, usize, bool),
    Mul(usize, usize, bool),
    /// `true`: 0 under it fails (an amount is above).
    Over(usize, usize, bool),
    /// Units.
    AddCur(usize, usize),
    SubCur(usize, usize),
    /// An amount times a whole number, or times or over any (a result below [`ROUNDED`]).
    Times(usize, usize),
    /// `true`: one past that is computed alone ([`Typed::wide`]).
    TimesReal(usize, usize, bool),
    OverCur(usize, usize),
    /// An amount as a double, a whole number in units, a whole number among amounts.
    Double(usize),
    Units(usize),
    Among(usize),
    /// Whole numbers as such, and the product of two.
    Long(usize),
    MulLong(usize, usize),
    Neg(usize),
    NegCur(usize),
    Abs(usize),
    AbsCur(usize),
    Compare(Rel, usize, usize),
    And(usize, usize),
    Or(usize, usize),
    Both(usize, usize),
    Not(usize),
    IsBlank(usize),
    /// Of doubles (`false`), units (`true`).
    If(usize, usize, usize, bool),
    IfFlag(usize, usize, usize),
    Coalesce(usize, usize, bool),
    /// `DIVIDE` of the first by the second: the fourth where 0 is under it, else the third, the quotient.
    Else([usize; 4], bool),
    /// The second, failed where the first is.
    After(usize, usize),
    /// A function of one register (given twice) or two, and their kinds.
    Fun(Fun, (usize, Kd), (usize, Kd)),
}

impl Do {
    /// The registers it reads.
    fn reads(&self) -> [Option<usize>; 4] {
        let (a, b, c, d) = match *self {
            Do::Nums(..)
            | Do::Curs(..)
            | Do::Rows(..)
            | Do::Line(..)
            | Do::Amounts(..)
            | Do::Held(..)
            | Do::Within(..)
            | Do::Flags(..)
            | Do::Num(_)
            | Do::Cur(_)
            | Do::Flag(_)
            | Do::Null => (None, None, None, None),
            Do::Double(a)
            | Do::Units(a)
            | Do::Among(a)
            | Do::Long(a)
            | Do::Neg(a)
            | Do::NegCur(a)
            | Do::Abs(a)
            | Do::AbsCur(a)
            | Do::Not(a)
            | Do::IsBlank(a) => (Some(a), None, None, None),
            Do::Add(a, b, _)
            | Do::Sub(a, b, _)
            | Do::Mul(a, b, _)
            | Do::Over(a, b, _)
            | Do::AddCur(a, b)
            | Do::SubCur(a, b)
            | Do::Times(a, b)
            | Do::MulLong(a, b)
            | Do::TimesReal(a, b, _)
            | Do::OverCur(a, b)
            | Do::Compare(_, a, b)
            | Do::And(a, b)
            | Do::Or(a, b)
            | Do::Both(a, b)
            | Do::Coalesce(a, b, _)
            | Do::After(a, b)
            | Do::Fun(_, (a, _), (b, _)) => (Some(a), Some(b), None, None),
            Do::If(a, b, c, _) | Do::IfFlag(a, b, c) => (Some(a), Some(b), Some(c), None),
            Do::Else([a, b, c, d], _) => (Some(a), Some(b), Some(c), Some(d)),
        };
        [a, b, c, d]
    }
}

/// The values of a register in a block. Which arrays are filled is its type's to say.
#[derive(Default)]
struct Reg {
    nums: Vec<f64>,
    units: Vec<i64>,
    flags: Vec<u8>,
    st: Vec<u8>,
}

/// What a block of rows reads of a column.
enum Read {
    Codes(Arc<ColData>),
    /// The ids it is stored as.
    Ids(Arc<ColData>),
    /// The rows' own places, by which their numbers are held.
    Rows,
    /// The ids of the numbers held for each row.
    Held(Held),
}

/// The programs of an iterator, typed: the expression, and the condition of its `FILTER`.
pub(super) struct Typed {
    cols: Vec<Read>,
    ops: Vec<(Do, Ty)>,
    /// Whether the value of each is read.
    used: Vec<bool>,
    body: usize,
    kept: Option<usize>,
    /// Operations of the condition, which run first.
    first: usize,
    /// Amounts times a decimal number may be larger than [`ROUNDED`], up to what 64 bits hold.
    wide: bool,
}

/// The values of a column by code; `None`: other values than numbers and blanks, or amounts and
/// numbers.
pub(super) fn flat_of(d: &ColData) -> Option<Flat> {
    let (_, all_cur, all_int) = d.kinds();
    let cur = all_cur && !all_int;
    let bits = d.values.each(|v| bits_of(P::of(&V::of_cell(v)), cur));
    flat(bits, cur)
}

/// The dates of a column by code, as the numbers they are; `None`: other values than dates and blanks.
pub(super) fn flat_dates(d: &ColData) -> Option<Flat> {
    if d.values.texts() || d.only_numbers() {
        return None;
    }
    let dates = d
        .values
        .each(|v| bits_of(date_number(P::of(&V::of_cell(v))), false));
    Some(Flat {
        date: true,
        ..flat(dates, false)?
    })
}

/// The number of a date, or a blank; `None`: another value.
fn date_number(p: Option<P>) -> Option<P> {
    match p {
        Some(P::Date(x)) => Some(P::Num(x)),
        Some(P::Blank) => p,
        _ => None,
    }
}

fn bits_of(p: Option<P>, cur: bool) -> u64 {
    match (p, cur) {
        (Some(P::Blank), true) => NO_CUR,
        (Some(P::Blank), false) => NO_NUM,
        (Some(P::Num(x)), false) if x.to_bits() != NO_NUM => x.to_bits(),
        (Some(P::Cur(n)), true) if n.cast_unsigned() != NO_CUR => n.cast_unsigned(),
        (_, true) => OTHER_CUR,
        (_, false) => OTHER_NUM,
    }
}

/// The values `bits`, and what is known of them; `None`: some is not of the type.
fn flat(bits: Vec<u64>, cur: bool) -> Option<Flat> {
    let (blank, other) = if cur {
        (NO_CUR, OTHER_CUR)
    } else {
        (NO_NUM, OTHER_NUM)
    };
    let parts: Vec<&[u64]> = bits.chunks(TASK).collect();
    // (values of another type, a blank past code 0, a fraction, the largest magnitude)
    let known = scan::pool::map(parts.len(), |i| {
        let mut k = (false, false, false, 0.0f64);
        let (mut least, mut greatest) = (f64::INFINITY, f64::NEG_INFINITY);
        for (j, b) in parts.get(i).copied().unwrap_or_default().iter().enumerate() {
            if *b == other {
                k.0 = true;
            } else if *b == blank {
                k.1 |= i > 0 || j > 0;
            } else if cur {
                let n = b.cast_signed();
                k.3 = k.3.max(n.unsigned_abs() as f64);
                (least, greatest) = (least.min(n as f64), greatest.max(n as f64));
            } else {
                let x = f64::from_bits(*b);
                k.2 |= x.fract() != 0.0;
                // (NaN is no magnitude: nothing is known)
                k.3 = if x.is_nan() {
                    f64::INFINITY
                } else {
                    k.3.max(x.abs())
                };
                (least, greatest) = (least.min(x), greatest.max(x));
            }
        }
        (k, least, greatest)
    })?;
    let ends = known
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, g), (_, a, b)| {
            (l.min(*a), g.max(*b))
        });
    let known = known.into_iter().map(|(k, ..)| k);
    let all = known.into_iter().fold((false, false, false, 0.0f64), |a, b| {
        (a.0 | b.0, a.1 | b.1, a.2 | b.2, a.3.max(b.3))
    });
    (!all.0).then_some(Flat {
        date: false,
        bits,
        cur,
        blank: all.1,
        // (past what a double holds, a number without a fraction is not one of its whole numbers)
        whole: !cur && !all.2 && !whole::is_past(all.3),
        most: all.3,
        ends,
    })
}

/// [`flat_of`] of values by code.
pub(super) fn flat_values(vals: &[P]) -> Option<Flat> {
    if vals.iter().any(|p| matches!(p, P::Date(_))) {
        let dates = vals.iter().map(|p| bits_of(date_number(Some(*p)), false));
        return Some(Flat {
            date: true,
            ..flat(dates.collect(), false)?
        });
    }
    let cur = vals.iter().any(|p| matches!(p, P::Cur(_)));
    flat(vals.iter().map(|p| bits_of(Some(*p), cur)).collect(), cur)
}

/// The values of `of` a lookup `map` leads to.
pub(super) fn flat_through(of: &Flat, map: &[u32]) -> Option<Flat> {
    let none = if of.cur { NO_CUR } else { NO_NUM };
    let at = |i: usize| {
        let code = map.get(i).copied().unwrap_or(u32::MAX);
        of.bits.get(code as usize).copied().unwrap_or(none)
    };
    Some(Flat {
        date: of.date,
        ..flat(scan::pool::table(map.len(), at), of.cur)?
    })
}

/// The value of `bits`.
pub(super) fn value_of(bits: u64, cur: bool) -> P {
    match (bits, cur) {
        (NO_CUR, true) | (NO_NUM, false) => P::Blank,
        (b, true) => P::Cur(b.cast_signed()),
        (b, false) => P::Num(f64::from_bits(b)),
    }
}

/// Whether the aggregation `agg` adds values up, or counts them.
pub(in crate::preview::general::storage) fn adds(agg: Agg) -> bool {
    matches!(agg, Agg::Sum | Agg::Avg | Agg::Count)
}

/// Whether an iterator of the body `of` and the condition `kept` over `rows` rows is computed here.
pub(super) fn is_typed(of: &Program, kept: Option<&Program>, rows: usize) -> bool {
    let typed = || {
        let t = Typed::of(of, kept, rows)?;
        added_as(t.ty(t.body)?, of.whole, rows)
    };
    !off() && typed().is_some()
}

/// How values of the type `ty` over `rows` rows are added up, `whole` when their expression is one of whole
/// numbers; `None`: not here.
fn added_as(ty: Ty, whole: bool, rows: usize) -> Option<How> {
    let most = ty.most * rows as f64;
    match ty.kd {
        Kd::Cur | Kd::Mix if ty.most < HELD => Some(How::Units),
        Kd::Num if ty.whole && (whole || most < whole::FROM as f64) => Some(How::Whole),
        Kd::Long if whole => Some(How::Whole),
        // (decimal numbers, by their type: added as doubles however large)
        Kd::Num | Kd::Date if !whole => Some(How::Doubles),
        _ => None,
    }
}

/// Whether the condition `p` holds in each of the `n` rows of its table (one more slot, false); `None`: it is not typed, or it fails in one, which
/// the program tells.
pub(super) fn truths(p: &Program, n: usize) -> Option<Vec<bool>> {
    let typed = Typed::of(p, None, n).filter(|_| !off())?;
    if typed.ty(typed.body)?.kd != Kd::Bool {
        return None;
    }
    let rows = Rows {
        typed: &typed,
        mask: None,
        keys: &[],
        count: u32::MAX,
    };
    let mut out = vec![false; n.saturating_add(1)];
    let own = out.get_mut(..n)?;
    let each = task_rows(n);
    let failed = AtomicBool::new(false);
    let done = scan::pool::each(own.chunks_mut(each).collect(), |i, out: &mut [bool]| {
        let mut h = Hand::new(&typed);
        for (j, out) in out.chunks_mut(BLOCK).enumerate() {
            let from = i.saturating_mul(each).saturating_add(j.saturating_mul(BLOCK));
            let held = rows.block(from, out.len(), &mut h);
            match h.regs.get(typed.body) {
                Some(r) if held.is_some() && r.flags.len() == out.len() => {
                    out.iter_mut().zip(&r.flags).for_each(|(o, f)| *o = *f != 0);
                }
                _ => return failed.store(true, Atomic::Relaxed),
            }
        }
    });
    (done && !failed.load(Atomic::Relaxed)).then_some(out)
}

impl Typed {
    /// The body `of`, and the condition `kept`, over a table of `rows` rows; `None`: an operation that is
    /// not typed.
    pub(super) fn of(of: &Program, kept: Option<&Program>, rows: usize) -> Option<Typed> {
        Typed::made(of, kept, rows, false)
    }

    fn made(of: &Program, kept: Option<&Program>, rows: usize, wide: bool) -> Option<Typed> {
        let mut t = Typed {
            wide,
            cols: Vec::new(),
            ops: Vec::new(),
            used: Vec::new(),
            body: 0,
            kept: None,
            first: 0,
        };
        if let Some(k) = kept {
            let at = t.program(k, rows)?;
            let at = t.flag(at)?;
            // (one every row meets is none)
            let every = matches!(t.ops.get(at), Some((Do::Flag(true), _)));
            t.kept = (!every).then_some(at);
            t.first = t.ops.len();
        }
        t.body = t.program(of, rows)?;
        t.used = vec![false; t.ops.len()];
        for at in [Some(t.body), t.kept].into_iter().flatten() {
            *t.used.get_mut(at)? = true;
        }
        for (i, (op, _)) in t.ops.iter().enumerate().rev() {
            if t.used.get(i) == Some(&true) {
                for at in op.reads().into_iter().flatten() {
                    *t.used.get_mut(at)? = true;
                }
            }
        }
        Some(t)
    }

    fn ty(&self, at: usize) -> Option<Ty> {
        self.ops.get(at).map(|(_, ty)| *ty)
    }

    fn push(&mut self, op: Do, ty: Ty) -> usize {
        self.ops.push((op, ty));
        self.ops.len().saturating_sub(1)
    }

    fn col(&mut self, read: Read) -> usize {
        let same = |c: &Read| match (c, &read) {
            (Read::Codes(a), Read::Codes(b)) | (Read::Ids(a), Read::Ids(b)) => Arc::ptr_eq(a, b),
            (Read::Rows, Read::Rows) => true,
            (Read::Held(a), Read::Held(b)) => Arc::ptr_eq(&a.of, &b.of),
            _ => false,
        };
        self.cols.iter().position(same).unwrap_or_else(|| {
            self.cols.push(read);
            self.cols.len().saturating_sub(1)
        })
    }

    /// Adds the operations of `p`: the place of its value.
    fn program(&mut self, p: &Program, rows: usize) -> Option<usize> {
        let mut at: Vec<usize> = Vec::with_capacity(p.ops.len());
        for (i, op) in p.ops.iter().enumerate() {
            // (a comparison of a column with a constant is known by code, when that costs less)
            let made = match *op {
                Op::Cmp(cmp, a, b) => self.by_code(p, cmp, (a, b), rows),
                _ => None,
            };
            let made = match made {
                Some(made) => made,
                None => self.lower(p, *op, &at)?,
            };
            debug_assert_eq!(at.len(), i);
            at.push(made);
        }
        at.last().copied()
    }

    /// `a cmp b` where one side is a column of few values and the other a constant.
    fn by_code(&mut self, p: &Program, cmp: Cmp, (a, b): (usize, usize), rows: usize) -> Option<usize> {
        let rel = Rel::of(cmp)?;
        let (leaf, k, rel) = match (p.ops.get(a)?, p.ops.get(b)?) {
            (Op::Leaf(l), Op::Const(k)) => (*l, k.number()?, rel),
            (Op::Const(k), Op::Leaf(l)) => (*l, k.number()?, rel.turned()),
            _ => return None,
        };
        let leaf = p.leaves.get(leaf)?;
        if let Table::Held(h) = &*leaf.vals {
            let (last, blanks) = (h.of.last(), h.of.blank());
            let within = Within::of(rel, h.of.line(), last, h.cur, k)?;
            return Some(match within.always(last, blanks) {
                Some(held) => self.push(Do::Flag(held), Ty::flag(false)),
                None => {
                    let col = self.col(Read::Held(h.clone()));
                    self.push(Do::Within(col, within, blanks), Ty::flag(false))
                }
            });
        }
        let Table::Flat(f) = &*leaf.vals else {
            return None;
        };
        // (the same for the least value, the greatest and a blank: for every one)
        let ends = if f.cur {
            (f.ends.0 / currency::SCALE, f.ends.1 / currency::SCALE)
        } else {
            f.ends
        };
        if f.most.is_finite() && ends.0 <= ends.1 && !matches!(rel, Rel::Eq | Rel::Ne) {
            let held = rel.holds(ends.0, k);
            if held == rel.holds(ends.1, k) && held == rel.holds(0.0, k) {
                return Some(self.push(Do::Flag(held), Ty::flag(false)));
            }
        }
        let Source::Codes(d) = p.cols.get(leaf.col)? else {
            return None;
        };
        if let Some(of) = line(d, f) {
            let last = d.codes.col_packed()?.max_id();
            // (ids below the first are blanks: code 0, which compares as 0)
            let within = Within::of(rel, of, last, f.cur, k)?;
            let col = self.col(Read::Ids(Arc::clone(d)));
            return Some(self.push(Do::Within(col, within, true), Ty::flag(false)));
        }
        if f.bits.len() > rows / 4 {
            return None;
        }
        let of = |b: &u64| value_of(*b, f.cur).number().unwrap_or(0.0);
        let flags = f.bits.iter().map(|b| u8::from(rel.holds(of(b), k))).collect();
        let col = self.col(Read::Codes(Arc::clone(d)));
        Some(self.push(Do::Flags(col, flags), Ty::flag(false)))
    }

    fn lower(&mut self, p: &Program, op: Op, at: &[usize]) -> Option<usize> {
        let reg = |i: usize| at.get(i).copied();
        Some(match op {
            Op::Leaf(l) => {
                let leaf = p.leaves.get(l)?;
                let d = match (p.cols.get(leaf.col)?, &*leaf.vals) {
                    (Source::Codes(d), _) => d,
                    (Source::Rows, Table::Rows(v, blank)) => {
                        let col = self.col(Read::Rows);
                        let ty = Ty::num(v.wholes(), v.most(), *blank);
                        return Some(self.push(Do::Rows(col, Arc::clone(v)), ty));
                    }
                    (Source::Rows, Table::Held(h)) => {
                        let ty = Ty {
                            kd: if h.cur { Kd::Cur } else { Kd::Num },
                            whole: !h.cur,
                            most: h.most(),
                            st: h.of.blank(),
                        };
                        let col = self.col(Read::Held(h.clone()));
                        let of = h.of.line();
                        // (an amount is computed on whole numbers)
                        let line = h.cur || self.exact(col, of);
                        let op = if line {
                            Do::Line(col, of, h.cur)
                        } else {
                            Do::Held(col, of)
                        };
                        return Some(self.push(op, ty));
                    }
                    (Source::Rows, _) => return None,
                };
                let by_id = match &*leaf.vals {
                    Table::Flat(f) => line(d, f),
                    _ => None,
                };
                let col = self.col(match by_id {
                    Some(_) => Read::Ids(Arc::clone(d)),
                    None => Read::Codes(Arc::clone(d)),
                });
                match &*leaf.vals {
                    Table::Rows(..) | Table::Held(_) => return None,
                    Table::Flat(f) => {
                        // (code 0 is blank, or leads to what no row does)
                        let first = f.bits.first().is_none_or(|b| value_of(*b, f.cur) == P::Blank);
                        let ty = Ty {
                            kd: match f.cur {
                                true => Kd::Cur,
                                false if f.date => Kd::Date,
                                false => Kd::Num,
                            },
                            whole: f.whole && !f.date,
                            most: f.most,
                            st: f.blank || first && d.codes.known_blank() != Some(false),
                        };
                        self.push(
                            match by_id {
                                Some(of) => Do::Line(col, of, f.cur),
                                None if f.cur => Do::Curs(col, Arc::clone(f)),
                                None => Do::Nums(col, Arc::clone(f)),
                            },
                            ty,
                        )
                    }
                    Table::Any(v) => {
                        // (a condition on one column, known for each of its values)
                        let flag = |p: &P| match p {
                            P::Bool(b) => Some(u8::from(*b)),
                            _ => None,
                        };
                        let mut flags = Vec::with_capacity(v.len());
                        for (i, x) in v.iter().enumerate() {
                            // (a code no row has holds nothing)
                            let unused = *x == P::Blank && i == 0 && d.codes.known_blank() == Some(false);
                            flags.push(if unused { 0 } else { flag(x)? });
                        }
                        self.push(Do::Flags(col, flags), Ty::flag(false))
                    }
                }
            }
            Op::Const(k) => self.constant(k)?,
            Op::Arith(op, a, b, of) => {
                let (a, b) = (reg(a)?, reg(b)?);
                if matches!(op, Ar::Pow) {
                    return self.function(p, Op::Arith(op, a, b, of), (a, b));
                }
                if self.ty(a)?.kd == Kd::Date || self.ty(b)?.kd == Kd::Date {
                    return self.dated(op, (a, b), of);
                }
                // (whole numbers by their type are computed as such where a double may not hold the result)
                let long = match of {
                    (Some(Kind::Int), Some(Kind::Int)) => self.long_of(op, a, b),
                    _ => None,
                };
                match long {
                    Some(at) => at,
                    None => self.arith(op, a, b, (told(op, of), decimal(of)))?,
                }
            }
            Op::Cmp(Cmp::StrictEq, a, b) => self.same(reg(a)?, reg(b)?)?,
            Op::Cmp(cmp, a, b) => self.compare(Rel::of(cmp)?, reg(a)?, reg(b)?)?,
            Op::Case(v, c) => {
                let (v, c) = (reg(v)?, reg(c)?);
                let (tv, tc) = (self.ty(v)?, self.ty(c)?);
                // (a condition is the truth it is compared with; one is never blank, and fails where it does)
                if matches!(self.ops.get(v), Some((Do::Flag(true), _))) && tc.kd == Kd::Bool {
                    return Some(c);
                }
                // (a blank is a case of its own)
                if tc.st || tv.kd == Kd::Null {
                    return None;
                }
                let equal = self.compare(Rel::Eq, v, c)?;
                if !tv.st {
                    return Some(equal);
                }
                let blank = self.push(Do::IsBlank(v), Ty::flag(true));
                let held = self.push(Do::Not(blank), Ty::flag(true));
                self.push(Do::Both(equal, held), Ty::flag(true))
            }
            Op::And(a, b) | Op::Or(a, b) | Op::BothAnd(a, b) => {
                let (a, b) = (self.flag(reg(a)?)?, self.flag(reg(b)?)?);
                let st = self.ty(a)?.st || self.ty(b)?.st;
                let of = match op {
                    Op::And(..) => Do::And(a, b),
                    Op::Or(..) => Do::Or(a, b),
                    _ => Do::Both(a, b),
                };
                self.push(of, Ty::flag(st))
            }
            Op::Not(a) => {
                let a = self.flag(reg(a)?)?;
                let st = self.ty(a)?.st;
                self.push(Do::Not(a), Ty::flag(st))
            }
            Op::Neg(a) | Op::Whole("ABS", a) => {
                let a = reg(a)?;
                let ty = self.ty(a)?;
                let neg = matches!(op, Op::Neg(_));
                let of = match (ty.kd, neg) {
                    (Kd::Num, true) => Do::Neg(a),
                    (Kd::Num, false) => Do::Abs(a),
                    (Kd::Cur, true) if ty.most < HELD => Do::NegCur(a),
                    (Kd::Cur, false) if ty.most < HELD => Do::AbsCur(a),
                    _ => return None,
                };
                self.push(of, ty)
            }
            Op::If(c, a, b) => {
                let c = self.flag(reg(c)?)?;
                let (a, b, ty) = self.alike(reg(a)?, reg(b)?)?;
                let st = ty.st || self.ty(c)?.st;
                let of = match ty.kd {
                    Kd::Bool => Do::IfFlag(c, a, b),
                    kd => Do::If(c, a, b, kd.units()),
                };
                self.push(of, Ty { st, ..ty })
            }
            Op::As(amount, a) => {
                let a = reg(a)?;
                let ty = self.ty(a)?;
                match (ty.kd, amount) {
                    (Kd::Null, _) | (Kd::Cur, true) | (Kd::Num, false) => a,
                    (Kd::Num, true) if ty.whole && ty.most * currency::SCALE < HELD => {
                        self.push(Do::Units(a), Ty::cur(ty.most * currency::SCALE, ty.st))
                    }
                    (Kd::Cur, false) => self.double(a)?,
                    _ => return None,
                }
            }
            Op::Coalesce(a, b) => {
                let (a, b, ty) = self.alike(reg(a)?, reg(b)?)?;
                if ty.kd == Kd::Bool {
                    return None;
                }
                self.push(Do::Coalesce(a, b, ty.kd.units()), ty)
            }
            Op::Divide(a, b, alt) => {
                let (a, b, alt) = (reg(a)?, reg(b)?, reg(alt)?);
                let quotient = self.arith(Ar::Div, a, b, (None, false))?;
                let (quotient, alt, ty) = self.alike(quotient, alt)?;
                if ty.kd == Kd::Bool {
                    return None;
                }
                let under = self.double(b)?;
                self.push(
                    Do::Else([a, under, quotient, alt], ty.kd.units()),
                    Ty { st: true, ..ty },
                )
            }
            Op::IsBlank(a) => {
                let a = reg(a)?;
                let st = self.ty(a)?.st;
                self.push(Do::IsBlank(a), Ty::flag(st))
            }
            Op::After(a, b) => {
                let (a, b) = (reg(a)?, reg(b)?);
                let (ta, tb) = (self.ty(a)?, self.ty(b)?);
                if a == b || !ta.st {
                    return Some(b);
                }
                self.push(Do::After(a, b), Ty { st: true, ..tb })
            }
            Op::Whole(_, a) | Op::One(_, _, a) => self.function(p, op, (reg(a)?, reg(a)?))?,
            Op::Round(a, b) | Op::Extreme(_, a, b, _) | Op::Two(_, _, a, b) => {
                self.function(p, op, (reg(a)?, reg(b)?))?
            }
            Op::Iterate(..) | Op::Join(..) | Op::Text(..) => return None,
        })
    }

    fn constant(&mut self, k: P) -> Option<usize> {
        Some(match k {
            P::Blank => self.push(
                Do::Null,
                Ty {
                    kd: Kd::Null,
                    whole: true,
                    most: 0.0,
                    st: true,
                },
            ),
            P::Num(x) => self.push(
                Do::Num(x),
                Ty::num(x.fract() == 0.0 && !whole::is_past(x), x.abs(), false),
            ),
            P::Date(x) => self.push(
                Do::Num(x),
                Ty {
                    kd: Kd::Date,
                    ..Ty::num(false, x.abs(), false)
                },
            ),
            P::Cur(n) => self.push(Do::Cur(n), Ty::cur(n.unsigned_abs() as f64, false)),
            P::Bool(b) => self.push(Do::Flag(b), Ty::flag(false)),
            P::Whole(_) | P::Text(_) | P::Err => return None,
        })
    }

    /// The register `at` as a condition.
    fn flag(&mut self, at: usize) -> Option<usize> {
        (self.ty(at)?.kd == Kd::Bool).then_some(at)
    }

    /// Whether doubles hold `a + b` times each id of the column `col` and each step to it.
    fn exact(&self, col: usize, of: (i64, i64)) -> bool {
        let last = match self.cols.get(col) {
            Some(Read::Held(h)) => Some(h.of.last()),
            Some(Read::Ids(d)) => d.codes.col_packed().map(scan::Packed::max_id),
            _ => None,
        };
        last.is_some_and(|last| small_line(of, last))
    }

    /// The register `at` as doubles.
    fn double(&mut self, at: usize) -> Option<usize> {
        let ty = self.ty(at)?;
        match ty.kd {
            Kd::Num | Kd::Date => Some(at),
            Kd::Cur => {
                let of = match self.ops.get(at) {
                    Some((Do::Line(c, of, true), _)) if self.exact(*c, *of) => Do::Amounts(*c, *of),
                    _ => Do::Double(at),
                };
                Some(self.push(of, Ty::num(false, ty.most / currency::SCALE, ty.st)))
            }
            _ => None,
        }
    }

    fn compare(&mut self, rel: Rel, a: usize, b: usize) -> Option<usize> {
        // (two amounts that a double may not tell apart)
        let past = |t: Ty| t.kd == Kd::Cur && t.most >= currency::EXACT as f64;
        if past(self.ty(a)?) && past(self.ty(b)?) {
            return None;
        }
        let (a, b) = (self.double(a)?, self.double(b)?);
        let st = self.ty(a)?.st || self.ty(b)?.st;
        Some(self.push(Do::Compare(rel, a, b), Ty::flag(st)))
    }

    /// Two values one of which is chosen, as registers of one type.
    fn alike(&mut self, a: usize, b: usize) -> Option<(usize, usize, Ty)> {
        let (ta, tb) = (self.ty(a)?, self.ty(b)?);
        let all = Ty {
            kd: ta.kd,
            whole: ta.whole && tb.whole,
            most: ta.most.max(tb.most),
            st: ta.st || tb.st,
        };
        if ta.kd == tb.kd {
            return (ta.kd != Kd::Null).then_some((a, b, all));
        }
        match (ta.kd, tb.kd) {
            (Kd::Null, kd) | (kd, Kd::Null) => (kd != Kd::Bool).then_some((a, b, Ty { kd, ..all })),
            (Kd::Cur | Kd::Mix, Kd::Cur | Kd::Mix | Kd::Num) | (Kd::Num, Kd::Cur | Kd::Mix) => {
                let (a, b) = (self.among(a)?, self.among(b)?);
                let most = self.ty(a)?.most.max(self.ty(b)?.most);
                // (what is a number is said row by row)
                Some((
                    a,
                    b,
                    Ty {
                        kd: Kd::Mix,
                        whole: false,
                        most,
                        st: true,
                    },
                ))
            }
            _ => None,
        }
    }

    fn among(&mut self, at: usize) -> Option<usize> {
        let ty = self.ty(at)?;
        if ty.kd != Kd::Num {
            return Some(at);
        }
        let most = ty.most * currency::SCALE;
        (ty.whole && most < HELD).then(|| {
            let ty = Ty {
                kd: Kd::Mix,
                whole: false,
                most,
                st: true,
            };
            self.push(Do::Among(at), ty)
        })
    }

    /// The register `at` of whole numbers as such.
    fn long(&mut self, at: usize) -> Option<usize> {
        let ty = self.ty(at)?;
        match ty.kd {
            Kd::Long => Some(at),
            Kd::Num if ty.whole => Some(self.push(Do::Long(at), Ty { kd: Kd::Long, ..ty })),
            _ => None,
        }
    }

    /// `a op b` of two whole numbers where a double may not hold it, or one of them, and 64 bits do; `None`: another.
    fn long_of(&mut self, op: Ar, a: usize, b: usize) -> Option<usize> {
        let (ta, tb) = (self.ty(a)?, self.ty(b)?);
        let most = match op {
            Ar::Add | Ar::Sub => ta.most + tb.most,
            Ar::Mul => ta.most * tb.most,
            Ar::Div | Ar::Pow => return None,
        };
        let long = |ty: Ty| ty.kd == Kd::Long;
        let whole = |ty: Ty| long(ty) || ty.kd == Kd::Num && ty.whole;
        let past = long(ta) || long(tb) || most >= whole::FROM as f64;
        // (a bound that is no number is none)
        let held = most < HELD;
        if !(past && held && whole(ta) && whole(tb)) {
            return None;
        }
        let (a, b) = (self.long(a)?, self.long(b)?);
        let of = match op {
            Ar::Add => Do::AddCur(a, b),
            Ar::Sub => Do::SubCur(a, b),
            _ => Do::MulLong(a, b),
        };
        let ty = Ty {
            kd: Kd::Long,
            whole: true,
            most,
            st: ta.st || tb.st,
        };
        Some(self.push(of, ty))
    }

    /// `a op b`, `of` the types of the sides by their expressions where they matter; `real`: one of them is of decimal
    /// numbers, so that two numbers make one however large, whole or not.
    fn arith(
        &mut self,
        op: Ar,
        a: usize,
        b: usize,
        (of, real): (Option<super::Sides>, bool),
    ) -> Option<usize> {
        let (ta, tb) = (self.ty(a)?, self.ty(b)?);
        let st = ta.st || tb.st;
        let whole = ta.whole && tb.whole;
        // (the types say what the values are)
        if let Some((l, r)) = of {
            let told = |ty: Ty, k: Option<Kind>| match k {
                Some(Kind::Currency) => ty.kd == Kd::Cur,
                Some(Kind::Int) => ty.kd == Kd::Num && ty.whole,
                Some(Kind::Real) => ty.kd == Kd::Num,
                // (a blank one plus a number is a date)
                Some(Kind::Date) | None => false,
            };
            if !told(ta, l) || !told(tb, r) {
                return None;
            }
        }
        let numbers = |ty: Ty| ty.kd == Kd::Num;
        let doubles = numbers(ta) && numbers(tb);
        Some(match op {
            Ar::Add | Ar::Sub => {
                let add = matches!(op, Ar::Add);
                if doubles || of.is_some_and(|(l, r)| l == Some(Kind::Real) || r == Some(Kind::Real)) {
                    let (a, b) = (self.double(a)?, self.double(b)?);
                    let most = self.ty(a)?.most + self.ty(b)?.most;
                    let past = most.is_nan() || most >= whole::FROM as f64;
                    let look = past && !(real && doubles);
                    if look && whole {
                        return None;
                    }
                    let whole = whole && !past;
                    let of = if add { Do::Add } else { Do::Sub };
                    return Some(self.push(of(a, b, look), Ty::num(whole && doubles, most, st)));
                }
                let mut units = |at: usize, ty: Ty| match ty.kd {
                    Kd::Cur => Some(at),
                    Kd::Num if ty.whole && of.is_some() => {
                        let ty = Ty::cur(ty.most * currency::SCALE, ty.st);
                        (ty.most < HELD).then(|| self.push(Do::Units(at), ty))
                    }
                    _ => None,
                };
                let (a, b) = (units(a, ta)?, units(b, tb)?);
                let most = self.ty(a)?.most + self.ty(b)?.most;
                if most.is_nan() || most >= HELD {
                    return None;
                }
                let of = if add { Do::AddCur } else { Do::SubCur };
                self.push(of(a, b), Ty::cur(most, st))
            }
            Ar::Mul => match (ta.kd, tb.kd) {
                (Kd::Num, Kd::Num) | (Kd::Cur, Kd::Cur) => {
                    let (a, b) = (self.double(a)?, self.double(b)?);
                    let most = self.ty(a)?.most * self.ty(b)?.most;
                    let past = most.is_nan() || most >= whole::FROM as f64;
                    let look = past && !(real && doubles);
                    if look && whole {
                        return None;
                    }
                    let whole = whole && !past;
                    self.push(Do::Mul(a, b, look), Ty::num(whole && doubles, most, st))
                }
                (Kd::Cur, Kd::Num) | (Kd::Num, Kd::Cur) => {
                    let ((c, tc), (x, tx)) = if ta.kd == Kd::Cur {
                        ((a, ta), (b, tb))
                    } else {
                        ((b, tb), (a, ta))
                    };
                    let most = tc.most * tx.most;
                    if tx.whole && most < HELD {
                        self.push(Do::Times(c, x), Ty::cur(most, st))
                    } else if tc.most < ROUNDED {
                        let most = if self.wide {
                            most.min(HELD / 2.0)
                        } else {
                            most.min(ROUNDED)
                        };
                        self.push(Do::TimesReal(c, x, self.wide), Ty::cur(most, st))
                    } else {
                        return None;
                    }
                }
                _ => return None,
            },
            Ar::Div => match (ta.kd, tb.kd) {
                (Kd::Cur, Kd::Num) if ta.most < ROUNDED => {
                    self.push(Do::OverCur(a, b), Ty::cur(ROUNDED, true))
                }
                (Kd::Num | Kd::Cur, Kd::Num | Kd::Cur) if (ta.kd, tb.kd) != (Kd::Cur, Kd::Num) => {
                    let fails = ta.kd == Kd::Cur;
                    let (a, b) = (self.double(a)?, self.double(b)?);
                    self.push(Do::Over(a, b, fails), Ty::num(false, f64::INFINITY, st || fails))
                }
                _ => return None,
            },
            Ar::Pow => return None,
        })
    }

    /// Runs the operations `ops` over a block of `k` rows, whose codes are in `codes`; `false`: a result
    /// that its array may not hold.
    fn run(&self, ops: std::ops::Range<usize>, k: usize, codes: &[Vec<u32>], regs: &mut [Reg]) -> bool {
        let mut held = true;
        for i in ops {
            let Some((op, ty)) = self.ops.get(i) else {
                return false;
            };
            let Some((done, [out, ..])) = regs.split_at_mut_checked(i) else {
                return false;
            };
            if self.used.get(i) == Some(&true) {
                held &= scan::wide(
                    #[inline(always)]
                    move || step(op, *ty, k, codes, done, out),
                );
            }
        }
        held
    }
}

/// The types of the sides of `+` or `-` by their expressions, when one is alone a decimal number or an
/// amount, which its values may not tell.
fn told(op: Ar, of: super::Sides) -> Option<super::Sides> {
    let is = |k| (of.0 == Some(k), of.1 == Some(k));
    let (decimal, currency) = (is(Kind::Real), is(Kind::Currency));
    let date = is(Kind::Date);
    let alone = decimal.0 || decimal.1 || date.0 || date.1 || currency.0 != currency.1;
    (alone && matches!(op, Ar::Add | Ar::Sub)).then_some(of)
}

/// Whether one of the sides is of decimal numbers by its expression.
fn decimal(of: super::Sides) -> bool {
    of.0 == Some(Kind::Real) || of.1 == Some(Kind::Real)
}

/// How the ids the column `d` is stored as say its values, when `f` holds them: each is `a + b` times its
/// id, exactly in the doubles or units it is computed in.
fn line(d: &ColData, f: &Arc<Flat>) -> Option<(i64, i64)> {
    if f.date {
        return None;
    }
    let own = d.derived.get();
    let own = own.flat.get()?.as_ref()?;
    let (packed, a, b) = d.codes.affine().filter(|_| Arc::ptr_eq(own, f))?;
    if f.bits.len() <= NEAR_VALUES.get() {
        return None;
    }
    let id = i64::from(i32::try_from(packed.max_id()).ok()?);
    let held = |n: i64| f.cur || whole::is_small(n);
    let last = b.checked_mul(id)?;
    (held(a) && held(b) && held(last) && held(a.checked_add(last)?)).then_some((a, b))
}

/// Whether doubles hold `a + b` times each id up to `last`, an id of 31 bits, and each step to it.
fn small_line((a, b): (i64, i64), last: u32) -> bool {
    let held = whole::is_small;
    let end = || b.checked_mul(i64::from(last))?.checked_add(a);
    i32::try_from(last).is_ok()
        && held(a)
        && held(b)
        && b.checked_mul(i64::from(last)).is_some_and(held)
        && end().is_some_and(held)
}

impl Kd {
    /// Held as whole numbers of 64 bits.
    fn units(self) -> bool {
        matches!(self, Kd::Cur | Kd::Mix | Kd::Long)
    }
}

impl Ty {
    fn num(whole: bool, most: f64, st: bool) -> Ty {
        Ty {
            kd: Kd::Num,
            whole,
            most,
            st,
        }
    }

    fn cur(most: f64, st: bool) -> Ty {
        Ty {
            kd: Kd::Cur,
            whole: false,
            most,
            st,
        }
    }

    fn flag(st: bool) -> Ty {
        Ty {
            kd: Kd::Bool,
            whole: false,
            most: 1.0,
            st,
        }
    }
}

impl Rel {
    fn of(cmp: Cmp) -> Option<Rel> {
        Some(match cmp {
            Cmp::Eq => Rel::Eq,
            Cmp::Ne => Rel::Ne,
            Cmp::Lt => Rel::Lt,
            Cmp::Le => Rel::Le,
            Cmp::Gt => Rel::Gt,
            Cmp::Ge => Rel::Ge,
            Cmp::StrictEq => return None,
        })
    }

    /// The same with its sides the other way round.
    fn turned(self) -> Rel {
        match self {
            Rel::Lt => Rel::Gt,
            Rel::Le => Rel::Ge,
            Rel::Gt => Rel::Lt,
            Rel::Ge => Rel::Le,
            r => r,
        }
    }

    /// (nothing holds with NaN but that they differ, as [`super::compare`] has it)
    #[inline(always)]
    pub(super) fn holds(self, x: f64, y: f64) -> bool {
        match self {
            Rel::Eq => x == y,
            Rel::Ne => x != y,
            Rel::Lt => x < y,
            Rel::Le => x <= y,
            Rel::Gt => x > y,
            Rel::Ge => x >= y,
        }
    }
}

/// The whole number `x`, of a magnitude under 2^51: added to 1.5 times 2^52, its bits are the lowest of the sum. (A conversion
/// looks for what is past 64 bits, a value at a time on most processors.)
#[inline(always)]
fn small_whole(x: f64) -> i64 {
    const UP: f64 = 6_755_399_441_055_744.0;
    (x + UP).to_bits().wrapping_sub(UP.to_bits()).cast_signed()
}

/// `y` units, rounded half away from zero (below 2^63).
#[inline(always)]
fn rounded(y: f64) -> i64 {
    let whole = y as i64;
    let rest = y - whole as f64;
    whole
        .wrapping_add(i64::from(rest >= 0.5))
        .wrapping_sub(i64::from(rest <= -0.5))
}

/// Fills `out` with `f` of the values of `a` and `b`. (A loop over slices, as those below: one that adds to a vector is a
/// function of its own, not compiled for the vectors [`scan::wide`] runs on.)
#[inline(always)]
fn two<A: Copy, B: Copy, T: Copy + Default>(a: &[A], b: &[B], out: &mut Vec<T>, f: impl Fn(A, B) -> T) {
    out.resize(a.len().min(b.len()), T::default());
    for ((o, x), y) in out.as_mut_slice().iter_mut().zip(a).zip(b) {
        *o = f(*x, *y);
    }
}

#[inline(always)]
fn one<A: Copy, T: Copy + Default>(a: &[A], out: &mut Vec<T>, f: impl Fn(A) -> T) {
    out.resize(a.len(), T::default());
    for (o, x) in out.as_mut_slice().iter_mut().zip(a) {
        *o = f(*x);
    }
}

/// 0 where the value is blank or failed: a blank adds nothing, and is 0 beside a number.
#[inline(always)]
fn cleared<T: Copy + Default>(v: &mut [T], st: &[u8]) {
    for (v, s) in v.iter_mut().zip(st) {
        *v = if *s & (BLANK | FAILED) != 0 {
            T::default()
        } else {
            *v
        };
    }
}

/// Whether a row of the block failed.
#[inline(always)]
fn fails(st: &[u8]) -> bool {
    st.iter().fold(0, |all, s| all | s) & FAILED != 0
}

/// How the states of two sides make that of the result.
#[derive(Clone, Copy)]
enum Sides {
    /// Blank when both are.
    Every,
    /// Blank when one is.
    Any,
    /// Never blank.
    Never,
}

/// The state of the result of `a` and `b` in `st`, when it has one.
#[inline(always)]
fn states(sides: Sides, a: &[u8], b: &[u8], st: &mut Vec<u8>, k: usize) {
    // (what each bit needs: of both sides, or of one)
    let (both, either) = match sides {
        Sides::Every => (BLANK, FAILED),
        Sides::Any => (0, BLANK | FAILED),
        Sides::Never => (0, FAILED),
    };
    let none = move |x: u8, y: u8| (x & y & both) | ((x | y) & either);
    match (a.is_empty(), b.is_empty()) {
        (false, false) => two(a, b, st, none),
        (false, true) => one(a, st, |x| none(x, 0)),
        (true, false) => one(b, st, |y| none(0, y)),
        (true, true) => {
            st.clear();
            st.resize(k, 0);
        }
    }
}

/// Reads the values of `codes` in the table `bits`; `false`: a code past it.
#[inline(always)]
fn read<T: Copy + Default>(bits: &[u64], codes: &[u32], out: &mut Vec<T>, of: impl Fn(u64) -> T) -> bool {
    out.resize(codes.len(), T::default());
    let Some(last) = bits.len().checked_sub(1) else {
        return codes.is_empty();
    };
    // (no place past the last: a loop the compiler has no way out of, and turns into vectors)
    for (o, c) in out.as_mut_slice().iter_mut().zip(codes) {
        *o = of(bits.get((*c as usize).min(last)).copied().unwrap_or_default());
    }
    codes.iter().fold(0, |most, c| (*c).max(most)) as usize <= last
}

/// The values the condition `c` chooses between `a` and `b`.
#[inline(always)]
fn choose<T: Copy + Default>(c: &[u8], a: &[T], b: &[T], out: &mut Vec<T>) {
    out.resize(c.len().min(a.len()).min(b.len()), T::default());
    for (o, (c, (a, b))) in out.as_mut_slice().iter_mut().zip(c.iter().zip(a.iter().zip(b))) {
        *o = if *c != 0 { *a } else { *b };
    }
}

/// The state of a value chosen by `c` between those of the states `a` and `b` (none: no state).
#[inline(always)]
fn chosen(c: &[u8], a: &[u8], b: &[u8], st: &mut Vec<u8>) {
    match (a.is_empty(), b.is_empty()) {
        (false, false) => choose(c, a, b, st),
        (false, true) => two(c, a, st, |c, a| if c != 0 { a } else { 0 }),
        (true, false) => two(c, b, st, |c, b| if c != 0 { 0 } else { b }),
        (true, true) => one(c, st, |_| 0),
    }
}

/// One operation over a block; `false`: a result its array may not hold.
#[inline(always)]
fn step(op: &Do, ty: Ty, k: usize, codes: &[Vec<u32>], done: &[Reg], out: &mut Reg) -> bool {
    let none = Reg::default();
    let at = |i: usize| done.get(i).unwrap_or(&none);
    let codes = |c: usize| codes.get(c).map_or(&[][..], Vec::as_slice);
    // (a result past the whole numbers a double holds, of two whole numbers)
    let past = |v: &[f64], a: &Reg, b: &Reg| {
        let whole = |x: &f64| whole::of_f64(*x).is_some();
        v.iter().fold(false, |p, x| p | whole::is_past(*x))
            && v.iter()
                .zip(a.nums.iter().zip(&b.nums))
                .any(|(v, (x, y))| whole::is_past(*v) && whole(x) && whole(y))
    };
    match *op {
        Do::Nums(c, ref f) => {
            let mut held = read(&f.bits, codes(c), &mut out.nums, f64::from_bits);
            if ty.st {
                one(&out.nums, &mut out.st, |x| u8::from(x.to_bits() == NO_NUM));
                cleared(&mut out.nums, &out.st);
            }
            held &= out.nums.len() == k;
            return held;
        }
        Do::Curs(c, ref f) => {
            let mut held = read(&f.bits, codes(c), &mut out.units, u64::cast_signed);
            if ty.st {
                one(&out.units, &mut out.st, |x| u8::from(x.cast_unsigned() == NO_CUR));
                cleared(&mut out.units, &out.st);
            }
            held &= out.units.len() == k;
            return held;
        }
        Do::Rows(c, ref v) => {
            let (rows, v) = (codes(c), v.by_rows());
            out.nums.clear();
            // (they ascend, none twice: `k` of them from the first to the last are all of these, listed or not)
            match (rows.first(), rows.last()) {
                (Some(first), Some(last)) if last.wrapping_sub(*first) as usize == k.wrapping_sub(1) => {
                    let own = v.get(*first as usize..=*last as usize);
                    out.nums.extend_from_slice(own.unwrap_or(&[]));
                }
                _ => {
                    let of = |r: &u32| v.get(*r as usize).copied();
                    out.nums.extend(rows.iter().map_while(of));
                }
            }
            if ty.st {
                one(&out.nums, &mut out.st, |x| {
                    u8::from(scan::RealValues::present(x).is_none())
                });
                cleared(&mut out.nums, &out.st);
            }
            return out.nums.len() == k;
        }
        Do::Line(c, (a, b), cur) => {
            let ids = codes(c);
            if cur {
                one(ids, &mut out.units, move |id| {
                    b.wrapping_mul(i64::from(id)).wrapping_add(a)
                });
            } else {
                // (whole numbers a double holds, and so is each step)
                let (a, b) = (a as f64, b as f64);
                one(ids, &mut out.nums, move |id| b * f64::from(id.cast_signed()) + a);
            }
            if ty.st {
                one(ids, &mut out.st, |id| u8::from(id < FIRST_DATA_ID));
                cleared(&mut out.nums, &out.st);
                cleared(&mut out.units, &out.st);
            }
            return ids.len() == k;
        }
        Do::Held(c, (a, b)) => {
            let ids = codes(c);
            // (whole numbers a double holds; an id may take all of its 32 bits)
            one(ids, &mut out.nums, move |id| {
                b.wrapping_mul(i64::from(id)).wrapping_add(a) as f64
            });
            if ty.st {
                one(ids, &mut out.st, |id| u8::from(id < FIRST_DATA_ID));
                cleared(&mut out.nums, &out.st);
            }
            return ids.len() == k;
        }
        Do::Amounts(c, (a, b)) => {
            let ids = codes(c);
            // (units a double holds, and so is each step: the one rounding is that of the division)
            let (a, b) = (a as f64, b as f64);
            one(ids, &mut out.nums, move |id| {
                (b * f64::from(id.cast_signed()) + a) / currency::SCALE
            });
            if ty.st {
                one(ids, &mut out.st, |id| u8::from(id < FIRST_DATA_ID));
                cleared(&mut out.nums, &out.st);
            }
            return ids.len() == k;
        }
        Do::Within(c, ref within, blanks) => within.judge(codes(c), blanks, &mut out.flags),
        Do::Flags(c, ref f) => one(codes(c), &mut out.flags, |c| {
            f.get(c as usize).copied().unwrap_or(0)
        }),
        // (the same in every block)
        // (written once: a register holds nothing else)
        Do::Num(x) => out.nums.resize(k, x),
        Do::Cur(n) => out.units.resize(k, n),
        Do::Flag(b) => out.flags.resize(k, u8::from(b)),
        Do::Null => {
            out.nums.clear();
            out.nums.resize(k, 0.0);
            out.units.clear();
            out.units.resize(k, 0);
            out.st.clear();
            out.st.resize(k, BLANK);
        }
        Do::Add(a, b, look) | Do::Sub(a, b, look) => {
            let (a, b) = (at(a), at(b));
            if matches!(op, Do::Add(..)) {
                two(&a.nums, &b.nums, &mut out.nums, |x, y| x + y);
            } else {
                two(&a.nums, &b.nums, &mut out.nums, |x, y| x - y);
            }
            if ty.st {
                states(Sides::Every, &a.st, &b.st, &mut out.st, k);
                cleared(&mut out.nums, &out.st);
            }
            return !(look && past(&out.nums, a, b));
        }
        Do::Mul(a, b, look) => {
            let (a, b) = (at(a), at(b));
            two(&a.nums, &b.nums, &mut out.nums, |x, y| x * y);
            if ty.st {
                states(Sides::Any, &a.st, &b.st, &mut out.st, k);
                cleared(&mut out.nums, &out.st);
            }
            return !(look && past(&out.nums, a, b));
        }
        Do::Over(a, b, fails) => {
            let (a, b) = (at(a), at(b));
            two(&a.nums, &b.nums, &mut out.nums, |x, y| x / y);
            if ty.st {
                // (a blank under it is 0)
                over(a, b, fails, &mut out.st);
                cleared(&mut out.nums, &out.st);
            }
        }
        Do::AddCur(a, b) | Do::SubCur(a, b) => {
            let (a, b) = (at(a), at(b));
            if matches!(op, Do::AddCur(..)) {
                two(&a.units, &b.units, &mut out.units, i64::wrapping_add);
            } else {
                two(&a.units, &b.units, &mut out.units, i64::wrapping_sub);
            }
            if ty.st {
                states(Sides::Every, &a.st, &b.st, &mut out.st, k);
                cleared(&mut out.units, &out.st);
            }
        }
        Do::Long(a) => {
            let a = at(a);
            one(&a.nums, &mut out.units, |x| x as i64);
            out.st.clone_from(&a.st);
        }
        Do::MulLong(a, b) => {
            let (a, b) = (at(a), at(b));
            two(&a.units, &b.units, &mut out.units, i64::wrapping_mul);
            if ty.st {
                states(Sides::Any, &a.st, &b.st, &mut out.st, k);
                cleared(&mut out.units, &out.st);
            }
        }
        Do::Times(c, x) => {
            let (c, x) = (at(c), at(x));
            two(&c.units, &x.nums, &mut out.units, |n, x| n.wrapping_mul(x as i64));
            if ty.st {
                states(Sides::Any, &c.st, &x.st, &mut out.st, k);
                cleared(&mut out.units, &out.st);
            }
        }
        Do::TimesReal(c, x, wide) => {
            let (c, x) = (at(c), at(x));
            two(&c.units, &x.nums, &mut out.nums, |n, x| n as f64 * x);
            if ty.st {
                states(Sides::Any, &c.st, &x.st, &mut out.st, k);
                cleared(&mut out.nums, &out.st);
            }
            one(&out.nums, &mut out.units, rounded);
            let small = |y: &f64| y.abs() < ROUNDED;
            if wide && !out.nums.iter().fold(true, |h, y| h & small(y)) {
                let sides = c.units.iter().zip(&x.nums);
                for ((o, y), (n, x)) in out.units.iter_mut().zip(&out.nums).zip(sides) {
                    if !small(y) {
                        match currency::times(*n, *x).filter(|n| (*n as f64).abs() < HELD / 2.0) {
                            Some(n) => *o = n,
                            None => return false,
                        }
                    }
                }
                return true;
            }
            // (NaN too)
            return out.nums.iter().fold(true, |h, y| h & (y.abs() < ROUNDED));
        }
        Do::OverCur(a, b) => {
            let (a, b) = (at(a), at(b));
            two(&a.units, &b.nums, &mut out.nums, |n, x| n as f64 / x);
            over(a, b, true, &mut out.st);
            cleared(&mut out.nums, &out.st);
            one(&out.nums, &mut out.units, rounded);
            return out.nums.iter().fold(true, |h, y| h & (y.abs() < ROUNDED));
        }
        Do::Double(a) => {
            let a = at(a);
            one(&a.units, &mut out.nums, currency::to_f64);
            out.st.clone_from(&a.st);
        }
        Do::Units(a) => {
            let a = at(a);
            one(&a.nums, &mut out.units, |x| {
                (x as i64).wrapping_mul(currency::SCALE as i64)
            });
            out.st.clone_from(&a.st);
        }
        Do::Among(a) => {
            let a = at(a);
            one(&a.nums, &mut out.units, |x| {
                (x as i64).wrapping_mul(currency::SCALE as i64)
            });
            if a.st.is_empty() {
                out.st.clear();
                out.st.resize(k, NUMBER);
            } else {
                one(&a.st, &mut out.st, |s| if s == 0 { NUMBER } else { s });
            }
        }
        Do::Neg(a) | Do::Abs(a) => {
            let a = at(a);
            if matches!(op, Do::Neg(_)) {
                one(&a.nums, &mut out.nums, |x| -x);
            } else {
                one(&a.nums, &mut out.nums, f64::abs);
            }
            out.st.clone_from(&a.st);
            cleared(&mut out.nums, &out.st);
        }
        Do::NegCur(a) | Do::AbsCur(a) => {
            let a = at(a);
            if matches!(op, Do::NegCur(_)) {
                one(&a.units, &mut out.units, i64::wrapping_neg);
            } else {
                one(&a.units, &mut out.units, i64::wrapping_abs);
            }
            out.st.clone_from(&a.st);
        }
        Do::Compare(rel, a, b) => {
            let (a, b) = (at(a), at(b));
            // (a loop for each)
            macro_rules! loops {
                ($($r:path),*) => {
                    match rel {
                        $($r => two(&a.nums, &b.nums, &mut out.flags, |x, y| u8::from($r.holds(x, y))),)*
                    }
                };
            }
            loops!(Rel::Eq, Rel::Ne, Rel::Lt, Rel::Le, Rel::Gt, Rel::Ge);
            if ty.st {
                states(Sides::Never, &a.st, &b.st, &mut out.st, k);
                cleared(&mut out.flags, &out.st);
            }
        }
        Do::And(a, b) | Do::Or(a, b) | Do::Both(a, b) => {
            let (a, b) = (at(a), at(b));
            let or = matches!(op, Do::Or(..));
            if or {
                two(&a.flags, &b.flags, &mut out.flags, |x, y| x | y);
            } else {
                two(&a.flags, &b.flags, &mut out.flags, |x, y| x & y);
            }
            if ty.st && !fails(&a.st) && !fails(&b.st) {
                out.st.clear();
                out.st.resize(k, 0);
            } else if ty.st {
                states(Sides::Never, &a.st, &b.st, &mut out.st, k);
                if !matches!(op, Do::Both(..)) {
                    // (the right side counts in the rows that reach it)
                    let failed = |s: &[u8], i: usize| s.get(i).copied().unwrap_or(0) & FAILED;
                    for (i, (s, x)) in out.st.iter_mut().zip(&a.flags).enumerate() {
                        let left = failed(&a.st, i);
                        let reached = left == 0 && (*x != 0) != or;
                        *s = if reached { failed(&b.st, i) } else { left };
                    }
                }
                cleared(&mut out.flags, &out.st);
            }
        }
        Do::Not(a) => {
            let a = at(a);
            one(&a.flags, &mut out.flags, |x| x ^ 1);
            out.st.clone_from(&a.st);
            cleared(&mut out.flags, &out.st);
        }
        Do::IsBlank(a) => {
            let a = at(a);
            if a.st.is_empty() {
                out.flags.clear();
                out.flags.resize(k, 0);
            } else {
                one(&a.st, &mut out.flags, |s| s & BLANK);
            }
            if ty.st {
                one(&a.st, &mut out.st, |s| s & FAILED);
            }
        }
        Do::If(c, a, b, units) => {
            let (c, a, b) = (at(c), at(a), at(b));
            if units {
                choose(&c.flags, &a.units, &b.units, &mut out.units);
            } else {
                choose(&c.flags, &a.nums, &b.nums, &mut out.nums);
            }
            if ty.st {
                chosen(&c.flags, &a.st, &b.st, &mut out.st);
                fail_with(c, out);
            }
        }
        Do::IfFlag(c, a, b) => {
            let (c, a, b) = (at(c), at(a), at(b));
            choose(&c.flags, &a.flags, &b.flags, &mut out.flags);
            if ty.st {
                chosen(&c.flags, &a.st, &b.st, &mut out.st);
                fail_with(c, out);
            }
        }
        Do::Coalesce(a, b, units) => {
            let (a, b) = (at(a), at(b));
            // (where the first has a value)
            if a.st.is_empty() {
                out.flags.clear();
                out.flags.resize(k, 1);
            } else {
                one(&a.st, &mut out.flags, |s| (s & BLANK) ^ BLANK);
            }
            if units {
                choose(&out.flags, &a.units, &b.units, &mut out.units);
            } else {
                choose(&out.flags, &a.nums, &b.nums, &mut out.nums);
            }
            if ty.st {
                chosen(&out.flags, &a.st, &b.st, &mut out.st);
            }
        }
        Do::Else([over, under, q, alt], units) => {
            let (under, q, alt) = (at(under), at(q), at(alt));
            one(&under.nums, &mut out.flags, |x| u8::from(x != 0.0));
            if units {
                choose(&out.flags, &q.units, &alt.units, &mut out.units);
            } else {
                choose(&out.flags, &q.nums, &alt.nums, &mut out.nums);
            }
            chosen(&out.flags, &q.st, &alt.st, &mut out.st);
            fail_with(under, out);
            fail_with(at(over), out);
        }
        Do::Fun(f, (a, ka), (b, kb)) => return functions::step(f, ty, k, (at(a), ka), (at(b), kb), out),
        Do::After(a, b) => {
            let (a, b) = (at(a), at(b));
            out.nums.clone_from(&b.nums);
            out.units.clone_from(&b.units);
            out.flags.clone_from(&b.flags);
            if b.st.is_empty() {
                out.st.clear();
                out.st.resize(k, 0);
            } else {
                out.st.clone_from(&b.st);
            }
            fail_with(a, out);
        }
    }
    true
}

/// The state of `a / b`: blank where `a` is, failed where one is, or (`fails`) where 0 is under it.
#[inline(always)]
fn over(a: &Reg, b: &Reg, fails: bool, st: &mut Vec<u8>) {
    one(&b.nums, st, move |y| if fails && y == 0.0 { FAILED } else { 0 });
    for (s, b) in st.iter_mut().zip(&b.st) {
        *s |= b & FAILED;
    }
    for (s, a) in st.iter_mut().zip(&a.st) {
        // (a side that fails does so whatever the other is; a blank over 0 is blank)
        let failed = a & FAILED;
        *s = if a & BLANK != 0 { BLANK } else { *s | failed };
    }
    if !a.st.is_empty() && !b.st.is_empty() {
        for (s, b) in st.iter_mut().zip(&b.st) {
            *s = if b & FAILED != 0 { FAILED } else { *s };
        }
    }
}

/// Fails the values of `out` in the rows where `of` failed.
fn fail_with(of: &Reg, out: &mut Reg) {
    if !fails(&of.st) {
        return;
    }
    for (s, of) in out.st.iter_mut().zip(&of.st) {
        *s = if of & FAILED != 0 { FAILED } else { *s };
    }
    cleared(&mut out.nums, &out.st);
    cleared(&mut out.units, &out.st);
    cleared(&mut out.flags, &out.st);
}

/// The values of a cell added up.
#[derive(Debug, Clone)]
pub(in crate::preview::general) struct Total {
    pub(in crate::preview::general) count: u64,
    /// Whole numbers among the amounts.
    numbers: u64,
    units: i128,
    /// Of doubles.
    sum: scan::RealSum,
    /// The least or the greatest number ([`How::End`]).
    end: f64,
}

impl Total {
    pub(in crate::preview::general) const NEW: Total = Total {
        count: 0,
        numbers: 0,
        units: 0,
        sum: scan::RealSum::NEW,
        end: 0.0,
    };

    /// The sum of its whole numbers, when it has no other value.
    fn whole_units(&self) -> i128 {
        self.units / 10_000
    }

    /// Adds the values of another cell, or of the same rows read by another thread.
    pub(in crate::preview::general) fn merge(&mut self, o: &Total) {
        self.count = self.count.saturating_add(o.count);
        self.numbers = self.numbers.saturating_add(o.numbers);
        self.units = self.units.saturating_add(o.units);
        self.sum.merge(&o.sum);
    }
}

/// What is added up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum How {
    /// Rows with a value.
    Counted,
    /// Amounts, and whole numbers among them.
    Units,
    /// Whole numbers.
    Whole,
    Doubles,
    /// The least (`true`) or the greatest of numbers, or (the second) of amounts.
    End(bool, bool),
    /// Numbers, or (`true`) amounts as units, and their squares.
    Squares(bool),
}

/// What a scan added up for each cell.
pub(in crate::preview::general) struct Totals {
    /// None: no row met the condition.
    all: Option<Adder>,
    lanes: usize,
    sums: Sums,
    /// The whole numbers of a cell may add up past what a double holds.
    past: bool,
    /// Whether the expression is a Currency, its whole numbers too (`Engine::as_currency`).
    currency: bool,
}

impl Totals {
    /// The values of the cell `i` added up.
    pub(in crate::preview::general) fn cell(&self, i: usize) -> Total {
        self.all
            .as_ref()
            .map_or(Total::NEW, |a| a.total(i, self.lanes, self.sums.wide))
    }

    /// The variance of the cell `i`, or its root, as `agg` says ([`How::Squares`]).
    pub(super) fn spread(&self, i: usize, agg: Agg) -> V {
        let of = self.all.as_ref().and_then(|a| a.squares.as_ref());
        let var = of.and_then(|s| s.variance(i, agg.of_a_sample()));
        let var = match self.sums.how {
            How::Squares(true) => var.map(currency::of_squares),
            _ => var,
        };
        super::super::super::more::deviated(agg.is_root(), var)
    }

    /// The aggregation of cell `t`; `None`: a result too large, or whole numbers a double may not hold.
    pub(in crate::preview::general) fn value(&self, t: &Total, agg: Agg) -> Option<V> {
        let n = t.count;
        let units = self.sums.how == How::Units;
        // (a cell without an amount: whole numbers, added as doubles, which units past 2^53 would round)
        let numbers = units && t.numbers == n;
        if numbers && n > 0 && self.past && agg != Agg::Count {
            return None;
        }
        let amounts = units && (t.numbers == 0 || self.currency);
        Some(match agg {
            _ if n == 0 => V::Blank,
            Agg::Count => V::Num(n as f64),
            _ if let How::End(_, cur) = self.sums.how => match cur {
                true => V::amount(t.units),
                false => V::Num(t.end),
            },
            Agg::Avg if amounts => V::amount_of(currency::div_wide(t.units, i128::from(n))).ok()?,
            _ if amounts => V::amount_of(Some(t.units)).ok()?,
            Agg::Avg if numbers => V::Num(mean(t.whole_units() as f64, n)),
            _ if numbers => V::Num(t.whole_units() as f64),
            Agg::Avg if units => V::Num(mean(whole::units_sum(t.units), n)),
            _ if units => V::Num(whole::units_sum(t.units)),
            // (no amount in any row, of an expression that is one: `IFERROR(T[whole], T[amount])`)
            _ if self.currency && self.sums.how == How::Whole => {
                let units = t.units.checked_mul(10_000)?;
                match agg {
                    Agg::Avg => V::amount_of(currency::div_wide(units, i128::from(n))).ok()?,
                    _ => V::amount_of(Some(units)).ok()?,
                }
            }
            Agg::Avg if self.sums.how == How::Whole => V::Num(t.units as f64 / n as f64),
            _ if self.sums.how == How::Whole => V::whole_result(t.units),
            Agg::Avg => V::Num(mean(t.sum.value(), n)),
            _ => V::Num(t.sum.value()),
        })
    }
}

/// What a thread adds for a cell.
#[derive(Clone, Copy, Default)]
struct Slot {
    /// The low 64 bits of the sum of units, or of whole numbers.
    units: i64,
    /// The same sum as a double, which tells the bits above where there may be some.
    sum: f64,
    count: u64,
    numbers: u64,
}

impl Slot {
    /// The sum: `units` and as many times 2^64 as bring it next to `sum`, which is off by
    /// far less.
    fn whole(&self) -> i128 {
        const TURN: f64 = 18_446_744_073_709_551_616.0;
        let turns = ((self.sum - self.units as f64) / TURN).round();
        i128::from(self.units).saturating_add((turns as i128).saturating_mul(1 << 64))
    }
}

/// Least and greatest values: `units` or `sum` is the one so far, once there is a `count`.
impl Slot {
    /// Keeps the amount `n` or the number `x` of `row`, when there is none before it in the order `how`.
    #[inline(always)]
    fn keep(&mut self, how: How, (n, x): (i64, f64), row: u64) {
        let How::End(least, cur) = how else { return };
        let better = match (cur, least) {
            (true, true) => n < self.units,
            (true, false) => n > self.units,
            (false, true) => x < self.sum,
            (false, false) => x > self.sum,
        };
        if better || self.count == 0 {
            (self.units, self.sum) = (n, x);
        }
        if !cur && x == 0.0 {
            // (0 and -0 are equal: the first row's is told)
            let first = !(row << 1 | u64::from(x.is_sign_negative()));
            self.numbers = self.numbers.max(first);
        }
        self.count = self.count.wrapping_add(1);
    }

    /// Keeps what another place of the cell has.
    fn end_with(&mut self, o: &Slot, how: How) {
        if o.count == 0 {
            return;
        }
        let (count, zeros) = (self.count, self.numbers.max(o.numbers));
        self.keep(how, (o.units, o.sum), 0);
        self.numbers = zeros;
        self.count = count.wrapping_add(o.count);
    }

    /// The number it keeps.
    fn end(&self) -> f64 {
        let negative = !self.numbers & 1 == 1;
        match self.sum == 0.0 {
            true => {
                if negative {
                    -0.0
                } else {
                    0.0
                }
            }
            false => self.sum,
        }
    }
}

/// What a thread reuses from block to block.
struct Hand {
    unpacked: Vec<u32>,
    /// The codes of the block's columns, and those of the rows kept.
    codes: Vec<Vec<u32>>,
    few: Vec<Vec<u32>>,
    regs: Vec<Reg>,
    picks: Vec<u32>,
    all: Vec<u32>,
    cell: Vec<u32>,
    keep: Vec<u8>,
    /// Whole numbers as such.
    whole: Vec<i64>,
    /// Amounts as the numbers of their units.
    real: Vec<f64>,
    /// The first row of the block, and whether only those of `picks` are held.
    from: usize,
    sparse: bool,
}

impl Hand {
    fn new(t: &Typed) -> Hand {
        let mut regs = Vec::new();
        regs.resize_with(t.ops.len(), Reg::default);
        Hand {
            unpacked: Vec::new(),
            codes: vec![Vec::new(); t.cols.len()],
            few: vec![Vec::new(); t.cols.len()],
            regs,
            picks: Vec::with_capacity(BLOCK),
            all: Vec::with_capacity(BLOCK),
            cell: Vec::with_capacity(BLOCK),
            keep: Vec::with_capacity(BLOCK),
            whole: Vec::with_capacity(BLOCK),
            real: Vec::new(),
            from: 0,
            sparse: false,
        }
    }
}

/// What a thread adds of the rows it reads.
struct Adder {
    /// Counts, units and whole numbers.
    slots: Vec<Slot>,
    doubles: Option<scan::CellSums>,
    squares: Option<scan::CellSquares>,
    /// [`How::End`], when that is what is looked for.
    end: Option<How>,
}

impl Adder {
    /// `cells` without a value.
    fn new(cells: usize, how: How) -> Adder {
        let doubles = how == How::Doubles;
        let squares = matches!(how, How::Squares(_));
        Adder {
            slots: vec![Slot::default(); if doubles || squares { 0 } else { cells }],
            squares: squares.then(|| scan::CellSquares::new(cells)),
            doubles: doubles.then(|| scan::CellSums::new(cells)),
            end: matches!(how, How::End(..)).then_some(how),
        }
    }

    /// Bytes a cell takes, and at most.
    fn bytes(how: How) -> (usize, usize) {
        match how {
            How::Doubles => (scan::CellSums::CELL, scan::CellSums::CELL_MOST),
            How::Squares(_) => (
                scan::CellSums::CELL.saturating_mul(3),
                scan::CellSquares::CELL_MOST,
            ),
            _ => (size_of::<Slot>(), size_of::<Slot>()),
        }
    }

    /// The total of the cell `i`, of `lanes` places; `wide`: its units may pass 64 bits.
    fn total(&self, i: usize, lanes: usize, wide: bool) -> Total {
        let mut t = Total::NEW;
        if let Some(how @ How::End(_, cur)) = self.end {
            let from = i.saturating_mul(lanes);
            let all = self.slots.get(from..from.saturating_add(lanes)).unwrap_or(&[]);
            let all = all.iter().fold(Slot::default(), |mut all, s| {
                all.end_with(s, how);
                all
            });
            t.count = all.count;
            t.units = if cur { i128::from(all.units) } else { 0 };
            t.end = all.end();
            return t;
        }
        if let Some(d) = &self.doubles {
            (t.sum, t.count) = d.sum(i);
            return t;
        }
        let from = i.saturating_mul(lanes);
        for s in self.slots.get(from..from.saturating_add(lanes)).unwrap_or(&[]) {
            t.count = t.count.saturating_add(s.count);
            t.numbers = t.numbers.saturating_add(s.numbers);
            let units = if wide { s.whole() } else { i128::from(s.units) };
            t.units = t.units.saturating_add(units);
        }
        t
    }
}

/// What a scan reads: the rows of a table, those shown, and the cells they fall in.
struct Rows<'a> {
    typed: &'a Typed,
    mask: Option<&'a [bool]>,
    keys: &'a [(Arc<ColData>, KPart)],
    /// The cells; a row that is dropped goes to one more.
    count: u32,
}

impl Rows<'_> {
    /// Computes the values of the rows `from..from + len` in the last register of `h`, and their cells in
    /// `h.cell`: the rows it holds; `None`: the program's to compute.
    fn block(&self, from: usize, len: usize, h: &mut Hand) -> Option<usize> {
        let t = self.typed;
        let mut shown = len;
        h.keep.clear();
        if let Some(m) = self.mask {
            h.keep
                .extend(m.get(from..from.checked_add(len)?)?.iter().map(|k| u8::from(*k)));
            shown = h.keep.iter().map(|k| usize::from(*k)).sum();
            if shown == 0 {
                return Some(0);
            }
        }
        for (read, codes) in t.cols.iter().zip(&mut h.codes) {
            let col = match read {
                Read::Rows => {
                    let (first, count) = (u32::try_from(from).ok()?, u32::try_from(len).ok()?);
                    codes.clear();
                    // (the first and the last tell all of them, where none is left out)
                    if self.mask.is_none() && t.kept.is_none() && count > 0 {
                        codes.extend([first, first.checked_add(count.saturating_sub(1))?]);
                    } else {
                        codes.extend(first..first.checked_add(count)?);
                    }
                    continue;
                }
                Read::Held(h) => {
                    codes.resize(len, 0);
                    h.of.fill(from, codes);
                    continue;
                }
                Read::Ids(d) => {
                    codes.resize(len, 0);
                    d.codes.as_packed()?.fill_ids(from, codes);
                    continue;
                }
                Read::Codes(d) => d.codes.col(),
            };
            match col {
                scan::Col::Packed(packed) => {
                    codes.resize(len, 0);
                    packed.fill(from, codes);
                }
                col => {
                    codes.clear();
                    codes.extend_from_slice(col.block(from, len, &mut h.unpacked));
                }
            }
        }
        if let Some(kept) = t.kept {
            if !t.run(0..t.first, len, &h.codes, &mut h.regs) {
                return None;
            }
            let r = h.regs.get(kept)?;
            if h.keep.is_empty() {
                h.keep.extend_from_slice(&r.flags);
            } else {
                // (an error in a row that is not shown is none)
                if r.st.iter().zip(&h.keep).any(|(s, k)| s & FAILED != 0 && *k != 0) {
                    return None;
                }
                h.keep.iter_mut().zip(&r.flags).for_each(|(k, f)| *k &= f);
            }
            if self.mask.is_none() && r.st.iter().any(|s| s & FAILED != 0) {
                return None;
            }
            shown = h.keep.iter().map(|k| usize::from(*k)).sum();
            if shown == 0 {
                return Some(0);
            }
        }
        let sparse = shown.saturating_mul(SPARSE.get()) < len;
        (h.from, h.sparse) = (from, sparse);
        let k = if sparse { shown } else { len };
        let body = t.first..t.ops.len();
        let held = if sparse {
            h.picks.clear();
            let kept = h.keep.iter().zip(0u32..).filter(|(k, _)| **k != 0);
            h.picks.extend(kept.map(|(_, i)| i));
            for (all, few) in h.codes.iter().zip(&mut h.few) {
                few.clear();
                few.extend(h.picks.iter().map(|p| all.get(*p as usize).copied().unwrap_or(0)));
            }
            t.run(body, k, &h.few, &mut h.regs)
        } else {
            t.run(body, k, &h.codes, &mut h.regs)
        };
        if !held {
            return None;
        }
        h.cell.clear();
        h.cell.resize(k, 0);
        for (i, (d, (_, l))) in self.keys.iter().enumerate() {
            let col = l.part(d).codes;
            let codes = col.block(from, len, &mut h.unpacked);
            let codes = if sparse {
                h.all.clear();
                h.all.extend(
                    h.picks
                        .iter()
                        .map(|p| codes.get(*p as usize).copied().unwrap_or(0)),
                );
                h.all.as_slice()
            } else {
                codes
            };
            let card = u32::try_from(l.card.max(1)).ok()?;
            let next = |c: u32, code: u32| {
                if i == 0 {
                    code
                } else {
                    c.saturating_mul(card).saturating_add(code)
                }
            };
            match &l.map {
                Some(m) => {
                    for (c, code) in h.cell.iter_mut().zip(codes) {
                        *c = next(*c, m.get(*code as usize).copied().unwrap_or(0));
                    }
                }
                None => {
                    for (c, code) in h.cell.iter_mut().zip(codes) {
                        *c = next(*c, *code);
                    }
                }
            }
        }
        if !sparse && !h.keep.is_empty() {
            for (c, k) in h.cell.iter_mut().zip(&h.keep) {
                *c = if *k != 0 { *c } else { self.count };
            }
        }
        // (an error in a row that counts)
        let st = &h.regs.get(t.body)?.st;
        let failed = st
            .iter()
            .zip(&h.cell)
            .any(|(s, c)| s & FAILED != 0 && *c != self.count);
        (!failed).then_some(k)
    }
}

/// Adds the values `v` of the cells `cell` to `slots`, `lanes` places for each cell.
#[inline(always)]
fn add_all<T: Copy>(
    slots: &mut [Slot],
    (cell, st): (&[u32], &[u8]),
    v: &[T],
    lanes: usize,
    add: impl Fn(&mut Slot, T),
) {
    let turn = lanes.saturating_sub(1);
    let place = |i: usize, c: u32| (c as usize).wrapping_mul(lanes).wrapping_add(i & turn);
    if st.is_empty() {
        for (i, (c, v)) in cell.iter().zip(v).enumerate() {
            if let Some(s) = slots.get_mut(place(i, *c)) {
                add(s, *v);
                s.count = s.count.wrapping_add(1);
            }
        }
        return;
    }
    for (i, ((c, v), st)) in cell.iter().zip(v).zip(st).enumerate() {
        if let Some(s) = slots.get_mut(place(i, *c)) {
            add(s, *v);
            s.count = s.count.wrapping_add(u64::from((st & BLANK) ^ BLANK));
            s.numbers = s.numbers.wrapping_add(u64::from(st & NUMBER != 0));
        }
    }
}

impl Engine<'_, '_> {
    /// The totals of the values of an iterator over the rows `p` shows, for each of the `count`
    /// combinations of the codes of `cells`; `None`: an expression that is not typed, or values its arrays
    /// may not hold: the program computes them.
    pub(in crate::preview::general::storage) fn totals_by_vectors(
        &mut self,
        agg: Agg,
        it: &Iterated,
        p: Option<&PredSet>,
        cells: (&[KPart], usize),
    ) -> Result<Option<Totals>, Fail> {
        // (larger amounts are looked for once some are met: nearly no question has any)
        let mut met = false;
        match self.totals_of_type(agg, it, p, cells, (false, &mut met))? {
            None if met => self.totals_of_type(agg, it, p, cells, (true, &mut met)),
            made => Ok(made),
        }
    }

    /// [`Engine::totals_by_vectors`], with amounts as large as [`Typed::wide`] says; `met`: it gave up where such amounts may be why.
    fn totals_of_type(
        &mut self,
        agg: Agg,
        it: &Iterated,
        p: Option<&PredSet>,
        (cells, count): (&[KPart], usize),
        (wide, met): (bool, &mut bool),
    ) -> Result<Option<Totals>, Fail> {
        let (of, kept) = (&it.of, it.kept.as_ref());
        let n = self.rows(it.t)?;
        let spread = agg.is_deviation();
        if off() || !adds(agg) && !spread && !matches!(agg, Agg::Min | Agg::Max) {
            return Ok(None);
        }
        let Some(typed) = Typed::made(of, kept, n, wide) else {
            return Ok(None);
        };
        let Some(ty) = typed.ty(typed.body) else {
            return Ok(None);
        };
        let how = match ty.kd {
            Kd::Num | Kd::Cur | Kd::Mix | Kd::Long | Kd::Date if agg == Agg::Count => Some(How::Counted),
            Kd::Num | Kd::Date if spread => Some(How::Squares(false)),
            // (each amount is a double as such)
            Kd::Cur if spread && ty.most <= 2.0 * ROUNDED => Some(How::Squares(true)),
            _ if spread => None,
            // (whole numbers of an expression of amounts are amounts: the program's)
            Kd::Num if !adds(agg) && !it.currency => Some(How::End(agg == Agg::Min, false)),
            Kd::Cur if !adds(agg) => Some(How::End(agg == Agg::Min, true)),
            _ if !adds(agg) => None,
            _ => added_as(ty, of.whole, n),
        };
        // (numbers that may be whole or not, of an amount by its type: the values tell)
        let how = how.filter(|how| *how != How::Doubles || it.way != Way::Units);
        let Some(how) = how else {
            return Ok(None);
        };
        let past = adds(agg) && ty.most * n as f64 >= whole::FROM as f64 * currency::SCALE;
        let sums = Sums {
            how,
            wide: matches!(how, How::Whole | How::Units) && ty.most * n as f64 >= HELD,
            small: ty.most < ROUNDED,
            long: ty.kd == Kd::Long,
        };
        // (doubles have places of their own)
        let lanes = if count <= FEW_CELLS && !matches!(how, How::Doubles | How::Squares(_)) {
            LANES
        } else {
            1
        };
        let made = |all: Option<Adder>| Totals {
            all,
            lanes,
            sums,
            past,
            currency: it.way == Way::Units,
        };
        // (a condition no row meets)
        if let Some((Do::Flag(false), _)) = typed.kept.and_then(|k| typed.ops.get(k)) {
            return Ok(Some(made(None)));
        }
        let Some(dropped) = u32::try_from(count).ok() else {
            return Ok(None);
        };
        let mask = match p {
            Some(p) => Some(self.materialize(p)?),
            None => None,
        };
        let mut keys = Vec::with_capacity(cells.len());
        for (g, l) in cells {
            keys.push((self.col(l.col)?, (*g, Arc::clone(l))));
        }
        let rows = Rows {
            typed: &typed,
            mask: mask.as_deref(),
            keys: &keys,
            count: dropped,
        };
        let all = self.added_by_thread(&rows, n, (sums, lanes))?;
        *met = all.is_none() && typed.ops.iter().any(|(op, _)| matches!(op, Do::TimesReal(..)));
        Ok(all.map(|all| made(Some(all))))
    }

    /// The sums `sums` of the values of the `n` rows, each cell in `lanes` places: each thread adds the rows it reads.
    fn added_by_thread(
        &mut self,
        rows: &Rows<'_>,
        n: usize,
        (sums, lanes): (Sums, usize),
    ) -> Result<Option<Adder>, Fail> {
        let count = rows.count as usize;
        let each = task_rows(n);
        let places = count.saturating_mul(lanes);
        let (usual, most) = Adder::bytes(sums.how);
        // (each is made, then added to the others)
        let state = usual.saturating_mul(places).saturating_mul(2);
        let threads = scan::threads_for(n.saturating_mul(COST.get()), state);
        let _held = self.charge_bytes(
            &move || format!("the sums of an expression for {count} cells"),
            most.saturating_mul(places).saturating_mul(threads),
        )?;
        let hands: Vec<Mutex<Option<(Hand, Adder)>>> = (0..threads).map(|_| Mutex::new(None)).collect();
        let tasks = n.div_ceil(each);
        let held = AtomicBool::new(true);
        for wave in (0..tasks).step_by(WAVE) {
            let end = wave.saturating_add(WAVE).min(tasks);
            self.tick(end.saturating_sub(wave).saturating_mul(each))?;
            let next = AtomicUsize::new(wave);
            let ran = scan::pool::run(threads, |w| {
                let Some(Ok(mut hand)) = hands.get(w).map(Mutex::lock) else {
                    return held.store(false, Atomic::Relaxed);
                };
                let (h, own) =
                    hand.get_or_insert_with(|| (Hand::new(rows.typed), Adder::new(places, sums.how)));
                while held.load(Atomic::Relaxed) {
                    let task = next.fetch_add(1, Atomic::Relaxed);
                    if task >= end {
                        break;
                    }
                    let first = task.saturating_mul(each);
                    let last = first.saturating_add(each).min(n);
                    for from in (first..last).step_by(BLOCK) {
                        let len = BLOCK.min(last.saturating_sub(from));
                        let Some(k) = rows.block(from, len, h) else {
                            return held.store(false, Atomic::Relaxed);
                        };
                        if k > 0 && !own.add(rows, h, lanes, sums) {
                            return held.store(false, Atomic::Relaxed);
                        }
                    }
                }
            });
            if !ran {
                return internal();
            }
            if !held.load(Atomic::Relaxed) {
                return Ok(None);
            }
        }
        let mut all: Option<Adder> = None;
        for hand in hands {
            let Ok(Some((_, own))) = hand.into_inner() else {
                continue;
            };
            match &mut all {
                None => all = Some(own),
                Some(all) => all.merge(own, sums.wide),
            }
        }
        self.tick(0)?;
        let none = || Adder::new(places, sums.how);
        Ok(Some(all.unwrap_or_else(none)))
    }
}

/// How the values of the cells are added.
#[derive(Clone, Copy)]
struct Sums {
    how: How,
    /// The sum of whole numbers or units may pass 64 bits.
    wide: bool,
    /// Every value is under 2^51: whole numbers are read by [`small_whole`].
    small: bool,
    /// The whole numbers are as such, not doubles.
    long: bool,
}

impl Adder {
    /// Adds the rows of the block `h` holds, each cell in `lanes` places; `false`: a value that has no order.
    fn add(&mut self, rows: &Rows<'_>, h: &mut Hand, lanes: usize, sums: Sums) -> bool {
        let Some(r) = h.regs.get(rows.typed.body) else {
            return false;
        };
        if let Some(d) = &mut self.doubles {
            // (a row without a value is in no cell)
            for (c, s) in h.cell.iter_mut().zip(&r.st) {
                *c = if s & BLANK != 0 { u32::MAX } else { *c };
            }
            d.add(&h.cell, &r.nums);
            return true;
        }
        let at = (h.cell.as_slice(), r.st.as_slice());
        if let Some(squares) = &mut self.squares {
            for (c, s) in h.cell.iter_mut().zip(&r.st) {
                *c = if s & BLANK != 0 { u32::MAX } else { *c };
            }
            if sums.how == How::Squares(false) {
                return squares.add(&h.cell, &r.nums);
            }
            // (under 2^51, each as such)
            h.real.clear();
            h.real.extend(r.units.iter().map(|n| *n as f64));
            return squares.add(&h.cell, &h.real);
        }
        let slots = &mut self.slots;
        match sums.how {
            How::End(_, cur) => {
                if r.nums.iter().fold(false, |any, x| any | x.is_nan()) {
                    return false;
                }
                let row = |i: usize| match h.sparse {
                    true => h.picks.get(i).map_or(0, |p| *p as usize),
                    false => i,
                };
                let turn = lanes.saturating_sub(1);
                for (i, c) in h.cell.iter().enumerate() {
                    if r.st.get(i).is_some_and(|s| s & BLANK != 0) {
                        continue;
                    }
                    let place = (*c as usize).wrapping_mul(lanes).wrapping_add(i & turn);
                    let v = match cur {
                        true => (r.units.get(i).copied().unwrap_or(0), 0.0),
                        false => (0, r.nums.get(i).copied().unwrap_or(0.0)),
                    };
                    if let Some(s) = slots.get_mut(place) {
                        s.keep(sums.how, v, h.from.wrapping_add(row(i)) as u64);
                    }
                }
            }
            How::Counted => add_all(slots, at, &h.cell, lanes, |_, _| {}),
            // (their sum may pass 64 bits: [`Slot::whole`])
            How::Units | How::Whole if sums.wide && (sums.long || sums.how == How::Units) => {
                add_all(slots, at, &r.units, lanes, |s, n| {
                    s.units = s.units.wrapping_add(n);
                    s.sum += n as f64;
                })
            }
            How::Units | How::Whole if sums.long || sums.how == How::Units => {
                add_all(slots, at, &r.units, lanes, |s, n| {
                    s.units = s.units.wrapping_add(n);
                })
            }
            How::Whole if !sums.wide => {
                let whole = &mut h.whole;
                scan::wide(
                    #[inline(always)]
                    || match sums.small {
                        true => one(&r.nums, whole, small_whole),
                        false => one(&r.nums, whole, |x| x as i64),
                    },
                );
                add_all(slots, at, whole, lanes, |s, n| {
                    s.units = s.units.wrapping_add(n);
                });
            }
            _ => add_all(slots, at, &r.nums, lanes, |s, x| {
                s.units = s.units.wrapping_add(x as i64);
                s.sum += x;
            }),
        }
        true
    }

    /// Adds the same cells of other rows.
    fn merge(&mut self, mut other: Adder, wide: bool) {
        if let (Some(a), Some(b)) = (&mut self.doubles, &mut other.doubles) {
            a.merge(b);
        }
        if let (Some(a), Some(b)) = (&mut self.squares, &mut other.squares) {
            a.merge(b);
        }
        if let Some(how) = self.end {
            for (a, b) in self.slots.iter_mut().zip(&other.slots) {
                a.end_with(b, how);
            }
            return;
        }
        for (a, b) in self.slots.iter_mut().zip(&other.slots) {
            a.units = a.units.wrapping_add(b.units);
            a.count = a.count.wrapping_add(b.count);
            a.numbers = a.numbers.wrapping_add(b.numbers);
            if wide {
                a.sum += b.sum;
            }
        }
    }
}

#[cfg(test)]
thread_local! {
    /// The path turned off, for the tests, and the iterators it computed.
    static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Turns the path off (`true`) or on, on this thread (tests).
#[cfg(test)]
pub(in crate::preview::general) fn set_vectors_off(off: bool) {
    OFF.with(|o| o.set(off));
}

/// Iterators computed this way so far on this thread.
#[cfg(test)]
pub(in crate::preview::general) fn vector_hits() -> usize {
    HITS.with(std::cell::Cell::get)
}

pub(super) fn hit() {
    #[cfg(test)]
    HITS.with(|h| h.set(h.get() + 1));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_numbers_are_told_by_the_bits_of_a_sum() {
        let most = (1i64 << 51) - 1;
        for n in [0, 1, -1, 2, -7, 1_000_000_007, -4_999_999_999, most, -most] {
            assert_eq!(small_whole(n as f64), n);
        }
        assert_eq!(small_whole(-0.0), 0);
    }
}
