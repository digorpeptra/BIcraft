//! The functions of numbers, amounts and dates on vectors of one type (`docs/dev/column-store.md`, "Expressions computed by
//! blocks"): `ROUND`, `INT`, `MOD`, `POWER`, `MIN` and `MAX` of two values, arithmetic on dates and their parts, `==`.
//!
//! Role: evaluate function vector (fast-path)
//!
//! Each gives in a row what the evaluator's function gives. The usual ones are a loop over an array; the others
//! ([`Fun::One`], [`Fun::Two`]) are that function itself, a row at a time, between operations that stay on arrays.

use super::super::super::super::currency::{self, Kind};
use super::super::super::super::{
    INTERVALS, double_to_places, month_index, quarter_index, round, shift_month, text, whole, ymd,
};
use super::super::super::V;
use super::super::{One, Op, P, Program, Sides, Two};
use super::{Ar, BLANK, Do, FAILED, HELD, Kd, ROUNDED, Reg, Ty, Typed, cleared, one, two};
use whole::Round;

/// The days a date may fall on, either side of 1899-12-30.
const DAYS: f64 = 3_000_000.0;

/// A function of the values of a row.
#[derive(Debug, Clone, Copy)]
pub(super) enum Fun {
    Sqrt,
    /// The whole number below, of a number or (`true`) an amount.
    Int(bool),
    Sign,
    /// The rest of a division, of the sign of what divides.
    Mod,
    /// The whole part of a division.
    Quotient,
    /// To so many decimals, of a number or (`true`) an amount.
    Places(Round, i32, bool),
    /// The least (`true`) or the greatest of two numbers, or of two amounts.
    Least(bool, bool),
    /// `POWER`, and `^` (`true`), which gives what is no number too.
    Power(bool),
    Year,
    Month,
    Day,
    Quarter,
    /// The seconds into the day, over the first, without the second's whole times.
    Clock(i64, i64, bool),
    /// The boundaries of an interval of [`INTERVALS`] between two dates.
    Between(&'static str),
    /// `==`: a blank is equal to a blank alone.
    Same,
    /// The evaluator's own, of one value or two.
    One(&'static str, One),
    Two(&'static str, Two),
}

/// What the values of an operation are, before any is made.
fn numbers(whole: bool, most: f64) -> Ty {
    Ty::num(whole, most, true)
}

impl Typed {
    /// The operation `op` of `p`, a function of the registers `a` and `b`; `None`: not here.
    pub(super) fn function(&mut self, p: &Program, op: Op, (a, b): (usize, usize)) -> Option<usize> {
        let (ta, tb) = (self.ty(a)?, self.ty(b)?);
        let value = |ty: Ty| matches!(ty.kd, Kd::Num | Kd::Cur | Kd::Date);
        // (an amount that no double holds is computed as units, a row at a time)
        let plain = |ty: Ty| value(ty) && (ty.kd != Kd::Cur || ty.most <= ROUNDED);
        // (no digits are those of 0: `TRUNC(x)`)
        let rounds = matches!(op, Op::Round(..) | Op::Two("TRUNC" | "ROUNDUP" | "ROUNDDOWN", ..));
        let b = if rounds && tb.kd == Kd::Null { a } else { b };
        if !plain(ta) || !plain(self.ty(b)?) {
            return None;
        }
        let cur = ta.kd == Kd::Cur;
        // (the same digits in every row)
        let digits = |at: usize| match *p.ops.get(at)? {
            Op::Const(P::Blank) => Some(0),
            // (as [`super::super::super::super::to_places`] has them)
            Op::Const(P::Num(d)) => Some(d.clamp(-400.0, 400.0).trunc() as i32),
            _ => None,
        };
        let to_places = |how: Round, at: usize| {
            let d = digits(at)?;
            // (up, at most by a unit of the last place)
            let unit = 10f64.powi(d.saturating_neg().clamp(-400, 308));
            let ty = match cur {
                true => Ty::cur(ta.most + unit.max(1.0) * currency::SCALE, ta.st),
                false => Ty::num(ta.whole, ta.most * 2.0 + unit, ta.st),
            };
            (!cur || ty.most < HELD).then_some((Fun::Places(how, d, cur), ty))
        };
        let whole_below = |most: f64| numbers(true, most);
        // (the time of a number below 0 is not that of a date: `Moment::of_number`)
        let dated = ta.kd == Kd::Date;
        let (fun, ty, doubles) = match op {
            Op::Whole("INT", _) if cur => (Fun::Int(true), Ty::cur(ta.most + currency::SCALE, ta.st), false),
            Op::Whole("INT", _) => {
                let most = (ta.most + 1.0).min(whole::FROM as f64);
                (Fun::Int(false), Ty::num(true, most, ta.st), false)
            }
            Op::Whole("SIGN", _) => (Fun::Sign, Ty::num(true, 1.0, ta.st), true),
            Op::One("SQRT", ..) => (Fun::Sqrt, numbers(false, ta.most.max(1.0)), true),
            Op::One("YEAR", ..) => (Fun::Year, whole_below(1e4), true),
            Op::One("MONTH", ..) => (Fun::Month, whole_below(12.0), true),
            Op::One("DAY", ..) => (Fun::Day, whole_below(31.0), true),
            Op::One("QUARTER", ..) => (Fun::Quarter, whole_below(4.0), true),
            Op::One("HOUR", ..) => (Fun::Clock(3_600, 24, dated), Ty::num(true, 24.0, ta.st), true),
            Op::One("MINUTE", ..) => (Fun::Clock(60, 60, dated), Ty::num(true, 60.0, ta.st), true),
            Op::One("SECOND", ..) => (Fun::Clock(1, 60, dated), Ty::num(true, 60.0, ta.st), true),
            Op::One(name, f, _) => (Fun::One(name, f), numbers(false, f64::INFINITY), false),
            Op::Two("MOD", ..) if !cur => {
                let whole = ta.whole && tb.whole;
                (Fun::Mod, numbers(whole, self.double_most(tb) * 2.0), true)
            }
            Op::Two("POWER", ..) => (Fun::Power(false), numbers(false, f64::INFINITY), true),
            Op::Round(_, d) => match to_places(Round::Half, d) {
                Some((fun, ty)) => (fun, ty, false),
                None => (Fun::Two("ROUND", |_, v, d| round(v, d)), self.like(ta), false),
            },
            Op::Two("TRUNC", _, _, d) if let Some((fun, ty)) = to_places(Round::Down, d) => (fun, ty, false),
            Op::Two("ROUNDDOWN", _, _, d) if let Some((fun, ty)) = to_places(Round::Down, d) => {
                (fun, ty, false)
            }
            Op::Two("ROUNDUP", _, _, d) if let Some((fun, ty)) = to_places(Round::Up, d) => (fun, ty, false),
            Op::Two(unit, ..) if INTERVALS.contains(&unit) => {
                let a_day = match unit {
                    "SECOND" => 86_400.0,
                    "MINUTE" => 1_440.0,
                    "HOUR" => 24.0,
                    _ => 1.0,
                };
                // (between the first date there may be and the last)
                (Fun::Between(unit), numbers(true, DAYS * 2.0 * a_day + 1.0), true)
            }
            Op::Two(name @ ("EDATE" | "EOMONTH"), ..) => {
                let ty = Ty {
                    kd: Kd::Date,
                    ..numbers(false, DAYS * 2.0)
                };
                (Fun::Two(name, shift_month), ty, false)
            }
            Op::Two("QUOTIENT", ..) => {
                let most = (self.double_most(ta) + 1.0).min(whole::FROM as f64);
                (Fun::Quotient, whole_below(most), true)
            }
            Op::Two(name @ ("CEILING" | "FLOOR" | "ISO.CEILING" | "MROUND"), f, ..)
                if cur || tb.kd == Kd::Cur =>
            {
                (Fun::Two(name, f), Ty::cur(ROUNDED, true), false)
            }
            Op::Two(name @ ("MOD" | "TRUNC" | "ROUNDUP" | "ROUNDDOWN"), f, ..) => {
                (Fun::Two(name, f), self.like(ta), false)
            }
            Op::Two(name @ ("CEILING" | "FLOOR" | "ISO.CEILING" | "MROUND"), f, ..)
                if ta.whole && tb.whole =>
            {
                (Fun::Two(name, f), whole_below(whole::FROM as f64), false)
            }
            Op::Two(name, f, ..) => (Fun::Two(name, f), numbers(false, f64::INFINITY), false),
            Op::Extreme(least, _, _, of) => return self.extreme(least, (a, b), of),
            Op::Arith(Ar::Pow, ..) => (
                Fun::Power(true),
                Ty::num(false, f64::INFINITY, ta.st || tb.st),
                true,
            ),
            _ => return None,
        };
        let (a, b) = match doubles {
            true => (self.double(a)?, self.double(b)?),
            false => (a, b),
        };
        self.fun(fun, (a, b), ty)
    }

    fn fun(&mut self, f: Fun, (a, b): (usize, usize), ty: Ty) -> Option<usize> {
        let (ka, kb) = (self.ty(a)?.kd, self.ty(b)?.kd);
        Some(self.push(Do::Fun(f, (a, ka), (b, kb)), ty))
    }

    /// `a op b`, one of which is a date; `of`: the types of their expressions.
    pub(super) fn dated(&mut self, op: Ar, (a, b): (usize, usize), of: Sides) -> Option<usize> {
        let (ta, tb) = (self.ty(a)?, self.ty(b)?);
        let date = |ty: Ty| ty.kd == Kd::Date;
        // (a blank date beside an amount is a date by its type alone)
        let told = (!date(ta) || of.0 == Some(Kind::Date)) && (!date(tb) || of.1 == Some(Kind::Date));
        let amount = ta.kd == Kd::Cur || tb.kd == Kd::Cur;
        let (x, y) = (self.or_blank(a)?, self.or_blank(b)?);
        let st = ta.st || tb.st;
        let most = (self.ty(x)?.most, self.ty(y)?.most);
        let (of, ty) = match op {
            Ar::Add | Ar::Sub if told || !amount => {
                let add = matches!(op, Ar::Add);
                // (an interval since another date is a date too, but for a number that a date is taken from)
                let kd = if add || date(ta) { Kd::Date } else { Kd::Num };
                let ty = Ty {
                    kd,
                    ..Ty::num(false, most.0 + most.1, st)
                };
                (
                    if add {
                        Do::Add(x, y, false)
                    } else {
                        Do::Sub(x, y, false)
                    },
                    ty,
                )
            }
            Ar::Mul if !amount => (Do::Mul(x, y, false), Ty::num(false, most.0 * most.1, st)),
            Ar::Div => {
                // (an amount over 0 is an error, and no infinite number)
                let fails = ta.kd == Kd::Cur;
                (Do::Over(x, y, fails), Ty::num(false, f64::INFINITY, st || fails))
            }
            _ => return None,
        };
        Some(self.push(of, ty))
    }

    /// The register `at` as doubles, or the blank it is.
    fn or_blank(&mut self, at: usize) -> Option<usize> {
        match self.ty(at)?.kd {
            Kd::Null => Some(at),
            _ => self.double(at),
        }
    }

    /// The largest magnitude of a register as doubles.
    fn double_most(&self, ty: Ty) -> f64 {
        match ty.kd {
            Kd::Cur => ty.most / currency::SCALE,
            _ => ty.most,
        }
    }

    /// An amount of an amount, a number of a number.
    fn like(&self, ty: Ty) -> Ty {
        match ty.kd {
            Kd::Cur => Ty::cur(ROUNDED, true),
            _ => numbers(false, f64::INFINITY),
        }
    }

    /// The least or the greatest of two values, as `least_or_greatest` types them by the kinds `of` of their expressions.
    fn extreme(&mut self, least: bool, (a, b): (usize, usize), of: Sides) -> Option<usize> {
        let (ta, tb) = (self.ty(a)?, self.ty(b)?);
        let whole = ta.whole && tb.whole;
        let both = |most: f64| Ty {
            kd: Kd::Num,
            whole,
            most,
            st: ta.st || tb.st,
        };
        let amount = |k: Option<Kind>| k == Some(Kind::Currency);
        let real = |k: Option<Kind>| matches!(k, Some(Kind::Real | Kind::Date));
        let int = |ty: Ty, k: Option<Kind>| ty.kd == Kd::Cur || ty.whole && k == Some(Kind::Int);
        Some(match (ta.kd, tb.kd) {
            // (an amount of blanks alone is held as a number)
            (Kd::Num, Kd::Num) if !amount(of.0) && !amount(of.1) => {
                self.fun(Fun::Least(least, false), (a, b), both(ta.most.max(tb.most)))?
            }
            // (a date in every row, or a number beside a blank one)
            (Kd::Date, Kd::Date) => {
                let ty = Ty {
                    kd: Kd::Date,
                    ..both(ta.most.max(tb.most))
                };
                self.fun(Fun::Least(least, false), (a, b), ty)?
            }
            (Kd::Cur, Kd::Cur) | (Kd::Cur, Kd::Num) | (Kd::Num, Kd::Cur)
                if int(ta, of.0) && int(tb, of.1) =>
            {
                let (a, b) = (self.units(a)?, self.units(b)?);
                let most = self.ty(a)?.most.max(self.ty(b)?.most);
                let ty = Ty::cur(most, ta.st || tb.st);
                self.fun(Fun::Least(least, true), (a, b), ty)?
            }
            (Kd::Cur, Kd::Num) if real(of.1) => self.extreme_of_doubles(least, (a, b), ta.st || tb.st)?,
            (Kd::Num, Kd::Cur) if real(of.0) => self.extreme_of_doubles(least, (a, b), ta.st || tb.st)?,
            _ => return None,
        })
    }

    fn extreme_of_doubles(&mut self, least: bool, (a, b): (usize, usize), st: bool) -> Option<usize> {
        let (a, b) = (self.double(a)?, self.double(b)?);
        let most = self.ty(a)?.most.max(self.ty(b)?.most);
        self.fun(Fun::Least(least, false), (a, b), Ty::num(false, most, st))
    }

    /// The register `at` of amounts or whole numbers as units.
    fn units(&mut self, at: usize) -> Option<usize> {
        let ty = self.ty(at)?;
        match ty.kd {
            Kd::Cur => Some(at),
            Kd::Num if ty.whole && ty.most * currency::SCALE < HELD => {
                Some(self.push(Do::Units(at), Ty::cur(ty.most * currency::SCALE, ty.st)))
            }
            _ => None,
        }
    }

    /// `a == b`.
    pub(super) fn same(&mut self, a: usize, b: usize) -> Option<usize> {
        let known = |ty: Ty| match ty.kd {
            Kd::Num | Kd::Date => true,
            Kd::Cur => ty.most <= ROUNDED,
            _ => false,
        };
        let (ta, tb) = (self.ty(a)?, self.ty(b)?);
        if !known(ta) || !known(tb) {
            return None;
        }
        let (a, b) = (self.double(a)?, self.double(b)?);
        self.fun(Fun::Same, (a, b), Ty::flag(ta.st || tb.st))
    }
}

/// The state of a result blank where `a` is, failed where a side is or `fails` says so.
#[inline(always)]
fn blank_as(a: &Reg, b: Option<&Reg>, out: &mut Reg) {
    // (`out.st` holds what failed)
    for (s, a) in out.st.iter_mut().zip(&a.st) {
        *s = if *s & FAILED != 0 { FAILED } else { *a };
    }
    for (s, b) in out.st.iter_mut().zip(b.map_or(&[][..], |b| &b.st)) {
        *s = if *b & FAILED != 0 { FAILED } else { *s };
    }
}

/// What failed by the values of `a` alone, in the state of `out`.
#[inline(always)]
fn failing(a: &[f64], out: &mut Reg, f: impl Fn(f64) -> bool) {
    one(a, &mut out.st, |x| if f(x) { FAILED } else { 0 });
}

#[inline(always)]
fn no_day(x: f64) -> bool {
    x.is_nan() || x.abs() >= DAYS
}

/// The value of row `i` of `r`, of the kind `kd`; `None`: it failed.
fn value(r: &Reg, kd: Kd, i: usize) -> Option<V> {
    let st = r.st.get(i).copied().unwrap_or(0);
    if st & FAILED != 0 {
        return None;
    }
    if st & BLANK != 0 {
        return Some(V::Blank);
    }
    let num = r.nums.get(i).copied();
    Some(match kd {
        Kd::Cur => V::Cur(r.units.get(i).copied()?),
        Kd::Date => V::Date(num?),
        _ => V::Num(num?),
    })
}

/// Writes what `f` gives for each of `k` rows; `false`: a value of another kind than `kd`, or too large.
fn each(ty: Ty, k: usize, out: &mut Reg, f: impl Fn(usize) -> Option<V>) -> bool {
    let kd = ty.kd;
    out.st.clear();
    out.nums.clear();
    out.units.clear();
    let mut held = true;
    for i in 0..k {
        let (mut x, mut n, mut st) = (0.0, 0, 0);
        match (f(i), kd) {
            (None, _) => st = FAILED,
            (Some(V::Blank), _) => st = BLANK,
            (Some(V::Num(v)), Kd::Num) | (Some(V::Date(v)), Kd::Date) => {
                x = v;
                held &= !ty.whole || whole::of_f64(v).is_some();
            }
            (Some(V::Cur(v)), Kd::Cur) => {
                n = v;
                held &= (v as f64).abs() < ROUNDED;
            }
            _ => held = false,
        }
        out.st.push(st);
        if kd == Kd::Cur {
            out.units.push(n);
        } else {
            out.nums.push(x);
        }
    }
    held
}

/// `x`, units, to a multiple of `unit`.
#[inline(always)]
pub(in crate::preview::general) fn units_to(n: i64, unit: i64, how: Round) -> i64 {
    let rest = n % unit;
    let down = n.wrapping_sub(rest);
    let away = match how {
        Round::Half => rest.wrapping_abs() >= unit - rest.wrapping_abs(),
        Round::Up => rest != 0,
        Round::Down => false,
    };
    if away {
        down.wrapping_add(unit.wrapping_mul(n.signum()))
    } else {
        down
    }
}

/// The numbers `a` to `d` decimals, as `double_to_places` has them.
#[inline(always)]
pub(in crate::preview::general) fn places(a: &[f64], d: i32, how: Round, out: &mut Vec<f64>) {
    let unit = 10f64.powi(d.saturating_abs());
    let (up, held) = (d >= 0, unit.is_finite());
    let near = |x: f64| {
        let scaled = if up { x * unit } else { x / unit };
        (
            scaled,
            if up {
                scaled.round() / unit
            } else {
                scaled.round() * unit
            },
        )
    };
    // (half away from zero by the digits it is written with: those next to a half are told one by one)
    if held && how == Round::Half {
        one(a, out, |x| near(x).1);
        let odd = |x: f64| {
            let (s, _) = near(x);
            let short = 0.5 - (s - s.trunc()).abs();
            // (too large, or no number)
            s.is_nan() || s.abs() >= whole::FROM as f64 || (short > 0.0) & (short <= s.abs() * 5.0e-15)
        };
        if a.iter().fold(false, |any, x| any | odd(*x)) {
            for (o, x) in out.iter_mut().zip(a).filter(|(_, x)| odd(**x)) {
                *o = double_to_places(*x, d, how);
            }
        }
        return;
    }
    if held && how == Round::Down {
        one(a, out, |x| {
            let (s, near) = near(x);
            let cut = if up { s.trunc() / unit } else { s.trunc() * unit };
            if near == x { near } else { cut }
        });
        let large = |x: &f64| {
            let (s, _) = near(*x);
            s.is_nan() || s.abs() >= whole::FROM as f64
        };
        if a.iter().fold(false, |any, x| any | large(x)) {
            one(a, out, |x| double_to_places(x, d, how));
        }
        return;
    }
    one(a, out, |x| double_to_places(x, d, how));
}

/// The function `f` of the registers `a` and `b` in `k` rows; `false`: a result its array may not hold.
#[inline(always)]
pub(super) fn step(
    f: Fun,
    ty: Ty,
    k: usize,
    (a, ka): (&Reg, Kd),
    (b, kb): (&Reg, Kd),
    out: &mut Reg,
) -> bool {
    let whole_or_not = |v: &[f64]| v.iter().fold(true, |h, x| h & (x.abs() < whole::FROM as f64));
    let mut held = true;
    match f {
        Fun::Sqrt => {
            one(&a.nums, &mut out.nums, f64::sqrt);
            failing(&a.nums, out, |x| x < 0.0);
            blank_as(a, None, out);
        }
        Fun::Int(true) => {
            let scale = currency::SCALE as i64;
            one(&a.units, &mut out.units, |n| n.wrapping_sub(n.rem_euclid(scale)));
            out.st.clone_from(&a.st);
        }
        Fun::Int(false) => {
            one(&a.nums, &mut out.nums, f64::floor);
            out.st.clone_from(&a.st);
            held = whole_or_not(&out.nums);
        }
        Fun::Sign => {
            one(&a.nums, &mut out.nums, |x| {
                x.signum() * f64::from(u8::from(x != 0.0))
            });
            out.st.clone_from(&a.st);
            // (what is no number has no sign, and is no whole number)
            held = whole_or_not(&out.nums);
        }
        Fun::Mod => {
            two(&a.nums, &b.nums, &mut out.nums, |x, y| x - y * (x / y).floor());
            failing(&b.nums, out, |y| y == 0.0);
            blank_as(a, Some(b), out);
        }
        Fun::Quotient => {
            two(&a.nums, &b.nums, &mut out.nums, |x, y| (x / y).trunc());
            failing(&b.nums, out, |y| y == 0.0);
            // (that of a blank is one)
            blank_as(a, Some(b), out);
            cleared(&mut out.nums, &out.st);
            held = whole_or_not(&out.nums);
        }
        Fun::Places(how, d, true) => {
            match u32::try_from(4i32.saturating_sub(d)) {
                Ok(places @ 1..=18) => {
                    let unit = 10i64.pow(places);
                    one(&a.units, &mut out.units, |n| units_to(n, unit, how));
                }
                Ok(0) | Err(_) => one(&a.units, &mut out.units, |n| n),
                _ => return false,
            }
            out.st.clone_from(&a.st);
        }
        Fun::Places(how, d, false) => {
            places(&a.nums, d, how, &mut out.nums);
            out.st.clone_from(&a.st);
        }
        Fun::Least(least, units) => {
            match (units, least) {
                (true, true) => two(&a.units, &b.units, &mut out.units, i64::min),
                (true, false) => two(&a.units, &b.units, &mut out.units, i64::max),
                (false, true) => two(&a.nums, &b.nums, &mut out.nums, f64::min),
                (false, false) => two(&a.nums, &b.nums, &mut out.nums, f64::max),
            }
            out.st.clear();
            if ty.st {
                super::states(super::Sides::Every, &a.st, &b.st, &mut out.st, k);
            }
        }
        Fun::Power(any) => {
            two(&a.nums, &b.nums, &mut out.nums, f64::powf);
            if any && !ty.st {
                return true;
            }
            out.st.clear();
            out.st.extend(
                out.nums
                    .iter()
                    .map(|r| if any || r.is_finite() { 0 } else { FAILED }),
            );
            for ((s, a), r) in out.st.iter_mut().zip(&a.st).zip(&out.nums) {
                // (`POWER` of a blank is one where it is 0)
                let blank = a & BLANK != 0 && (any || *r == 0.0);
                *s = if a & FAILED != 0 || *s & FAILED != 0 {
                    FAILED
                } else {
                    u8::from(blank) * BLANK
                };
            }
            for (s, b) in out.st.iter_mut().zip(&b.st) {
                *s = if b & FAILED != 0 { FAILED } else { *s };
            }
        }
        Fun::Year | Fun::Month | Fun::Day | Fun::Quarter => {
            failing(&a.nums, out, no_day);
            let day = |x: f64| ymd(x.floor() as i64);
            match f {
                Fun::Year => one(&a.nums, &mut out.nums, |x| day(x).0 as f64),
                Fun::Month => one(&a.nums, &mut out.nums, |x| day(x).1 as f64),
                Fun::Day => one(&a.nums, &mut out.nums, |x| day(x).2 as f64),
                _ => one(&a.nums, &mut out.nums, |x| ((day(x).1 - 1) / 3 + 1) as f64),
            }
            blank_as(a, None, out);
        }
        Fun::Clock(over, turn, dated) => {
            one(&a.nums, &mut out.nums, |x| {
                let x = if dated { x } else { x.abs() };
                (text::seconds_into(x) / over % turn) as f64
            });
            out.st.clone_from(&a.st);
        }
        Fun::Between(unit) => {
            failing(&a.nums, out, no_day);
            for (s, y) in out.st.iter_mut().zip(&b.nums) {
                *s |= if no_day(*y) { FAILED } else { 0 };
            }
            between(unit, &a.nums, &b.nums, &mut out.nums);
            blank_as(a, Some(b), out);
            for (s, b) in out.st.iter_mut().zip(&b.st) {
                *s |= if *s & FAILED == 0 { b & BLANK } else { 0 };
            }
        }
        Fun::Same => {
            two(&a.nums, &b.nums, &mut out.flags, |x, y| u8::from(x == y));
            if ty.st {
                let blank = |st: &[u8], i: usize| st.get(i).copied().unwrap_or(0);
                out.st.clear();
                for (i, f) in out.flags.iter_mut().enumerate() {
                    let (x, y) = (blank(&a.st, i), blank(&b.st, i));
                    *f = if (x | y) & BLANK != 0 {
                        u8::from(x & y & BLANK != 0)
                    } else {
                        *f
                    };
                    out.st.push((x | y) & FAILED);
                }
                cleared(&mut out.flags, &out.st);
            }
            return true;
        }
        Fun::One(name, f) => {
            held = each(ty, k, out, |i| value(a, ka, i).and_then(|v| f(name, &v).ok()));
        }
        Fun::Two(name, f) => {
            held = each(ty, k, out, |i| {
                let (x, y) = value(a, ka, i).zip(value(b, kb, i))?;
                f(name, &x, &y).ok()
            });
        }
    }
    cleared(&mut out.nums, &out.st);
    cleared(&mut out.units, &out.st);
    held
}

/// `DATEDIFF` of dates in range, as `date_diff` counts it.
#[inline(always)]
fn between(unit: &str, a: &[f64], b: &[f64], out: &mut Vec<f64>) {
    let day = |x: f64| x.floor() as i64;
    let within = |ms: i64| move |x: f64| ((x * 86_400_000.0).round() as i64).div_euclid(ms);
    macro_rules! of {
        ($f:expr) => {{
            let f = $f;
            two(a, b, out, |x, y| (f(y) - f(x)) as f64)
        }};
    }
    match unit {
        "SECOND" => of!(within(1_000)),
        "MINUTE" => of!(within(60_000)),
        "HOUR" => of!(within(3_600_000)),
        "DAY" => two(a, b, out, |x, y| y.floor() - x.floor()),
        // (weeks start on Sunday: day 1 is one)
        "WEEK" => of!(|x: f64| (day(x) - 1).div_euclid(7)),
        "MONTH" => of!(|x: f64| month_index(day(x))),
        "QUARTER" => of!(|x: f64| quarter_index(day(x))),
        _ => of!(|x: f64| ymd(day(x)).0),
    }
}
