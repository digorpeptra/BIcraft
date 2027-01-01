//! Blocks of a row expression made of `+`, `-` and `*` over columns of numbers and of Currency, of `/` over
//! numbers, of comparisons, `&&`, `||`, `NOT`, `IF`, `ISBLANK` and `COALESCE` over them, and of constants: every
//! value of an operation is a decimal number, a Currency amount or a truth, whatever the row, so
//! that a block is an array of machine values and not of values that each say what they are
//! (`docs/dev/engine.md`, "Expressions computed by blocks").
//!
//! What it gives is what the operations of [`super`] give. A block with a result that is not surely so (a
//! whole number a double may not hold, an amount too large) is not computed here.
//!
//! Role: evaluate dax-expression row (fast-path)

use super::super::super::currency::{self, Kind};
use super::super::super::whole;
use super::{Ar, BLANK_BITS, BLANK_UNITS, Cmp, Op, P, Program, Table, small, times};

/// Most values of a column that are looked at to know whether a condition on it only gives truths.
const MAX_TRUTHS: usize = 1 << 16;

/// The values of an operation in the rows of a block: a blank number is the NaN of [`BLANK_BITS`], a blank
/// amount [`BLANK_UNITS`], a blank truth false.
#[derive(Debug)]
pub(super) enum Reg {
    Num(Vec<f64>),
    Cur(Vec<i64>),
    Truth(Vec<bool>),
}

/// The kind of a [`Reg`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Of {
    Num,
    Cur,
    Truth,
}

pub(super) fn is_blank(x: f64) -> bool {
    x.to_bits() == BLANK_BITS
}

/// The operations of a program, each known to give values of one kind.
pub(super) struct Typed(Vec<Of>);

impl Typed {
    /// `None`: `p` has another operation, or one whose sides do not make its type plain.
    pub(super) fn of(p: &Program) -> Option<Typed> {
        let mut kinds: Vec<Of> = Vec::with_capacity(p.ops.len());
        for op in &p.ops {
            let is = |at: usize| kinds.get(at).copied();
            let truths = |at: &[usize]| at.iter().all(|a| is(*a) == Some(Of::Truth));
            let value = |at: usize| is(at).filter(|k| *k != Of::Truth);
            let blank = |at: usize| matches!(p.ops.get(at), Some(Op::Const(P::Blank)));
            let kind = match *op {
                Op::Leaf(l) => match &*p.leaves.get(l)?.vals {
                    Table::Flat(f) if f.date => return None,
                    Table::Flat(f) if f.cur => Of::Cur,
                    Table::Held(h) if h.cur => Of::Cur,
                    Table::Flat(_) | Table::Rows(..) | Table::Held(_) => Of::Num,
                    Table::Any(v) => {
                        let truth = |p: &P| matches!(p, P::Bool(_) | P::Blank);
                        (v.len() <= MAX_TRUTHS && v.iter().all(truth)).then_some(Of::Truth)?
                    }
                },
                Op::Const(P::Num(x)) if !is_blank(x) => Of::Num,
                Op::Const(P::Cur(n)) if n != BLANK_UNITS => Of::Cur,
                Op::Const(P::Blank) => Of::Num,
                Op::After(_, b) => is(b)?,
                Op::Arith(Ar::Mul, a, b, _) if value(a)? != value(b)? => Of::Cur,
                Op::Arith(Ar::Mul, ..) => Of::Num,
                Op::Arith(Ar::Div, a, b, _) => (is(a)? == Of::Num && is(b)? == Of::Num).then_some(Of::Num)?,
                Op::Arith(Ar::Add | Ar::Sub, a, b, (l, r)) => {
                    // (a blank beside an amount is one of its type, or a decimal number; the blanks of a
                    // Currency column without a value are held as numbers, and make amounts)
                    let of = value(a)?;
                    let other = if of == Of::Num { Kind::Currency } else { Kind::Real };
                    let plain = [l, r].iter().all(|k| *k != Some(other) && *k != Some(Kind::Date));
                    (of == is(b)? && plain).then_some(of)?
                }
                // (`==` tells a blank from 0)
                Op::Cmp(op, a, b) if !matches!(op, Cmp::StrictEq) => {
                    value(a).and(value(b)).map(|_| Of::Truth)?
                }
                Op::And(a, b) | Op::Or(a, b) | Op::BothAnd(a, b) => truths(&[a, b]).then_some(Of::Truth)?,
                Op::Not(a) => truths(&[a]).then_some(Of::Truth)?,
                Op::IsBlank(a) => value(a).map(|_| Of::Truth)?,
                Op::If(c, a, b) if truths(&[c]) => match (value(a)?, value(b)?) {
                    (x, y) if x == y || blank(b) => x,
                    (_, y) if blank(a) => y,
                    _ => return None,
                },
                Op::As(true, a) => value(a).map(|_| Of::Cur)?,
                Op::As(false, a) => value(a).map(|_| Of::Num)?,
                Op::Coalesce(a, b) => value(a).filter(|k| is(b) == Some(*k))?,
                _ => return None,
            };
            kinds.push(kind);
        }
        Some(Typed(kinds))
    }

    /// Whether its values are truths, in every row.
    pub(super) fn gives_truths(&self) -> bool {
        self.0.last() == Some(&Of::Truth)
    }

    /// Computes the `k` rows of `codes` (by column: a block's rows, in their order) in `regs`, the last of which holds the values;
    /// `false`: not here.
    pub(super) fn run(&self, p: &Program, k: usize, codes: &[Vec<u32>], regs: &mut Vec<Reg>) -> bool {
        regs.resize_with(p.ops.len(), || Reg::Num(Vec::new()));
        for ((i, op), of) in p.ops.iter().enumerate().zip(&self.0) {
            let Some((done, [out, ..])) = regs.split_at_mut_checked(i) else {
                return false;
            };
            match (of, &*out) {
                (Of::Num, Reg::Num(_)) | (Of::Cur, Reg::Cur(_)) | (Of::Truth, Reg::Truth(_)) => {}
                (Of::Num, _) => *out = Reg::Num(Vec::with_capacity(k)),
                (Of::Cur, _) => *out = Reg::Cur(Vec::with_capacity(k)),
                (Of::Truth, _) => *out = Reg::Truth(Vec::with_capacity(k)),
            }
            if !step(p, *op, k, codes, done, out) {
                return false;
            }
        }
        true
    }
}

/// `f` of each pair, unless one gives none.
fn pairs<A: Copy, B: Copy, T: Default>(
    a: &[A],
    b: &[B],
    out: &mut Vec<T>,
    f: impl Fn(A, B) -> (T, bool),
) -> bool {
    let mut sure = true;
    out.extend(a.iter().zip(b).map(|(a, b)| {
        let (v, ok) = f(*a, *b);
        sure &= ok;
        v
    }));
    sure
}

/// `f` of the numbers a comparison takes the values of `a` and `b` for.
fn compared(a: &Reg, b: &Reg, out: &mut Vec<bool>, f: impl Fn(f64, f64) -> bool) -> bool {
    let num = |x: &f64| if is_blank(*x) { 0.0 } else { *x };
    let cur = |n: &i64| {
        if *n == BLANK_UNITS {
            0.0
        } else {
            currency::to_f64(*n)
        }
    };
    match (a, b) {
        (Reg::Num(a), Reg::Num(b)) => out.extend(a.iter().zip(b).map(|(x, y)| f(num(x), num(y)))),
        (Reg::Num(a), Reg::Cur(b)) => out.extend(a.iter().zip(b).map(|(x, y)| f(num(x), cur(y)))),
        (Reg::Cur(a), Reg::Num(b)) => out.extend(a.iter().zip(b).map(|(x, y)| f(cur(x), num(y)))),
        // (two amounts by their ten-thousandths: a double does not tell the largest apart)
        (Reg::Cur(a), Reg::Cur(b)) => {
            let units = |n: &i64| if *n == BLANK_UNITS { 0 } else { *n };
            out.extend(a.iter().zip(b).map(|(x, y)| {
                let order = units(x).cmp(&units(y)) as i8;
                f(f64::from(order), 0.0)
            }));
        }
        _ => return false,
    }
    true
}

/// The value of `a` where `c` holds, else that of `b`; a side of no value (a constant blank) gives `blank`.
fn chosen<T: Copy>(c: &[bool], a: Option<&[T]>, b: Option<&[T]>, blank: T, out: &mut Vec<T>) {
    match (a, b) {
        (Some(a), Some(b)) => {
            let sides = a.iter().zip(b);
            out.extend(c.iter().zip(sides).map(|(c, (a, b))| if *c { *a } else { *b }));
        }
        (Some(a), None) => out.extend(c.iter().zip(a).map(|(c, a)| if *c { *a } else { blank })),
        (None, Some(b)) => out.extend(c.iter().zip(b).map(|(c, b)| if *c { blank } else { *b })),
        (None, None) => out.resize(c.len(), blank),
    }
}

fn step(p: &Program, op: Op, k: usize, codes: &[Vec<u32>], done: &[Reg], out: &mut Reg) -> bool {
    let blank = f64::from_bits(BLANK_BITS);
    match out {
        Reg::Num(v) => v.clear(),
        Reg::Cur(v) => v.clear(),
        Reg::Truth(v) => v.clear(),
    }
    match (op, out) {
        (Op::Leaf(l), out) => {
            let Some(l) = p.leaves.get(l) else { return false };
            let codes = codes.get(l.col).map_or(&[][..], Vec::as_slice);
            match (&*l.vals, out) {
                (Table::Flat(f), Reg::Num(out)) => {
                    let of = |c: &u32| f.bits.get(*c as usize).copied().unwrap_or(BLANK_BITS);
                    out.extend(codes.iter().map(|c| f64::from_bits(of(c))));
                }
                (Table::Flat(f), Reg::Cur(out)) => {
                    let of = |c: &u32| f.bits.get(*c as usize).copied().map(u64::cast_signed);
                    out.extend(codes.iter().map(|c| of(c).unwrap_or(BLANK_UNITS)));
                }
                (Table::Rows(vals, _), Reg::Num(out)) => {
                    let vals = vals.by_rows();
                    // (a block's rows ascend, none twice: as many as from the first to the last are all of them)
                    if let [first, .., last] = codes
                        && (last.wrapping_sub(*first) as usize) == codes.len().wrapping_sub(1)
                        && let Some(vals) = vals.get(*first as usize..=*last as usize)
                    {
                        let of = |x: &f64| bicraft_scan::RealValues::present(*x).unwrap_or(blank);
                        out.extend(vals.iter().map(of));
                        return true;
                    }
                    let of = |r: &u32| {
                        vals.get(*r as usize)
                            .copied()
                            .and_then(bicraft_scan::RealValues::present)
                    };
                    out.extend(codes.iter().map(|r| of(r).unwrap_or(blank)));
                }
                (Table::Held(h), out) => {
                    let mut ids = Vec::new();
                    h.ids(codes, &mut ids);
                    let numbers = ids.iter().map(|id| h.of.number(*id));
                    match out {
                        Reg::Num(out) => out.extend(numbers.map(|n| n.map_or(blank, |n| n as f64))),
                        Reg::Cur(out) => out.extend(numbers.map(|n| n.unwrap_or(BLANK_UNITS))),
                        Reg::Truth(_) => return false,
                    }
                }
                (Table::Any(vals), Reg::Truth(out)) => {
                    let of = |c: &u32| matches!(vals.get(*c as usize), Some(P::Bool(true)));
                    out.extend(codes.iter().map(of));
                }
                _ => return false,
            }
            true
        }
        (Op::Const(P::Blank), Reg::Num(out)) => {
            out.resize(k, blank);
            true
        }
        (Op::Const(P::Num(x)), Reg::Num(out)) => {
            out.resize(k, x);
            true
        }
        (Op::Const(P::Cur(n)), Reg::Cur(out)) => {
            out.resize(k, n);
            true
        }
        (Op::After(_, b), out) => match (done.get(b), out) {
            (Some(Reg::Num(b)), Reg::Num(out)) => {
                out.extend_from_slice(b);
                true
            }
            (Some(Reg::Cur(b)), Reg::Cur(out)) => {
                out.extend_from_slice(b);
                true
            }
            (Some(Reg::Truth(b)), Reg::Truth(out)) => {
                out.extend_from_slice(b);
                true
            }
            _ => false,
        },
        (Op::As(_, a), out) => match (done.get(a), out) {
            (Some(Reg::Num(a)), Reg::Num(out)) => {
                out.extend_from_slice(a);
                true
            }
            (Some(Reg::Cur(a)), Reg::Cur(out)) => {
                out.extend_from_slice(a);
                true
            }
            (Some(Reg::Cur(a)), Reg::Num(out)) => {
                out.extend(a.iter().map(|n| {
                    if *n == BLANK_UNITS {
                        blank
                    } else {
                        currency::to_f64(*n)
                    }
                }));
                true
            }
            // (a whole number whose units a double holds; another is left to the values one by one)
            (Some(Reg::Num(a)), Reg::Cur(out)) => {
                let mut sure = true;
                out.extend(a.iter().map(|x| {
                    let held = x.fract() == 0.0 && x.abs() < 1.0e11;
                    sure &= held || is_blank(*x);
                    if is_blank(*x) {
                        BLANK_UNITS
                    } else {
                        (*x * currency::SCALE) as i64
                    }
                }));
                sure
            }
            _ => false,
        },
        (Op::Cmp(op, a, b), Reg::Truth(out)) => {
            let (Some(a), Some(b)) = (done.get(a), done.get(b)) else {
                return false;
            };
            // (what is no number is neither less, nor greater, nor equal: [`super::compare`])
            match op {
                Cmp::Eq => compared(a, b, out, |x, y| x == y),
                Cmp::Ne => compared(a, b, out, |x, y| x != y),
                Cmp::Lt => compared(a, b, out, |x, y| x < y),
                Cmp::Le => compared(a, b, out, |x, y| x <= y),
                Cmp::Gt => compared(a, b, out, |x, y| x > y),
                Cmp::Ge => compared(a, b, out, |x, y| x >= y),
                Cmp::StrictEq => false,
            }
        }
        (Op::And(a, b) | Op::BothAnd(a, b) | Op::Or(a, b), Reg::Truth(out)) => {
            let (Some(Reg::Truth(a)), Some(Reg::Truth(b))) = (done.get(a), done.get(b)) else {
                return false;
            };
            let two = a.iter().zip(b);
            match op {
                Op::Or(..) => out.extend(two.map(|(a, b)| *a | *b)),
                _ => out.extend(two.map(|(a, b)| *a & *b)),
            }
            true
        }
        (Op::Not(a), Reg::Truth(out)) => match done.get(a) {
            Some(Reg::Truth(a)) => {
                out.extend(a.iter().map(|x| !x));
                true
            }
            _ => false,
        },
        (Op::IsBlank(a), Reg::Truth(out)) => {
            match done.get(a) {
                Some(Reg::Num(a)) => out.extend(a.iter().map(|x| is_blank(*x))),
                Some(Reg::Cur(a)) => out.extend(a.iter().map(|n| *n == BLANK_UNITS)),
                _ => return false,
            }
            true
        }
        (Op::If(c, a, b), out) => {
            let Some(Reg::Truth(c)) = done.get(c) else {
                return false;
            };
            match out {
                Reg::Num(out) => {
                    let of = |at| match done.get(at) {
                        Some(Reg::Num(v)) => Some(v.as_slice()),
                        _ => None,
                    };
                    chosen(c, of(a), of(b), blank, out);
                }
                // (a side of numbers is a constant blank: [`Typed::of`])
                Reg::Cur(out) => {
                    let of = |at| match done.get(at) {
                        Some(Reg::Cur(v)) => Some(v.as_slice()),
                        _ => None,
                    };
                    chosen(c, of(a), of(b), BLANK_UNITS, out);
                }
                Reg::Truth(_) => return false,
            }
            true
        }
        (Op::Coalesce(a, b), out) => match (done.get(a), done.get(b), out) {
            (Some(Reg::Num(a)), Some(Reg::Num(b)), Reg::Num(out)) => {
                out.extend(a.iter().zip(b).map(|(a, b)| if is_blank(*a) { *b } else { *a }));
                true
            }
            (Some(Reg::Cur(a)), Some(Reg::Cur(b)), Reg::Cur(out)) => {
                let two = a.iter().zip(b);
                out.extend(two.map(|(a, b)| if *a == BLANK_UNITS { *b } else { *a }));
                true
            }
            _ => false,
        },
        (Op::Arith(op, a, b, _), out) => match (op, done.get(a), done.get(b), out) {
            (Ar::Mul, Some(Reg::Num(a)), Some(Reg::Num(b)), Reg::Num(out)) => pairs(a, b, out, |x, y| {
                let r = x * y;
                match is_blank(x) || is_blank(y) {
                    true => (blank, true),
                    false => (r, !whole::is_past(r)),
                }
            }),
            // (a blank divided is one, and divides as 0)
            (Ar::Div, Some(Reg::Num(a)), Some(Reg::Num(b)), Reg::Num(out)) => pairs(a, b, out, |x, y| {
                let by = if is_blank(y) { 0.0 } else { y };
                (if is_blank(x) { blank } else { x / by }, true)
            }),
            // (two amounts make a decimal number)
            (Ar::Mul, Some(Reg::Cur(a)), Some(Reg::Cur(b)), Reg::Num(out)) => {
                pairs(a, b, out, |x, y| match x == BLANK_UNITS || y == BLANK_UNITS {
                    true => (blank, true),
                    false => (currency::to_f64(x) * currency::to_f64(y), true),
                })
            }
            (Ar::Mul, Some(Reg::Cur(a)), Some(Reg::Num(b)), Reg::Cur(out)) => pairs(a, b, out, scaled),
            (Ar::Mul, Some(Reg::Num(a)), Some(Reg::Cur(b)), Reg::Cur(out)) => {
                pairs(a, b, out, |x, y| scaled(y, x))
            }
            (Ar::Add | Ar::Sub, Some(Reg::Num(a)), Some(Reg::Num(b)), Reg::Num(out)) => {
                let sign = if matches!(op, Ar::Sub) { -1.0 } else { 1.0 };
                pairs(a, b, out, |x, y| {
                    if is_blank(x) && is_blank(y) {
                        return (blank, true);
                    }
                    let or_zero = |x: f64| if is_blank(x) { 0.0 } else { x };
                    let r = or_zero(x) + sign * or_zero(y);
                    (r, !whole::is_past(r))
                })
            }
            (Ar::Add | Ar::Sub, Some(Reg::Cur(a)), Some(Reg::Cur(b)), Reg::Cur(out)) => {
                let sign = if matches!(op, Ar::Sub) { -1 } else { 1 };
                pairs(a, b, out, |x, y| {
                    if x == BLANK_UNITS && y == BLANK_UNITS {
                        return (BLANK_UNITS, true);
                    }
                    let or_zero = |n: i64| if n == BLANK_UNITS { 0 } else { n };
                    let (x, y) = (or_zero(x), or_zero(y));
                    (x.wrapping_add(y.wrapping_mul(sign)), small(x) && small(y))
                })
            }
            _ => false,
        },
        _ => false,
    }
}

/// The amount `n` times `y`.
fn scaled(n: i64, y: f64) -> (i64, bool) {
    if n == BLANK_UNITS || is_blank(y) {
        return (BLANK_UNITS, true);
    }
    match times(n, y).filter(|_| small(n)) {
        Some(r) => (r, true),
        None => (0, false),
    }
}
