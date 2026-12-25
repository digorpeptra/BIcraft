//! Financial functions of securities for the DAX evaluator ([`super`]), over plain numbers: coupon
//! dates (`COUPDAYBS`, `COUPDAYS`, `COUPDAYSNC`, `COUPNCD`, `COUPNUM`, `COUPPCD`), prices and yields
//! (`PRICE`, `YIELD`, `DURATION`, `MDURATION`, `ODDFPRICE`, `ODDFYIELD`, `ODDLPRICE`, `ODDLYIELD`,
//! `PRICEMAT`, `YIELDMAT`), accrued interest (`ACCRINT`, `ACCRINTM`), discounts (`DISC`, `INTRATE`,
//! `RECEIVED`, `PRICEDISC`, `YIELDDISC`) and Treasury bills (`TBILLEQ`, `TBILLPRICE`, `TBILLYIELD`).
//!
//! Role: evaluate dax-expression number
//!
//! The formulas are those of each function's page of the public DAX reference
//! (learn.microsoft.com/dax, `<name>-function-dax`, read 2026-12-23). Days are counted as `YEARFRAC`
//! counts them, which was checked against the engine ([`super::math::year_frac`]); the example of
//! `DISC` over 30 years gives the same year length. Where a page leaves the count open (a coupon at
//! a month's end, days of 30/360 that do not add up), the call is refused in words
//! (`docs/formats/dax-functions.md`, "Financial functions").

use super::super::Fail;
use super::finance::Args;
use super::math::{days_360, year_frac};
use super::{dax_error, days_in_month, month_end, month_index, shift_clip, unsupported, ymd};

/// Functions this module evaluates.
pub(super) fn handles(up: &str) -> bool {
    gives_a_date(up)
        || matches!(
            up,
            "COUPDAYBS"
                | "COUPDAYS"
                | "COUPDAYSNC"
                | "COUPNUM"
                | "PRICE"
                | "YIELD"
                | "DURATION"
                | "MDURATION"
                | "ODDFPRICE"
                | "ODDFYIELD"
                | "ODDLPRICE"
                | "ODDLYIELD"
                | "PRICEMAT"
                | "YIELDMAT"
                | "ACCRINT"
                | "ACCRINTM"
                | "DISC"
                | "INTRATE"
                | "RECEIVED"
                | "PRICEDISC"
                | "YIELDDISC"
                | "TBILLEQ"
                | "TBILLPRICE"
                | "TBILLYIELD"
        )
}

pub(super) fn gives_a_date(up: &str) -> bool {
    matches!(up, "COUPNCD" | "COUPPCD")
}

/// A date argument, without its time.
pub(super) fn day(a: &Args<'_>, i: usize) -> Result<i64, Fail> {
    let x = a.num(i);
    a.check((0.0..2_958_466.0).contains(&x), "an argument is not a valid date")?;
    Ok(x.trunc() as i64)
}

/// The day count (0 US 30/360, 1 actual/actual, 2 actual/360, 3 actual/365, 4 European 30/360).
fn basis(a: &Args<'_>, i: usize) -> Result<i64, Fail> {
    let b = a.whole(i, 0.0);
    a.check((0.0..=4.0).contains(&b), "the basis must be 0 to 4")?;
    Ok(b as i64)
}

/// Days from `a` to `b` by a day count.
fn days(a: i64, b: i64, basis: i64) -> f64 {
    match basis {
        0 | 4 => days_360(a, b, basis == 0) as f64,
        _ => (b - a) as f64,
    }
}

/// The part of a year from `a` to `b`: the days between over the days of the year.
fn years(a: i64, b: i64, basis: i64) -> f64 {
    year_frac(a, b, basis).unwrap_or(f64::NAN)
}

/// `anchor` moved by `months`, a coupon date of the same schedule. The reference does not say
/// whether the coupons of a security paid on the last day of a short month (June 30) fall on the
/// last day of the long ones (December 31): `None` where that matters.
fn coupon_date(anchor: i64, months: i64) -> Option<i64> {
    let (y, m, d) = ymd(anchor);
    let clipped = shift_clip(anchor, months);
    let ends = d == days_in_month(y, m) && month_end(month_index(clipped)) != clipped;
    (!ends).then_some(clipped)
}

/// The periods a security pays its coupons at: how many months apart, from one of its dates.
#[derive(Clone, Copy)]
struct Schedule {
    anchor: i64,
    step: i64,
    basis: i64,
}

impl Schedule {
    fn new(a: &Args<'_>, anchor: i64, frequency: usize, basis: i64) -> Result<Schedule, Fail> {
        let f = a.whole(frequency, 0.0);
        a.check(matches!(f, 1.0 | 2.0 | 4.0), "the frequency must be 1, 2 or 4")?;
        Ok(Schedule {
            anchor,
            step: 12 / f as i64,
            basis,
        })
    }

    fn frequency(&self) -> f64 {
        12.0 / self.step as f64
    }

    /// The `k`-th date after the anchor (before it, when negative).
    fn date(&self, up: &str, k: i64) -> Result<i64, Fail> {
        match coupon_date(self.anchor, k * self.step) {
            Some(d) => Ok(d),
            None => unsupported(format!(
                "{up}() of a security paid on the last day of a short month: the reference does not say \
                 whether its coupons fall on the last day of the others"
            )),
        }
    }

    /// The number of the last date on or before `day`.
    fn at(&self, up: &str, day: i64) -> Result<i64, Fail> {
        let months = month_index(day) - month_index(self.anchor);
        let mut k = months.div_euclid(self.step);
        while self.date(up, k)? > day {
            k -= 1;
        }
        while self.date(up, k + 1)? <= day {
            k += 1;
        }
        Ok(k)
    }

    /// The days of a whole period: the year's over the coupons of a year, or the actual ones.
    fn length(&self, from: i64, to: i64) -> f64 {
        match self.basis {
            1 => (to - from) as f64,
            3 => 365.0 / self.frequency(),
            _ => 360.0 / self.frequency(),
        }
    }

    /// The periods from `from` to `to`, each counted as its days in them over its own days.
    fn periods(&self, up: &str, from: i64, to: i64) -> Result<f64, Fail> {
        let mut k = self.at(up, from)?;
        let mut total = 0.0;
        loop {
            let (start, end) = (self.date(up, k)?, self.date(up, k + 1)?);
            if start >= to {
                return Ok(total);
            }
            let whole = from <= start && end <= to;
            if whole && matches!(self.basis, 2 | 3) {
                return unsupported(format!(
                    "{up}() by the actual days of a year of {} over a whole coupon period: the reference \
                     does not say whether it counts for its days or for one period",
                    if self.basis == 2 { 360 } else { 365 }
                ));
            }
            total += if whole {
                1.0
            } else {
                days(from.max(start), to.min(end), self.basis) / self.length(start, end)
            };
            k += 1;
        }
    }
}

/// The coupon period a security is bought in, and the coupons left.
struct Coupons {
    previous: i64,
    next: i64,
    /// Coupons from the purchase to the maturity.
    left: f64,
    /// `A`: days from the start of the period to the purchase.
    since: f64,
    /// `DSC`: days from the purchase to the next coupon.
    until: f64,
    /// `E`: days of the period.
    length: f64,
}

/// The settlement (argument 0) and maturity (argument 1) of a security.
fn term(a: &Args<'_>) -> Result<(i64, i64), Fail> {
    let (settlement, maturity) = (day(a, 0)?, day(a, 1)?);
    a.check(settlement < maturity, "the settlement is not before the maturity")?;
    Ok((settlement, maturity))
}

fn coupons(a: &Args<'_>, frequency: usize) -> Result<(Coupons, Schedule), Fail> {
    let (settlement, maturity) = term(a)?;
    let s = Schedule::new(a, maturity, frequency, basis(a, frequency + 1)?)?;
    let k = s.at(a.up, settlement)?;
    let (previous, next) = (s.date(a.up, k)?, s.date(a.up, k + 1)?);
    Ok((
        Coupons {
            previous,
            next,
            left: -k as f64,
            since: days(previous, settlement, s.basis),
            until: days(settlement, next, s.basis),
            length: s.length(previous, next),
        },
        s,
    ))
}

impl Coupons {
    /// By 30/360, a period whose two parts are not its days.
    fn adds_up(self, up: &str, s: &Schedule) -> Result<Coupons, Fail> {
        if matches!(s.basis, 0 | 4) && self.since + self.until != self.length {
            return unsupported(format!(
                "{up}() where the days of 30/360 before and after the settlement do not make a coupon \
                 period: the reference does not say which count holds"
            ));
        }
        Ok(self)
    }
}

/// What a security still pays: each amount and when, in coupon periods from the settlement.
struct Payments {
    paid: Vec<(f64, f64)>,
    /// The accrued interest the price leaves out.
    accrued: f64,
}

impl Payments {
    fn value(&self, per_period: f64) -> f64 {
        let g = per_period.ln_1p();
        self.paid.iter().map(|(t, x)| x * (-t * g).exp()).sum()
    }

    fn price(&self, per_period: f64) -> f64 {
        self.value(per_period) - self.accrued
    }

    fn slope(&self, per_period: f64) -> f64 {
        let g = per_period.ln_1p();
        -self
            .paid
            .iter()
            .map(|(t, x)| t * x * (-(t + 1.0) * g).exp())
            .sum::<f64>()
    }

    /// The yield per period that gives `price`: Newton's method, a hundred steps at most as the page
    /// tells. The price falls as the yield grows, less and less: from the first step on, the
    /// steps come from below.
    fn yields(&self, up: &str, price: f64, guess: f64) -> Result<f64, Fail> {
        let mut y = guess;
        for _ in 0..100 {
            let next = y - (self.price(y) - price) / self.slope(y);
            let next = if next > -1.0 { next } else { (y - 1.0) / 2.0 };
            if !next.is_finite() {
                break;
            }
            if (next - y).abs() <= 1e-15 * (1.0 + next.abs()) {
                return Ok(next);
            }
            y = next;
        }
        if (self.price(y) - price).abs() <= 1e-9 * price.abs() {
            return Ok(y);
        }
        dax_error(format!("{up}(): no yield gives this price"))
    }
}

/// `left` coupons of `coupon` and the redemption, the first after `first` periods.
fn payments(left: f64, first: f64, coupon: f64, redemption: f64, accrued: f64) -> Payments {
    let n = left as usize;
    let mut paid: Vec<(f64, f64)> = (0..n).map(|k| (k as f64 + first, coupon)).collect();
    paid.push((left - 1.0 + first, redemption));
    Payments { paid, accrued }
}

/// `PRICE`, `YIELD`, `DURATION` and `MDURATION`.
fn regular(a: &Args<'_>) -> Result<f64, Fail> {
    let lasts = matches!(a.up, "DURATION" | "MDURATION");
    let frequency = if lasts { 4 } else { 5 };
    let (c, s) = coupons(a, frequency)?;
    let (rate, given) = (a.num(2), a.num(3));
    a.check(rate >= 0.0, "the coupon rate is negative")?;
    if a.up == "YIELD" {
        a.check(given > 0.0, "the price is not above 0")?;
    } else {
        a.check(given >= 0.0, "the yield is negative")?;
    }
    let redemption = if lasts { 100.0 } else { a.num(4) };
    a.check(redemption > 0.0, "the redemption value is not above 0")?;
    let c = c.adds_up(a.up, &s)?;
    let f = s.frequency();
    let coupon = 100.0 * rate / f;
    let accrued = coupon * c.since / c.length;
    if c.left <= 1.0 && !lasts {
        let last = coupon + redemption;
        return Ok(if a.up == "PRICE" {
            last / (given / f * (c.length - c.since) / c.length + 1.0) - accrued
        } else {
            (last - (given + accrued)) / (given + accrued) * f * c.length / c.until
        });
    }
    let p = payments(c.left, c.until / c.length, coupon, redemption, accrued);
    Ok(match a.up {
        "PRICE" => p.price(given / f),
        "YIELD" => p.yields(a.up, given, (rate / f).max(0.01))? * f,
        _ => {
            let g = (given / f).ln_1p();
            let weighted: f64 = p.paid.iter().map(|(t, x)| t * x * (-t * g).exp()).sum();
            let years = weighted / p.value(given / f) / f;
            if a.up == "MDURATION" {
                years / (1.0 + given / f)
            } else {
                years
            }
        }
    })
}

/// `ODDFPRICE` and `ODDFYIELD`: a first coupon of another length.
fn odd_first(a: &Args<'_>) -> Result<f64, Fail> {
    let (settlement, maturity) = term(a)?;
    let (issue, first) = (day(a, 2)?, day(a, 3)?);
    a.check(
        issue < settlement && settlement < first && first < maturity,
        "the issue, settlement, first coupon and maturity are not in this order",
    )?;
    let (rate, given, redemption) = (a.num(4), a.num(5), a.num(6));
    let s = Schedule::new(a, first, 7, basis(a, 8)?)?;
    a.check(rate >= 0.0, "the coupon rate is negative")?;
    if a.up == "ODDFPRICE" {
        a.check(given >= 0.0, "the yield is negative")?;
    } else {
        a.check(given > 0.0, "the price is not above 0")?;
    }
    a.check(redemption > 0.0, "the redemption value is not above 0")?;
    let start = s.date(a.up, -1)?;
    if issue < start {
        return unsupported(format!(
            "{}() with a first coupon longer than the others: the two powers of the reference's formula \
             do not agree",
            a.up
        ));
    }
    let length = s.length(start, first);
    // the coupons after the first one, a part of a period counted as one
    let whole = s.at(a.up, maturity)?;
    let after = whole + i64::from(s.date(a.up, whole)? < maturity);
    let f = s.frequency();
    let coupon = 100.0 * rate / f;
    let until = days(settlement, first, s.basis) / length;
    let accrued = coupon * days(issue, settlement, s.basis) / length;
    let mut p = payments((after + 1) as f64, until, coupon, redemption, accrued);
    if let Some(x) = p.paid.first_mut() {
        x.1 = coupon * days(issue, first, s.basis) / length;
    }
    Ok(if a.up == "ODDFPRICE" {
        p.price(given / f)
    } else {
        p.yields(a.up, given, (rate / f).max(0.01))? * f
    })
}

/// `ODDLPRICE` and `ODDLYIELD`: a last coupon of another length, simple interest over it.
fn odd_last(a: &Args<'_>) -> Result<f64, Fail> {
    let (settlement, maturity) = term(a)?;
    let last = day(a, 2)?;
    a.check(last < settlement, "the settlement is not after the last interest")?;
    let (rate, given, redemption) = (a.num(3), a.num(4), a.num(5));
    let s = Schedule::new(a, last, 6, basis(a, 7)?)?;
    a.check(rate >= 0.0, "the coupon rate is negative")?;
    if a.up == "ODDLPRICE" {
        a.check(given >= 0.0, "the yield is negative")?;
    } else {
        a.check(given > 0.0, "the price is not above 0")?;
    }
    a.check(redemption > 0.0, "the redemption value is not above 0")?;
    let f = s.frequency();
    let coupon = 100.0 * rate / f;
    let accrued = coupon * s.periods(a.up, last, settlement)?;
    let paid = redemption + coupon * s.periods(a.up, last, maturity)?;
    let left = s.periods(a.up, settlement, maturity)?;
    Ok(if a.up == "ODDLPRICE" {
        paid / (1.0 + left * given / f) - accrued
    } else {
        (paid - (given + accrued)) / (given + accrued) * f / left
    })
}

/// `PRICEMAT` and `YIELDMAT`: interest paid at maturity.
fn at_maturity(a: &Args<'_>) -> Result<f64, Fail> {
    let (settlement, maturity) = term(a)?;
    let issue = day(a, 2)?;
    a.check(issue < settlement, "the settlement is not after the issue")?;
    let (rate, given, b) = (a.num(3), a.num(4), basis(a, 5)?);
    a.check(rate >= 0.0, "the rate is negative")?;
    if a.up == "PRICEMAT" {
        a.check(given >= 0.0, "the yield is negative")?;
    } else {
        a.check(given > 0.0, "the price is not above 0")?;
    }
    let spans = [(issue, maturity), (settlement, maturity), (issue, settlement)];
    let [whole, left, before] = spans.map(|(x, y)| years(x, y, b));
    if b == 1 {
        // one year length is meant for the three
        let [x, y, z] = spans.map(|(x, y)| days(x, y, b) / years(x, y, b));
        if (x - y).abs() > 1e-9 || (x - z).abs() > 1e-9 {
            return unsupported(format!(
                "{}() by actual days over years of different lengths: the reference does not say which one \
                 counts",
                a.up
            ));
        }
    }
    let (paid, accrued) = (100.0 + whole * rate * 100.0, before * rate * 100.0);
    Ok(if a.up == "PRICEMAT" {
        paid / (1.0 + left * given) - accrued
    } else {
        (paid / (given + accrued) - 1.0) / left
    })
}

/// `ACCRINT`: the interest from the issue to the settlement, period by period.
fn accrued(a: &Args<'_>, from_issue: bool) -> Result<f64, Fail> {
    let (issue, first, settlement) = (day(a, 0)?, day(a, 1)?, day(a, 2)?);
    let (rate, par) = (a.num(3), a.num(4));
    a.check(issue < settlement, "the issue is not before the settlement")?;
    a.check(rate > 0.0, "the rate is not above 0")?;
    a.check(par > 0.0, "the par value is not above 0")?;
    let s = Schedule::new(a, first, 5, basis(a, 6)?)?;
    if !from_issue {
        return unsupported(
            "ACCRINT() with calc_method FALSE: the example of the reference is not the interest from the \
             first interest date that its text tells",
        );
    }
    Ok(par * rate / s.frequency() * s.periods(a.up, issue, settlement)?)
}

/// `TBILLEQ`, `TBILLPRICE` and `TBILLYIELD`.
fn treasury_bill(a: &Args<'_>) -> Result<f64, Fail> {
    let (settlement, maturity) = term(a)?;
    a.check(
        maturity <= shift_clip(settlement, 12),
        "the maturity is more than a year away",
    )?;
    let (given, left) = (a.num(2), (maturity - settlement) as f64);
    let bad = if a.up == "TBILLYIELD" {
        "the price is not above 0"
    } else {
        "the discount rate is not above 0"
    };
    a.check(given > 0.0, bad)?;
    Ok(match a.up {
        "TBILLEQ" => 365.0 * given / (360.0 - given * left),
        "TBILLPRICE" => 100.0 * (1.0 - given * left / 360.0),
        _ => (100.0 - given) / given * 360.0 / left,
    })
}

/// A function of [`handles`]; `flag`: `ACCRINT`'s last argument.
pub(super) fn security(a: &Args<'_>, flag: bool) -> Result<f64, Fail> {
    Ok(match a.up {
        "COUPDAYBS" | "COUPDAYS" | "COUPDAYSNC" | "COUPNCD" | "COUPNUM" | "COUPPCD" => {
            let (c, s) = coupons(a, 2)?;
            match a.up {
                "COUPNCD" => c.next as f64,
                "COUPPCD" => c.previous as f64,
                "COUPNUM" => c.left,
                "COUPDAYS" => c.length,
                up => {
                    let c = c.adds_up(up, &s)?;
                    if up == "COUPDAYBS" { c.since } else { c.until }
                }
            }
        }
        "PRICE" | "YIELD" | "DURATION" | "MDURATION" => regular(a)?,
        "ODDFPRICE" | "ODDFYIELD" => odd_first(a)?,
        "ODDLPRICE" | "ODDLYIELD" => odd_last(a)?,
        "PRICEMAT" | "YIELDMAT" => at_maturity(a)?,
        "ACCRINT" => accrued(a, flag)?,
        "ACCRINTM" => {
            let (issue, maturity) = (day(a, 0)?, day(a, 1)?);
            // (the page refuses one day for both; the engine gave a value)
            a.check(issue <= maturity, "the issue is after the maturity")?;
            a.check(
                a.num(2) > 0.0 && a.num(3) > 0.0,
                "the rate and the par value must be above 0",
            )?;
            a.num(3) * a.num(2) * years(issue, maturity, basis(a, 4)?)
        }
        "DISC" | "INTRATE" | "RECEIVED" | "PRICEDISC" | "YIELDDISC" => {
            let (settlement, maturity) = term(a)?;
            let (x, y) = (a.num(2), a.num(3));
            let left = years(settlement, maturity, basis(a, 4)?);
            a.check(x > 0.0 && y > 0.0, "an amount or a rate is not above 0")?;
            match a.up {
                "DISC" => (y - x) / y / left,
                "INTRATE" | "YIELDDISC" => (y - x) / x / left,
                "RECEIVED" => x / (1.0 - y * left),
                _ => y - x * y * left,
            }
        }
        _ => treasury_bill(a)?,
    })
}
