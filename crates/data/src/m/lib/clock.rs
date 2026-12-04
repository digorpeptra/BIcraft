//! The `Date.IsIn*` and `DateTime.IsIn*` tests and `DateTimeZone.ToLocal`: functions that compare
//! a value with the clock the caller gave (`SourceOptions::clock_utc_ms` and
//! `clock_local_offset_minutes`). Without a clock they are unsupported, never guessed.
//!
//! A test places the value and the current local time in periods of one unit (day, week, month,
//! quarter, year, hour, minute, second) and compares the period numbers: the current period, the
//! next or the previous one, the next or previous N (which never include the current one), and the
//! year to date (this year, on or before today). Weeks start on the culture's first day. A
//! `datetimezone` is first moved to local time. See docs/formats/data-sources.md, "Added in G108".

use super::datetime::{clock, local_ms};
use super::{Builtin, arg, b, conv_err, number};
use crate::m::convert::{weekday, ymd};
use crate::m::eval::{Interp, MS_PER_DAY, in_range};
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
fn local_offset(interp: &Interp) -> Option<i32> {
    interp.clock_utc_ms()?;
    interp.clock_local_offset_minutes()
}

/// A date, datetime or datetimezone as local milliseconds since 1899-12-30; `None` for null.
fn local_value(v: &Value, offset: i32) -> Res<Option<i64>> {
    Ok(Some(match v {
        Value::Null => return Ok(None),
        Value::Date(d) => d.saturating_mul(MS_PER_DAY),
        Value::DateTime(ms) => *ms,
        Value::DateTimeZone(ms, zone) => ms
            .saturating_sub(i64::from(*zone).saturating_mul(60_000))
            .saturating_add(i64::from(offset).saturating_mul(60_000)),
        other => return conv_err(other, "DateTime"),
    }))
}

/// The number of the period of `unit` that holds `ms`; consecutive periods have consecutive
/// numbers.
fn period(ms: i64, unit: Unit, first_day: i64) -> i64 {
    let day = ms.div_euclid(MS_PER_DAY);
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
        Unit::Hour => ms.div_euclid(3_600_000),
        Unit::Minute => ms.div_euclid(60_000),
        Unit::Second => ms.div_euclid(1000),
    }
}

fn is_in(interp: &mut Interp, a: &[Value], unit: Unit, span: Span) -> Res<Value> {
    let n = match span {
        Span::NextN | Span::PreviousN => {
            // a whole count; a huge one reaches as far as the calendar does
            let n = number(arg(a, 1))?;
            if n.fract() != 0.0 {
                return expr_err(format!("The count {n} must be a whole number."));
            }
            n as i64
        }
        _ => 0,
    };
    let (Some(now), Some(offset)) = (local_ms(interp), local_offset(interp)) else {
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

/// `DateTimeZone.ToLocal`: the same instant in the local zone.
fn to_local(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let Some(offset) = local_offset(interp) else {
        return clock(interp, a);
    };
    let shift = i64::from(offset).saturating_mul(60_000);
    match arg(a, 0) {
        Value::Null => Ok(Value::Null),
        Value::DateTimeZone(ms, zone) => {
            let utc = ms.saturating_sub(i64::from(*zone).saturating_mul(60_000));
            in_range(Value::DateTimeZone(utc.saturating_add(shift), offset))
        }
        other => conv_err(other, "DateTimeZone"),
    }
}
