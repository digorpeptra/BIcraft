//! The parts of a DuckDB date or timestamp (`EXTRACT`, `date_part` and the functions named after one), the parts
//! between two of them (`date_diff`), and the pieces of a text (`left`, `right`, `split_part`), as DuckDB answers them
//! (docs/formats/local-sql.md, *Functions*; recorded in `localsql-answers11.json`).
//!
//! Role: evaluate value sql

use std::rc::Rc;

use bicraft_locale::calendar::{civil_from_days, days_from_civil, days_in_month};

use super::Dialect;
use super::funcs::{DAYS, MONTHS, Moment, duck_moment, name_of};
use super::val::{VRes, Val, compare, int64};

/// A part of a date, by DuckDB's name for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    Year,
    Month,
    Day,
    Decade,
    Century,
    Millennium,
    Quarter,
    Week,
    IsoYear,
    YearWeek,
    DayOfWeek,
    IsoDayOfWeek,
    DayOfYear,
    Hour,
    Minute,
    Second,
    Millisecond,
    Microsecond,
    /// The seconds since 1970, a `DOUBLE`.
    Epoch,
    /// `epoch_ms(x)`, which no part names.
    EpochMs,
}

impl Part {
    /// The part a text names in `date_part` and `date_diff`.
    pub(crate) fn named(name: &str) -> Option<Part> {
        use Part::*;
        Some(match name.to_ascii_lowercase().as_str() {
            "year" | "yr" | "y" | "years" | "yrs" => Year,
            "month" | "mon" | "months" | "mons" => Month,
            "day" | "days" | "d" | "dayofmonth" => Day,
            "decade" | "dec" | "decades" | "decs" => Decade,
            "century" | "cent" | "centuries" | "c" => Century,
            "millennium" | "mil" | "millenniums" | "millennia" | "mils" => Millennium,
            "quarter" | "quarters" => Quarter,
            "week" | "weeks" | "w" | "weekofyear" => Week,
            "isoyear" => IsoYear,
            "yearweek" => YearWeek,
            "dow" | "dayofweek" | "weekday" => DayOfWeek,
            "isodow" => IsoDayOfWeek,
            "doy" | "dayofyear" => DayOfYear,
            "hour" | "hr" | "hours" | "hrs" | "h" => Hour,
            "minute" | "min" | "minutes" | "mins" | "m" => Minute,
            "second" | "sec" | "seconds" | "secs" | "s" => Second,
            "milliseconds" | "millisecond" | "ms" | "msec" | "msecs" => Millisecond,
            "microseconds" | "microsecond" | "us" | "usec" | "usecs" => Microsecond,
            "epoch" => Epoch,
            _ => return None,
        })
    }

    /// The part the function `name` gives.
    pub(crate) fn of_function(name: &str) -> Option<Part> {
        use Part::*;
        Some(match name {
            "decade" => Decade,
            "century" => Century,
            "millennium" => Millennium,
            "quarter" => Quarter,
            "week" | "weekofyear" => Week,
            "isoyear" => IsoYear,
            "yearweek" => YearWeek,
            "dayofweek" | "weekday" => DayOfWeek,
            "isodow" => IsoDayOfWeek,
            "dayofyear" => DayOfYear,
            "dayofmonth" => Day,
            "hour" => Hour,
            "minute" => Minute,
            "second" => Second,
            "epoch" => Epoch,
            "epoch_ms" => EpochMs,
            _ => return None,
        })
    }

    /// The word of DuckDB's grammar `EXTRACT` may name its part with, in the singular.
    pub(crate) fn keyword(word: &str) -> Option<&'static str> {
        Some(match word.to_ascii_lowercase().as_str() {
            "year" | "years" => "year",
            "month" | "months" => "month",
            "day" | "days" => "day",
            "hour" | "hours" => "hour",
            "minute" | "minutes" => "minute",
            "second" | "seconds" => "second",
            "millisecond" | "milliseconds" => "millisecond",
            "microsecond" | "microseconds" => "microsecond",
            "week" | "weeks" => "week",
            "quarter" | "quarters" => "quarter",
            "decade" | "decades" => "decade",
            "century" | "centuries" => "century",
            "millennium" | "millennia" => "millennium",
            _ => return None,
        })
    }
}

/// The ISO 8601 year and week of a day: those of its week's Thursday.
fn iso_week(m: Moment) -> (i64, i64) {
    let monday = m.days - (m.weekday() + 6) % 7;
    let thursday = Moment {
        days: monday + 3,
        us: 0,
    };
    (thursday.ymd().0, thursday.yday0() / 7 + 1)
}

/// The years these parts are told of: before year 1, DuckDB's own counting of centuries is not followed.
fn told(y: i64) -> VRes<i64> {
    match y {
        1.. => Ok(y),
        _ => Err("BIcraft's SQL subset takes these parts of dates from year 1 on only.".into()),
    }
}

/// `date_part(part, x)`.
pub(crate) fn part(p: Part, x: &Val) -> VRes<Val> {
    let Some(m) = duck_moment(x)? else {
        return Ok(Val::Null);
    };
    let (y, mo, d) = m.ymd();
    let (h, mi, s, frac) = m.hms();
    let micros = || {
        m.days
            .checked_mul(86_400_000_000)
            .and_then(|us| us.checked_add(m.us))
            .ok_or_else(|| "A date past the TIMESTAMP range.".to_string())
    };
    Ok(int64(match p {
        Part::Year => y,
        Part::Month => mo,
        Part::Day => d,
        Part::Decade => told(y)? / 10,
        Part::Century => (told(y)? - 1) / 100 + 1,
        Part::Millennium => (told(y)? - 1) / 1000 + 1,
        Part::Quarter => (mo - 1) / 3 + 1,
        Part::Week => iso_week(m).1,
        Part::IsoYear => iso_week(m).0,
        Part::YearWeek => {
            let (y, w) = iso_week(m);
            told(y)? * 100 + w
        }
        Part::DayOfWeek => m.weekday(),
        Part::IsoDayOfWeek => (m.weekday() + 6) % 7 + 1,
        Part::DayOfYear => m.yday0() + 1,
        Part::Hour => h,
        Part::Minute => mi,
        Part::Second => s,
        Part::Millisecond => s * 1000 + frac / 1000,
        Part::Microsecond => s * 1_000_000 + frac,
        Part::Epoch => return Ok(Val::Real(micros()? as f64 / 1e6)),
        Part::EpochMs => micros()?.div_euclid(1000),
    }))
}

/// `date_diff(part, a, b)`: how many starts of the part are passed from `a` to `b`, but for weeks, which are seven
/// whole days.
pub(crate) fn diff(p: Part, a: &Val, b: &Val) -> VRes<Val> {
    let (Some(a), Some(b)) = (duck_moment(a)?, duck_moment(b)?) else {
        return Ok(Val::Null);
    };
    let years = |n: i64| -> VRes<i64> { Ok(told(b.ymd().0)? / n - told(a.ymd().0)? / n) };
    // the clock's units since 1970
    let clock = |us: i64| {
        let of = |m: Moment| m.days.checked_mul(86_400_000_000 / us)?.checked_add(m.us / us);
        of(b)
            .zip(of(a))
            .and_then(|(b, a)| b.checked_sub(a))
            .ok_or_else(|| "The dates of a date_diff are too far apart.".to_string())
    };
    let months = |m: Moment| {
        let (y, mo, _) = m.ymd();
        y * 12 + mo - 1
    };
    Ok(int64(match p {
        Part::Year => b.ymd().0 - a.ymd().0,
        Part::Month => months(b) - months(a),
        Part::Quarter => months(b).div_euclid(3) - months(a).div_euclid(3),
        Part::Day => b.days - a.days,
        Part::Week => (b.days - a.days) / 7,
        Part::Decade => years(10)?,
        Part::Century => years(100)?,
        Part::Millennium => years(1000)?,
        Part::IsoYear => iso_week(b).0 - iso_week(a).0,
        Part::Hour => clock(3_600_000_000)?,
        Part::Minute => clock(60_000_000)?,
        Part::Second => clock(1_000_000)?,
        Part::Millisecond => clock(1000)?,
        Part::Microsecond => clock(1)?,
        Part::YearWeek => return Err(uncounted("yearweek")),
        Part::DayOfWeek => return Err(uncounted("dayofweek")),
        Part::IsoDayOfWeek => return Err(uncounted("isodow")),
        Part::DayOfYear => return Err(uncounted("dayofyear")),
        Part::Epoch | Part::EpochMs => return Err(uncounted("epoch")),
    }))
}

/// The error of a part `date_diff` does not count by.
fn uncounted(part: &str) -> String {
    format!("BIcraft's SQL subset does not count a date_diff by {part}.")
}

/// `dayname` or `monthname` (`month`) of a date, in English.
pub(crate) fn name(x: &Val, month: bool) -> VRes<Val> {
    Ok(match duck_moment(x)? {
        None => Val::Null,
        Some(m) if month => Val::Text(Rc::from(name_of(&MONTHS, m.ymd().1 - 1))),
        Some(m) => Val::Text(Rc::from(name_of(&DAYS, m.weekday()))),
    })
}

fn date(days: i64) -> VRes<Val> {
    i32::try_from(days)
        .map(Val::Date)
        .map_err(|_| "A DATE is out of range.".into())
}

/// `last_day(x)`: the last day of its month.
pub(crate) fn last_day(x: &Val) -> VRes<Val> {
    let Some(m) = duck_moment(x)? else {
        return Ok(Val::Null);
    };
    let (y, mo, _) = m.ymd();
    date(days_from_civil(y, mo, days_in_month(y, mo)))
}

/// `make_date(year, month, day)`.
pub(crate) fn make_date(parts: [Option<i64>; 3]) -> VRes<Val> {
    let [Some(y), Some(m), Some(d)] = parts else {
        return Ok(Val::Null);
    };
    let known = (1..=9999).contains(&y) && (1..=12).contains(&m) && (1..=days_in_month(y, m)).contains(&d);
    let days = known.then(|| days_from_civil(y, m, d));
    match days.filter(|n| civil_from_days(*n) == (y, m, d)) {
        Some(days) => date(days),
        None => Err(format!("The date {y}-{m}-{d} is out of range.")),
    }
}

/// `left(text, n)` or `right(text, n)` (`right`): `n` characters, or all but `-n` of them.
pub(crate) fn side(s: &str, n: i64, right: bool) -> String {
    let all = s.chars().count();
    let of = usize::try_from(n.unsigned_abs()).unwrap_or(usize::MAX);
    let kept = if n < 0 {
        all.saturating_sub(of)
    } else {
        of.min(all)
    };
    let skipped = if right { all - kept } else { 0 };
    s.chars().skip(skipped).take(kept).collect()
}

/// `split_part(text, separator, n)`: the `n`th piece from 1, or from the end below 0; empty when there is none. An
/// empty separator parts the characters.
pub(crate) fn split_part(s: &str, separator: &str, n: i64) -> String {
    let back = usize::try_from(n.unsigned_abs())
        .ok()
        .and_then(|n| n.checked_sub(1));
    let Some(at) = back else { return String::new() };
    if separator.is_empty() {
        let c = if n > 0 {
            s.chars().nth(at)
        } else {
            s.chars().rev().nth(at)
        };
        return c.map(String::from).unwrap_or_default();
    }
    let piece = match n > 0 {
        true => s.split(separator).nth(at),
        // (from the end as they are counted from the start)
        false => {
            let count = s.split(separator).count();
            count
                .checked_sub(at + 1)
                .and_then(|at| s.split(separator).nth(at))
        }
    };
    piece.unwrap_or_default().to_string()
}

/// `MEDIAN` of the values of a group: the middle one in DuckDB's order, or the middle of the two; a day is the
/// timestamp it starts.
pub(crate) fn median(mut all: Vec<Val>) -> VRes<Val> {
    let mut failed = None;
    all.sort_by(|a, b| {
        compare(a, b, Dialect::Duckdb).unwrap_or_else(|e| {
            failed.get_or_insert(e);
            std::cmp::Ordering::Equal
        })
    });
    if let Some(e) = failed {
        return Err(e);
    }
    let Some(last) = all.len().checked_sub(1) else {
        return Ok(Val::Null);
    };
    let (Some(a), Some(b)) = (all.get(last / 2), all.get(last - last / 2)) else {
        return Ok(Val::Null);
    };
    let alone = last % 2 == 0;
    let midnight = |d: &i32| i128::from(*d) * 86_400_000_000;
    let of_micros = |a: i128, b: i128| {
        // (halves are rounded away from 1970)
        let sum = a + b;
        let half = (sum + sum.signum()) / 2;
        i64::try_from(half).map_or(Val::Null, Val::Ts)
    };
    Ok(match (a, b) {
        (Val::Int(a, ..), Val::Int(b, ..)) => {
            let (a, b) = (*a as f64, *b as f64);
            Val::Real(if alone { a } else { a + (b - a) * 0.5 })
        }
        (Val::Real(a), Val::Real(b)) => Val::Real(if alone { *a } else { a + (b - a) * 0.5 }),
        (Val::Float(a), Val::Float(b)) => Val::Float(if alone { *a } else { a + (b - a) * 0.5 }),
        (Val::Dec(a, s), Val::Dec(b, t)) if s == t => {
            let sum = a.checked_add(*b).ok_or("Overflow in MEDIAN of DECIMAL values.")?;
            Val::Dec(sum.div_euclid(2), *s)
        }
        (Val::Date(a), Val::Date(b)) => of_micros(midnight(a), midnight(b)),
        (Val::Ts(a), Val::Ts(b)) => of_micros(i128::from(*a), i128::from(*b)),
        (a, _) => {
            return Err(format!(
                "BIcraft's SQL subset does not take the median of {} values here.",
                a.type_name(Dialect::Duckdb)
            ));
        }
    })
}
