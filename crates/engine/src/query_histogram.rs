//! The histogram of a column profile (`query.profile {column}`, G122): the column's values
//! counted by value range, for number, date and datetime columns. BIcraft's own view; Desktop's
//! column profile has no such chart.
//!
//! Role: group statistics column
//!
//! The bins are chosen from the smallest and largest value only, so the same values always give
//! the same bins:
//!
//! - numbers: a step of 1, 2 or 5 times a power of ten giving about ten bins (whole-number
//!   columns never step below 1), the bins starting on a multiple of the step;
//! - dates and datetimes: the first calendar step that gives at most [`DATE_BINS`] bins, from
//!   minutes (datetimes only) through hours, days, weeks starting on Monday, months, quarters
//!   and half years to years, each bin starting on its unit's first instant.
//!
//! Each bin holds the values from its `from` (included) up to its `to` (excluded). Null and error
//! values are counted apart. A duration loads as a number of days, so its histogram is a number
//! histogram in days. The work is bounded by the column's distinct values, which the profile
//! already keeps (the first 1000 rows, or the entire data set with `full`).

use bicraft_locale::calendar;
use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

/// Most bins of a histogram.
pub const MAX_BINS: usize = 20;
/// About how many bins a number histogram has.
const TARGET: f64 = 10.0;
/// Most bins of a date histogram: the first calendar step giving no more is taken.
const DATE_BINS: i64 = 12;
const MS_PER_DAY: i64 = 86_400_000;
/// Largest absolute OLE date read (beyond the year 9999).
const MAX_OLE: f64 = 3_000_000.0;
/// Largest absolute bin index of a number histogram: bounds stay exact doubles.
const MAX_INDEX: f64 = 4.0e15;

/// What a histogram's bounds are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Numbers; `whole`: the column holds whole numbers.
    Number {
        whole: bool,
    },
    Date,
    DateTime,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Number { .. } => "number",
            Kind::Date => "date",
            Kind::DateTime => "datetime",
        }
    }
}

/// The histogram of `values` (each distinct value and how often it was seen; dates as OLE days),
/// with the column's `nulls` and `errors` counted apart. `None` when there is no value to bin.
pub fn histogram(kind: Kind, values: &[(f64, usize)], nulls: usize, errors: usize) -> Option<Value> {
    let finite = values.iter().filter(|(x, _)| x.is_finite());
    let (min, max) = finite.fold(None, |acc: Option<(f64, f64)>, (x, _)| match acc {
        None => Some((*x, *x)),
        Some((a, b)) => Some((a.min(*x), b.max(*x))),
    })?;
    let (step, bins) = match kind {
        Kind::Number { whole } => numbers(values, min, max, whole)?,
        Kind::Date | Kind::DateTime => dates(values, min, max, kind == Kind::DateTime)?,
    };
    let binned: usize = bins.iter().map(|b| b.2).fold(0, usize::saturating_add);
    Some(json!({
        "kind": kind.name(),
        "step": step,
        "bins": bins
            .into_iter()
            .map(|(from, to, count)| json!({"from": from, "to": to, "count": count}))
            .collect::<Vec<_>>(),
        "binned": binned,
        "nulls": nulls,
        "errors": errors,
    }))
}

type Bins = Vec<(Value, Value, usize)>;

fn num(x: f64) -> Value {
    if x.fract() == 0.0 && x.abs() < 9.0e15 {
        json!(x as i64)
    } else {
        serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number)
    }
}

/// A number step `m × 10^e` (m 1, 2 or 5): bound `k` is `k × m × 10^e`, computed so that a
/// decimal bound prints as written (0.1, not 0.1000000001).
#[derive(Clone, Copy)]
struct Step {
    m: f64,
    e: i32,
}

impl Step {
    fn of(raw: f64, whole: bool) -> Option<Self> {
        if !(raw.is_finite() && raw > 0.0) {
            return None;
        }
        let mut e = raw.log10().floor() as i32;
        let f = raw / 10f64.powi(e);
        let m = if f <= 1.0 {
            1.0
        } else if f <= 2.0 {
            2.0
        } else if f <= 5.0 {
            5.0
        } else {
            e = e.checked_add(1)?;
            1.0
        };
        let s = Step { m, e };
        Some(if whole && s.value() < 1.0 {
            Step { m: 1.0, e: 0 }
        } else {
            s
        })
    }

    fn value(self) -> f64 {
        self.bound(1.0)
    }

    fn bound(self, k: f64) -> f64 {
        if self.e >= 0 {
            k * self.m * 10f64.powi(self.e)
        } else {
            k * self.m / 10f64.powi(-self.e)
        }
    }

    /// The bin index of `x`: the `k` with `bound(k) <= x < bound(k + 1)`.
    fn index(self, x: f64) -> f64 {
        let mut k = (x / self.value()).floor();
        if self.bound(k) > x {
            k -= 1.0;
        } else if self.bound(k + 1.0) <= x {
            k += 1.0;
        }
        k
    }
}

fn numbers(values: &[(f64, usize)], min: f64, max: f64, whole: bool) -> Option<(Value, Bins)> {
    let range = max - min;
    // one value: a bin a tenth of its size wide (1 for whole numbers)
    let raw = if range > 0.0 {
        range / TARGET
    } else {
        min.abs().max(1.0) / TARGET
    };
    let step = Step::of(raw, whole)?;
    let (lo, hi) = (step.index(min), step.index(max));
    if !(lo.abs() < MAX_INDEX && hi.abs() < MAX_INDEX) {
        return None;
    }
    let n = usize::try_from((hi - lo) as i64 + 1)
        .ok()
        .filter(|n| (1..=MAX_BINS).contains(n))?;
    let mut counts = vec![0usize; n];
    for (x, c) in values.iter().filter(|(x, _)| x.is_finite()) {
        let i = (step.index(*x) - lo) as i64;
        if let Some(slot) = usize::try_from(i).ok().and_then(|i| counts.get_mut(i)) {
            *slot = slot.saturating_add(*c);
        }
    }
    let bins = counts
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            let k = lo + i as f64;
            (num(step.bound(k)), num(step.bound(k + 1.0)), c)
        })
        .collect();
    Some((num(step.value()), bins))
}

/// A calendar step of a date histogram.
#[derive(Clone, Copy)]
enum Unit {
    /// A fixed length in milliseconds (minutes to days), bins starting at midnight.
    Ms(i64),
    /// Seven days from a Monday.
    Week,
    Months(i64),
    Years(i64),
}

const SUB_DAY: [i64; 8] = [
    60_000,
    5 * 60_000,
    15 * 60_000,
    30 * 60_000,
    3_600_000,
    3 * 3_600_000,
    6 * 3_600_000,
    12 * 3_600_000,
];
const LONG: [Unit; 6] = [
    Unit::Ms(MS_PER_DAY),
    Unit::Week,
    Unit::Months(1),
    Unit::Months(3),
    Unit::Months(6),
    Unit::Years(1),
];
/// Serial 2 (1900-01-01) is a Monday.
const MONDAY: i64 = 2;

impl Unit {
    fn name(self) -> String {
        match self {
            Unit::Ms(ms) if ms < 3_600_000 => format!("{} minutes", ms / 60_000),
            Unit::Ms(ms) if ms < MS_PER_DAY => format!("{} hours", ms / 3_600_000),
            Unit::Ms(_) => "1 day".into(),
            Unit::Week => "1 week".into(),
            Unit::Months(n) => format!("{n} months"),
            Unit::Years(n) => format!("{n} years"),
        }
    }

    /// The bin of instant `ms` (milliseconds from serial 0).
    fn index(self, ms: i64) -> i64 {
        let day = ms.div_euclid(MS_PER_DAY);
        match self {
            Unit::Ms(step) => ms.div_euclid(step),
            Unit::Week => day.saturating_sub(MONDAY).div_euclid(7),
            Unit::Months(n) => calendar::month_index(day).div_euclid(n),
            Unit::Years(n) => calendar::civil_from_serial(day).0.div_euclid(n),
        }
    }

    /// The first instant of bin `k`, in milliseconds from serial 0.
    fn start(self, k: i64) -> Option<i64> {
        let day = match self {
            Unit::Ms(step) => return k.checked_mul(step),
            Unit::Week => k.checked_mul(7)?.checked_add(MONDAY)?,
            Unit::Months(n) => calendar::month_start(k.checked_mul(n)?),
            Unit::Years(n) => calendar::serial_from_civil(k.checked_mul(n)?, 1, 1),
        };
        day.checked_mul(MS_PER_DAY)
    }
}

/// The units tried in order: from minutes (datetimes) up to years, then 2, 5, 10… years.
fn units(sub_day: bool) -> impl Iterator<Item = Unit> {
    let short = SUB_DAY.into_iter().map(Unit::Ms).filter(move |_| sub_day);
    let years = (0..4u32).flat_map(|p| {
        let base = 10i64.pow(p);
        [2 * base, 5 * base, 10 * base].map(Unit::Years)
    });
    short.chain(LONG).chain(years)
}

fn as_ms(x: f64) -> Option<i64> {
    (x.is_finite() && x.abs() <= MAX_OLE).then(|| (x * MS_PER_DAY as f64).round() as i64)
}

fn iso(ms: i64) -> Value {
    crate::preview::cell_json(&CellValue::DateTime(ms as f64 / MS_PER_DAY as f64))
}

fn dates(values: &[(f64, usize)], min: f64, max: f64, sub_day: bool) -> Option<(Value, Bins)> {
    let (lo_ms, hi_ms) = (as_ms(min)?, as_ms(max)?);
    let unit = units(sub_day).find(|u| {
        u.index(hi_ms)
            .checked_sub(u.index(lo_ms))
            .is_some_and(|d| d < DATE_BINS)
    })?;
    let (lo, hi) = (unit.index(lo_ms), unit.index(hi_ms));
    let n = usize::try_from(hi.checked_sub(lo)?.checked_add(1)?).ok()?;
    let mut counts = vec![0usize; n];
    for (x, c) in values {
        let Some(ms) = as_ms(*x) else { continue };
        let i = unit.index(ms).saturating_sub(lo);
        if let Some(slot) = usize::try_from(i).ok().and_then(|i| counts.get_mut(i)) {
            *slot = slot.saturating_add(*c);
        }
    }
    let mut bins = Vec::with_capacity(n);
    for (i, c) in counts.into_iter().enumerate() {
        let k = lo.checked_add(i64::try_from(i).ok()?)?;
        let (from, to) = (unit.start(k)?, unit.start(k.checked_add(1)?)?);
        bins.push((iso(from), iso(to), c));
    }
    Some((json!(unit.name()), bins))
}
