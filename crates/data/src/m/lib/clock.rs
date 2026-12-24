//! The `Date.IsIn*` and `DateTime.IsIn*` tests and `DateTimeZone.ToLocal`: functions that compare
//! a value with the clock the caller gave (`SourceOptions::clock_utc_ms` and
//! `clock_local_offset_minutes`). Without a clock they are unsupported, never guessed.
//!
//! A test places the value and the current local time in periods of one unit (day, week, month,
//! quarter, year, hour, minute, second) and compares the period numbers: the current period, the
//! next or the previous one, the next or previous N (which never include the current one), and the
//! year to date (this year, on or before today). Weeks start on the culture's first day. A
//! `datetimezone` is first moved to local time. See docs/formats/data-sources.md, "Added in G108".
//! [`test_days`] gives the days a test keeps, from the same periods, for a source that filters
//! dates itself (Google Analytics' report dates).

use super::datetime::{clock, local_ticks};
use super::{Builtin, arg, b, conv_err, number};
use crate::m::convert::{weekday, ymd};
use crate::m::eval::{
    Interp, MAX_DAY, MIN_DAY, TICKS_PER_DAY, TICKS_PER_HOUR, TICKS_PER_MINUTE, TICKS_PER_SECOND, in_range,
};
use crate::m::value::{Res, Value, expr_err};

#[derive(Clone, Copy)]
enum Unit {
    Day,
    Week,
    Month,
    Quarter,
    Year,
    Hour,
    Minute,
    Second,
}

#[derive(Clone, Copy)]
enum Span {
    Current,
    Next,
    Previous,
    NextN,
    PreviousN,
    YearToDate,
}

/// Defines one library function per (name, unit, span).
macro_rules! tests {
    ($($f:ident $name:literal $max:literal $unit:ident $span:ident;)*) => {
        $(fn $f(interp: &mut Interp, a: &[Value]) -> Res<Value> {
            is_in(interp, a, Unit::$unit, Span::$span)
        })*
        pub(crate) static FUNCS: &[Builtin] = &[
            $(b($name, $max, $max, $f),)*
            b("DateTimeZone.ToLocal", 1, 1, to_local),
        ];
        /// The unit and span of the clock test `name`.
        fn test_of(name: &str) -> Option<(Unit, Span)> {
            match name {
                $($name => Some((Unit::$unit, Span::$span)),)*
                _ => None,
            }
        }
    };
}

tests! {
    current_day "Date.IsInCurrentDay" 1 Day Current;
    current_week "Date.IsInCurrentWeek" 1 Week Current;
    current_month "Date.IsInCurrentMonth" 1 Month Current;
    current_quarter "Date.IsInCurrentQuarter" 1 Quarter Current;
    current_year "Date.IsInCurrentYear" 1 Year Current;
    next_day "Date.IsInNextDay" 1 Day Next;
    next_week "Date.IsInNextWeek" 1 Week Next;
    next_month "Date.IsInNextMonth" 1 Month Next;
    next_quarter "Date.IsInNextQuarter" 1 Quarter Next;
    next_year "Date.IsInNextYear" 1 Year Next;
    previous_day "Date.IsInPreviousDay" 1 Day Previous;
    previous_week "Date.IsInPreviousWeek" 1 Week Previous;
    previous_month "Date.IsInPreviousMonth" 1 Month Previous;
    previous_quarter "Date.IsInPreviousQuarter" 1 Quarter Previous;
    previous_year "Date.IsInPreviousYear" 1 Year Previous;
    next_n_days "Date.IsInNextNDays" 2 Day NextN;
    next_n_weeks "Date.IsInNextNWeeks" 2 Week NextN;
    next_n_months "Date.IsInNextNMonths" 2 Month NextN;
    next_n_quarters "Date.IsInNextNQuarters" 2 Quarter NextN;
    next_n_years "Date.IsInNextNYears" 2 Year NextN;
    previous_n_days "Date.IsInPreviousNDays" 2 Day PreviousN;
    previous_n_weeks "Date.IsInPreviousNWeeks" 2 Week PreviousN;
    previous_n_months "Date.IsInPreviousNMonths" 2 Month PreviousN;
    previous_n_quarters "Date.IsInPreviousNQuarters" 2 Quarter PreviousN;
    previous_n_years "Date.IsInPreviousNYears" 2 Year PreviousN;
    year_to_date "Date.IsInYearToDate" 1 Day YearToDate;
    current_hour "DateTime.IsInCurrentHour" 1 Hour Current;
    current_minute "DateTime.IsInCurrentMinute" 1 Minute Current;
    current_second "DateTime.IsInCurrentSecond" 1 Second Current;
    next_hour "DateTime.IsInNextHour" 1 Hour Next;
    next_minute "DateTime.IsInNextMinute" 1 Minute Next;
    next_second "DateTime.IsInNextSecond" 1 Second Next;
    previous_hour "DateTime.IsInPreviousHour" 1 Hour Previous;
    previous_minute "DateTime.IsInPreviousMinute" 1 Minute Previous;
    previous_second "DateTime.IsInPreviousSecond" 1 Second Previous;
    next_n_hours "DateTime.IsInNextNHours" 2 Hour NextN;
    next_n_minutes "DateTime.IsInNextNMinutes" 2 Minute NextN;
    next_n_seconds "DateTime.IsInNextNSeconds" 2 Second NextN;
    previous_n_hours "DateTime.IsInPreviousNHours" 2 Hour PreviousN;
    previous_n_minutes "DateTime.IsInPreviousNMinutes" 2 Minute PreviousN;
    previous_n_seconds "DateTime.IsInPreviousNSeconds" 2 Second PreviousN;
}

/// The local offset from UTC in minutes, when the caller gave a clock.
pub(crate) fn local_offset(interp: &Interp) -> Option<i32> {
    interp.clock_utc_ms()?;
    interp.clock_local_offset_minutes()
}

/// A date, datetime or datetimezone as local ticks since 1899-12-30; `None` for null.
fn local_value(v: &Value, offset: i32) -> Res<Option<i64>> {
    Ok(Some(match v {
        Value::Null => return Ok(None),
        Value::Date(d) => d.saturating_mul(TICKS_PER_DAY),
        Value::DateTime(t) => *t,
        Value::DateTimeZone(t, zone) => t
            .saturating_sub(i64::from(*zone).saturating_mul(TICKS_PER_MINUTE))
            .saturating_add(i64::from(offset).saturating_mul(TICKS_PER_MINUTE)),
        other => return conv_err(other, "DateTime"),
    }))
}

/// The number of the period of `unit` that holds `t`; consecutive periods have consecutive
/// numbers.
fn period(t: i64, unit: Unit, first_day: i64) -> i64 {
    let day = t.div_euclid(TICKS_PER_DAY);
    match unit {
        Unit::Day => day,
        Unit::Week => (day - (weekday(day) - first_day).rem_euclid(7)).div_euclid(7),
        Unit::Month | Unit::Quarter | Unit::Year => {
            let (y, m, _) = ymd(day);
            match unit {
                Unit::Month => y * 12 + m - 1,
                Unit::Quarter => y * 4 + (m - 1) / 3,
                _ => y,
            }
        }
        Unit::Hour => t.div_euclid(TICKS_PER_HOUR),
        Unit::Minute => t.div_euclid(TICKS_PER_MINUTE),
        Unit::Second => t.div_euclid(TICKS_PER_SECOND),
    }
}

/// The count of a next or previous N test (its second argument): a whole number; a huge one
/// reaches as far as the calendar does.
fn count(span: Span, v: &Value) -> Res<i64> {
    Ok(match span {
        Span::NextN | Span::PreviousN => {
            let n = number(v)?;
            if n.fract() != 0.0 {
                return expr_err(format!("The count {n} must be a whole number."));
            }
            n as i64
        }
        _ => 0,
    })
}

fn is_in(interp: &mut Interp, a: &[Value], unit: Unit, span: Span) -> Res<Value> {
    let n = count(span, arg(a, 1))?;
    let (Some(now), Some(offset)) = (local_ticks(interp), local_offset(interp)) else {
        return clock(interp, a);
    };
    let Some(v) = local_value(arg(a, 0), offset)? else {
        return Ok(Value::Null);
    };
    let fd = i64::from(interp.culture.first_day);
    let (p, c) = (period(v, unit, fd), period(now, unit, fd));
    Ok(Value::Logical(match span {
        Span::Current => p == c,
        Span::Next => Some(p) == c.checked_add(1),
        Span::Previous => Some(p) == c.checked_sub(1),
        Span::NextN => p > c && p <= c.saturating_add(n),
        Span::PreviousN => p < c && p >= c.saturating_sub(n),
        Span::YearToDate => {
            period(v, Unit::Year, fd) == period(now, Unit::Year, fd)
                && period(v, Unit::Day, fd) <= period(now, Unit::Day, fd)
        }
    }))
}

/// The first and last days (OLE day numbers, inclusive; the first after the last: none) whose
/// dates the clock test `name` keeps under the evaluation's clock, `count_arg` its second
/// argument (the next and previous N only). The days are those whose period, as [`is_in`] numbers it, the test
/// keeps, found by bisection over the date range (periods only grow with the day), so they agree
/// with the test for every date. `None` when `name` is no clock test, the count is not a whole
/// number (or is given to another test) or no clock was given: the test then runs, and says so.
pub(crate) fn test_days(interp: &Interp, name: &str, count_arg: Option<&Value>) -> Option<(i64, i64)> {
    let (unit, span) = test_of(name)?;
    let n = match (span, count_arg) {
        (Span::NextN | Span::PreviousN, Some(v)) => count(span, v).ok()?,
        (Span::NextN | Span::PreviousN, None) | (_, Some(_)) => return None,
        (_, None) => 0,
    };
    let (now, _) = (local_ticks(interp)?, local_offset(interp)?);
    let fd = i64::from(interp.culture.first_day);
    let of = |unit: Unit| move |day: i64| period(day.saturating_mul(TICKS_PER_DAY), unit, fd);
    let c = period(now, unit, fd);
    let today = period(now, Unit::Day, fd);
    // the periods kept, first and last, as `is_in` compares them
    let (first, last) = match span {
        Span::Current => (Some(c), Some(c)),
        Span::Next => (c.checked_add(1), c.checked_add(1)),
        Span::Previous => (c.checked_sub(1), c.checked_sub(1)),
        Span::NextN => (c.checked_add(1), Some(c.saturating_add(n))),
        Span::PreviousN => (Some(c.saturating_sub(n)), c.checked_sub(1)),
        Span::YearToDate => {
            let year = period(now, Unit::Year, fd);
            let from = first_day_from(year, of(Unit::Year)).unwrap_or(MAX_DAY.saturating_add(1));
            return Some((from, today));
        }
    };
    let (Some(first), Some(last)) = (first, last) else {
        return Some((MAX_DAY, MIN_DAY));
    };
    let from = first_day_from(first, of(unit)).unwrap_or(MAX_DAY.saturating_add(1));
    let to = match last.checked_add(1) {
        Some(after) => first_day_from(after, of(unit)).map_or(MAX_DAY, |d| d.saturating_sub(1)),
        None => MAX_DAY,
    };
    Some((from, to))
}

/// The first day of the date range whose period (`of`, growing with the day) is at least
/// `target`.
fn first_day_from(target: i64, of: impl Fn(i64) -> i64) -> Option<i64> {
    let (mut lo, mut hi) = (MIN_DAY, MAX_DAY);
    if of(hi) < target {
        return None;
    }
    while lo < hi {
        let mid = lo.saturating_add(hi.saturating_sub(lo) / 2);
        if of(mid) >= target {
            hi = mid;
        } else {
            lo = mid.saturating_add(1);
        }
    }
    Some(lo)
}

/// `DateTimeZone.ToLocal`: the same instant in the local zone.
fn to_local(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let Some(offset) = local_offset(interp) else {
        return clock(interp, a);
    };
    let shift = i64::from(offset).saturating_mul(TICKS_PER_MINUTE);
    match arg(a, 0) {
        Value::Null => Ok(Value::Null),
        Value::DateTimeZone(t, zone) => {
            let utc = t.saturating_sub(i64::from(*zone).saturating_mul(TICKS_PER_MINUTE));
            in_range(Value::DateTimeZone(utc.saturating_add(shift), offset))
        }
        other => conv_err(other, "DateTimeZone"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SourceOptions;
    use crate::value::MS_PER_DAY;

    /// The clock tests, with the counts a next or previous N test is given (none for the others).
    fn date_tests() -> Vec<(&'static str, Option<f64>)> {
        let mut out = Vec::new();
        for b in FUNCS.iter().filter(|b| b.name.contains(".IsIn")) {
            if b.max == 2 {
                for n in [0.0, 1.0, 3.0, -2.0] {
                    out.push((b.name, Some(n)));
                }
            } else {
                out.push((b.name, None));
            }
        }
        out
    }

    #[test]
    fn the_days_of_a_test_are_the_dates_it_keeps() {
        // local clocks around year, quarter and month ends and mid-week, at several offsets
        let clocks: &[(i64, i32)] = &[
            (45_427 * MS_PER_DAY + 37_800_000, 60),  // 2024-05-15 11:30 local
            (45_291 * MS_PER_DAY + 84_600_000, 120), // 2023-12-31 23:30 UTC: 2024-01-01 local
            (45_291 * MS_PER_DAY + 3_600_000, -300), // 2023-12-31 01:00 UTC: 2023-12-30 local
            (45_382 * MS_PER_DAY, 0),                // 2024-03-31
            (45_351 * MS_PER_DAY + 43_200_000, 0),   // 2024-02-29 noon
        ];
        for &(utc, offset) in clocks {
            let opts = SourceOptions {
                clock_utc_ms: Some(utc),
                clock_local_offset_minutes: Some(offset),
                ..SourceOptions::default()
            };
            let mut interp = Interp::new(&opts, Vec::new());
            for first_day in [0, 1, 6] {
                interp.culture.first_day = first_day;
                let today = local_ticks(&interp).unwrap().div_euclid(TICKS_PER_DAY);
                for (name, n) in date_tests() {
                    let count = n.map(|n| Value::Number(n.into()));
                    let (first, last) = test_days(&interp, name, count.as_ref()).unwrap();
                    let (unit, span) = test_of(name).unwrap();
                    for day in today - 1500..=today + 1500 {
                        let mut args = vec![Value::Date(day)];
                        args.extend(count.clone());
                        let kept = is_in(&mut interp, &args, unit, span).unwrap();
                        let inside = first <= day && day <= last;
                        assert!(
                            matches!(kept, Value::Logical(k) if k == inside),
                            "{name}({day}, {n:?}) at {utc}{offset:+}, first day {first_day}: days {first}..={last}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_test_without_a_clock_or_a_whole_count_has_no_days() {
        let interp = Interp::new(&SourceOptions::default(), Vec::new());
        assert_eq!(test_days(&interp, "Date.IsInCurrentDay", None), None);
        let opts = SourceOptions {
            clock_utc_ms: Some(45_427 * MS_PER_DAY),
            clock_local_offset_minutes: Some(0),
            ..SourceOptions::default()
        };
        let interp = Interp::new(&opts, Vec::new());
        let n = |x: f64| Value::Number(x.into());
        assert_eq!(test_days(&interp, "Date.IsInNextNDays", Some(&n(1.5))), None);
        assert_eq!(test_days(&interp, "Date.IsInNextNDays", None), None);
        assert_eq!(test_days(&interp, "Date.IsInCurrentDay", Some(&n(1.0))), None);
        assert_eq!(test_days(&interp, "DateTimeZone.ToLocal", None), None);
        // a huge count reaches the end of the date range
        let (first, last) = test_days(&interp, "Date.IsInNextNYears", Some(&n(1e300))).unwrap();
        assert_eq!((first, last), (45_658, MAX_DAY));
    }
}
