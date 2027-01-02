//! The scalar functions stage 3 adds to the local SQL subset, on values: `TRIM`, `REPLACE`,
//! `INSTR`/`STRPOS`, `CONCAT`, `SIGN`, DuckDB's `FLOOR` and `CEIL`, `TYPEOF`, and the date functions
//! (SQLite's `date`, `time`, `datetime` and `strftime` with their modifiers; DuckDB's
//! `date_trunc`, `year`, `month`, `day` and `strftime`, and `INTERVAL` arithmetic), each with its
//! engine's rules (docs/formats/local-sql.md, *Functions*).
//!
//! Role: evaluate value sql

use std::fmt::Write as _;
use std::rc::Rc;

use bicraft_locale::calendar::{civil_from_days, day_of_year, days_from_civil, days_in_month};

use super::ast::IntervalUnit;
use super::val::{IntTy, VRes, Val, int64, pow10, sqlite_prefix};

/// The longest text a function builds, in bytes (`REPLACE` and `CONCAT` can multiply their
/// input).
pub(crate) const MAX_TEXT_BYTES: usize = 1 << 24;

pub(crate) fn too_long<T>() -> VRes<T> {
    Err(format!(
        "BIcraft's SQL subset stops at texts longer than {MAX_TEXT_BYTES} bytes."
    ))
}

/// `s` without the characters of `set` at its start (`left`) and its end (`right`).
pub(crate) fn trim(s: &str, set: &str, left: bool, right: bool) -> String {
    let is = |c: char| set.contains(c);
    let mut t = s;
    if left {
        t = t.trim_start_matches(is);
    }
    if right {
        t = t.trim_end_matches(is);
    }
    t.to_string()
}

/// `s` with every `from` replaced by `to`; an empty `from` changes nothing.
pub(crate) fn replace(s: &str, from: &str, to: &str) -> VRes<String> {
    if from.is_empty() {
        return Ok(s.to_string());
    }
    let len = s
        .matches(from)
        .count()
        .checked_mul(to.len())
        .and_then(|x| x.checked_add(s.len()));
    match len {
        Some(n) if n <= MAX_TEXT_BYTES => Ok(s.replace(from, to)),
        _ => too_long(),
    }
}

/// Texts joined, within the text bound.
pub(crate) fn concat(parts: &[Rc<str>]) -> VRes<String> {
    let mut out = String::new();
    for p in parts {
        if out.len().saturating_add(p.len()) > MAX_TEXT_BYTES {
            return too_long();
        }
        out.push_str(p);
    }
    Ok(out)
}

fn position(before: usize) -> i64 {
    i64::try_from(before).unwrap_or(i64::MAX).saturating_add(1)
}

/// The 1-based character position of `needle` in `hay`, 0 when it is not there.
pub(crate) fn instr(hay: &str, needle: &str) -> i64 {
    match hay.find(needle) {
        Some(at) => position(hay.get(..at).map_or(0, |p| p.chars().count())),
        None => 0,
    }
}

/// The 1-based byte position of `needle` in `hay` (SQLite's `instr` of two blobs), 0 when it is
/// not there.
pub(crate) fn instr_bytes(hay: &[u8], needle: &[u8]) -> i64 {
    if needle.is_empty() {
        return 1;
    }
    hay.windows(needle.len())
        .position(|w| w == needle)
        .map_or(0, position)
}

/// SQLite's number of a value for `sign`: a number, or text that is a
/// number throughout; `None` otherwise (the function then gives NULL).
fn sqlite_whole_number(v: &Val) -> Option<Val> {
    match v {
        Val::Int(..) | Val::Real(_) => Some(v.clone()),
        Val::Text(t) => match sqlite_prefix(t) {
            (n, true) if !t.trim().is_empty() => Some(n),
            _ => None,
        },
        _ => None,
    }
}

fn signum(v: &Val) -> Option<i64> {
    Some(match v {
        Val::Int(i, ..) => i.signum() as i64,
        Val::Dec(x, _) => x.signum() as i64,
        Val::Real(r) if r.is_nan() => return None,
        Val::Real(r) if *r > 0.0 => 1,
        Val::Real(r) if *r < 0.0 => -1,
        Val::Real(_) => 0,
        _ => return None,
    })
}

/// `SIGN(x)`: SQLite's INTEGER (NULL for text that is no number), DuckDB's TINYINT.
pub(crate) fn sign(v: &Val, duck: bool) -> VRes<Val> {
    if v.is_null() {
        return Ok(Val::Null);
    }
    if duck {
        return match signum(v) {
            Some(s) => Ok(Val::Int(i128::from(s), IntTy::I8, false)),
            None => Err("BIcraft's SQL subset takes SIGN of numbers only.".into()),
        };
    }
    Ok(match sqlite_whole_number(v).as_ref().and_then(signum) {
        Some(s) => int64(s),
        None => Val::Null,
    })
}

/// DuckDB's `FLOOR(x)` (`up` false) or `CEIL(x)`: a DOUBLE for an integer or a DOUBLE, a DECIMAL
/// of scale 0 for a DECIMAL (SQLite's are refused: its builds include them only on request).
pub(crate) fn floor_ceil(v: &Val, up: bool) -> VRes<Val> {
    let f = |x: f64| if up { x.ceil() } else { x.floor() };
    Ok(match v {
        Val::Null => Val::Null,
        Val::Int(i, ..) => Val::Real(*i as f64),
        Val::Real(r) => Val::Real(f(*r)),
        Val::Dec(x, s) => {
            let k = pow10(u32::from(*s)).ok_or("a DECIMAL scale past 38")?;
            let q = x.div_euclid(k);
            Val::Dec(if up && x.rem_euclid(k) != 0 { q + 1 } else { q }, 0)
        }
        _ => return Err("BIcraft's SQL subset takes FLOOR and CEIL of numbers only.".into()),
    })
}

/// SQLite's `typeof(x)`.
pub(crate) fn sqlite_typeof(v: &Val) -> &'static str {
    match v {
        Val::Null => "null",
        Val::Int(..) => "integer",
        Val::Real(_) => "real",
        Val::Text(_) => "text",
        _ => "blob",
    }
}

// ---------------------------------------------------------------------------------------------
// Calendar parts shared by both dialects

pub(super) const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
pub(super) const DAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// A moment's calendar parts: the day (days since 1970) and the time of day in microseconds.
#[derive(Clone, Copy)]
pub(super) struct Moment {
    pub(super) days: i64,
    pub(super) us: i64,
}

impl Moment {
    pub(super) fn ymd(self) -> (i64, i64, i64) {
        civil_from_days(self.days)
    }
    /// 0 = Sunday … 6 = Saturday (1970-01-01 was a Thursday).
    pub(super) fn weekday(self) -> i64 {
        (self.days + 4).rem_euclid(7)
    }
    /// Day of the year, 0-based.
    pub(super) fn yday0(self) -> i64 {
        let (y, m, d) = self.ymd();
        day_of_year(y, m, d) - 1
    }
    pub(super) fn hms(self) -> (i64, i64, i64, i64) {
        let s = self.us.div_euclid(1_000_000);
        (s / 3600, s / 60 % 60, s % 60, self.us.rem_euclid(1_000_000))
    }
}

pub(super) fn name_of<'a>(list: &[&'a str], i: i64) -> &'a str {
    usize::try_from(i)
        .ok()
        .and_then(|i| list.get(i))
        .copied()
        .unwrap_or("")
}

/// One conversion of a format, the parts both engines print alike; `None` for another letter.
fn common_part(out: &mut String, m: Moment, c: char) -> Option<()> {
    let (y, mo, d) = m.ymd();
    let (h, mi, s, _) = m.hms();
    let h12 = if h % 12 == 0 { 12 } else { h % 12 };
    let wd = m.weekday();
    let yd = m.yday0();
    let _ = match c {
        'Y' => write!(out, "{y:04}"),
        'm' => write!(out, "{mo:02}"),
        'd' => write!(out, "{d:02}"),
        'H' => write!(out, "{h:02}"),
        'M' => write!(out, "{mi:02}"),
        'S' => write!(out, "{s:02}"),
        'I' => write!(out, "{h12:02}"),
        'j' => write!(out, "{:03}", yd + 1),
        'w' => write!(out, "{wd}"),
        'u' => write!(out, "{}", if wd == 0 { 7 } else { wd }),
        'U' => write!(out, "{:02}", (yd + 7 - wd) / 7),
        'W' => write!(out, "{:02}", (yd + 7 - (wd + 6) % 7) / 7),
        'p' => write!(out, "{}", if h < 12 { "AM" } else { "PM" }),
        '%' => write!(out, "%"),
        _ => return None,
    };
    Some(())
}

// ---------------------------------------------------------------------------------------------
// SQLite's date and time functions

const MS_PER_DAY: i64 = 86_400_000;

fn digits(s: &str, n: usize) -> Option<(i64, &str)> {
    let head = s.get(..n)?;
    if !head.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((head.parse().ok()?, s.get(n..)?))
}

/// `HH:MM[:SS[.fff]]` at the start of `s`: milliseconds into the day, and the rest. The digits after
/// the third round the milliseconds, up to 999; hour 24 is only midnight, the next day's.
fn sqlite_clock(s: &str) -> Option<(i64, &str)> {
    let (h, s) = digits(s, 2)?;
    let (m, mut s) = digits(s.strip_prefix(':')?, 2)?;
    let (mut sec, mut ms) = (0, 0);
    if let Some(r) = s.strip_prefix(':') {
        let (x, r) = digits(r, 2)?;
        sec = x;
        s = r;
        if let Some(r) = s.strip_prefix('.') {
            let n = r.bytes().take_while(u8::is_ascii_digit).count();
            let (f, _) = digits(r, n.min(3))?;
            let up = matches!(r.as_bytes().get(3), Some(b'5'..=b'9'));
            ms = match n {
                1 => f * 100,
                2 => f * 10,
                _ => (f + i64::from(up)).min(999),
            };
            s = r.get(n..)?;
        }
    }
    let at = ((h * 60 + m) * 60 + sec) * 1000 + ms;
    ((h <= 23 && m <= 59 && sec <= 59) || at == MS_PER_DAY && h == 24).then_some((at, s))
}

/// `YYYY-MM-DD` at the start of `s` (a day up to 31 in any month, carried into the next as
/// SQLite does): days since 1970, and the rest.
fn sqlite_day(s: &str) -> Option<(i64, &str)> {
    let (y, r) = digits(s, 4)?;
    let (m, r) = digits(r.strip_prefix('-')?, 2)?;
    let (d, r) = digits(r.strip_prefix('-')?, 2)?;
    ((1..=12).contains(&m) && (1..=31).contains(&d)).then(|| (days_from_civil(y, m, d), r))
}

/// A SQLite time value written as text: `YYYY-MM-DD[( |T)HH:MM[:SS[.fff]]]` or `HH:MM[…]` (on
/// 2000-01-01), spaces after it allowed, none before; `Ok(None)` when it is no time value (the
/// functions then give NULL).
fn sqlite_text_time(s: &str) -> VRes<Option<i64>> {
    let t = s.trim_end();
    if t.eq_ignore_ascii_case("now") {
        return Err("BIcraft's SQL subset does not read the time value 'now' (the time it runs).".into());
    }
    let (ms, rest) = if let Some((days, r)) = sqlite_day(t) {
        // any number of blanks and `T`s before the time, which may be missing
        let clock = r.trim_start_matches(['T', ' ', '\t', '\n', '\r']);
        if clock.len() == r.len() || clock.is_empty() {
            (days * MS_PER_DAY, clock)
        } else {
            match sqlite_clock(clock) {
                Some((ms, r)) => (days * MS_PER_DAY + ms, r),
                None => return Ok(None),
            }
        }
    } else if let Some((ms, r)) = sqlite_clock(t) {
        (days_from_civil(2000, 1, 1) * MS_PER_DAY + ms, r)
    } else {
        if !t.is_empty() && sqlite_prefix(t).1 {
            return Err("BIcraft's SQL subset does not read a Julian day number as a time value.".into());
        }
        return Ok(None);
    };
    if rest.trim_start().starts_with(['Z', 'z', '+', '-']) {
        return Err(format!(
            "BIcraft's SQL subset does not read the time zone of '{s}'."
        ));
    }
    Ok(rest.is_empty().then_some(ms))
}

/// A modifier's amount and unit (`'+3 days'`, `'-1 month'`); `None` when it is not one.
fn amount(m: &str) -> Option<(i64, &str)> {
    let m = m.trim();
    let end = m
        .char_indices()
        .find(|&(i, c)| !(c.is_ascii_digit() || (i == 0 && (c == '+' || c == '-'))))
        .map_or(m.len(), |(i, _)| i);
    let n: i64 = m.get(..end)?.parse().ok()?;
    let unit = m.get(end..)?.trim();
    Some((n, unit.strip_suffix(['s', 'S']).unwrap_or(unit)))
}

/// A SQLite moment after one modifier.
fn sqlite_modify(ms: i64, m: &str) -> VRes<i64> {
    let refused = || {
        Err(format!(
            "BIcraft's SQL subset does not apply the date modifier '{m}'."
        ))
    };
    let days = ms.div_euclid(MS_PER_DAY);
    let tod = ms.rem_euclid(MS_PER_DAY);
    let (y, mo, d) = civil_from_days(days);
    let lower = m.trim().to_ascii_lowercase();
    let out = match lower.as_str() {
        "start of day" => days.checked_mul(MS_PER_DAY),
        "start of month" => days_from_civil(y, mo, 1).checked_mul(MS_PER_DAY),
        "start of year" => days_from_civil(y, 1, 1).checked_mul(MS_PER_DAY),
        w if w.starts_with("weekday ") => {
            let Ok(n) = w.trim_start_matches("weekday ").trim().parse::<i64>() else {
                return refused();
            };
            if !(0..=6).contains(&n) {
                return refused();
            }
            let wd = (days + 4).rem_euclid(7);
            (days + (n - wd).rem_euclid(7))
                .checked_mul(MS_PER_DAY)
                .and_then(|x| x.checked_add(tod))
        }
        _ => {
            let Some((n, unit)) = amount(&lower) else {
                return refused();
            };
            let step = |k: i64| n.checked_mul(k).and_then(|x| ms.checked_add(x));
            match unit {
                "day" => step(MS_PER_DAY),
                "hour" => step(3_600_000),
                "minute" => step(60_000),
                "second" => step(1000),
                "month" | "year" => {
                    let months = if unit == "year" {
                        n.checked_mul(12)
                    } else {
                        Some(n)
                    };
                    months
                        .and_then(|k| mo.checked_add(k))
                        .map(|mo| days_from_civil(y, mo, d))
                        .and_then(|days| days.checked_mul(MS_PER_DAY))
                        .and_then(|x| x.checked_add(tod))
                }
                _ => return refused(),
            }
        }
    };
    out.ok_or_else(|| format!("The date modifier '{m}' goes past the dates SQLite reads."))
}

/// The moment of a SQLite time value and its modifiers; `Ok(None)` for NULL (an argument that
/// is NULL or no time value); a result outside the years 0000 to 9999 is refused.
pub(crate) fn sqlite_moment(value: &Val, mods: &[Val]) -> VRes<Option<i64>> {
    let mut mods = mods.iter().peekable();
    let unixepoch =
        |v: Option<&&Val>| matches!(v, Some(Val::Text(t)) if t.trim().eq_ignore_ascii_case("unixepoch"));
    let mut ms = match value {
        Val::Null => return Ok(None),
        Val::Text(t) => match sqlite_text_time(t)? {
            Some(ms) => ms,
            None => return Ok(None),
        },
        Val::Int(i, ..) if unixepoch(mods.peek()) => {
            mods.next();
            match i64::try_from(*i).ok().and_then(|s| s.checked_mul(1000)) {
                Some(ms) => ms,
                None => return Ok(None),
            }
        }
        Val::Int(..) | Val::Real(_) => {
            return Err("BIcraft's SQL subset reads a number as a time value only before 'unixepoch' (whole seconds).".into());
        }
        _ => return Err("BIcraft's SQL subset does not read a BLOB as a time value.".into()),
    };
    for m in mods {
        let m = match m {
            Val::Null => return Ok(None),
            Val::Text(t) => t,
            _ => return Err("BIcraft's SQL subset takes date modifiers written as text.".into()),
        };
        ms = sqlite_modify(ms, m)?;
    }
    let (y, ..) = civil_from_days(ms.div_euclid(MS_PER_DAY));
    if !(0..=9999).contains(&y) {
        return Err("BIcraft's SQL subset gives SQLite dates in the years 0000 to 9999 only.".into());
    }
    Ok(Some(ms))
}

fn sqlite_parts(ms: i64) -> Moment {
    Moment {
        days: ms.div_euclid(MS_PER_DAY),
        us: ms.rem_euclid(MS_PER_DAY) * 1000,
    }
}

/// SQLite's `strftime` of a moment.
pub(crate) fn sqlite_strftime(fmt: &str, ms: i64) -> VRes<String> {
    let m = sqlite_parts(ms);
    let (y, mo, d) = m.ymd();
    let (h, mi, s, _) = m.hms();
    let mut out = String::new();
    let mut chars = fmt.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let Some(c) = chars.next() else {
            return Err("A strftime format that ends with %.".into());
        };
        if common_part(&mut out, m, c).is_some() {
            continue;
        }
        let h12 = if h % 12 == 0 { 12 } else { h % 12 };
        let _ = match c {
            'e' => write!(out, "{d:2}"),
            'f' => write!(out, "{s:02}.{:03}", ms.rem_euclid(1000)),
            'F' => write!(out, "{y:04}-{mo:02}-{d:02}"),
            'k' => write!(out, "{h:2}"),
            'l' => write!(out, "{h12:2}"),
            'P' => write!(out, "{}", if h < 12 { "am" } else { "pm" }),
            'R' => write!(out, "{h:02}:{mi:02}"),
            'T' => write!(out, "{h:02}:{mi:02}:{s:02}"),
            's' => write!(out, "{}", ms.div_euclid(1000)),
            other => {
                return Err(format!(
                    "BIcraft's SQL subset does not run the strftime format %{other} for SQLite."
                ));
            }
        };
    }
    if out.len() > MAX_TEXT_BYTES {
        return too_long();
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// DuckDB's date functions

const US_PER_DAY: i64 = 86_400_000_000;

pub(super) fn duck_moment(v: &Val) -> VRes<Option<Moment>> {
    Ok(Some(match v {
        Val::Null => return Ok(None),
        Val::Date(d) => Moment {
            days: i64::from(*d),
            us: 0,
        },
        Val::Ts(us) => Moment {
            days: us.div_euclid(US_PER_DAY),
            us: us.rem_euclid(US_PER_DAY),
        },
        _ => {
            return Err(
                "BIcraft's SQL subset takes DuckDB's date functions on DATE and TIMESTAMP values only."
                    .into(),
            );
        }
    }))
}

/// A DATE or TIMESTAMP plus (or minus, `sub`) an interval of months, days and microseconds, as DuckDB adds one (`Interval::Add`): the months first, the day clipped to the
/// new month's last; then the days; then the microseconds' whole days, and their rest added to
/// the time of day, carrying into the date. A TIMESTAMP; an infinite one stays as it is.
fn duck_shift(base: &Val, by: [i64; 3], sub: bool) -> VRes<Val> {
    let [months, days, micros] = if sub { times(by, -1)? } else { by };
    let (mut date, mut time) = match base {
        Val::Date(d) => (i64::from(*d), 0),
        Val::Ts(us) => (us.div_euclid(US_PER_DAY), us.rem_euclid(US_PER_DAY)),
        Val::Other(v, "DATE" | "TIMESTAMP") => return Ok(Val::Other(v.clone(), "TIMESTAMP")),
        _ => return Err("BIcraft's SQL subset adds an INTERVAL to DATE and TIMESTAMP values only.".into()),
    };
    let out = || "A TIMESTAMP is out of range.".to_string();
    if months != 0 {
        let (y, m, d) = civil_from_days(date);
        let total = y
            .checked_mul(12)
            .and_then(|t| t.checked_add(m - 1))
            .and_then(|t| t.checked_add(months))
            .ok_or_else(out)?;
        let (y, m) = (total.div_euclid(12), total.rem_euclid(12) + 1);
        date = days_from_civil(y, m, d.min(days_in_month(y, m)));
    }
    date = date
        .checked_add(days)
        .and_then(|x| x.checked_add(micros / US_PER_DAY))
        .ok_or_else(out)?;
    time += micros % US_PER_DAY;
    if time >= US_PER_DAY {
        time -= US_PER_DAY;
        date = date.checked_add(1).ok_or_else(out)?;
    } else if time < 0 {
        time += US_PER_DAY;
        date = date.checked_sub(1).ok_or_else(out)?;
    }
    date.checked_mul(US_PER_DAY)
        .and_then(|x| x.checked_add(time))
        .map(Val::Ts)
        .ok_or_else(out)
}

/// An interval's parts within the widths DuckDB keeps them in: months and days in 32 bits,
/// microseconds in 64.
fn span(parts: [Option<i128>; 3]) -> VRes<[i64; 3]> {
    let range = || "An INTERVAL is out of range.".to_string();
    let [months, days, us] = parts;
    let small = |x: Option<i128>| x.and_then(|x| i32::try_from(x).ok()).map(i64::from);
    Ok([
        small(months).ok_or_else(range)?,
        small(days).ok_or_else(range)?,
        us.and_then(|x| i64::try_from(x).ok()).ok_or_else(range)?,
    ])
}

fn times(x: [i64; 3], n: i128) -> VRes<[i64; 3]> {
    span(x.map(|k| i128::from(k).checked_mul(n)))
}

/// DuckDB's `INTERVAL amount unit`: the amount as a DOUBLE, its fraction dropped but for seconds
/// and milliseconds, which are rounded to the microsecond.
pub(crate) fn duck_interval(amount: &Val, unit: IntervalUnit) -> VRes<Val> {
    if amount.is_null() {
        return Ok(Val::Null);
    }
    let bad = || {
        format!(
            "An INTERVAL amount is not a number: a {} value.",
            amount.type_name(super::Dialect::Duckdb)
        )
    };
    let Val::Real(x) = super::val::cast(amount, "DOUBLE", &[], super::Dialect::Duckdb)? else {
        return Err(bad());
    };
    let per = unit.span();
    let whole = |x: f64| (x.is_finite() && x.abs() < 1.0e19).then_some(x as i128);
    let n = if unit.duck_function().1 == "DOUBLE" {
        let us = whole((x * per[2] as f64).round_ties_even());
        return Ok(Val::Interval(span([Some(0), Some(0), us])?));
    } else {
        whole(x.trunc()).ok_or("An INTERVAL is out of range.")?
    };
    Ok(Val::Interval(times(per, n)?))
}

/// DuckDB's arithmetic on dates, timestamps and intervals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Calendar {
    /// A DATE or TIMESTAMP plus, or minus (`true`), an INTERVAL: a TIMESTAMP.
    Shift(bool),
    /// The time between two of them: whole days (BIGINT) for two DATEs, else an INTERVAL of days
    /// and a time.
    Between,
    /// Two INTERVALs added, or subtracted (`true`), part by part.
    Spans(bool),
    /// An INTERVAL times an integer.
    Times,
    /// A DATE plus, or minus (`true`), an integer of days: a DATE.
    Days(bool),
}

pub(crate) fn duck_calendar(op: Calendar, a: &Val, b: &Val) -> VRes<Val> {
    let instant = |x: &Val| match x {
        Val::Date(d) => i128::from(*d).checked_mul(i128::from(US_PER_DAY)),
        Val::Ts(us) => Some(i128::from(*us)),
        _ => None,
    };
    let unlike = || {
        Err(format!(
            "BIcraft's SQL subset does not run this arithmetic on {} and {} values.",
            a.type_name(super::Dialect::Duckdb),
            b.type_name(super::Dialect::Duckdb)
        ))
    };
    Ok(match (op, a, b) {
        (_, Val::Null, _) | (_, _, Val::Null) => Val::Null,
        (Calendar::Shift(sub), x, Val::Interval(by)) => duck_shift(x, *by, sub)?,
        (Calendar::Between, Val::Date(x), Val::Date(y)) => {
            Val::Int(i128::from(*x) - i128::from(*y), IntTy::I64, false)
        }
        (Calendar::Between, x, y) => {
            let (Some(x), Some(y)) = (instant(x), instant(y)) else {
                return unlike();
            };
            let (us, day) = (x - y, i128::from(US_PER_DAY));
            Val::Interval(span([Some(0), Some(us / day), Some(us % day)])?)
        }
        (Calendar::Spans(sub), Val::Interval(x), Val::Interval(y)) => {
            let part = |i: usize| {
                let (x, y) = (x.get(i).copied()?, y.get(i).copied()?);
                Some(i128::from(x) + i128::from(y) * if sub { -1 } else { 1 })
            };
            Val::Interval(span([part(0), part(1), part(2)])?)
        }
        (Calendar::Times, Val::Interval(x), Val::Int(n, ..)) => Val::Interval(times(*x, *n)?),
        // DuckDB adds an INTEGER, not a wider type, to a DATE
        (Calendar::Days(sub), Val::Date(d), Val::Int(n, t, _)) if t.bits < 32 || *t == IntTy::I32 => {
            let n = if sub { -*n } else { *n };
            match i32::try_from(i128::from(*d) + n) {
                Ok(d) if d.unsigned_abs() < i32::MAX.unsigned_abs() => Val::Date(d),
                _ => return Err("A DATE is out of range.".into()),
            }
        }
        _ => return unlike(),
    })
}

/// The months, days and microseconds of DuckDB's `INTERVAL 'text'`: amounts each followed by their
/// unit (`'1 month 2 days'`, `'-90 minutes'`), then a time (`'1 day 02:30:00'`); a fraction only
/// of days or shorter units, and only when it is a whole number of microseconds. `None` for other
/// text.
pub(crate) fn interval_text(text: &str) -> Option<[i64; 3]> {
    let mut words = text.split_whitespace().peekable();
    let mut total = [0i128; 3];
    let mut any = false;
    while let Some(amount) = words.next() {
        any = true;
        let (negative, digits) = match amount.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, amount),
        };
        let sign = if negative { -1 } else { 1 };
        let whole = |s: &str| {
            (!s.is_empty() && s.len() <= 12 && s.bytes().all(|b| b.is_ascii_digit()))
                .then(|| s.parse::<i128>().ok())
                .flatten()
        };
        let (n, fraction) = digits.split_once('.').unwrap_or((digits, "0"));
        // the fraction of `unit` microseconds
        let part = |unit: i128| {
            let scale = 10i128.checked_pow(u32::try_from(fraction.len()).ok()?)?;
            let us = whole(fraction)?.checked_mul(unit)?;
            (us % scale == 0).then_some(us / scale)
        };
        if n.contains(':') {
            if words.peek().is_some() {
                return None;
            }
            let p: Vec<&str> = n.split(':').collect();
            let [h, m, s] = p.as_slice() else { return None };
            let (h, m, s) = (whole(h)?, whole(m)?, whole(s)?);
            if m > 59 || s > 59 {
                return None;
            }
            total[2] += sign * (((h * 60 + m) * 60 + s) * 1_000_000 + part(1_000_000)?);
            break;
        }
        let unit = IntervalUnit::from_word(words.next()?)?;
        let per = unit.span();
        let n = whole(n)?;
        for (t, k) in total.iter_mut().zip(per) {
            *t += sign * n * i128::from(k);
        }
        if digits.contains('.') {
            let us = match unit {
                IntervalUnit::Day => US_PER_DAY,
                _ if per[0] == 0 && per[1] == 0 => per[2],
                _ => return None,
            };
            total[2] += sign * part(i128::from(us))?;
        }
    }
    if !any {
        return None;
    }
    span(total.map(Some)).ok()
}

/// DuckDB's `year`, `month` or `day` (`part` 0, 1 or 2) of a DATE or TIMESTAMP, as BIGINT.
pub(crate) fn duck_part(v: &Val, part: usize) -> VRes<Val> {
    Ok(match duck_moment(v)? {
        Some(m) => {
            let (y, mo, d) = m.ymd();
            int64([y, mo, d].get(part).copied().unwrap_or(0))
        }
        None => Val::Null,
    })
}

/// DuckDB's `date_trunc(part, x)`: the TIMESTAMP at the start of the part.
pub(crate) fn duck_date_trunc(part: &Val, v: &Val) -> VRes<Val> {
    let (Val::Text(p), Some(m)) = (part, duck_moment(v)?) else {
        return Ok(Val::Null);
    };
    let (y, mo, _) = m.ymd();
    let hour = 3_600_000_000;
    let (days, us) = match p.to_ascii_lowercase().as_str() {
        "year" => (days_from_civil(y, 1, 1), 0),
        "quarter" => (days_from_civil(y, (mo - 1) / 3 * 3 + 1, 1), 0),
        "month" => (days_from_civil(y, mo, 1), 0),
        "week" => (m.days - (m.weekday() + 6) % 7, 0),
        "day" => (m.days, 0),
        "hour" => (m.days, m.us - m.us % hour),
        "minute" => (m.days, m.us - m.us % 60_000_000),
        "second" => (m.days, m.us - m.us % 1_000_000),
        _ => return Err(format!("BIcraft's SQL subset does not run date_trunc to '{p}'.")),
    };
    days.checked_mul(US_PER_DAY)
        .and_then(|x| x.checked_add(us))
        .map(Val::Ts)
        .ok_or_else(|| "A date_trunc past the TIMESTAMP range.".into())
}

/// DuckDB's `strftime(x, format)` of a DATE or TIMESTAMP.
pub(crate) fn duck_strftime(v: &Val, fmt: &Val) -> VRes<Val> {
    let (Some(m), Val::Text(f)) = (duck_moment(v)?, fmt) else {
        return Ok(Val::Null);
    };
    let (y, mo, d) = m.ymd();
    if !(1..=9999).contains(&y) {
        return Err("BIcraft's SQL subset prints the years 1 to 9999 only.".into());
    }
    let (h, mi, s, frac) = m.hms();
    let h12 = if h % 12 == 0 { 12 } else { h % 12 };
    let mut out = String::new();
    let mut chars = f.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let unknown = |c: &str| {
            Err(format!(
                "BIcraft's SQL subset does not run the strftime format %{c} for DuckDB."
            ))
        };
        match chars.next() {
            None => return unknown(""),
            Some('-') => {
                let Some(c) = chars.next() else {
                    return unknown("-");
                };
                let n = match c {
                    'd' => d,
                    'm' => mo,
                    'y' => y % 100,
                    'H' => h,
                    'I' => h12,
                    'M' => mi,
                    'S' => s,
                    'j' => m.yday0() + 1,
                    _ => return unknown(&format!("-{c}")),
                };
                let _ = write!(out, "{n}");
            }
            Some(c) => {
                if common_part(&mut out, m, c).is_some() {
                    continue;
                }
                let _ = match c {
                    'a' => write!(out, "{}", name_of(&DAYS, m.weekday()).get(..3).unwrap_or("")),
                    'A' => write!(out, "{}", name_of(&DAYS, m.weekday())),
                    'b' | 'h' => write!(out, "{}", name_of(&MONTHS, mo - 1).get(..3).unwrap_or("")),
                    'B' => write!(out, "{}", name_of(&MONTHS, mo - 1)),
                    'y' => write!(out, "{:02}", y % 100),
                    'g' => write!(out, "{:03}", frac / 1000),
                    'f' => write!(out, "{frac:06}"),
                    other => return unknown(&other.to_string()),
                };
            }
        }
        if out.len() > MAX_TEXT_BYTES {
            return too_long();
        }
    }
    Ok(Val::Text(Rc::from(out)))
}
