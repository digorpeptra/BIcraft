//! Math, trigonometric, information, bit, conversion, time and path functions of the DAX
//! evaluator ([`super`]): `PI`, `SIN`, `COS`, `TAN`, `ASIN`, `ACOS`, `ATAN`, `SINH`, `COSH`,
//! `TANH`, `ASINH`, `ACOSH`, `ATANH`, `COT`, `COTH`, `DEGREES`, `RADIANS`, `EXP`, `LN`, `LOG`,
//! `LOG10`, `SQRTPI`, `FACT`, `COMBIN`, `COMBINA`, `PERMUT`, `GCD`, `LCM`, `EVEN`, `ODD`,
//! `QUOTIENT`, `CEILING`, `FLOOR`, `ISO.CEILING`, `MROUND`, `BITAND`, `BITOR`, `BITXOR`,
//! `BITLSHIFT`, `BITRSHIFT`, `ISEVEN`, `ISODD`, `ISNUMBER`, `ISTEXT`, `ISNONTEXT`, `ISLOGICAL`,
//! `ISERROR`, `IFERROR`, `CONVERT`, `TIME`, `TIMEVALUE`, `DATEVALUE`, `YEARFRAC`, `NETWORKDAYS`,
//! `FIXED`, `PATHITEM`, `PATHITEMREVERSE`, `PATHLENGTH`, `PATHCONTAINS`, `COMBINEVALUES`; `ACOT`,
//! `ACOTH`, `ISNUMERIC`, `ISSTRING`, `ISBOOLEAN`, `ISDATETIME`, `ISCURRENCY`, `ISDECIMAL`,
//! `ISINTEGER`, `ISINT64`, `ISDOUBLE`.
//!
//! Role: evaluate dax-expression number
//!
//! Semantics follow the public DAX reference; each function was checked against the Analysis
//! Services engine of Power BI Desktop 2.159 (`tests/dax_coverage/expected.json`), blank
//! arguments and errors included:
//! - a blank number argument gives the result for 0, or blank when that result is 0
//!   (`SIN(BLANK())` and `CEILING(BLANK(), 1)` are blank, `COS(BLANK())` is 1), without the
//!   domain check (`LN(BLANK())` is -Infinity, `LN(0)` an error; `ACOSH(BLANK())` is one too); a result that is not a finite
//!   number is an error (`EXP(1000)`);
//! - whole-number arguments are rounded half away from zero (`GCD(24.9, 36.2)` is 1,
//!   `ISEVEN(3.9)` is TRUE, `TIME(1.9, 30.9, 0)` is 02:31), except the one of `FACT`, which is
//!   truncated;
//! - rounding to a multiple (`CEILING`, `FLOOR`, `ISO.CEILING`, `MROUND`) works on the
//!   quotient by the significance; a number and a significance of opposite signs are an error
//!   for `FLOOR`, `CEILING` (positive number) and `MROUND`;
//! - the last nine functions follow their pages of the public DAX reference
//!   (learn.microsoft.com/dax, `<name>-function-dax`, read 2026-12-23) and were not checked against the
//!   engine. A whole number and a decimal one are one kind of value here, told apart by the type of the
//!   expression ([`Engine::is_whole`]): when it is not known, a number without decimals is refused;
//! - `ISERROR` and `IFERROR` catch the evaluation errors DAX catches (conversions, division of
//!   Currency by zero, a table of several values used as a value, `ERROR`), never a construct
//!   bicraft does not evaluate: that stays `unsupported`.

use bicraft_dax::ast::Expr;
use bicraft_locale::{Locale, vb};

use super::super::Fail;
use super::text::MAX_TEXT;
use super::values::Reads;
use super::{
    Engine, Scope, V, arg, big_whole, currency, dax_error, days_in_month, keyword, need, num, serial,
    text_of, truth, unsupported, ymd,
};

/// Functions this module evaluates.
pub(super) fn handles(up: &str) -> bool {
    matches!(
        up,
        "PI" | "SIN"
            | "COS"
            | "TAN"
            | "ASIN"
            | "ACOS"
            | "ATAN"
            | "SINH"
            | "COSH"
            | "TANH"
            | "ASINH"
            | "ACOSH"
            | "ATANH"
            | "ACOT"
            | "ACOTH"
            | "COT"
            | "COTH"
            | "DEGREES"
            | "RADIANS"
            | "EXP"
            | "LN"
            | "LOG"
            | "LOG10"
            | "SQRTPI"
            | "FACT"
            | "COMBIN"
            | "COMBINA"
            | "PERMUT"
            | "GCD"
            | "LCM"
            | "EVEN"
            | "ODD"
            | "QUOTIENT"
            | "CEILING"
            | "FLOOR"
            | "ISO.CEILING"
            | "MROUND"
            | "BITAND"
            | "BITOR"
            | "BITXOR"
            | "BITLSHIFT"
            | "BITRSHIFT"
            | "ISEVEN"
            | "ISODD"
            | "ISNUMBER"
            | "ISTEXT"
            | "ISNONTEXT"
            | "ISLOGICAL"
            | "ISNUMERIC"
            | "ISSTRING"
            | "ISBOOLEAN"
            | "ISDATETIME"
            | "ISCURRENCY"
            | "ISDECIMAL"
            | "ISINTEGER"
            | "ISINT64"
            | "ISDOUBLE"
            | "ISERROR"
            | "IFERROR"
            | "CONVERT"
            | "TIME"
            | "TIMEVALUE"
            | "DATEVALUE"
            | "YEARFRAC"
            | "NETWORKDAYS"
            | "FIXED"
            | "PATHITEM"
            | "PATHITEMREVERSE"
            | "PATHLENGTH"
            | "PATHCONTAINS"
            | "COMBINEVALUES"
    )
}

/// Largest argument of `FACT` (170! is the largest finite double).
const MAX_FACT: f64 = 170.0;

/// `COT` takes angles below it.
const MAX_ANGLE: f64 = 134_217_728.0;

/// `LCM` gives numbers below it (2^53).
const MAX_MULTIPLE: i128 = 1 << 53;

/// `n!` for `0 <= n <= 170`.
fn factorial(n: f64) -> f64 {
    let mut r = 1.0f64;
    let mut k = 2.0f64;
    while k <= n {
        r *= k;
        k += 1.0;
    }
    r
}

/// `C(n, k)` with integer `0 <= k <= n`, by the multiplicative formula (exact for small values).
fn combinations(n: f64, k: f64) -> f64 {
    let k = k.min(n - k);
    let mut r = 1.0f64;
    let mut i = 1.0f64;
    // (each step makes it larger: once infinite it stays so)
    while i <= k && r.is_finite() {
        r = r * (n - k + i) / i;
        i += 1.0;
    }
    r.round()
}

/// `n (n - 1) … (n - k + 1)` with integer `0 <= k <= n`.
fn permutations(n: f64, k: f64) -> f64 {
    let mut r = 1.0f64;
    let mut i = 0.0f64;
    // (each step but the last makes it larger: once infinite it stays so)
    while i < k && r.is_finite() {
        r *= n - i;
        i += 1.0;
    }
    r
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

/// The result of a function of a number given a blank: blank when it is 0.
fn of_blank(r: f64) -> V {
    if r == 0.0 { V::Blank } else { V::Num(r) }
}

/// A finite result, else the DAX error for an argument outside the function's domain.
fn finite(f: &str, x: f64) -> Result<V, Fail> {
    if x.is_finite() {
        Ok(V::Num(x))
    } else {
        dax_error(format!("{f}(): an argument is outside the function's domain"))
    }
}

/// `QUOTIENT(a, b)` of numbers a double holds.
pub(super) fn quotient(up: &str, a: &V, b: &V) -> Result<V, Fail> {
    let blank = a.is_blank();
    let (a, b) = (num(a)?.unwrap_or(0.0), num(b)?.unwrap_or(0.0));
    if b == 0.0 {
        return dax_error("QUOTIENT(): division by zero");
    }
    let r = (a / b).trunc();
    if blank {
        Ok(of_blank(r))
    } else {
        finite(up, r).map(|_| V::whole_of(r))
    }
}

/// [`quotient`] or [`to_multiple`], as `up` says, of whole numbers a double may not hold (`whole`:
/// [`super::whole_pair`]); `None`: they are not.
pub(super) fn of_wholes(up: &str, whole: Option<(i64, i64)>) -> Result<Option<V>, Fail> {
    let Some((x, y)) = whole else {
        return Ok(None);
    };
    if up == "QUOTIENT" {
        let q = i128::from(x).checked_div(i128::from(y));
        return Ok(q.map(V::whole_result));
    }
    // (their signs)
    multiple(up, x as f64, y as f64)?;
    Ok(whole_multiple(up, x.into(), y.into()).map(V::whole_result))
}

/// `CEILING(x, m)`, `FLOOR(x, m)`, `ISO.CEILING(x, m)` or `MROUND(x, m)`, as `up` says, of numbers a
/// double holds.
pub(super) fn to_multiple(up: &str, xv: &V, mv: &V) -> Result<V, Fail> {
    let (x, m) = (num(xv)?.unwrap_or(0.0), num(mv)?.unwrap_or(0.0));
    let r = multiple(up, x, m)?;
    if xv.is_blank() {
        return Ok(of_blank(r));
    }
    // A Currency number or significance gives a Currency (Desktop 2.159).
    if xv.is_amount() || mv.is_amount() {
        let units = |v: &V| super::side_of(v).and_then(currency::Side::wide_units);
        // (amounts no double holds)
        let large = |v: &V| v.units().is_some_and(|n| !currency::is_exact(n));
        let exact = units(xv).zip(units(mv)).filter(|_| large(xv) || large(mv));
        let exact = exact.and_then(|(x, m)| whole_multiple(up, x, m));
        return match exact.or_else(|| currency::wide_from_f64(r)) {
            Some(n) => Ok(V::amount(n)),
            None => dax_error(format!("{up}(): the result is too large for a Currency")),
        };
    }
    finite(up, r)
}

/// `x` rounded half away from zero (the rounding of `MROUND`, `EVEN`, `CONVERT`…).
pub(super) fn round_half_away(x: f64) -> f64 {
    x.round()
}

/// The month (1–12) a word names in `loc`, or in English too where `english` says so, full or abbreviated.
fn month_word(w: &str, loc: &Locale, english: bool) -> Option<i64> {
    let w = w.trim_end_matches('.');
    if w.len() < 3 {
        return None;
    }
    let en = Locale::en_us();
    let own = [&loc.months, &loc.months_abbr];
    for names in own
        .into_iter()
        .chain([&en.months, &en.months_abbr].into_iter().filter(|_| english))
    {
        if let Some(i) = names
            .iter()
            .position(|m| m.trim_end_matches('.').eq_ignore_ascii_case(w))
        {
            return i64::try_from(i).ok().map(|i| i + 1);
        }
    }
    None
}

/// The (month, day) of a `year_end_date` text, whose year is optional and ignored: month and day
/// in the order of the culture (`6/30`, `30/06`), a year first (`2023-06-30`) or a month's name in its
/// language (`Jun 30`, `30 June 2023`), "any string that resolves to a month/day" as the reference of
/// `STARTOFYEAR` and `ENDOFYEAR` says. February 29 is February's last day where a year or the month's name is written;
/// `2/29` alone is no day of most years, and is read as a month and a year: the first of February 2029 (Power BI Desktop
/// 2.161.851.0, docs/formats/dax-functions.md, "Odd calendars").
pub(super) fn year_end_text(t: &str, loc: &Locale, day_first: bool) -> Option<(i64, i64)> {
    let parts: Vec<&str> = t
        .split(['/', '-', '.', ',', ' '])
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() > 3 {
        return None;
    }
    let mut month = None;
    let mut nums: Vec<i64> = Vec::new();
    for p in &parts {
        match p.parse() {
            Ok(n) => nums.push(n),
            Err(_) if month.is_none() => month = Some(month_word(p, loc, false)?),
            Err(_) => return None,
        }
    }
    // (a year is written first in `2023-06-30`)
    if nums.len() > 1 && nums.first().is_some_and(|y| *y > 31) {
        nums.remove(0);
        if month.is_none() && nums.len() < 2 {
            return None;
        }
        return month_day(month.or(nums.first().copied())?, *nums.last()?);
    }
    match (month, nums.as_slice()) {
        (Some(m), [d] | [d, _]) => month_day(m, *d),
        (None, [2, 29] | [29, 2]) => Some((2, 1)),
        (None, [a, b] | [a, b, _]) if *a > 12 || *b <= 12 && day_first => month_day(*b, *a),
        (None, [a, b] | [a, b, _]) => month_day(*a, *b),
        _ => None,
    }
}

/// `(m, d)` when some year has that day.
fn month_day(m: i64, d: i64) -> Option<(i64, i64)> {
    ((1..=12).contains(&m) && (1..=days_in_month(2024, m)).contains(&d)).then_some((m, d))
}

/// A day number of a text date, as DAX converts text to a date in culture `loc`: `YYYY-MM-DD`,
/// `MM/DD/YYYY` (`DD/MM/YYYY` in a day-first culture), a month name (`March 5, 2024`,
/// `5 March 2024`, `March 2024`: the first of the month), each with an optional time; or a time
/// alone (`14:30`, `2:30 PM`: a fraction of day 0). An ISO `T` separator is refused, as by
/// `DATEVALUE`.
pub(super) fn text_date(t: &str, loc: &Locale) -> Option<f64> {
    let t = t.trim();
    if t.is_empty() {
        return None;
    }
    // the time: from the first token holding a ':' (with a following AM/PM)
    let tokens: Vec<&str> = t.split([' ', ',']).filter(|s| !s.is_empty()).collect();
    let time_at = tokens.iter().position(|s| s.contains(':'));
    let (date_part, time_part) = match time_at {
        Some(i) => (tokens.get(..i).unwrap_or(&[]), tokens.get(i..).unwrap_or(&[])),
        None => (&tokens[..], &[][..]),
    };
    let mut day = 0.0f64;
    if !date_part.is_empty() {
        let (y, m, d) = match date_part {
            [one] => {
                let parts: Vec<&str> = one.split(['-', '/', '.']).collect();
                let [a, b, c] = parts.as_slice() else {
                    return None;
                };
                let (a, b, c): (i64, i64, i64) = (a.parse().ok()?, b.parse().ok()?, c.parse().ok()?);
                if a > 31 {
                    (a, b, c)
                } else if loc.day_first() {
                    (c, b, a)
                } else {
                    (c, a, b)
                }
            }
            words => {
                let mut month = None;
                let mut nums = Vec::new();
                for w in words {
                    match w.parse::<i64>() {
                        Ok(n) => nums.push(n),
                        Err(_) => match month_word(w, loc, true) {
                            Some(m) if month.is_none() => month = Some(m),
                            _ => return None,
                        },
                    }
                }
                let m = month?;
                match nums.as_slice() {
                    [y] => (*y, m, 1),
                    [a, b] if *a > 31 => (*a, m, *b),
                    [d, y] => (*y, m, *d),
                    _ => return None,
                }
            }
        };
        if !(1..=12).contains(&m) || !(1..=9999).contains(&y) || d < 1 || d > days_in_month(y, m) {
            return None;
        }
        day = serial(y, m, d) as f64;
    }
    if !time_part.is_empty() {
        day += time_text(&time_part.join(" "))?;
    }
    Some(day)
}

/// A number as DAX writes it in text: whole numbers in full, others with 15 significant digits,
/// in scientific notation from 1E+15 (`1E+20`), plain below 1 (`0.00001`); infinities as `inf`
/// (Desktop 2.159).
pub(super) fn number_text(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".into() } else { "-inf".into() };
    }
    if x.fract() == 0.0 && x.abs() < 9.0e15 {
        return format!("{}", x as i64);
    }
    let g = bicraft_locale::number::general(x, '.');
    let Some((mant, exp)) = g.split_once("E-") else {
        return g;
    };
    // small numbers: plain digits instead of `1E-05`
    let neg = mant.starts_with('-');
    let digits: String = mant.chars().filter(char::is_ascii_digit).collect();
    let zeros = exp.parse::<usize>().unwrap_or(0).saturating_sub(1);
    format!("{}0.{}{digits}", if neg { "-" } else { "" }, "0".repeat(zeros))
}

/// The fraction of a day of `hh:mm[:ss]` with an optional `AM`/`PM`.
fn time_text(t: &str) -> Option<f64> {
    let up = t.trim().to_ascii_uppercase();
    let (body, pm) = match (up.strip_suffix("PM"), up.strip_suffix("AM")) {
        (Some(b), _) => (b.trim().to_string(), Some(true)),
        (_, Some(b)) => (b.trim().to_string(), Some(false)),
        _ => (up, None),
    };
    let mut q = body.split(':');
    let mut h: f64 = q.next()?.trim().parse().ok()?;
    let mi: f64 = q.next().map_or(Some(0.0), |s| s.trim().parse().ok())?;
    let se: f64 = q.next().map_or(Some(0.0), |s| s.trim().parse().ok())?;
    if q.next().is_some() || !(0.0..60.0).contains(&mi) || !(0.0..60.0).contains(&se) {
        return None;
    }
    match pm {
        Some(true) if h < 12.0 => h += 12.0,
        Some(false) if h == 12.0 => h = 0.0,
        _ => {}
    }
    if !(0.0..24.0).contains(&h) {
        return None;
    }
    Some((h * 3600.0 + mi * 60.0 + se) / 86_400.0)
}

/// Days from `a` to `b` (day numbers) in months of 30 days: the US (NASD) count, or the European one.
pub(super) fn days_360(a: i64, b: i64, us: bool) -> i64 {
    let (y1, m1, mut d1) = ymd(a);
    let (y2, m2, mut d2) = ymd(b);
    if us {
        let last_feb = |y: i64, m: i64, d: i64| m == 2 && d == days_in_month(y, 2);
        if last_feb(y1, m1, d1) {
            if last_feb(y2, m2, d2) {
                d2 = 30;
            }
            d1 = 30;
        }
        if d2 == 31 && d1 >= 30 {
            d2 = 30;
        }
        if d1 == 31 {
            d1 = 30;
        }
    } else {
        d1 = d1.min(30);
        d2 = d2.min(30);
    }
    (y2 - y1) * 360 + (m2 - m1) * 30 + (d2 - d1)
}

/// Excel's `YEARFRAC` for bases 0 (US 30/360), 1 (actual/actual), 2 (actual/360), 3
/// (actual/365) and 4 (European 30/360); `a <= b` are day numbers.
pub(super) fn year_frac(a: i64, b: i64, basis: i64) -> Option<f64> {
    let (y1, m1, d1) = ymd(a);
    let (y2, m2, d2) = ymd(b);
    Some(match basis {
        0 | 4 => days_360(a, b, basis == 0) as f64 / 360.0,
        2 => (b - a) as f64 / 360.0,
        3 => (b - a) as f64 / 365.0,
        1 => {
            let leap = |y: i64| days_in_month(y, 2) == 29;
            let days = (b - a) as f64;
            if y1 == y2 {
                days / if leap(y1) { 366.0 } else { 365.0 }
            } else if y2 == y1 + 1 && (m2 < m1 || (m2 == m1 && d2 <= d1)) {
                // less than a year apart: 366 if a leap day falls inside the interval
                let feb29 = |y: i64| leap(y).then(|| serial(y, 2, 29));
                let inside = [feb29(y1), feb29(y2)]
                    .into_iter()
                    .flatten()
                    .any(|f| a <= f && f <= b);
                days / if inside { 366.0 } else { 365.0 }
            } else {
                let years = (y2 - y1 + 1) as f64;
                let total = (serial(y2.saturating_add(1), 1, 1) - serial(y1, 1, 1)) as f64;
                days / (total / years)
            }
        }
        _ => return None,
    })
}

/// Whether the decimal number `x` is a multiple of `m` as both are written, where their quotient is just
/// beside a whole number: 0.3 / 0.1 is 2.9999999999999996.
fn is_multiple(x: f64, m: f64) -> bool {
    let q = x / m;
    let near = q.round();
    if near == q || near == 0.0 || (q - near).abs() > 1e-9 * near.abs() {
        return false;
    }
    // the digits of each, as whole numbers of one power of ten
    let digits = |v: f64| -> Option<(i128, i32)> {
        let t = format!("{:e}", v.abs());
        let (mantissa, exp) = t.split_once('e')?;
        let decimals = mantissa.split_once('.').map_or(0, |(_, d)| d.len());
        let n = mantissa.replace('.', "").parse().ok()?;
        Some((
            n,
            exp.parse::<i32>()
                .ok()?
                .checked_sub(i32::try_from(decimals).ok()?)?,
        ))
    };
    let multiple = || {
        let ((a, i), (b, j)) = (digits(x)?, digits(m)?);
        let low = i.min(j);
        let at = |n: i128, e: i32| n.checked_mul(10i128.checked_pow(u32::try_from(e - low).ok()?)?);
        Some(at(a, i)?.checked_rem(at(b, j)?)? == 0)
    };
    multiple() == Some(true)
}

/// `x` rounded to a multiple of `m` by `CEILING`, `FLOOR`, `ISO.CEILING` or `MROUND`.
fn multiple(up: &str, x: f64, m: f64) -> Result<f64, Fail> {
    if m == 0.0 {
        return Ok(0.0);
    }
    let opposite = (x > 0.0 && m < 0.0) || (x < 0.0 && m > 0.0);
    if up != "MROUND" && !(x > 0.0 && m < 0.0 && up != "ISO.CEILING") && is_multiple(x, m) {
        return Ok(x);
    }
    Ok(match up {
        "ISO.CEILING" => (x / m.abs()).ceil() * m.abs(),
        "MROUND" if opposite => {
            return dax_error("MROUND(): the number and the multiple have different signs");
        }
        // (by the digits written: 0.15 is one and a half times 0.1)
        "MROUND" => super::half_away(x / m) * m,
        _ if x > 0.0 && m < 0.0 => {
            return dax_error(format!(
                "{up}(): the number and the significance have different signs"
            ));
        }
        "CEILING" => (x / m).ceil() * m,
        _ => (x / m).floor() * m,
    })
}

/// [`multiple`] of whole numbers, whose signs it took; `None`: `m` is 0.
fn whole_multiple(up: &str, x: i128, m: i128) -> Option<i128> {
    let m = if up == "ISO.CEILING" { m.checked_abs()? } else { m };
    // x = q m + rest, `rest` of the sign of `m`: q m is towards minus infinity for a positive `m`
    let (mut q, mut rest) = (x.checked_div(m)?, x.checked_rem(m)?);
    if rest != 0 && (rest < 0) != (m < 0) {
        (q, rest) = (q.checked_sub(1)?, rest.checked_add(m)?);
    }
    let next = match up {
        "CEILING" | "ISO.CEILING" => rest != 0,
        // (both of one sign: half away from zero is half away from the smaller quotient)
        "MROUND" => rest.checked_mul(2)?.checked_abs()? >= m.checked_abs()?,
        _ => false,
    };
    q.checked_add(i128::from(next))?.checked_mul(m)
}

/// Weekend days (0 = Sunday … 6 = Saturday) of a `NETWORKDAYS` weekend code.
fn weekend_days(code: i64) -> Option<[bool; 7]> {
    let mut w = [false; 7];
    match code {
        1..=7 => {
            // 1: Saturday-Sunday, 2: Sunday-Monday, … 7: Friday-Saturday
            let first = (code + 5).rem_euclid(7);
            let first = usize::try_from(first).ok()?;
            *w.get_mut(first)? = true;
            *w.get_mut((first + 1) % 7)? = true;
        }
        11..=17 => {
            // 11: Sunday only, 12: Monday only, … 17: Saturday only
            *w.get_mut(usize::try_from(code - 11).ok()?)? = true;
        }
        _ => return None,
    }
    Some(w)
}

/// `f(v)`, a function of a number named `up` (see the module notes for blanks and domains).
fn unary_of(up: &str, v: &V, f: fn(f64) -> f64) -> Result<V, Fail> {
    match num(v)? {
        None => Ok(of_blank(f(0.0))),
        Some(x) => finite(up, f(x)),
    }
}

/// `EXP(v)`.
pub(super) fn exp(v: &V) -> Result<V, Fail> {
    unary_of("EXP", v, f64::exp)
}

/// The logarithm `up` (`LN`, `LOG10` or `LOG`) of `v` to `base`.
pub(super) fn log(up: &str, v: &V, base: f64) -> Result<V, Fail> {
    let Some(x) = num(v)? else {
        // the logarithm of 0, without the domain check (Desktop 2.159)
        return Ok(V::Num(f64::NEG_INFINITY));
    };
    if x <= 0.0 || base <= 0.0 || base == 1.0 {
        return dax_error(format!("{up}() of a number that is not positive"));
    }
    finite(
        up,
        match up {
            "LN" => x.ln(),
            "LOG10" => x.log10(),
            _ => x.ln() / base.ln(),
        },
    )
}

/// `LN(v)`, `LOG10(v)` or `LOG(v)`, as `up` says.
pub(super) fn log_of(up: &str, v: &V) -> Result<V, Fail> {
    log(up, v, if up == "LN" { std::f64::consts::E } else { 10.0 })
}

/// `LOG(v, base)`.
pub(super) fn log_in(up: &str, v: &V, base: &V) -> Result<V, Fail> {
    log(up, v, num(base)?.unwrap_or(0.0))
}

/// A number argument, blank as 0.
fn num_arg<'c, 'a: 'c>(r: &mut impl Reads<'c, 'a>, e: &Expr, s: &Scope) -> Result<f64, Fail> {
    Ok(num(&r.scalar(e, s)?)?.unwrap_or(0.0))
}

/// An optional number argument.
fn num_opt<'c, 'a: 'c>(
    r: &mut impl Reads<'c, 'a>,
    args: &[Option<Expr>],
    i: usize,
    default: f64,
    s: &Scope,
) -> Result<f64, Fail> {
    match arg(args, i) {
        Some(e) => num_arg(r, e, s),
        None => Ok(default),
    }
}

/// A whole-number argument (rounded half away from zero), in the i64 range.
fn whole_arg<'c, 'a: 'c>(r: &mut impl Reads<'c, 'a>, e: &Expr, s: &Scope, f: &str) -> Result<i64, Fail> {
    let v = r.scalar(e, s)?;
    if let V::Whole(n) = v {
        return Ok(n);
    }
    let x = round_half_away(num(&v)?.unwrap_or(0.0));
    if !x.is_finite() || x.abs() > 9.0e18 {
        return dax_error(format!("{f}(): a number is too large"));
    }
    Ok(x as i64)
}

/// Evaluates `e`; an evaluation error (not an unsupported construct) is `None`, and so is what is not a
/// finite number: `ISERROR(1 / 0)` is TRUE though `1 / 0` alone is infinity (Desktop 2.159).
fn caught<'c, 'a: 'c>(r: &mut impl Reads<'c, 'a>, e: &Expr, s: &Scope) -> Result<Option<V>, Fail> {
    match r.scalar(e, s) {
        Ok(V::Num(x)) if !x.is_finite() => Ok(None),
        Ok(v) => Ok(Some(v)),
        Err(Fail::Dax(_)) => Ok(None),
        Err(other) => Err(other),
    }
}

/// `f` of the first argument (see the module notes for blanks and domains).
fn unary<'c, 'a: 'c>(
    r: &mut impl Reads<'c, 'a>,
    up: &str,
    args: &[Option<Expr>],
    s: &Scope,
    f: fn(f64) -> f64,
) -> Result<V, Fail> {
    unary_of(up, &r.scalar(need(args, 0, up)?, s)?, f)
}

pub(super) fn function<'c, 'a: 'c, R: Reads<'c, 'a>>(
    r: &mut R,
    up: &str,
    args: &[Option<Expr>],
    s: &Scope,
) -> Result<V, Fail> {
    let one = |r: &mut R| -> Result<f64, Fail> { num_arg(r, need(args, 0, up)?, s) };
    let first_blank = |r: &mut R| -> Result<bool, Fail> {
        Ok(match arg(args, 0) {
            Some(e) => r.scalar(e, s)?.is_blank(),
            None => false,
        })
    };
    match up {
        "PI" => Ok(V::Num(std::f64::consts::PI)),
        "SIN" => unary(r, up, args, s, f64::sin),
        "COS" => unary(r, up, args, s, f64::cos),
        "TAN" => unary(r, up, args, s, f64::tan),
        "ASIN" => unary(r, up, args, s, f64::asin),
        "ACOS" => unary(r, up, args, s, f64::acos),
        "ATAN" => unary(r, up, args, s, f64::atan),
        "SINH" => unary(r, up, args, s, f64::sinh),
        "COSH" => unary(r, up, args, s, f64::cosh),
        "TANH" => unary(r, up, args, s, f64::tanh),
        "ASINH" => unary(r, up, args, s, f64::asinh),
        // (a blank is 0, which has none)
        "ACOSH" => finite(up, one(r)?.acosh()),
        "ATANH" => unary(r, up, args, s, f64::atanh),
        // (past a right angle for a negative number)
        "ACOT" => Ok(V::Num(1f64.atan2(one(r)?))),
        "ACOTH" => unary(r, up, args, s, |x| {
            (if x > 0.0 { 1.0 } else { -1.0 }) * 0.5 * (2.0 / (x.abs() - 1.0)).ln_1p()
        }),
        "COT" | "COTH" => {
            let x = one(r)?;
            if x == 0.0 {
                return dax_error(format!("{up}() of 0"));
            }
            if up == "COT" && x.abs() >= MAX_ANGLE {
                return dax_error("COT(): the angle is too large");
            }
            finite(up, 1.0 / if up == "COT" { x.tan() } else { x.tanh() })
        }
        "DEGREES" => unary(r, up, args, s, f64::to_degrees),
        "RADIANS" => unary(r, up, args, s, f64::to_radians),
        "EXP" => exp(&r.scalar(need(args, 0, up)?, s)?),
        "SQRTPI" => unary(r, up, args, s, |x| (x * std::f64::consts::PI).sqrt()),
        "LN" | "LOG10" | "LOG" => {
            let v = r.scalar(need(args, 0, up)?, s)?;
            let base = if up == "LOG" && !v.is_blank() {
                num_opt(r, args, 1, 10.0, s)?
            } else if up == "LOG10" {
                10.0
            } else {
                std::f64::consts::E
            };
            log(up, &v, base)
        }
        "FACT" => {
            let n = one(r)?.trunc();
            if !(0.0..=MAX_FACT).contains(&n) {
                return dax_error("FACT() of a negative or too large number");
            }
            Ok(V::Num(factorial(n)))
        }
        "COMBIN" | "COMBINA" | "PERMUT" => {
            let n = round_half_away(one(r)?);
            let k = round_half_away(num_arg(r, need(args, 1, up)?, s)?);
            let n = if up == "COMBINA" && k > 0.0 {
                n + k - 1.0
            } else {
                n
            };
            // (what is not a number is in no range)
            if !((0.0..=1.0e9).contains(&n) && (0.0..=n).contains(&k)) {
                return dax_error(format!("{up}(): the numbers are out of range"));
            }
            if up == "PERMUT" {
                return finite(up, permutations(n, k));
            }
            finite(up, combinations(n, k))
        }
        "GCD" | "LCM" => {
            let a = whole_arg(r, need(args, 0, up)?, s, up)?;
            let b = whole_arg(r, need(args, 1, up)?, s, up)?;
            let (Ok(x), Ok(y)) = (u64::try_from(a), u64::try_from(b)) else {
                return dax_error(format!("{up}(): the numbers must be positive"));
            };
            let g = gcd(x, y);
            if up == "GCD" {
                return Ok(V::whole_result(i128::from(g)));
            }
            // (two numbers below 2^63: within 128 bits)
            let q = x.checked_div(g).unwrap_or(0);
            let r = i128::from(q).saturating_mul(i128::from(y));
            if r >= MAX_MULTIPLE {
                return dax_error(format!("{up}(): a number is too large"));
            }
            Ok(V::whole_result(r))
        }
        "EVEN" | "ODD" => {
            let blank = first_blank(r)?;
            let v = r.scalar(need(args, 0, up)?, s)?;
            if let V::Whole(n) = v {
                let odd = n % 2 != 0;
                let more = i128::from(odd != (up == "ODD")) * i128::from(n.signum());
                return Ok(V::whole_result(i128::from(n) + more));
            }
            let x = num(&v)?.unwrap_or(0.0);
            let a = x.abs().ceil();
            let r = if up == "EVEN" {
                if a % 2.0 == 0.0 { a } else { a + 1.0 }
            } else if a % 2.0 == 1.0 {
                a
            } else {
                a + 1.0
            };
            let r = if x < 0.0 { -r } else { r };
            Ok(if blank { of_blank(r) } else { V::Num(r) })
        }
        "QUOTIENT" => {
            let av = r.scalar(need(args, 0, up)?, s)?;
            let bv = r.scalar(need(args, 1, up)?, s)?;
            let whole = r.eng().whole_args(&av, &bv, args, s);
            match of_wholes(up, whole)? {
                Some(q) => Ok(q),
                None => quotient(up, &av, &bv),
            }
        }
        "CEILING" | "FLOOR" | "ISO.CEILING" | "MROUND" => {
            let xv = r.scalar(need(args, 0, up)?, s)?;
            let mv = match (up, arg(args, 1)) {
                ("ISO.CEILING", None) => V::Num(1.0),
                _ => r.scalar(need(args, 1, up)?, s)?,
            };
            let whole = r.eng().whole_args(&xv, &mv, args, s);
            match of_wholes(up, whole)? {
                Some(r) => Ok(r),
                None => to_multiple(up, &xv, &mv),
            }
        }
        "BITAND" | "BITOR" | "BITXOR" | "BITLSHIFT" | "BITRSHIFT" => {
            let a = whole_arg(r, need(args, 0, up)?, s, up)?;
            let b = whole_arg(r, need(args, 1, up)?, s, up)?;
            Ok(V::whole(match up {
                "BITAND" => a & b,
                "BITOR" => a | b,
                "BITXOR" => a ^ b,
                _ => {
                    let left = (up == "BITLSHIFT") == (b >= 0);
                    let k = u32::try_from(b.unsigned_abs().min(63)).unwrap_or(63);
                    if left {
                        a.checked_shl(k).unwrap_or(0)
                    } else {
                        a >> k
                    }
                }
            }))
        }
        "ISEVEN" | "ISODD" => {
            let v = r.scalar(need(args, 0, up)?, s)?;
            let even = match v {
                V::Whole(n) => n % 2 == 0,
                v => round_half_away(num(&v)?.unwrap_or(0.0)) % 2.0 == 0.0,
            };
            Ok(V::Bool(even == (up == "ISEVEN")))
        }
        "ISNUMBER" | "ISNUMERIC" | "ISTEXT" | "ISSTRING" | "ISNONTEXT" | "ISLOGICAL" | "ISBOOLEAN"
        | "ISDATETIME" | "ISCURRENCY" | "ISDECIMAL" => {
            let v = r.scalar(need(args, 0, up)?, s)?;
            Ok(V::Bool(match up {
                "ISNUMBER" | "ISNUMERIC" => {
                    matches!(v, V::Num(_) | V::Whole(_) | V::Cur(_) | V::Large(_) | V::Date(_))
                }
                "ISTEXT" | "ISSTRING" => matches!(v, V::Text(_)),
                "ISNONTEXT" => !matches!(v, V::Text(_)),
                "ISDATETIME" => matches!(v, V::Date(_)),
                "ISCURRENCY" | "ISDECIMAL" => v.is_amount(),
                _ => matches!(v, V::Bool(_)),
            }))
        }
        "ISINTEGER" | "ISINT64" | "ISDOUBLE" => {
            let e = need(args, 0, up)?;
            let whole = match r.scalar(e, s)? {
                V::Whole(_) => true,
                V::Num(x) => match r.eng().is_whole(e, (s.rc, Some(s.fc)), s.env) {
                    Some(whole) => whole,
                    None if x.fract() != 0.0 || !x.is_finite() => false,
                    None => {
                        return unsupported(format!(
                            "{up}() of a number whose type, whole or decimal, is not known before it is \
                             evaluated"
                        ));
                    }
                },
                _ => return Ok(V::Bool(false)),
            };
            Ok(V::Bool(whole == (up != "ISDOUBLE")))
        }
        "ISERROR" => Ok(V::Bool(caught(r, need(args, 0, up)?, s)?.is_none())),
        "IFERROR" => match caught(r, need(args, 0, up)?, s)? {
            Some(v) => Ok(v),
            None => r.scalar(need(args, 1, up)?, s),
        },
        "CONVERT" => {
            let v = r.scalar(need(args, 0, up)?, s)?;
            let Some(ty) = arg(args, 1).and_then(keyword) else {
                return unsupported("CONVERT() to a type that is not a keyword");
            };
            if v.is_blank() {
                return Ok(V::Blank);
            }
            match ty.as_str() {
                "INTEGER" => {
                    if let Some(n) = big_whole(&v) {
                        return Ok(V::whole(n));
                    }
                    if let Some(n) = v.units() {
                        let whole = currency::div_wide(n, 10_000).and_then(|n| i64::try_from(n).ok());
                        return match whole {
                            Some(n) => Ok(V::whole(n)),
                            None => dax_error("CONVERT(): the number is too large for an integer"),
                        };
                    }
                    let x = round_half_away(num(&v)?.unwrap_or(0.0));
                    if !x.is_finite() || x.abs() > 9.2e18 {
                        return dax_error("CONVERT(): the number is too large for an integer");
                    }
                    Ok(V::whole_of(x))
                }
                "DOUBLE" => Ok(V::Num(num(&v)?.unwrap_or(0.0))),
                "CURRENCY" => match v {
                    V::Cur(_) | V::Large(_) => Ok(v),
                    other => match currency::from_f64(num(&other)?.unwrap_or(0.0)) {
                        Some(n) => Ok(V::Cur(n)),
                        None => dax_error("CONVERT(): the number is too large for a Currency"),
                    },
                },
                "STRING" => Ok(V::Text(text_of(&v))),
                "BOOLEAN" => Ok(V::Bool(truth(&v)?)),
                "DATETIME" => match v {
                    V::Text(t) => match text_date(&t, r.eng().culture(None)?) {
                        Some(x) => Ok(V::Date(x)),
                        None => dax_error(format!("cannot convert value '{t}' of type Text to type Date")),
                    },
                    other => match num(&other)?.unwrap_or(0.0) {
                        // the year 100 to 9999
                        x if (-657_434.0..2_958_466.0).contains(&x) => Ok(V::Date(x)),
                        _ => dax_error("CONVERT(): the number is out of the range of dates"),
                    },
                },
                other => unsupported(format!("CONVERT() to {other}")),
            }
        }
        "TIME" => {
            let h = whole_arg(r, need(args, 0, up)?, s, up)?;
            let m = whole_arg(r, need(args, 1, up)?, s, up)?;
            let sec = whole_arg(r, need(args, 2, up)?, s, up)?;
            let total = h
                .checked_mul(3600)
                .and_then(|x| x.checked_add(m.checked_mul(60)?))
                .and_then(|x| x.checked_add(sec));
            match total {
                Some(t) if t >= 0 && h <= 32_767 && m <= 32_767 && sec <= 32_767 => {
                    Ok(V::Date(t.rem_euclid(86_400) as f64 / 86_400.0))
                }
                _ => dax_error("TIME(): an argument is out of range"),
            }
        }
        "TIMEVALUE" | "DATEVALUE" => {
            let v = r.scalar(need(args, 0, up)?, s)?;
            let x = match v {
                V::Blank => return Ok(V::Blank),
                V::Text(t) => match text_date(&t, r.eng().culture(None)?)
                    .or_else(|| (up == "DATEVALUE").then(|| r.eng().date_other_way(&t))?)
                {
                    Some(x) => x,
                    None => {
                        return dax_error(format!("cannot convert value '{t}' of type Text to type Date"));
                    }
                },
                other => num(&other)?.unwrap_or(0.0),
            };
            Ok(V::Date(if up == "TIMEVALUE" {
                x - x.floor()
            } else {
                x.floor()
            }))
        }
        "YEARFRAC" => {
            let a = r.scalar(need(args, 0, up)?, s)?;
            let a = r.eng().whole_day(&a)?;
            let b = r.scalar(need(args, 1, up)?, s)?;
            let b = r.eng().whole_day(&b)?;
            let basis = num_opt(r, args, 2, 0.0, s)?.trunc() as i64;
            let (a, b) = if a <= b { (a, b) } else { (b, a) };
            match year_frac(a, b, basis) {
                Some(x) => Ok(V::Num(x)),
                None => dax_error("YEARFRAC(): the basis must be 0 to 4"),
            }
        }
        "NETWORKDAYS" => networkdays(r, args, s),
        "FIXED" => {
            let x = one(r)?;
            let d = num_opt(r, args, 1, 2.0, s)?.trunc().clamp(-15.0, 15.0) as i32;
            let no_commas = match arg(args, 2) {
                Some(e) => truth(&r.scalar(e, s)?)?,
                None => false,
            };
            let p = 10f64.powi(d);
            let rounded = (x * p).round() / p;
            let places = usize::try_from(d.max(0)).unwrap_or(0);
            let mut f = if no_commas {
                "0".to_string()
            } else {
                "#,0".to_string()
            };
            if places > 0 {
                f.push('.');
                f.push_str(&"0".repeat(places));
            }
            let loc = r.eng().culture(None)?;
            match vb::format_number(rounded, &f, loc) {
                Some(t) => Ok(V::Text(t)),
                None => unsupported("FIXED() of this number"),
            }
        }
        "PATHLENGTH" | "PATHITEM" | "PATHITEMREVERSE" | "PATHCONTAINS" => {
            let path = text_of(&r.scalar(need(args, 0, up)?, s)?);
            r.eng().tick_text(path.len())?;
            // An empty path has one (empty) item; a blank one has none (Desktop 2.159).
            if up != "PATHCONTAINS" && r.scalar(need(args, 0, up)?, s)?.is_blank() {
                return Ok(V::Blank);
            }
            let items: Vec<&str> = path.split('|').collect();
            match up {
                "PATHLENGTH" => Ok(V::Num(items.len() as f64)),
                "PATHCONTAINS" => {
                    let item = text_of(&r.scalar(need(args, 1, up)?, s)?);
                    Ok(V::Bool(items.iter().any(|i| i.eq_ignore_ascii_case(&item))))
                }
                _ => {
                    let pos = whole_arg(r, need(args, 1, up)?, s, up)?;
                    let len = i64::try_from(items.len()).unwrap_or(i64::MAX);
                    let at = if up == "PATHITEM" {
                        pos.checked_sub(1)
                    } else {
                        len.checked_sub(pos)
                    };
                    let integer = match arg(args, 2) {
                        None => false,
                        Some(e) => match keyword(e).as_deref() {
                            Some("INTEGER") => true,
                            Some("TEXT") => false,
                            _ => match num(&r.scalar(e, s)?)?.unwrap_or(0.0) {
                                0.0 => false,
                                1.0 => true,
                                _ => return dax_error(format!("{up}(): the type must be 0 or 1")),
                            },
                        },
                    };
                    let found = at
                        .filter(|_| pos >= 1)
                        .and_then(|i| usize::try_from(i).ok())
                        .and_then(|i| items.get(i));
                    let Some(item) = found else {
                        return Ok(V::Blank);
                    };
                    if integer {
                        if let Some(n) = big_whole(&V::Text((*item).to_string())) {
                            return Ok(V::whole(n));
                        }
                        match item.trim().parse::<f64>() {
                            Ok(x) => Ok(V::whole_of(x.trunc())),
                            Err(_) => dax_error(format!(
                                "cannot convert value '{item}' of type Text to type Integer"
                            )),
                        }
                    } else {
                        Ok(V::Text((*item).to_string()))
                    }
                }
            }
        }
        "COMBINEVALUES" => {
            let delim = text_of(&r.scalar(need(args, 0, up)?, s)?);
            let mut out = String::new();
            for (i, a) in args.iter().skip(1).enumerate() {
                let Some(a) = a else {
                    return unsupported("COMBINEVALUES() with a missing argument");
                };
                if i > 0 {
                    out.push_str(&delim);
                }
                out.push_str(&text_of(&r.scalar(a, s)?));
                if out.len() > MAX_TEXT {
                    return dax_error(format!("a text value longer than {MAX_TEXT} bytes"));
                }
            }
            Ok(V::Text(out))
        }
        _ => unsupported(format!("{up}() is not evaluated by the preview")),
    }
}

fn networkdays<'c, 'a: 'c>(r: &mut impl Reads<'c, 'a>, args: &[Option<Expr>], s: &Scope) -> Result<V, Fail> {
    let (from, to) = (need(args, 0, "NETWORKDAYS")?, need(args, 1, "NETWORKDAYS")?);
    let (from, to) = (r.scalar(from, s)?, r.scalar(to, s)?);
    if from.is_blank() && to.is_blank() {
        return Ok(V::Blank);
    }
    let code = num_opt(r, args, 2, 1.0, s)?;
    let holidays = match arg(args, 3) {
        Some(h) => r.listed("NETWORKDAYS", h, s)?,
        None => Vec::new(),
    };
    r.eng().working_days([&from, &to], code, &holidays)
}

impl Engine<'_, '_> {
    /// A text `DATEVALUE` reads though the model's date format does not: the day and the month the other
    /// way round (`20/4/2018` in a month-first culture), or without a year, the clock's then.
    fn date_other_way(&self, t: &str) -> Option<f64> {
        let loc = self.culture(None).ok()?;
        let parts: Vec<i64> = t
            .trim()
            .split(['/', '-', '.'])
            .map(|p| p.parse().ok())
            .collect::<Option<_>>()?;
        let (a, b, y) = match parts.as_slice() {
            [a, b, y] => (*a, *b, *y),
            [a, b] => {
                self.ctx.note_clock(false);
                (*a, *b, ymd(self.ctx.limits.now.floor() as i64).0)
            }
            _ => return None,
        };
        let real = |m: i64, d: i64| {
            ((1..=9999).contains(&y) && (1..=12).contains(&m) && (1..=days_in_month(y, m)).contains(&d))
                .then(|| serial(y, m, d) as f64)
        };
        let (this, other) = if loc.day_first() {
            ((b, a), (a, b))
        } else {
            ((a, b), (b, a))
        };
        real(this.0, this.1).or_else(|| real(other.0, other.1))
    }

    /// A date argument as a whole day number (blank: day 0, 1899-12-30).
    fn whole_day(&mut self, v: &V) -> Result<i64, Fail> {
        let x = match v {
            V::Text(t) => match text_date(t, self.culture(None)?) {
                Some(x) => V::Num(x),
                None => return dax_error(format!("cannot convert value '{t}' of type Text to type Date")),
            },
            other => return day_number(other),
        };
        day_number(&x)
    }

    /// `NETWORKDAYS` between two days, the week's end being that of `code`, the first column of `closed` the holidays.
    pub(super) fn working_days(
        &mut self,
        [from, to]: [&V; 2],
        code: f64,
        closed: &[Vec<V>],
    ) -> Result<V, Fail> {
        if from.is_blank() && to.is_blank() {
            return Ok(V::Blank);
        }
        let (a, b) = (self.whole_day(from)?, self.whole_day(to)?);
        let weekend = weekend_of(code)?;
        let mut holidays = Vec::new();
        for r in closed {
            if let Some(x) = r.first().map(num).transpose()?.flatten() {
                holidays.push(x);
            }
        }
        self.tick(holidays.len())?;
        Ok(Closed::of(holidays).worked(a, b, weekend))
    }
}

/// The days of the week's end that the number `code` names.
fn weekend_of(code: f64) -> Result<[bool; 7], Fail> {
    match weekend_days(code.trunc() as i64) {
        Some(days) => Ok(days),
        None => dax_error("NETWORKDAYS(): the weekend code is not valid"),
    }
}

/// The days of a list of holidays.
pub(super) struct Closed {
    /// In order, none twice.
    days: Vec<i64>,
    /// How many of those before each place, and after the last, fall on each day of the week.
    before: Vec<[u32; 7]>,
}

impl Closed {
    /// The days that the numbers `dates` fall on.
    pub(super) fn of(dates: Vec<f64>) -> Closed {
        let mut days: Vec<i64> = dates.into_iter().map(|x| x.floor() as i64).collect();
        days.sort_unstable();
        days.dedup();
        let mut all = [0u32; 7];
        let mut before = vec![all];
        for d in &days {
            if let Some(n) = all.get_mut(day_of_week(*d)) {
                *n = n.saturating_add(1);
            }
            before.push(all);
        }
        Closed { days, before }
    }

    /// The days from `a` to `b`, both with them, that are neither of the `weekend` nor one of these; below 0 when `b` comes
    /// first.
    fn worked(&self, a: i64, b: i64, weekend: [bool; 7]) -> V {
        let (lo, hi, sign) = if a <= b { (a, b, 1.0) } else { (b, a, -1.0) };
        let at = |d: i64| {
            let place = self.days.partition_point(|x| *x < d);
            self.before.get(place).copied().unwrap_or_default()
        };
        let (from, to) = (at(lo), at(hi.saturating_add(1)));
        let days = hi.saturating_sub(lo).saturating_add(1);
        let first = day_of_week(lo) as i64;
        let mut n = 0i64;
        for (w, (from, to)) in (0i64..).zip(from.into_iter().zip(to)) {
            if usize::try_from(w).ok().and_then(|w| weekend.get(w)) == Some(&false) {
                // (whole weeks, and one more where it is among the days left)
                let rest = i64::from((w - first).rem_euclid(7) < days % 7);
                n = n.saturating_add(days / 7).saturating_add(rest);
                n = n.saturating_sub(i64::from(to.saturating_sub(from)));
            }
        }
        V::Num(n as f64 * sign)
    }

    /// [`Engine::working_days`] between two dates that are no texts.
    pub(super) fn between(&self, [from, to]: [&V; 2], code: f64) -> Result<V, Fail> {
        if from.is_blank() && to.is_blank() {
            return Ok(V::Blank);
        }
        let (a, b) = (day_number(from)?, day_number(to)?);
        Ok(self.worked(a, b, weekend_of(code)?))
    }
}

/// 0 (Sunday) to 6, of the day number `d`.
fn day_of_week(d: i64) -> usize {
    usize::try_from(d.saturating_add(6).rem_euclid(7)).unwrap_or(0)
}

/// The day a date or a number falls on (blank: day 0, 1899-12-30).
fn day_number(v: &V) -> Result<i64, Fail> {
    let x = num(v)?.unwrap_or(0.0);
    if !x.is_finite() || x.abs() > 3.0e6 {
        return dax_error("date out of range");
    }
    Ok(x.floor() as i64)
}

#[cfg(test)]
mod tests {
    use super::super::serial;
    use super::{Locale, number_text, text_date, year_frac};

    /// The working days between two dates are those counted one by one, whatever the week's end and the holidays.
    #[test]
    fn working_days_are_those_counted_one_by_one() {
        let holidays = [7, 8, 8, 15, 21, 22, 40, 41, 100];
        let closed = super::Closed::of(holidays.iter().map(|d| *d as f64 + 0.25).collect());
        for code in (1..=7).chain(11..=17) {
            let weekend = super::weekend_days(code).unwrap();
            for from in -9i64..30 {
                for to in -9i64..110 {
                    let (lo, hi, sign) = if from <= to {
                        (from, to, 1.0)
                    } else {
                        (to, from, -1.0)
                    };
                    // (day 1, 1899-12-31, is a Sunday)
                    let open = |d: &i64| !weekend[(d - 1).rem_euclid(7) as usize] && !holidays.contains(d);
                    let want = (lo..=hi).filter(open).count() as f64 * sign;
                    assert_eq!(
                        closed.worked(from, to, weekend),
                        super::V::Num(want),
                        "{code}: {from} to {to}"
                    );
                }
            }
        }
    }

    #[test]
    fn year_fractions() {
        let d = |y, m, dd| serial(y, m, dd);
        assert_eq!(year_frac(d(2024, 1, 1), d(2024, 7, 1), 0), Some(0.5));
        let x = year_frac(d(2024, 1, 1), d(2024, 7, 1), 1).unwrap();
        assert!((x - 182.0 / 366.0).abs() < 1e-12);
        assert_eq!(year_frac(d(2024, 1, 1), d(2024, 7, 1), 9), None);
    }

    #[test]
    fn text_dates() {
        let en = Locale::get("en-US");
        let fr = Locale::get("fr-FR");
        assert_eq!(text_date("2024-02-29", en), Some(serial(2024, 2, 29) as f64));
        assert_eq!(text_date("3/5/2024", en), Some(serial(2024, 3, 5) as f64));
        assert_eq!(text_date("3/5/2024", fr), Some(serial(2024, 5, 3) as f64));
        assert_eq!(text_date("March 5, 2024", en), Some(serial(2024, 3, 5) as f64));
        assert_eq!(text_date("March 2024", en), Some(serial(2024, 3, 1) as f64));
        assert_eq!(text_date("5 mars 2024", fr), Some(serial(2024, 3, 5) as f64));
        assert_eq!(text_date("5 mars 2024", en), None);
        assert_eq!(text_date("14:30", en), Some(14.5 / 24.0));
        assert_eq!(text_date("2:30 PM", en), Some(14.5 / 24.0));
        assert_eq!(
            text_date("2024-03-05 14:30", en),
            Some(serial(2024, 3, 5) as f64 + 14.5 / 24.0)
        );
        assert_eq!(text_date("2024-02-30", en), None);
        assert_eq!(text_date("abc", en), None);
        assert_eq!(text_date("2024-03-05T10:00:00", en), None);
    }

    #[test]
    fn numbers_as_text() {
        assert_eq!(number_text(1.5), "1.5");
        assert_eq!(number_text(0.00001), "0.00001");
        assert_eq!(number_text(1e-12), "0.000000000001");
        assert_eq!(number_text(1.0 / 3.0), "0.333333333333333");
        assert_eq!(number_text(123_456_789_012_345.6), "123456789012346");
        assert_eq!(number_text(1e20), "1E+20");
        assert_eq!(number_text(-0.5), "-0.5");
        assert_eq!(number_text(f64::INFINITY), "inf");
    }
}
