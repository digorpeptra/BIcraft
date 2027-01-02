//! Financial functions of the DAX evaluator ([`super`]) over plain numbers: annuities (`PMT`, `PV`,
//! `FV`, `NPER`, `RATE`, `IPMT`, `PPMT`, `ISPMT`, `CUMIPMT`, `CUMPRINC`), growth (`EFFECT`,
//! `NOMINAL`, `PDURATION`, `RRI`), depreciation (`SLN`, `SYD`, `DB`, `DDB`, `VDB`, `AMORLINC`),
//! `DOLLARDE`, `DOLLARFR`, and the cash flows of a table (`XNPV`, `XIRR`). The functions of
//! securities are in [`super::bonds`].
//!
//! Role: evaluate dax-expression number
//!
//! The formulas, the arguments that are rounded and the ones that are an error are those of each
//! function's page of the public DAX reference (learn.microsoft.com/dax, `<name>-function-dax`, read
//! 2026-12-23), whose examples are the tests. What the pages leave open is refused by name
//! (`docs/formats/dax-functions.md`, "Financial functions"). A blank argument is 0, as the pages of
//! `PV` and `XIRR` tell; a result that is not a finite number is an error, as for the other number
//! functions ([`super::math`]).

#[cfg(test)]
use super::arg;
#[cfg(test)]
use super::need;
use bicraft_dax::ast::Expr;
use bicraft_scan::pool;

use super::super::Fail;
use super::math::{round_half_away, year_frac};
use super::values::Reads;
use super::{Engine, Scope, V, bonds, dax_error, num, truth, unsupported};

/// Most periods `VDB` goes through one by one.
const MAX_PERIODS: f64 = 1.0e6;

/// Functions of numbers this module evaluates.
fn handles_numbers(up: &str) -> bool {
    matches!(
        up,
        "PMT"
            | "PV"
            | "FV"
            | "NPER"
            | "RATE"
            | "IPMT"
            | "PPMT"
            | "ISPMT"
            | "CUMIPMT"
            | "CUMPRINC"
            | "EFFECT"
            | "NOMINAL"
            | "PDURATION"
            | "RRI"
            | "SLN"
            | "SYD"
            | "DB"
            | "DDB"
            | "VDB"
            | "AMORLINC"
            | "AMORDEGRC"
            | "DOLLARDE"
            | "DOLLARFR"
    )
}

/// Functions whose value depends on their arguments' values alone.
pub(super) fn handles(up: &str) -> bool {
    handles_numbers(up) || bonds::handles(up)
}

/// The arguments of a call, as numbers: `None` where one is left out, a blank as 0.
pub(super) struct Args<'a> {
    pub(super) up: &'a str,
    pub(super) values: Vec<Option<f64>>,
}

impl Args<'_> {
    pub(super) fn opt(&self, i: usize, default: f64) -> f64 {
        self.values.get(i).copied().flatten().unwrap_or(default)
    }

    pub(super) fn num(&self, i: usize) -> f64 {
        self.opt(i, 0.0)
    }

    /// An argument the page rounds to the nearest whole number.
    pub(super) fn whole(&self, i: usize, default: f64) -> f64 {
        round_half_away(self.opt(i, default))
    }

    /// An error unless `ok`: what the page says of an argument.
    pub(super) fn check(&self, ok: bool, what: &str) -> Result<(), Fail> {
        if ok {
            Ok(())
        } else {
            dax_error(format!("{}(): {what}", self.up))
        }
    }

    /// When payments are due: at the end (0) or at the beginning (1) of the period.
    fn due(&self, i: usize) -> Result<f64, Fail> {
        match self.whole(i, 0.0) {
            t @ (0.0 | 1.0) => Ok(t),
            t => unsupported(format!(
                "{}() with a type of {t}: the reference gives 0 and 1 only",
                self.up
            )),
        }
    }
}

/// `(1 + rate)^n - 1`, to the last digits for small rates.
fn growth(rate: f64, n: f64) -> f64 {
    if rate > -1.0 {
        (n * rate.ln_1p()).exp_m1()
    } else {
        (1.0 + rate).powf(n) - 1.0
    }
}

/// What a payment of 1 per period is worth after `n` periods.
fn annuity(rate: f64, n: f64, due: f64) -> f64 {
    if rate == 0.0 {
        n
    } else {
        (1.0 + rate * due) * growth(rate, n) / rate
    }
}

fn pmt(rate: f64, n: f64, pv: f64, fv: f64, due: f64) -> f64 {
    -(pv * (1.0 + growth(rate, n)) + fv) / annuity(rate, n, due)
}

fn fv(rate: f64, n: f64, pmt: f64, pv: f64, due: f64) -> f64 {
    -(pv * (1.0 + growth(rate, n)) + pmt * annuity(rate, n, due))
}

/// The interest part of the payment of period `per`.
fn ipmt(rate: f64, per: f64, n: f64, pv: f64, fv_: f64, due: f64) -> f64 {
    if due == 1.0 && per == 1.0 {
        return 0.0;
    }
    let p = pmt(rate, n, pv, fv_, due);
    fv(rate, per - 1.0, p, pv, due) * rate / (1.0 + rate * due)
}

/// The sum of `((1 + rate)^k - 1) / rate` for `k` from 0 to `n - 1`, for a small `rate * n`: its powers of `rate`
/// have the binomial coefficients `n` over 2, 3… for factors, where the closed form subtracts neighbours.
fn grown(rate: f64, n: f64) -> f64 {
    let mut term = n * (n - 1.0) / 2.0;
    let mut sum = 0.0;
    for k in 2..12 {
        sum += term;
        term *= rate * (n - f64::from(k)) / f64::from(k + 1);
    }
    sum
}

/// The interest paid in the periods `from` to `to`: the sum of [`ipmt`], through the sum of the
/// powers of `1 + rate`.
fn interest_paid(rate: f64, n: f64, pv: f64, from: f64, to: f64, due: f64) -> f64 {
    let p = pmt(rate, n, pv, 0.0, due);
    // nothing is due in the first period when payments are made at its beginning
    let from = if due == 1.0 { from.max(2.0) } else { from };
    if to < from {
        return 0.0;
    }
    let powers = (growth(rate, to) - growth(rate, from - 1.0)) / rate;
    // what the payments of 1 made before each of these periods are worth in it, added up
    let paid = if rate * to < 0.01 {
        grown(rate, to) - grown(rate, from - 1.0)
    } else {
        (powers - (to - from + 1.0)) / rate
    };
    let owed = -(pv * powers + p * (1.0 + rate * due) * paid);
    owed * rate / (1.0 + rate * due)
}

/// `RATE`: Newton's method on the annuity equation, from `guess`, then on the payment that solves it, as Desktop finds the
/// rate of a usual loan from the default guess (2.161.851.0: `RATE(360, -1000, 100000)` is 0.009689); `None` past 20 steps of
/// each.
fn rate(n: f64, pmt: f64, pv: f64, fv_: f64, due: f64, guess: f64) -> Option<f64> {
    let later = |r: f64| fv(r, n, pmt, pv, due) - fv_;
    // over many periods and from a rate that is too large, that grows so fast that a step hardly comes nearer; the payment
    // that the rate asks for grows nearly as the rate does
    let each = |r: f64| self::pmt(r, n, pv, fv_, due) - pmt;
    root(later, guess).or_else(|| root(each, guess))
}

/// Where `f` is zero, from `guess`, in the 20 steps the page gives.
fn root(f: impl Fn(f64) -> f64, guess: f64) -> Option<f64> {
    let mut r = guess;
    for _ in 0..20 {
        let h = 1e-6 * (1.0 + r.abs());
        let slope = (f(r + h) - f(r - h)) / (2.0 * h);
        let next = r - f(r) / slope;
        if !next.is_finite() || next <= -1.0 {
            return None;
        }
        if (next - r).abs() < 1e-7 {
            // the last digits: two more steps of a method that doubles the right ones
            let polished = next - f(next) / slope;
            return Some(if polished.is_finite() { polished } else { next });
        }
        r = next;
    }
    None
}

/// `DDB`'s depreciation of a period: a share of what is left, never below the salvage value.
fn declining(cost: f64, salvage: f64, life: f64, period: f64, factor: f64) -> f64 {
    let share = factor / life;
    let left = if share >= 1.0 {
        if period <= 1.0 { cost } else { 0.0 }
    } else {
        cost * (1.0 - share).powf(period - 1.0)
    };
    (left * share).min(left - salvage).max(0.0)
}

/// `VDB`: a part of a period has that part of its depreciation, at the start as at the end.
fn variable_declining(a: &Args<'_>, no_switch: bool) -> Result<f64, Fail> {
    let (cost, salvage, life) = (a.num(0), a.num(1), a.num(2));
    let (start, end, factor) = (a.num(3), a.num(4), a.opt(5, 2.0));
    a.check(cost >= 0.0, "the cost is negative")?;
    a.check(salvage >= 0.0, "the salvage value is negative")?;
    a.check(life >= 1.0, "the life is less than 1")?;
    a.check(
        (0.0..=end).contains(&start) && end <= life,
        "the periods are not in the asset's life",
    )?;
    a.check(factor >= 0.0, "the factor is negative")?;
    if salvage > cost {
        return unsupported("VDB() of an asset whose salvage value is above its cost");
    }
    if end > MAX_PERIODS {
        return unsupported("VDB() over more than a million periods");
    }
    let (mut left, mut total, mut done) = (cost, 0.0f64, 0.0f64);
    let mut straight = None;
    while done < end {
        let falling = (left * (factor / life)).min(left - salvage).max(0.0);
        let even = (left - salvage) / (life - done);
        let d = match straight {
            Some(d) => d,
            None if !no_switch && even > falling => *straight.insert(even),
            None => falling,
        };
        let d = d.min(left - salvage).max(0.0);
        total += d * ((end - done).min(1.0) - (start - done).max(0.0)).max(0.0);
        left -= d;
        done += 1.0;
    }
    Ok(total)
}

/// An asset depreciated from the day it is bought, as the arguments of `AMORLINC` and `AMORDEGRC` tell.
struct Bought {
    cost: f64,
    salvage: f64,
    period: f64,
    rate: f64,
    /// How much of a year the first period (0) is.
    first: f64,
}

fn bought(a: &Args<'_>) -> Result<Bought, Fail> {
    let (cost, salvage, rate) = (a.num(0), a.num(3), a.num(5));
    let (bought, first) = (bonds::day(a, 1)?, bonds::day(a, 2)?);
    let (period, basis) = (a.whole(4, 0.0), a.whole(6, 0.0));
    a.check(cost >= 0.0, "the cost is negative")?;
    a.check(bought <= first, "the first period ends before the purchase")?;
    a.check(
        (0.0..=cost).contains(&salvage),
        "the salvage value is not between 0 and the cost",
    )?;
    a.check(period >= 0.0, "the period is negative")?;
    a.check(rate > 0.0, "the rate is not above 0")?;
    a.check(
        matches!(basis, 0.0 | 1.0 | 3.0 | 4.0),
        "the basis must be 0, 1, 3 or 4",
    )?;
    Ok(Bought {
        cost,
        salvage,
        period,
        rate,
        first: year_frac(bought, first, basis as i64).unwrap_or(0.0),
    })
}

/// `AMORDEGRC`: a share of what is left each period, the first one (0) in proportion to its length. The share is the rate times a
/// coefficient that the life of the asset tells (its page). Each amount is a whole number (Power BI Desktop 2.161.851.0,
/// 2027-01-01). Refused: the last periods, whose share the page raises without saying which they are, and an amount that depends on
/// whether those before were whole.
fn falling_from_purchase(a: &Args<'_>) -> Result<f64, Fail> {
    let b = bought(a)?;
    let life = 1.0 / b.rate;
    let by = match life {
        x if (3.0..=4.0).contains(&x) => 1.5,
        x if (5.0..=6.0).contains(&x) => 2.0,
        x if x > 6.0 => 2.5,
        _ => return dax_error("AMORDEGRC(): an asset of less than 3 years, or of 4 to 5"),
    };
    if b.period >= life.floor() - 1.0 {
        return unsupported(
            "AMORDEGRC() of the last periods: the reference does not say which have half of what is left, then all",
        );
    }
    if b.period > MAX_PERIODS {
        return unsupported("AMORDEGRC() over more than a million periods");
    }
    let share = b.rate * by;
    // (what is left once the amounts before are taken away, whole or as they are)
    let (mut whole, mut exact) = (b.cost, b.cost);
    let mut of = share * b.first;
    let mut period = 0.0;
    while period < b.period {
        whole -= round_half_away(whole * of);
        exact -= exact * of;
        of = share;
        period += 1.0;
    }
    let own = round_half_away(whole * of);
    if own != round_half_away(exact * of) {
        return unsupported(
            "AMORDEGRC() of a period whose amount depends on how those before are rounded: the reference does not say",
        );
    }
    if whole - own < b.salvage || exact - own < b.salvage {
        return unsupported(
            "AMORDEGRC() of a period that leaves less than the salvage value: the reference does not say",
        );
    }
    Ok(own)
}

/// `AMORLINC`: the same amount each period, the first one (0) in proportion to its length, until
/// the salvage value is left.
fn even_from_purchase(a: &Args<'_>) -> Result<f64, Fail> {
    let Bought {
        cost,
        salvage,
        period,
        rate,
        first,
    } = bought(a)?;
    let whole = cost * rate;
    let part = whole * first;
    let limit = cost - salvage;
    let before = if period == 0.0 {
        0.0
    } else {
        (part + whole * (period - 1.0)).min(limit)
    };
    let own = if period == 0.0 { part } else { whole };
    Ok(own.min(limit - before).max(0.0))
}

/// `DOLLARDE`'s power of ten: the digits a numerator of `fraction` takes.
fn digits(fraction: f64) -> f64 {
    let mut p = 1.0f64;
    while p < fraction {
        p *= 10.0;
    }
    p
}

fn numbers(a: &Args<'_>, flag: bool) -> Result<f64, Fail> {
    let n = |i| a.num(i);
    let periods = |x: f64| a.check(x >= 1.0, "the number of periods is less than 1");
    Ok(match a.up {
        "PMT" => {
            periods(n(1))?;
            pmt(n(0), n(1), n(2), n(3), a.due(4)?)
        }
        "FV" => {
            periods(n(1))?;
            fv(n(0), n(1), n(2), n(3), a.due(4)?)
        }
        "PV" => {
            periods(n(1))?;
            -(n(3) + n(2) * annuity(n(0), n(1), a.due(4)?)) / (1.0 + growth(n(0), n(1)))
        }
        "NPER" => {
            let (r, p, pv, f, due) = (n(0), n(1), n(2), n(3), a.due(4)?);
            if r == 0.0 {
                -(pv + f) / p
            } else {
                let p = p * (1.0 + r * due);
                // (of 1 and what is added to it: nearly 1 for a small rate or a large payment)
                (-(f + pv) * r / (p + pv * r)).ln_1p() / r.ln_1p()
            }
        }
        "RATE" => {
            a.check(n(0) > 0.0, "the number of periods is not above 0")?;
            match rate(n(0), n(1), n(2), n(3), a.due(4)?, a.opt(5, 0.1)) {
                Some(r) => r,
                None => return dax_error("RATE() does not converge: try another guess"),
            }
        }
        "IPMT" | "PPMT" => {
            let (r, per, of, pv, f, due) = (n(0), n(1), n(2), n(3), n(4), a.due(5)?);
            periods(of)?;
            a.check((1.0..=of).contains(&per), "the period is not one of the periods")?;
            let interest = ipmt(r, per, of, pv, f, due);
            if a.up == "IPMT" {
                interest
            } else {
                pmt(r, of, pv, f, due) - interest
            }
        }
        "ISPMT" => {
            let (r, per, of, pv) = (n(0), n(1), n(2), n(3));
            // (the page asks for a period from 0 to nper - 1; the engine gave a value for one past it)
            a.check(of != 0.0, "the number of periods is 0")?;
            pv * r * (per / of - 1.0)
        }
        "CUMIPMT" | "CUMPRINC" => {
            let (r, of, pv) = (n(0), n(1), n(2));
            let (from, to, due) = (a.whole(3, 0.0), a.whole(4, 0.0), a.whole(5, 0.0));
            a.check(r > 0.0, "the rate is not above 0")?;
            periods(of)?;
            a.check(pv > 0.0, "the present value is not above 0")?;
            a.check(
                (1.0..=to).contains(&from) && to <= of,
                "the periods are not in the loan's",
            )?;
            a.check(matches!(due, 0.0 | 1.0), "the type must be 0 or 1")?;
            let interest = interest_paid(r, of, pv, from, to, due);
            if a.up == "CUMIPMT" {
                interest
            } else {
                pmt(r, of, pv, 0.0, due) * (to - from + 1.0) - interest
            }
        }
        "EFFECT" | "NOMINAL" => {
            let (r, times) = (n(0), a.whole(1, 0.0));
            a.check(r > 0.0, "the rate is not above 0")?;
            a.check(times >= 1.0, "the number of periods per year is less than 1")?;
            if a.up == "EFFECT" {
                growth(r / times, times)
            } else {
                growth(r, 1.0 / times) * times
            }
        }
        "PDURATION" => {
            a.check(
                n(0) > 0.0 && n(1) > 0.0 && n(2) > 0.0,
                "an argument is not above 0",
            )?;
            (n(2).ln() - n(1).ln()) / n(0).ln_1p()
        }
        "RRI" => {
            a.check(n(0) > 0.0, "the number of periods is not above 0")?;
            (n(2) / n(1)).powf(1.0 / n(0)) - 1.0
        }
        "SLN" => {
            a.check(n(2) != 0.0, "the life is 0")?;
            (n(0) - n(1)) / n(2)
        }
        "SYD" => {
            let (life, per) = (n(2), n(3));
            a.check(life >= 1.0, "the life is less than 1")?;
            a.check(
                (1.0..=life).contains(&per),
                "the period is not in the asset's life",
            )?;
            (n(0) - n(1)) * (life - per + 1.0) * 2.0 / (life * (life + 1.0))
        }
        "DB" => {
            let (cost, salvage, life) = (n(0), n(1), n(2));
            let (period, month) = (a.whole(3, 0.0), a.whole(4, 12.0));
            a.check(cost >= 0.0, "the cost is negative")?;
            a.check(salvage >= 0.0, "the salvage value is negative")?;
            a.check(life >= 1.0, "the life is less than 1")?;
            a.check(
                (1.0..=12.0).contains(&month),
                "the months of the first year are not 1 to 12",
            )?;
            // the year after the last one holds the months the first year does not
            let last = month < 12.0 && period == life + 1.0;
            a.check(
                period >= 1.0 && (period <= life || last),
                "the period is not in the asset's life",
            )?;
            if cost == 0.0 {
                return unsupported("DB() of an asset that costs nothing");
            }
            let share = round_half_away((1.0 - (salvage / cost).powf(1.0 / life)) * 1000.0) / 1000.0;
            let first = cost * share * month / 12.0;
            if period == 1.0 {
                first
            } else {
                let left = (cost - first) * (1.0 - share).powf(period - 2.0);
                left * share * if last { (12.0 - month) / 12.0 } else { 1.0 }
            }
        }
        "DDB" => {
            let (cost, salvage, life) = (n(0), n(1), n(2));
            let (period, factor) = (a.whole(3, 0.0), a.opt(4, 2.0));
            a.check(cost >= 0.0, "the cost is negative")?;
            a.check(salvage >= 0.0, "the salvage value is negative")?;
            a.check(life >= 1.0, "the life is less than 1")?;
            a.check(
                (1.0..=life).contains(&period),
                "the period is not in the asset's life",
            )?;
            a.check(factor > 0.0, "the factor is not above 0")?;
            if salvage > cost {
                return unsupported("DDB() of an asset whose salvage value is above its cost");
            }
            declining(cost, salvage, life, period, factor)
        }
        "VDB" => variable_declining(a, flag)?,
        "AMORLINC" => even_from_purchase(a)?,
        "AMORDEGRC" => falling_from_purchase(a)?,
        "DOLLARDE" | "DOLLARFR" => {
            let of = a.whole(1, 0.0);
            a.check(of >= 1.0, "the fraction is less than 1")?;
            let (whole, rest) = (n(0).trunc(), n(0) - n(0).trunc());
            if a.up == "DOLLARDE" {
                whole + rest * digits(of) / of
            } else {
                whole + rest * of / digits(of)
            }
        }
        other => return unsupported(format!("{other}() is not evaluated by the preview")),
    })
}

/// A cash flow: its day and its amount.
pub(super) type Flow = (f64, f64);

/// The sum of `of` each flow, rounded once: the same whatever the order of the rows.
fn over_flows(flows: &[Flow], of: impl Fn(&Flow) -> f64) -> f64 {
    let mut sum = bicraft_scan::RealSum::NEW;
    flows.iter().for_each(|f| sum.add(of(f)));
    sum.value()
}

fn present_value(flows: &[Flow], first: f64, rate: f64) -> f64 {
    let year = rate.ln_1p() / 365.0;
    over_flows(flows, |(day, paid)| paid * (-(day - first) * year).exp())
}

/// The rate at which `flows` are worth nothing: Newton's method from `guess`, then between two
/// rates on each side of it; `None`: there is none. `size`: the amounts added up without their signs.
fn internal_rate(flows: &[Flow], first: f64, guess: f64, size: f64) -> Option<f64> {
    let f = |r: f64| present_value(flows, first, r);
    let slope = |r: f64| -> f64 {
        over_flows(flows, |(day, paid)| {
            let years = (day - first) / 365.0;
            -years * paid * (-(years + 1.0) * r.ln_1p()).exp()
        })
    };
    let mut r = guess;
    for _ in 0..100 {
        let next = r - f(r) / slope(r);
        // never at or below -100 %
        let next = if next > -1.0 { next } else { (r - 1.0) / 2.0 };
        if !next.is_finite() {
            break;
        }
        if (next - r).abs() <= 1e-14 * (1.0 + next.abs()) {
            return (f(next).abs() <= 1e-9 * size).then_some(next);
        }
        r = next;
    }
    // rates from -99.99 % up, each step a fifth further from -100 %
    let (mut a, mut fa) = (-0.9999f64, f(-0.9999));
    for _ in 0..200 {
        let b = (a + 1.0) * 1.2 - 1.0;
        let fb = f(b);
        if fa.is_finite() && fb.is_finite() && fa.signum() != fb.signum() {
            let (mut lo, mut hi) = (a, b);
            for _ in 0..200 {
                let mid = lo + (hi - lo) / 2.0;
                if f(mid).signum() == fa.signum() {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            return Some(lo);
        }
        (a, fa) = (b, fb);
    }
    None
}

/// A function of [`handles`].
pub(super) fn function<'c, 'a: 'c, R: Reads<'c, 'a>>(
    r: &mut R,
    up: &str,
    args: &[Option<Expr>],
    s: &Scope,
) -> Result<V, Fail> {
    // (the last argument of VDB and of ACCRINT is a logical value)
    let logical = match up {
        "VDB" => Some(6),
        "ACCRINT" => Some(7),
        _ => None,
    };
    // (the yield of a security of many coupons takes milliseconds)
    r.eng().tick(0)?;
    let mut flag = up == "ACCRINT";
    let mut values = Vec::with_capacity(args.len());
    for (i, a) in args.iter().enumerate() {
        values.push(match a {
            None => None,
            Some(e) if logical == Some(i) => {
                flag = truth(&r.scalar(e, s)?)?;
                None
            }
            Some(e) => Some(num(&r.scalar(e, s)?)?.unwrap_or(0.0)),
        });
    }
    let a = Args { up, values };
    if up == "VDB" {
        r.eng().tick(a.num(4).clamp(0.0, MAX_PERIODS) as usize)?;
    }
    let x = if bonds::handles(up) {
        bonds::security(&a, flag)?
    } else {
        numbers(&a, flag)?
    };
    if !x.is_finite() {
        return dax_error(format!("{up}(): the result is not a number"));
    }
    Ok(if bonds::gives_a_date(up) {
        V::Date(x)
    } else {
        V::Num(x)
    })
}

impl Engine<'_, '_> {
    /// `XNPV(table, values, dates, rate)` and `XIRR(table, values, dates [, guess [, alternate]])`.
    #[cfg(test)]
    pub(super) fn cash_flows(&mut self, up: &str, args: &[Option<Expr>], s: &Scope) -> Result<V, Fail> {
        let t = self.table(need(args, 0, up)?, s)?;
        let paid = self.each(&t, need(args, 1, up)?, s)?;
        let days = self.each(&t, need(args, 2, up)?, s)?;
        let guess = match arg(args, 3) {
            Some(e) => Some(self.scalar(e, s)?),
            None => None,
        };
        match (flows_worth(up, &paid, &days, guess.as_ref())?, arg(args, 4)) {
            (Some(v), _) => Ok(v),
            (None, Some(e)) => self.scalar(e, s),
            (None, None) => no_rate(),
        }
    }
}

/// The error of `XIRR` where nothing is given for cash flows that no rate makes worth 0.
pub(super) fn no_rate<R>() -> Result<R, Fail> {
    dax_error("XIRR(): no rate makes these cash flows worth 0")
}

/// `XNPV` (`guess`: the rate) or `XIRR` of the amounts `paid` on the days `days`; `None`: `XIRR` finds no rate.
pub(super) fn flows_worth(up: &str, paid: &[V], days: &[V], guess: Option<&V>) -> Result<Option<V>, Fail> {
    let mut flows: Vec<Flow> = Vec::with_capacity(paid.len());
    for (p, d) in paid.iter().zip(days) {
        let Some(day) = num(d)? else { return no_day(up) };
        flows.push((day, num(p)?.unwrap_or(0.0)));
    }
    worth(up, &flows, guess)
}

/// What the two functions say of an amount without a day.
pub(super) fn no_day<R>(up: &str) -> Result<R, Fail> {
    unsupported(format!("{up}() of a cash flow without a date"))
}

/// Flows past which those of one day are added up first, and flows of a task.
const MANY: usize = crate::preview::limit(1 << 12, 8);
const FLOWS: usize = 1 << 16;
/// Most days between the first and the last where they are added up by day.
const DAYS: usize = 1 << 17;

/// `flows` with those of one day added up, in the order of the days, when they are many over few whole days. The sums do not
/// depend on the threads.
fn by_day(flows: &[Flow]) -> Option<Vec<Flow>> {
    if flows.len() < MANY {
        return None;
    }
    let tasks = flows.len().div_ceil(FLOWS);
    let all = |t: usize| {
        let from = t.saturating_mul(FLOWS);
        flows
            .get(from..from.saturating_add(FLOWS).min(flows.len()))
            .unwrap_or(&[])
    };
    let ends = |t: usize| {
        let days = all(t).iter().map(|(d, _)| *d);
        days.fold((f64::INFINITY, f64::NEG_INFINITY, true), |(a, b, whole), d| {
            (a.min(d), b.max(d), whole && d.fract() == 0.0)
        })
    };
    let read = pool::map(tasks, ends).unwrap_or_else(|| (0..tasks).map(ends).collect());
    let both = |a: (f64, f64, bool), b: (f64, f64, bool)| (a.0.min(b.0), a.1.max(b.1), a.2 && b.2);
    let (least, most, whole) = read.into_iter().reduce(both)?;
    let span = most - least;
    if !whole || !(0.0..DAYS as f64).contains(&span) || span as usize >= flows.len() {
        return None;
    }
    let count = (span as usize).saturating_add(1);
    let added = |t: usize| {
        let mut sums = vec![(bicraft_scan::RealSum::NEW, false); count];
        for (d, paid) in all(t) {
            if let Some((sum, met)) = sums.get_mut((d - least) as usize) {
                sum.add(*paid);
                *met = true;
            }
        }
        sums
    };
    // (a few tasks at a time: each has a sum for every day)
    let mut sums = vec![(bicraft_scan::RealSum::NEW, false); count];
    for first in (0..tasks).step_by(16) {
        let n = tasks.saturating_sub(first).min(16);
        let part = |i: usize| added(first.saturating_add(i));
        for own in pool::map(n, part).unwrap_or_else(|| (0..n).map(part).collect()) {
            for ((sum, met), (s, _)) in sums.iter_mut().zip(own).filter(|(_, (_, m))| *m) {
                sum.merge(&s);
                *met = true;
            }
        }
    }
    let days = sums.into_iter().enumerate().filter(|(_, (_, met))| *met);
    Some(
        days.map(|(i, (sum, _))| (least + i as f64, sum.value()))
            .collect(),
    )
}

/// [`flows_worth`] of numbers, the rows in their order.
pub(super) fn worth(up: &str, flows: &[Flow], guess: Option<&V>) -> Result<Option<V>, Fail> {
    let guess = match guess {
        Some(v) => num(v)?.unwrap_or(0.0),
        None => 0.1,
    };
    let mut first = flows.first().copied().unwrap_or((0.0, 0.0));
    let earliest = flows.iter().map(|(d, _)| *d).fold(first.0, f64::min);
    if up == "XNPV" {
        // (the page asks for a positive and a negative cash flow; the engine gave a value without)
        // (from the earliest day, whatever the order of the rows)
        let added = by_day(flows);
        let x = present_value(added.as_deref().unwrap_or(flows), earliest, guess);
        return if x.is_finite() {
            Ok(Some(V::Num(x)))
        } else {
            dax_error("XNPV(): the result is not a number")
        };
    }
    // (a first payment of 0 has no solution, as the page says; the rate is the same from any day)
    first.0 = earliest;
    let signs = flows.iter().any(|(_, p)| *p > 0.0) && flows.iter().any(|(_, p)| *p < 0.0);
    if !(signs && first.1 != 0.0 && guess > -1.0) {
        return Ok(None);
    }
    let size = over_flows(flows, |(_, paid)| paid.abs());
    let added = by_day(flows);
    let rate = internal_rate(added.as_deref().unwrap_or(flows), first.0, guess, size);
    Ok(rate.map(V::Num))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The interest of a loan at a rate near 0, and on both sides of where its sum changes form, against exact
    /// fractions: at 10⁻¹² the closed form kept five digits.
    #[test]
    fn the_interest_paid_at_a_small_rate_keeps_its_digits() {
        for (rate, n, pv, from, to, due, want) in [
            (1e-12, 360.0, 125000.0, 13.0, 24.0, 0.0, -1.4270833333457955e-06),
            (1e-09, 360.0, 125000.0, 1.0, 360.0, 0.0, -0.022562501349989585),
            (1e-12, 12.0, 1000.0, 1.0, 12.0, 1.0, -5.500000000006417e-09),
            (2.7e-05, 360.0, 125000.0, 300.0, 360.0, 0.0, -17.804566039454652),
            (2.8e-05, 360.0, 125000.0, 300.0, 360.0, 0.0, -18.466934194500748),
            (0.0075, 360.0, 125000.0, 13.0, 24.0, 0.0, -11135.232130750843),
        ] {
            let got = interest_paid(rate, n, pv, from, to, due);
            let off = (got / want - 1.0).abs();
            assert!(
                off < 1e-11,
                "{rate} from {from} to {to}, due {due}: {got}, not {want}"
            );
        }
    }
}
