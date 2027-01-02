//! `#date`, `#datetime`, `#datetimezone`, `#time`, `#duration` and the
//! `Date.*`, `DateTime.*`, `DateTimeZone.*`, `Time.*`, `Duration.*` functions.
//! Functions reading the clock need the clock the caller gives (`SourceOptions::clock_utc_ms`).
//!
//! Role: evaluate date

use super::{Builtin, arg, b, conv_err, culture_arg, int, number, opt_number, opt_text, text_read};
use crate::m::convert::{self, CultureInfo, days_in_month, make_date, split_ticks, weekday, ymd};
use crate::m::eval::{
    Interp, TICKS_PER_DAY, TICKS_PER_HOUR, TICKS_PER_MINUTE, TICKS_PER_MS, TICKS_PER_SECOND, date_ticks,
    whole,
};
use crate::m::hijri;
use crate::m::value::{Kind, MType, Res, Value, err, expr_err, unsupported};

pub(crate) static FUNCS: &[Builtin] = &[
    b("#date", 3, 3, hash_date),
    b("#datetime", 6, 6, hash_datetime),
    b("#datetimezone", 8, 8, hash_datetimezone),
    b("#time", 3, 3, hash_time),
    b("#duration", 4, 4, hash_duration),
    b("Date.From", 1, 2, date_from),
    b("Date.FromText", 1, 2, date_from_text),
    b("Date.ToText", 1, 3, to_text),
    b("Date.Year", 1, 1, year),
    b("Date.Month", 1, 1, month),
    b("Date.Day", 1, 1, day),
    b("Date.DayOfWeek", 1, 2, day_of_week),
    b("Date.DayOfWeekName", 1, 2, day_of_week_name),
    b("Date.DayOfYear", 1, 1, day_of_year),
    b("Date.DaysInMonth", 1, 1, days_in_month_fn),
    b("Date.WeekOfYear", 1, 2, week_of_year),
    b("Date.WeekOfMonth", 1, 2, week_of_month),
    b("Date.QuarterOfYear", 1, 1, quarter_of_year),
    b("Date.MonthName", 1, 2, month_name),
    b("Date.IsLeapYear", 1, 1, is_leap_year),
    b("Date.AddDays", 2, 2, add_days),
    b("Date.AddWeeks", 2, 2, add_weeks),
    b("Date.AddMonths", 2, 2, add_months),
    b("Date.AddQuarters", 2, 2, add_quarters),
    b("Date.AddYears", 2, 2, add_years),
    b("Date.StartOfDay", 1, 1, start_of_day),
    b("Date.EndOfDay", 1, 1, end_of_day),
    b("Date.StartOfWeek", 1, 2, start_of_week),
    b("Date.EndOfWeek", 1, 2, end_of_week),
    b("Date.StartOfMonth", 1, 1, start_of_month),
    b("Date.EndOfMonth", 1, 1, end_of_month),
    b("Date.StartOfQuarter", 1, 1, start_of_quarter),
    b("Date.EndOfQuarter", 1, 1, end_of_quarter),
    b("Date.StartOfYear", 1, 1, start_of_year),
    b("Date.EndOfYear", 1, 1, end_of_year),
    b("Date.ToRecord", 1, 1, date_to_record),
    b("DateTime.From", 1, 2, datetime_from),
    b("DateTime.FromText", 1, 2, datetime_from_text),
    b("DateTime.ToText", 1, 3, to_text),
    b("DateTime.Date", 1, 1, datetime_date),
    b("DateTime.Time", 1, 1, datetime_time),
    b("DateTime.AddZone", 2, 3, add_zone),
    b("DateTime.ToRecord", 1, 1, datetime_to_record),
    b("DateTime.LocalNow", 0, 0, local_now),
    b("DateTime.FixedLocalNow", 0, 0, local_now),
    b("DateTimeZone.LocalNow", 0, 0, local_now_zone),
    b("DateTimeZone.FixedLocalNow", 0, 0, local_now_zone),
    b("DateTimeZone.UtcNow", 0, 0, utc_now),
    b("DateTimeZone.FixedUtcNow", 0, 0, utc_now),
    b("DateTimeZone.From", 1, 2, dtz_from),
    b("DateTimeZone.FromText", 1, 2, dtz_from_text),
    b("DateTimeZone.ToText", 1, 3, to_text),
    b("DateTimeZone.RemoveZone", 1, 1, remove_zone),
    b("DateTimeZone.ZoneHours", 1, 1, zone_hours),
    b("DateTimeZone.ZoneMinutes", 1, 1, zone_minutes),
    b("DateTimeZone.ToUtc", 1, 1, to_utc),
    b("DateTimeZone.SwitchZone", 2, 3, switch_zone),
    b("Time.From", 1, 2, time_from),
    b("Time.FromText", 1, 2, time_from_text),
    b("Time.ToText", 1, 3, to_text),
    b("Time.Hour", 1, 1, hour),
    b("Time.Minute", 1, 1, minute),
    b("Time.Second", 1, 1, second),
    b("Time.StartOfHour", 1, 1, start_of_hour),
    b("Time.EndOfHour", 1, 1, end_of_hour),
    b("Duration.From", 1, 1, duration_from),
    b("Duration.FromText", 1, 1, duration_from_text),
    b("Duration.ToText", 1, 2, duration_to_text),
    b("Duration.Days", 1, 1, duration_days),
    b("Duration.Hours", 1, 1, duration_hours),
    b("Duration.Minutes", 1, 1, duration_minutes),
    b("Duration.Seconds", 1, 1, duration_seconds),
    b("Duration.TotalDays", 1, 1, total_days),
    b("Duration.TotalHours", 1, 1, total_hours),
    b("Duration.TotalMinutes", 1, 1, total_minutes),
    b("Duration.TotalSeconds", 1, 1, total_seconds),
];

pub(crate) fn clock(_: &mut Interp, _: &[Value]) -> Res<Value> {
    unsupported("a function that reads the current date or time (non-deterministic)")
}

/// The UTC clock, when the caller gave one (`SourceOptions::clock_utc_ms`, set by a refresh).
fn utc_now(interp: &mut Interp, _: &[Value]) -> Res<Value> {
    match interp.clock_utc_ms() {
        Some(ms) => super::super::eval::in_range(Value::DateTimeZone(ms.saturating_mul(TICKS_PER_MS), 0)),
        None => clock(interp, &[]),
    }
}

/// The local clock: the UTC clock plus the caller's offset (`SourceOptions::clock_local_offset_minutes`),
/// as a `datetime`.
fn local_now(interp: &mut Interp, _: &[Value]) -> Res<Value> {
    match local_ticks(interp) {
        Some(t) => super::super::eval::in_range(Value::DateTime(t)),
        None => clock(interp, &[]),
    }
}

/// The local clock as a `datetimezone` with the offset.
fn local_now_zone(interp: &mut Interp, _: &[Value]) -> Res<Value> {
    match (local_ticks(interp), interp.clock_local_offset_minutes()) {
        (Some(t), Some(off)) => super::super::eval::in_range(Value::DateTimeZone(t, off)),
        _ => clock(interp, &[]),
    }
}

pub(crate) fn local_ticks(interp: &Interp) -> Option<i64> {
    let off = interp.clock_local_offset_minutes()?;
    interp
        .clock_utc_ms()?
        .checked_mul(TICKS_PER_MS)?
        .checked_add(i64::from(off).checked_mul(TICKS_PER_MINUTE)?)
}

/// Hours, minutes and (fractional) seconds → ticks of the day.
pub(in crate::m) fn clock_ticks(h: f64, mi: f64, s: f64) -> Res<i64> {
    let (Some(h), Some(mi)) = (whole(h), whole(mi)) else {
        return expr_err("Hours and minutes must be whole numbers.");
    };
    if !(0.0..60.0).contains(&s) {
        return expr_err(format!("The seconds value {s} is out of range."));
    }
    let whole_s = s.trunc();
    let fraction = ((s - whole_s) * TICKS_PER_SECOND as f64).round() as i64;
    convert::time_ticks(h, mi, whole_s as i64, fraction.min(TICKS_PER_SECOND - 1)).or_else(expr_err)
}

fn ints3(a: &[Value]) -> Res<(i64, i64, i64)> {
    Ok((int(arg(a, 0))?, int(arg(a, 1))?, int(arg(a, 2))?))
}

fn hash_date(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let (y, m, d) = ints3(a)?;
    Ok(Value::Date(make_date(y, m, d)?))
}

/// The time of day of a `#datetime` or a `#datetimezone`, whose hour 24 no day has.
fn moment_ticks(a: &[Value]) -> Res<i64> {
    let ticks = clock_ticks(number(arg(a, 3))?, number(arg(a, 4))?, number(arg(a, 5))?)?;
    if ticks >= TICKS_PER_DAY {
        return expr_err("The hour must be from 0 to 23.");
    }
    Ok(ticks)
}

fn hash_datetime(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let (y, m, d) = ints3(a)?;
    let day = make_date(y, m, d)?;
    let ticks = moment_ticks(a)?;
    Ok(Value::DateTime(date_ticks(day)? + ticks))
}

fn hash_datetimezone(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let (y, m, d) = ints3(a)?;
    let day = make_date(y, m, d)?;
    let ticks = moment_ticks(a)?;
    let offset = offset_minutes(int(arg(a, 6))?, int(arg(a, 7))?)?;
    Ok(Value::DateTimeZone(date_ticks(day)? + ticks, offset))
}

fn hash_time(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(Value::Time(clock_ticks(
        number(arg(a, 0))?,
        number(arg(a, 1))?,
        number(arg(a, 2))?,
    )?))
}

fn hash_duration(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let units = [TICKS_PER_DAY, TICKS_PER_HOUR, TICKS_PER_MINUTE, TICKS_PER_SECOND];
    let mut total = 0i128;
    for (i, unit) in units.into_iter().enumerate() {
        let n = number(arg(a, i))?;
        // a whole number is counted exactly: a long duration has more ticks than a double's digits
        total += match whole(n) {
            Some(n) => i128::from(n) * i128::from(unit),
            None => i128::from(crate::m::eval::ticks_from_f64(n * unit as f64)?),
        };
    }
    match i64::try_from(total) {
        Ok(t) => Ok(Value::Duration(t)),
        Err(_) => expr_err("The duration is out of range."),
    }
}

// ---------------------------------------------------------------------------
// Decomposition.

#[derive(Clone, Copy)]
enum DKind {
    Date,
    DateTime,
    Zone(i32),
}

/// (OLE day, ticks of the day, kind) of a date, datetime or datetimezone.
fn parts(v: &Value) -> Res<Option<(i64, i64, DKind)>> {
    Ok(Some(match v {
        Value::Null => return Ok(None),
        Value::Date(d) => (*d, 0, DKind::Date),
        Value::DateTime(ticks) => {
            let (d, t) = split_ticks(*ticks);
            (d, t, DKind::DateTime)
        }
        Value::DateTimeZone(ticks, o) => {
            let (d, t) = split_ticks(*ticks);
            (d, t, DKind::Zone(*o))
        }
        other => return conv_err(other, "Date"),
    }))
}

fn rebuild(day: i64, ticks: i64, k: DKind) -> Res<Value> {
    if !(crate::m::eval::MIN_DAY..=crate::m::eval::MAX_DAY).contains(&day) {
        return err("Expression.Error", "The date is out of range.");
    }
    Ok(match k {
        DKind::Date => Value::Date(day),
        DKind::DateTime => Value::DateTime(date_ticks(day)? + ticks),
        DKind::Zone(o) => Value::DateTimeZone(date_ticks(day)? + ticks, o),
    })
}

fn with_date(a: &[Value], f: impl FnOnce(i64, i64, i64, i64) -> Res<f64>) -> Res<Value> {
    match parts(arg(a, 0))? {
        None => Ok(Value::Null),
        Some((d, _, _)) => {
            let (y, m, dd) = ymd(d);
            Ok(Value::num(f(d, y, m, dd)?))
        }
    }
}

fn year(_: &mut Interp, a: &[Value]) -> Res<Value> {
    with_date(a, |_, y, _, _| Ok(y as f64))
}

fn month(_: &mut Interp, a: &[Value]) -> Res<Value> {
    with_date(a, |_, _, m, _| Ok(m as f64))
}

fn day(_: &mut Interp, a: &[Value]) -> Res<Value> {
    with_date(a, |_, _, _, d| Ok(d as f64))
}

fn first_day(interp: &Interp, v: &Value) -> Res<i64> {
    Ok(match opt_number(v)? {
        None => i64::from(interp.culture.first_day),
        Some(n) => whole(n)
            .filter(|d| (0..7).contains(d))
            .map_or_else(|| expr_err("Bad first day of week."), Ok)?,
    })
}

fn day_of_week(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let fd = first_day(interp, arg(a, 1))?;
    with_date(a, |d, _, _, _| Ok((weekday(d) - fd).rem_euclid(7) as f64))
}

fn day_of_week_name(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let c = culture_arg(interp, arg(a, 1))?;
    match parts(arg(a, 0))? {
        None => Ok(Value::Null),
        Some((d, _, _)) => Ok(Value::text(
            c.days.get(weekday(d) as usize).copied().unwrap_or(""),
        )),
    }
}

fn day_of_year(_: &mut Interp, a: &[Value]) -> Res<Value> {
    with_date(a, |d, y, _, _| Ok((d - make_date(y, 1, 1)? + 1) as f64))
}

fn days_in_month_fn(_: &mut Interp, a: &[Value]) -> Res<Value> {
    with_date(a, |_, y, m, _| Ok(days_in_month(y, m) as f64))
}

fn week_of_year(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let fd = first_day(interp, arg(a, 1))?;
    with_date(a, |d, y, _, _| {
        let jan1 = make_date(y, 1, 1)?;
        let offset = (weekday(jan1) - fd).rem_euclid(7);
        Ok(((d - jan1 + offset) / 7 + 1) as f64)
    })
}

fn week_of_month(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let fd = first_day(interp, arg(a, 1))?;
    with_date(a, |d, y, m, _| {
        let first = make_date(y, m, 1)?;
        let offset = (weekday(first) - fd).rem_euclid(7);
        Ok(((d - first + offset) / 7 + 1) as f64)
    })
}

fn quarter_of_year(_: &mut Interp, a: &[Value]) -> Res<Value> {
    with_date(a, |_, _, m, _| Ok(((m - 1) / 3 + 1) as f64))
}

fn month_name(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let c = culture_arg(interp, arg(a, 1))?;
    match parts(arg(a, 0))? {
        None => Ok(Value::Null),
        Some((d, _, _)) => {
            let (_, m, _) = ymd(d);
            Ok(Value::text(c.months.get((m - 1) as usize).copied().unwrap_or("")))
        }
    }
}

fn is_leap_year(_: &mut Interp, a: &[Value]) -> Res<Value> {
    match parts(arg(a, 0))? {
        None => Ok(Value::Null),
        Some((d, _, _)) => {
            let (y, _, _) = ymd(d);
            Ok(Value::Logical(days_in_month(y, 2) == 29))
        }
    }
}

fn shift_days(a: &[Value], per: i64) -> Res<Value> {
    let n = int(arg(a, 1))?;
    match parts(arg(a, 0))? {
        None => Ok(Value::Null),
        Some((d, ticks, k)) => {
            let Some(nd) = n.checked_mul(per).and_then(|x| x.checked_add(d)) else {
                return err("Expression.Error", "The date is out of range.");
            };
            rebuild(nd, ticks, k)
        }
    }
}

fn add_days(_: &mut Interp, a: &[Value]) -> Res<Value> {
    shift_days(a, 1)
}

fn add_weeks(_: &mut Interp, a: &[Value]) -> Res<Value> {
    shift_days(a, 7)
}

fn shift_months(a: &[Value], per: i64) -> Res<Value> {
    let n = int(arg(a, 1))?;
    match parts(arg(a, 0))? {
        None => Ok(Value::Null),
        Some((d, ticks, k)) => {
            let (y, m, dd) = ymd(d);
            let Some(total) = n.checked_mul(per).and_then(|x| x.checked_add(y * 12 + m - 1)) else {
                return err("Expression.Error", "The date is out of range.");
            };
            let (ny, nm) = (total.div_euclid(12), total.rem_euclid(12) + 1);
            if !(1..=9999).contains(&ny) {
                return err("Expression.Error", "The date is out of range.");
            }
            let nd = dd.min(days_in_month(ny, nm));
            rebuild(make_date(ny, nm, nd)?, ticks, k)
        }
    }
}

fn add_months(_: &mut Interp, a: &[Value]) -> Res<Value> {
    shift_months(a, 1)
}

fn add_quarters(_: &mut Interp, a: &[Value]) -> Res<Value> {
    shift_months(a, 3)
}

fn add_years(_: &mut Interp, a: &[Value]) -> Res<Value> {
    shift_months(a, 12)
}

/// Applies `f(day, y, m, d) -> new day` and `end` (whether to set the time to the end of day).
fn boundary(a: &[Value], end: bool, f: impl FnOnce(i64, i64, i64, i64) -> Res<i64>) -> Res<Value> {
    match parts(arg(a, 0))? {
        None => Ok(Value::Null),
        Some((d, _, k)) => {
            let (y, m, dd) = ymd(d);
            let nd = f(d, y, m, dd)?;
            let ticks = if end { TICKS_PER_DAY - 1 } else { 0 };
            rebuild(nd, ticks, k)
        }
    }
}

fn start_of_day(_: &mut Interp, a: &[Value]) -> Res<Value> {
    boundary(a, false, |d, _, _, _| Ok(d))
}

fn end_of_day(_: &mut Interp, a: &[Value]) -> Res<Value> {
    boundary(a, true, |d, _, _, _| Ok(d))
}

fn start_of_week(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let fd = first_day(interp, arg(a, 1))?;
    boundary(a, false, |d, _, _, _| Ok(d - (weekday(d) - fd).rem_euclid(7)))
}

fn end_of_week(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let fd = first_day(interp, arg(a, 1))?;
    boundary(a, true, |d, _, _, _| Ok(d - (weekday(d) - fd).rem_euclid(7) + 6))
}

fn start_of_month(_: &mut Interp, a: &[Value]) -> Res<Value> {
    boundary(a, false, |_, y, m, _| make_date(y, m, 1))
}

fn end_of_month(_: &mut Interp, a: &[Value]) -> Res<Value> {
    boundary(a, true, |_, y, m, _| make_date(y, m, days_in_month(y, m)))
}

fn start_of_quarter(_: &mut Interp, a: &[Value]) -> Res<Value> {
    boundary(a, false, |_, y, m, _| make_date(y, (m - 1) / 3 * 3 + 1, 1))
}

fn end_of_quarter(_: &mut Interp, a: &[Value]) -> Res<Value> {
    boundary(a, true, |_, y, m, _| {
        let qm = (m - 1) / 3 * 3 + 3;
        make_date(y, qm, days_in_month(y, qm))
    })
}

fn start_of_year(_: &mut Interp, a: &[Value]) -> Res<Value> {
    boundary(a, false, |_, y, _, _| make_date(y, 1, 1))
}

fn end_of_year(_: &mut Interp, a: &[Value]) -> Res<Value> {
    boundary(a, true, |_, y, _, _| make_date(y, 12, 31))
}

fn date_to_record(_: &mut Interp, a: &[Value]) -> Res<Value> {
    match parts(arg(a, 0))? {
        None => Ok(Value::Null),
        Some((d, _, _)) => {
            let (y, m, dd) = ymd(d);
            Ok(Value::record(vec![
                ("Year", Value::num(y as f64)),
                ("Month", Value::num(m as f64)),
                ("Day", Value::num(dd as f64)),
            ]))
        }
    }
}

fn datetime_to_record(_: &mut Interp, a: &[Value]) -> Res<Value> {
    match parts(arg(a, 0))? {
        None => Ok(Value::Null),
        Some((d, ticks, _)) => {
            let (y, m, dd) = ymd(d);
            Ok(Value::record(vec![
                ("Year", Value::num(y as f64)),
                ("Month", Value::num(m as f64)),
                ("Day", Value::num(dd as f64)),
                ("Hour", Value::num((ticks / TICKS_PER_HOUR) as f64)),
                ("Minute", Value::num((ticks / TICKS_PER_MINUTE % 60) as f64)),
                ("Second", Value::num(clock_seconds(ticks))),
            ]))
        }
    }
}

// ---------------------------------------------------------------------------
// Conversions.

/// Options of the `*.FromText` / `*.ToText` functions: a record `[Format, Culture]`,
/// or (older signatures) a format text and a culture text.
/// Options of the `*.FromText` (`parse`) and `*.ToText` functions: a record
/// `[Format, Culture]`, or the older forms `FromText(text, culture)` and
/// `ToText(value, format, culture)`.
fn options(interp: &Interp, a: &[Value], parse: bool) -> Res<(Option<String>, CultureInfo)> {
    match arg(a, 1) {
        Value::Record(r) => {
            let fmt = match r.get("Format") {
                Some(Value::Text(t)) => Some(t.to_string()),
                _ => None,
            };
            let c = match r.get("Culture") {
                Some(Value::Text(t)) => interp.culture.named(t),
                _ => interp.culture.clone(),
            };
            Ok((fmt, c))
        }
        v if parse => Ok((None, culture_arg(interp, v)?)),
        v => {
            let fmt = opt_text(v)?.map(str::to_string);
            let c = culture_arg(interp, arg(a, 2))?;
            Ok((fmt, c))
        }
    }
}

fn convert_value(interp: &Interp, v: &Value, kind: Kind, culture: &Value) -> Res<Value> {
    let c = culture_arg(interp, culture)?;
    convert::convert_to(v, &MType::prim(kind), &c)
}

fn date_from(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    convert_value(interp, arg(a, 0), Kind::Date, arg(a, 1))
}

fn datetime_from(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    convert_value(interp, arg(a, 0), Kind::DateTime, arg(a, 1))
}

fn time_from(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    convert_value(interp, arg(a, 0), Kind::Time, arg(a, 1))
}

/// `DateTimeZone.From(value, culture)`: a value without an offset has the local one, when the
/// caller gave it (`SourceOptions::clock_local_offset_minutes`); without it, it is refused.
fn dtz_from(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    if let Value::Text(_) = arg(a, 0) {
        return dtz_from_text(interp, a);
    }
    convert_value(interp, arg(a, 0), Kind::DateTimeZone, arg(a, 1))
}

fn dtz_from_text(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let (ticks, offset) = match text_to_ticks(interp, a)? {
        None => return Ok(Value::Null),
        Some(Some(parsed)) => parsed,
        Some(None) => {
            return err(
                "DataFormat.Error",
                "We couldn't parse the input provided as a DateTimeZone value.",
            );
        }
    };
    match offset.or_else(|| super::clock::local_offset(interp).and(interp.culture.offset_of_local(ticks))) {
        Some(o) => super::super::eval::in_range(Value::DateTimeZone(ticks, o)),
        None => unsupported(
            "a conversion to datetimezone without an explicit offset (depends on the machine's time zone)",
        ),
    }
}

fn duration_from(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    convert_value(interp, arg(a, 0), Kind::Duration, &Value::Null)
}

/// The seconds of a time of day, with their fraction.
fn clock_seconds(t: i64) -> f64 {
    (t % TICKS_PER_MINUTE) as f64 / TICKS_PER_SECOND as f64
}

/// Parses text with a .NET custom format (`dd/MM/yyyy`, `yyyyMMdd HH:mm`, …) or a standard one: the ticks, and
/// the offset a `z` or a `K` read.
fn parse_with_format(s: &str, fmt: &str, c: &CultureInfo) -> Option<(i64, Option<i32>)> {
    // a letter alone is a standard format
    let standard = match fmt {
        "o" | "O" => Some("yyyy'-'MM'-'dd'T'HH':'mm':'ss'.'fffffffK".to_string()),
        _ => bicraft_locale::datefmt::standard_pattern(fmt, c.loc),
    };
    // the round-trip and sortable formats are Gregorian in every culture
    let hijri = c.hijri && !matches!(fmt, "o" | "O" | "s" | "u");
    let months = if hijri { &hijri::MONTHS } else { &c.months };
    let f: Vec<char> = standard.as_deref().unwrap_or(fmt).chars().collect();
    let t: Vec<char> = s.trim().chars().collect();
    let (mut i, mut j) = (0usize, 0usize);
    let (mut y, mut mo, mut d, mut h, mut mi, mut sec, mut fraction) =
        (1i64, 1i64, 1i64, 0i64, 0i64, 0i64, 0i64);
    let mut pm: Option<bool> = None;
    let mut offset: Option<i32> = None;
    let digits = |j: &mut usize, min: usize, max: usize| -> Option<i64> {
        let start = *j;
        while *j < t.len() && *j - start < max && t.get(*j).is_some_and(char::is_ascii_digit) {
            *j += 1;
        }
        if *j - start < min {
            return None;
        }
        t.get(start..*j)?.iter().collect::<String>().parse().ok()
    };
    while let Some(&ch) = f.get(i) {
        let mut n = 1;
        while f.get(i + n) == Some(&ch) {
            n += 1;
        }
        match ch {
            'y' => {
                y = digits(&mut j, n.min(4), if n <= 2 { 2 } else { 4 })?;
                y = if hijri && n <= 2 {
                    // the hundred years to 1451 (ours: .NET documents that there is a last year, not which)
                    y + if y <= 51 { 1400 } else { 1300 }
                } else if hijri {
                    y
                } else if n <= 2 {
                    c.loc.two_digit_year(y)
                } else {
                    c.loc.gregorian_year(y)
                };
            }
            'M' if n >= 3 => {
                let rest: String = t.get(j..)?.iter().collect();
                let lower = rest.to_lowercase();
                let mut hit = None;
                for (k, name) in months.iter().enumerate() {
                    let cand = if n == 3 && !hijri {
                        name.chars().take(3).collect::<String>()
                    } else {
                        name.to_string()
                    };
                    if lower.starts_with(&cand.to_lowercase()) {
                        hit = Some((k as i64 + 1, cand.chars().count()));
                        break;
                    }
                }
                let (m, len) = hit?;
                mo = m;
                j += len;
            }
            'M' => mo = digits(&mut j, n.min(2), 2)?,
            'd' if n >= 3 => {
                while j < t.len() && t.get(j).is_some_and(|c| c.is_alphabetic()) {
                    j += 1;
                }
            }
            'd' => d = digits(&mut j, n.min(2), 2)?,
            'H' | 'h' => h = digits(&mut j, n.min(2), 2)?,
            'm' => mi = digits(&mut j, n.min(2), 2)?,
            's' => sec = digits(&mut j, n.min(2), 2)?,
            'f' | 'F' => {
                // the letters say how many digits may be there; fewer count as tenths, hundredths, …
                let from = j;
                digits(&mut j, 1, n)?;
                let read: String = t.get(from..j)?.iter().collect();
                fraction = convert::fraction_ticks(&read);
            }
            't' => {
                let rest: String = t.get(j..)?.iter().collect::<String>().to_ascii_uppercase();
                if rest.starts_with("PM") {
                    pm = Some(true);
                } else if rest.starts_with("AM") {
                    pm = Some(false);
                } else {
                    return None;
                }
                j += if n == 1 { 1 } else { 2 };
            }
            'K' if matches!(t.get(j), Some('Z' | 'z')) => {
                offset = Some(0);
                j += 1;
            }
            // no offset written
            'K' if j == t.len() => {}
            'z' | 'K' => {
                let sign = match t.get(j)? {
                    '+' => 1,
                    '-' => -1,
                    _ => return None,
                };
                j += 1;
                let hours = digits(&mut j, n.min(2), 2)?;
                let minutes = if ch == 'K' || n >= 3 {
                    if t.get(j) != Some(&':') {
                        return None;
                    }
                    j += 1;
                    digits(&mut j, 2, 2)?
                } else {
                    0
                };
                if hours > 14 || minutes > 59 {
                    return None;
                }
                offset = Some(sign * (hours * 60 + minutes) as i32);
            }
            '\'' | '"' => {
                i += 1;
                while let Some(&q) = f.get(i) {
                    if q == ch {
                        break;
                    }
                    if t.get(j) != Some(&q) {
                        return None;
                    }
                    i += 1;
                    j += 1;
                }
                i += 1;
                continue;
            }
            other => {
                for _ in 0..n {
                    let lit = if other == '/' {
                        c.date_sep.chars().next().unwrap_or('/')
                    } else {
                        other
                    };
                    if t.get(j) != Some(&lit) && t.get(j) != Some(&other) {
                        return None;
                    }
                    j += 1;
                }
            }
        }
        i += n;
    }
    if j != t.len() {
        return None;
    }
    if let Some(pm) = pm {
        h = if pm { h % 12 + 12 } else { h % 12 };
    }
    let day = if hijri {
        hijri::to_serial(y, mo, d)?
    } else {
        crate::value::ole_date(y, mo, d).ok()?
    };
    let t = convert::time_ticks(h, mi, sec, fraction).ok()?;
    Some((day.checked_mul(TICKS_PER_DAY)?.checked_add(t)?, offset))
}

/// Ticks and optional offset parsed from text.
type Parsed = Option<(i64, Option<i32>)>;

/// `None` for a null input; `Some(None)` when the text does not parse.
fn text_to_ticks(interp: &Interp, a: &[Value]) -> Res<Option<Parsed>> {
    let Some(s) = text_read(arg(a, 0))? else {
        return Ok(None);
    };
    let (fmt, c) = options(interp, a, true)?;
    Ok(Some(match fmt {
        Some(f) => parse_with_format(s, &f, &c),
        None => convert::datetime_from_text(s, &c),
    }))
}

fn date_from_text(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    match text_to_ticks(interp, a)? {
        None => Ok(Value::Null),
        Some(Some((ticks, _))) => Ok(Value::Date(split_ticks(ticks).0)),
        Some(None) => err(
            "DataFormat.Error",
            "We couldn't parse the input provided as a Date value.",
        ),
    }
}

fn datetime_from_text(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    if let Some(s) = text_read(arg(a, 0))?
        && let (None, c) = options(interp, a, true)?
        && let Some(ticks) = convert::local_from_text(s, &c)
    {
        return Ok(Value::DateTime(ticks));
    }
    match text_to_ticks(interp, a)? {
        None => Ok(Value::Null),
        Some(Some((ticks, _))) => Ok(Value::DateTime(ticks)),
        Some(None) => err(
            "DataFormat.Error",
            "We couldn't parse the input provided as a DateTime value.",
        ),
    }
}

fn time_from_text(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let Some(s) = text_read(arg(a, 0))? else {
        return Ok(Value::Null);
    };
    let (fmt, c) = options(interp, a, true)?;
    let r = match fmt {
        Some(f) => parse_with_format(s, &f, &c).map(|(ticks, _)| split_ticks(ticks).1),
        None => convert::time_from_text(s, &c),
    };
    match r {
        Some(ticks) => Ok(Value::Time(ticks)),
        None => err(
            "DataFormat.Error",
            "We couldn't parse the input provided as a Time value.",
        ),
    }
}

fn to_text(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let v = arg(a, 0);
    if v.is_null() {
        return Ok(Value::Null);
    }
    let (fmt, c) = options(interp, a, false)?;
    let out = match fmt {
        None => convert::to_text(v, &c),
        Some(f) => convert::format_datetime(v, &f, &c),
    };
    match out {
        Some(s) => Ok(Value::text(s)),
        None => conv_err(v, "Date"),
    }
}

fn datetime_date(_: &mut Interp, a: &[Value]) -> Res<Value> {
    match parts(arg(a, 0))? {
        None => Ok(Value::Null),
        Some((d, _, _)) => Ok(Value::Date(d)),
    }
}

fn datetime_time(_: &mut Interp, a: &[Value]) -> Res<Value> {
    match parts(arg(a, 0))? {
        None => Ok(Value::Null),
        Some((_, ticks, _)) => Ok(Value::Time(ticks)),
    }
}

/// A time zone offset in minutes from hours and optional minutes (±14:00 at most).
fn offset_arg(a: &[Value]) -> Res<i32> {
    let h = int(arg(a, 1))?;
    let m = opt_number(arg(a, 2))?.map_or(Ok(0), |_| int(arg(a, 2)))?;
    offset_minutes(h, m)
}

/// Hours and minutes as minutes, which must not pass 14 hours either way.
fn offset_minutes(h: i64, m: i64) -> Res<i32> {
    match h.checked_mul(60).and_then(|h| h.checked_add(m)) {
        Some(offset @ -840..=840) if m.abs() <= 59 => Ok(offset as i32),
        _ => expr_err(format!("The time zone offset {h}:{m} is out of range.")),
    }
}

fn add_zone(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let o = offset_arg(a)?;
    match arg(a, 0) {
        Value::Null => Ok(Value::Null),
        Value::DateTime(ticks) => Ok(Value::DateTimeZone(*ticks, o)),
        Value::Date(d) => Ok(Value::DateTimeZone(date_ticks(*d)?, o)),
        other => conv_err(other, "DateTime"),
    }
}

fn remove_zone(_: &mut Interp, a: &[Value]) -> Res<Value> {
    match arg(a, 0) {
        Value::Null => Ok(Value::Null),
        Value::DateTimeZone(ticks, _) => Ok(Value::DateTime(*ticks)),
        other => conv_err(other, "DateTimeZone"),
    }
}

fn zone_hours(_: &mut Interp, a: &[Value]) -> Res<Value> {
    match arg(a, 0) {
        Value::Null => Ok(Value::Null),
        Value::DateTimeZone(_, o) => Ok(Value::num(f64::from(o / 60))),
        other => conv_err(other, "DateTimeZone"),
    }
}

fn zone_minutes(_: &mut Interp, a: &[Value]) -> Res<Value> {
    match arg(a, 0) {
        Value::Null => Ok(Value::Null),
        Value::DateTimeZone(_, o) => Ok(Value::num(f64::from(o % 60))),
        other => conv_err(other, "DateTimeZone"),
    }
}

fn to_utc(_: &mut Interp, a: &[Value]) -> Res<Value> {
    match arg(a, 0) {
        Value::Null => Ok(Value::Null),
        Value::DateTimeZone(ticks, o) => crate::m::eval::in_range(Value::DateTimeZone(
            ticks.saturating_sub(i64::from(*o) * TICKS_PER_MINUTE),
            0,
        )),
        other => conv_err(other, "DateTimeZone"),
    }
}

fn switch_zone(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let o = offset_arg(a)?;
    match arg(a, 0) {
        Value::Null => Ok(Value::Null),
        Value::DateTimeZone(ticks, old) => crate::m::eval::in_range(Value::DateTimeZone(
            ticks
                .saturating_sub(i64::from(*old) * TICKS_PER_MINUTE)
                .saturating_add(i64::from(o) * TICKS_PER_MINUTE),
            o,
        )),
        other => conv_err(other, "DateTimeZone"),
    }
}

fn time_part(a: &[Value]) -> Res<Option<i64>> {
    Ok(match arg(a, 0) {
        Value::Null => None,
        Value::Time(ticks) => Some(*ticks),
        Value::DateTime(ticks) | Value::DateTimeZone(ticks, _) => Some(split_ticks(*ticks).1),
        other => return conv_err(other, "Time"),
    })
}

fn hour(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(time_part(a)?.map_or(Value::Null, |ticks| Value::num((ticks / TICKS_PER_HOUR) as f64)))
}

fn minute(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(time_part(a)?.map_or(Value::Null, |ticks| {
        Value::num((ticks / TICKS_PER_MINUTE % 60) as f64)
    }))
}

fn second(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(time_part(a)?.map_or(Value::Null, |ticks| Value::num(clock_seconds(ticks))))
}

fn start_of_hour(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(match arg(a, 0) {
        Value::Null => Value::Null,
        Value::Time(ticks) => Value::Time(ticks - ticks % TICKS_PER_HOUR),
        Value::DateTime(ticks) => Value::DateTime(ticks - ticks.rem_euclid(TICKS_PER_HOUR)),
        Value::DateTimeZone(ticks, o) => Value::DateTimeZone(ticks - ticks.rem_euclid(TICKS_PER_HOUR), *o),
        other => return conv_err(other, "Time"),
    })
}

fn end_of_hour(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(match arg(a, 0) {
        Value::Null => Value::Null,
        Value::Time(ticks) => Value::Time(ticks - ticks % TICKS_PER_HOUR + TICKS_PER_HOUR - 1),
        Value::DateTime(ticks) => {
            Value::DateTime(ticks - ticks.rem_euclid(TICKS_PER_HOUR) + TICKS_PER_HOUR - 1)
        }
        Value::DateTimeZone(ticks, o) => {
            Value::DateTimeZone(ticks - ticks.rem_euclid(TICKS_PER_HOUR) + TICKS_PER_HOUR - 1, *o)
        }
        other => return conv_err(other, "Time"),
    })
}

fn duration_from_text(_: &mut Interp, a: &[Value]) -> Res<Value> {
    match text_read(arg(a, 0))? {
        None => Ok(Value::Null),
        Some(s) => match convert::duration_from_text(s) {
            Some(ticks) => Ok(Value::Duration(ticks)),
            None => err(
                "DataFormat.Error",
                "We couldn't parse the input provided as a Duration value.",
            ),
        },
    }
}

fn duration_to_text(_: &mut Interp, a: &[Value]) -> Res<Value> {
    if !arg(a, 1).is_null() {
        return expr_err("Duration.ToText takes no format.");
    }
    match arg(a, 0) {
        Value::Null => Ok(Value::Null),
        Value::Duration(ticks) => Ok(Value::text(convert::duration_text(*ticks))),
        other => conv_err(other, "Duration"),
    }
}

fn dur(a: &[Value], f: impl FnOnce(i64) -> f64) -> Res<Value> {
    match arg(a, 0) {
        Value::Null => Ok(Value::Null),
        Value::Duration(ticks) => Ok(Value::num(f(*ticks))),
        other => conv_err(other, "Duration"),
    }
}

fn duration_days(_: &mut Interp, a: &[Value]) -> Res<Value> {
    dur(a, |ticks| (ticks / TICKS_PER_DAY) as f64)
}

fn duration_hours(_: &mut Interp, a: &[Value]) -> Res<Value> {
    dur(a, |ticks| (ticks % TICKS_PER_DAY / TICKS_PER_HOUR) as f64)
}

fn duration_minutes(_: &mut Interp, a: &[Value]) -> Res<Value> {
    dur(a, |ticks| (ticks % TICKS_PER_HOUR / TICKS_PER_MINUTE) as f64)
}

fn duration_seconds(_: &mut Interp, a: &[Value]) -> Res<Value> {
    dur(a, clock_seconds)
}

/// A duration in `unit`s: the ticks times the unit's reciprocal, whose last digit is the one of
/// `Duration.TotalHours`' page (124.05055555555555 for 5.04:03:02, where the quotient ends in 6).
fn total(a: &[Value], unit: i64) -> Res<Value> {
    dur(a, |t| t as f64 * (1.0 / unit as f64))
}

fn total_days(_: &mut Interp, a: &[Value]) -> Res<Value> {
    total(a, TICKS_PER_DAY)
}

fn total_hours(_: &mut Interp, a: &[Value]) -> Res<Value> {
    total(a, TICKS_PER_HOUR)
}

fn total_minutes(_: &mut Interp, a: &[Value]) -> Res<Value> {
    total(a, TICKS_PER_MINUTE)
}

fn total_seconds(_: &mut Interp, a: &[Value]) -> Res<Value> {
    total(a, TICKS_PER_SECOND)
}
