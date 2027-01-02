//! Culture-aware conversions between M values and text, and the type
//! conversions of `Table.TransformColumnTypes` / `*.From`.
//!
//! Role: convert value text (locale)

use super::decimal::Dec;
use super::eval::{TICKS_PER_DAY, TICKS_PER_HOUR, TICKS_PER_MINUTE, TICKS_PER_MS, TICKS_PER_SECOND};
use super::hijri;
use super::value::{Facet, Kind, MType, Num, Res, Value, err, err_about};
use super::written::{Forms, Written};
use crate::stamp::{Losing, Trace};
use crate::value::{self as cv, DateOrder};
use bicraft_locale::Locale;
use bicraft_locale::datefmt::{self, DateParts};

/// The culture settings the M library needs: the `bicraft-locale` culture (separators, date
/// and time patterns, CLDR month and day names) plus the date order its parsers use.
#[derive(Debug, Clone)]
pub(crate) struct CultureInfo {
    pub name: String,
    pub loc: &'static Locale,
    pub decimal: char,
    pub group: char,
    pub order: DateOrder,
    pub date_sep: &'static str,
    pub months: [&'static str; 12],
    pub days: [&'static str; 7],
    /// First day of the week: 0 = Sunday, 1 = Monday.
    pub first_day: u8,
    /// The local time zone of the evaluation, minutes ahead of UTC
    /// (`SourceOptions::clock_local_offset_minutes`): not the culture's, but what the conversions
    /// that take a culture also need.
    pub local_offset: Option<i32>,
    /// The time zone that offset is the present one of (`SourceOptions::local_zone`).
    pub zone: Option<crate::LocalZone>,
    /// Whether a date format is in the Hijri calendar (`hijri`): `ar-SA`, as the examples of
    /// `Date.FromText` and `Date.ToText` show.
    pub hijri: bool,
    /// How plain numbers and dates are written.
    pub(super) forms: Forms,
    /// How the files of the culture write their numbers.
    pub(super) texts: cv::Culture,
}

const EN_MONTHS: [&str; 12] = [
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

impl CultureInfo {
    /// Settings for a culture name (`fr-FR`); a culture bicraft has no data for takes its
    /// language's, else en-US's; an empty name is the invariant culture.
    pub fn from_name(name: &str) -> Self {
        let loc = Locale::get(name);
        let order = if loc.year_first() {
            DateOrder::Ymd
        } else if loc.day_first() {
            DateOrder::Dmy
        } else {
            DateOrder::Mdy
        };
        Self {
            name: name.trim().to_string(),
            loc,
            decimal: loc.decimal,
            group: loc.group,
            order,
            date_sep: loc.date_separator,
            months: loc.months,
            days: loc.days,
            first_day: loc.first_day,
            local_offset: None,
            zone: None,
            hijri: name.trim().eq_ignore_ascii_case("ar-SA"),
            forms: Forms::of(loc, order),
            texts: cv::Culture::from_name(name),
        }
    }

    /// The culture `name`, in this one's time zone.
    pub fn named(&self, name: &str) -> Self {
        Self {
            local_offset: self.local_offset,
            zone: self.zone.clone(),
            ..Self::from_name(name)
        }
    }

    /// The local clock at the instant of a datetimezone (its page's "local datetime
    /// equivalent"); `None` when the caller gave no time zone.
    pub fn local_ticks(&self, t: i64, offset: i32) -> Option<i64> {
        let utc = utc_ticks(t, offset);
        let local = i64::from(self.offset_at(utc)?).saturating_mul(TICKS_PER_MINUTE);
        Some(utc.saturating_add(local))
    }

    /// The local offset at an instant (UTC ticks since 1899-12-30): the zone's then, or the
    /// present one without a zone.
    pub fn offset_at(&self, utc: i64) -> Option<i32> {
        let now = self.local_offset?;
        let zone = self.zone.as_ref();
        Some(zone.and_then(|z| z.at(unix_ms(utc))).unwrap_or(now))
    }

    /// The offset of a local time without one (ticks since 1899-12-30).
    pub fn offset_of_local(&self, local: i64) -> Option<i32> {
        let now = self.local_offset?;
        let zone = self.zone.as_ref();
        Some(zone.and_then(|z| z.of_local(unix_ms(local))).unwrap_or(now))
    }

    pub(super) fn parse_culture(&self) -> crate::Culture {
        crate::Culture {
            decimal_separator: self.decimal,
            date_order: self.order,
            currency_symbol: self.loc.pq.currency.symbol,
            year_offset: self.loc.year_offset(),
            // the evaluator reads its groups itself
            groups: "",
            indian_groups: false,
        }
    }
}

/// Ticks since 1899-12-30 as Unix milliseconds.
fn unix_ms(ticks: i64) -> i64 {
    ticks
        .div_euclid(TICKS_PER_MS)
        .saturating_add(bicraft_locale::calendar::SERIAL_EPOCH.saturating_mul(86_400_000))
}

// ---------------------------------------------------------------------------
// Calendar helpers.

pub(crate) fn ymd(day: i64) -> (i64, i64, i64) {
    bicraft_locale::calendar::civil_from_serial(day)
}

pub(crate) fn make_date(y: i64, m: i64, d: i64) -> Res<i64> {
    match cv::ole_date(y, m, d) {
        Ok(v) => Ok(v),
        Err(e) => err("Expression.Error", format!("The date is not valid: {e}.")),
    }
}

/// Day of week of an OLE day: 0 = Sunday.
pub(crate) fn weekday(day: i64) -> i64 {
    bicraft_locale::calendar::weekday_of_serial(day)
}

pub(crate) fn days_in_month(y: i64, m: i64) -> i64 {
    bicraft_locale::calendar::days_in_month(y, m)
}

/// The OLE day of a datetime, and the time of that day (both in ticks).
pub(crate) fn split_ticks(t: i64) -> (i64, i64) {
    (t.div_euclid(TICKS_PER_DAY), t.rem_euclid(TICKS_PER_DAY))
}

/// Ticks as days: a whole number of milliseconds is divided as such, which is the double a
/// loader that reads milliseconds gives.
pub(crate) fn ticks_to_days(t: i64) -> f64 {
    if t % TICKS_PER_MS == 0 {
        (t / TICKS_PER_MS) as f64 / cv::MS_PER_DAY as f64
    } else {
        t as f64 / TICKS_PER_DAY as f64
    }
}

/// The payload of a model's datetime: it holds milliseconds, so the ticks below one are dropped.
pub(crate) fn ticks_to_ole(day: i64, t: i64) -> f64 {
    cv::ole_value(day, t.div_euclid(TICKS_PER_MS))
}

// ---------------------------------------------------------------------------
// Numbers to text.

/// .NET-style general format with `digits` significant digits (`G15`).
pub(crate) fn format_general(n: f64, digits: usize, culture: &CultureInfo) -> String {
    if n.is_nan() {
        return "NaN".into();
    }
    if n.is_infinite() {
        return if n > 0.0 {
            "\u{221e}".into()
        } else {
            "-\u{221e}".into()
        };
    }
    if n == 0.0 {
        return "0".into();
    }
    let digits = digits.clamp(1, 17);
    let (mant_digits, exp): (String, i32) = if digits <= 15 {
        // .NET Framework: 15 significant digits first, then rounded half away from zero.
        let (d, point) = number_digits(Num::F(n));
        let (d, point) = round_digits(d, point, digits);
        (digit_text(&d), i32::try_from(point - 1).unwrap_or(0))
    } else {
        let sci = format!("{:.*e}", digits - 1, n);
        let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
        (
            mant.chars().filter(char::is_ascii_digit).collect(),
            exp.parse().unwrap_or(0),
        )
    };
    laid_out(n < 0.0, &mant_digits, exp, digits, culture.decimal)
}

/// The number whose digits are `mant_digits`, the first of them `exp` places before the point: with an exponent when it is long
/// for `digits` digits.
fn laid_out(neg: bool, mant_digits: &str, exp: i32, digits: usize, decimal: char) -> String {
    let mant_digits = mant_digits.trim_end_matches('0');
    let mant_digits = if mant_digits.is_empty() { "0" } else { mant_digits };
    let mut s = String::new();
    if neg {
        s.push('-');
    }
    if exp >= digits as i32 || exp < -4 {
        let (first, rest) = mant_digits.split_at(1);
        s.push_str(first);
        if !rest.is_empty() {
            s.push(decimal);
            s.push_str(rest);
        }
        s.push('E');
        s.push(if exp < 0 { '-' } else { '+' });
        s.push_str(&format!("{:02}", exp.unsigned_abs()));
        return s;
    }
    if exp < 0 {
        s.push('0');
        s.push(decimal);
        for _ in 0..(-exp - 1) {
            s.push('0');
        }
        s.push_str(mant_digits);
        return s;
    }
    let int_len = exp as usize + 1;
    if mant_digits.len() <= int_len {
        s.push_str(mant_digits);
        for _ in mant_digits.len()..int_len {
            s.push('0');
        }
    } else {
        let (a, b) = mant_digits.split_at(int_len);
        s.push_str(a);
        s.push(decimal);
        s.push_str(b);
    }
    s
}

/// Default number → text (`Text.From`, `Number.ToText` without a format), as Desktop prints
/// it:
/// - decimals with every digit of their scale (`2.680`, `123456789012345678`), no sign on
///   zero;
/// - whole doubles in full (`100000000000000000000`);
/// - other doubles in the .NET Framework round-trip form (15 significant digits when they
///   read back to the same double, else 17: `0.33333333333333331`).
pub(crate) fn number_to_text(n: Num, culture: &CultureInfo) -> String {
    let n = match n {
        Num::D(d) => return d.to_text(culture.decimal),
        Num::F(x) => x,
    };
    if n == 0.0 {
        return "0".into();
    }
    // Whole numbers in the decimal range are written out in full.
    if n.is_finite() && n.fract() == 0.0 && n.abs() < 79_228_162_514_264_337_593_543_950_336.0 {
        return format!("{n:.0}");
    }
    if let Some(s) = short_text(n, culture.decimal) {
        return s;
    }
    if !n.is_normal() {
        return general_text(n, culture);
    }
    // the shortest digits that read back to it are its first fifteen when they are no more; else seventeen are written
    let short = format!("{n:e}");
    let (mant, exp) = short.split_once('e').unwrap_or((&short, "0"));
    let mant: String = mant.chars().filter(char::is_ascii_digit).collect();
    if mant.len() > 15 {
        return format_general(n, 17, culture);
    }
    laid_out(n < 0.0, &mant, exp.parse().unwrap_or(0), 15, culture.decimal)
}

/// Fifteen digits when they read back to the same double, else seventeen, whatever the number.
fn general_text(n: f64, culture: &CultureInfo) -> String {
    let short = format_general(n, 15, &CultureInfo::from_name(""));
    let digits = if short.parse::<f64>().ok() == Some(n) {
        15
    } else {
        17
    };
    format_general(n, digits, culture)
}

/// [`number_to_text`] of a number of a few decimals: those of at most 15 digits in all that divide
/// back to it are the ones it is written with.
fn short_text(n: f64, decimal: char) -> Option<String> {
    let x = n.abs();
    if !(1e-3..1e12).contains(&x) {
        return None;
    }
    [(1usize, 10u64), (2, 100), (3, 1000), (4, 10_000)]
        .into_iter()
        .find_map(|(places, unit)| {
            let m = (x * unit as f64).round();
            if m >= 1e15 || m / unit as f64 != x {
                return None;
            }
            let (m, sign) = (m as u64, if n < 0.0 { "-" } else { "" });
            Some(format!("{sign}{}{decimal}{:0places$}", m / unit, m % unit))
        })
}

/// The significant digits of `|n|` (no leading zeros) and the number of digits before the
/// decimal point (`12.5` → `[1, 2, 5]`, 2; `0.05` → `[5]`, -1): doubles limited to 15
/// significant digits (as .NET Framework formats them), decimals exactly. Zero, NaN and
/// infinities give no digits.
fn number_digits(n: Num) -> (Vec<u8>, i64) {
    match n {
        Num::D(d) => {
            let (digits, point) = d.digits();
            let lead = digits.iter().take_while(|d| **d == 0).count();
            if lead == digits.len() {
                return (Vec::new(), 0);
            }
            let rest = digits.get(lead..).unwrap_or(&[]).to_vec();
            (rest, point - lead as i64)
        }
        Num::F(x) => {
            if !x.is_finite() || x == 0.0 {
                return (Vec::new(), 0);
            }
            let sci = format!("{:.14e}", x.abs());
            let (mant, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
            let exp: i64 = exp.parse().unwrap_or(0);
            let digits = mant
                .bytes()
                .filter(u8::is_ascii_digit)
                .map(|b| b - b'0')
                .collect();
            (digits, exp + 1)
        }
    }
}

fn is_negative(n: Num) -> bool {
    match n {
        Num::D(d) => d.is_negative(),
        Num::F(x) => x < 0.0,
    }
}

/// Keeps the first `keep` digits, rounding half away from zero (how .NET rounds formatted
/// numbers); a carry adds a leading digit and moves the point.
fn round_digits(mut digits: Vec<u8>, mut point: i64, keep: usize) -> (Vec<u8>, i64) {
    if keep >= digits.len() {
        return (digits, point);
    }
    let round_up = digits.get(keep).is_some_and(|d| *d >= 5);
    digits.truncate(keep);
    if round_up {
        let mut i = keep;
        loop {
            if i == 0 {
                digits.insert(0, 1);
                point += 1;
                break;
            }
            i -= 1;
            if let Some(d) = digits.get_mut(i) {
                if *d == 9 {
                    *d = 0;
                } else {
                    *d += 1;
                    break;
                }
            }
        }
    }
    (digits, point)
}

/// Digits of `|n|` rounded half away from zero at `decimals` places (see
/// [`number_digits`]). Returns the integer and fraction digits.
fn fixed_digits(n: Num, decimals: usize) -> (String, String) {
    let decimals = decimals.min(30);
    let (digits, point) = number_digits(n);
    if digits.is_empty() {
        return ("0".into(), "0".repeat(decimals));
    }
    // Keep the digits down to 10^-decimals.
    let keep = point + decimals as i64;
    if keep < 0 {
        return ("0".into(), "0".repeat(decimals));
    }
    let (mut digits, point) = round_digits(digits, point, keep as usize);
    let total = (point + decimals as i64).max(0) as usize;
    digits.resize(total.max(digits.len()), 0);
    let to_s = |ds: &[u8]| ds.iter().map(|d| char::from(b'0' + d)).collect::<String>();
    if point <= 0 {
        let lead = (-point) as usize;
        let mut frac = "0".repeat(lead.min(decimals));
        frac.push_str(&to_s(digits.get(..decimals.saturating_sub(lead)).unwrap_or(&[])));
        frac.truncate(decimals);
        while frac.len() < decimals {
            frac.push('0');
        }
        return ("0".into(), frac);
    }
    let p = point as usize;
    let int = to_s(digits.get(..p).unwrap_or(&[]));
    let mut frac = to_s(digits.get(p..).unwrap_or(&[]));
    frac.truncate(decimals);
    while frac.len() < decimals {
        frac.push('0');
    }
    (if int.is_empty() { "0".into() } else { int }, frac)
}

/// `int` with the culture's group separator (groups of three, or 3 then 2 in Indian grouping).
fn group_in(int: &str, c: &CultureInfo) -> String {
    if !c.loc.pq.indian_grouping {
        return group_digits(int, c.group);
    }
    let len = int.chars().count();
    let mut out = String::new();
    for (i, ch) in int.chars().enumerate() {
        let left = len - i;
        if i > 0 && (left == 3 || (left > 3 && (left - 3).is_multiple_of(2))) {
            out.push(c.group);
        }
        out.push(ch);
    }
    out
}

/// `Number.ToText(n, "C")`: the culture's currency layout.
fn currency_text(n: Num, decimals: Option<usize>, c: &CultureInfo) -> String {
    let cur = c.loc.pq.currency;
    let (int, frac) = fixed_digits(n, decimals.unwrap_or(usize::from(cur.digits)));
    let is_zero = int.chars().chain(frac.chars()).all(|ch| ch == '0');
    let affix = if is_negative(n) && !is_zero {
        cur.negative
    } else {
        cur.positive
    };
    let mut out = String::from(affix.prefix);
    out.push_str(&group_digits(&int, cur.group));
    if !frac.is_empty() {
        out.push(cur.decimal);
        out.push_str(&frac);
    }
    out.push_str(affix.suffix);
    out
}

fn group_digits(int: &str, group: char) -> String {
    let mut out = String::new();
    let len = int.chars().count();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push(group);
        }
        out.push(c);
    }
    out
}

fn fixed(n: Num, decimals: usize, culture: &CultureInfo, grouped: bool) -> String {
    let (int, frac) = fixed_digits(n, decimals);
    let mut out = String::new();
    let is_zero = int.chars().chain(frac.chars()).all(|c| c == '0');
    if is_negative(n) && !is_zero {
        out.push('-');
    }
    out.push_str(&if grouped {
        group_in(&int, culture)
    } else {
        int.clone()
    });
    if !frac.is_empty() {
        out.push(culture.decimal);
        out.push_str(&frac);
    }
    out
}

/// `n × 100` for the percent formats: exact for decimals.
fn times_100(n: Num) -> Num {
    match n {
        Num::D(d) => match Dec::from_i128(100).and_then(|h| d.mul(h).ok()) {
            Some(r) => Num::D(r),
            None => Num::F(d.to_f64() * 100.0),
        },
        Num::F(x) => Num::F(x * 100.0),
    }
}

fn digit_text(ds: &[u8]) -> String {
    ds.iter().map(|d| char::from(b'0' + d)).collect()
}

/// .NET general format of a decimal with `prec` significant digits (`G5`): rounded half away
/// from zero, scientific when the exponent is at least `prec` or below -5.
fn decimal_general(d: Dec, prec: usize, culture: &CultureInfo) -> String {
    let (digits, point) = number_digits(Num::D(d));
    if digits.is_empty() {
        return "0".into();
    }
    let (mut digits, point) = round_digits(digits, point, prec.max(1));
    while digits.len() > 1 && digits.last() == Some(&0) {
        digits.pop();
    }
    let exp = point - 1;
    let mut s = String::new();
    if d.is_negative() {
        s.push('-');
    }
    if exp >= prec as i64 || exp < -5 {
        let (first, rest) = digits.split_at(1);
        s.push_str(&digit_text(first));
        if !rest.is_empty() {
            s.push(culture.decimal);
            s.push_str(&digit_text(rest));
        }
        s.push('E');
        s.push(if exp < 0 { '-' } else { '+' });
        s.push_str(&format!("{:02}", exp.unsigned_abs()));
        return s;
    }
    if point <= 0 {
        s.push('0');
        s.push(culture.decimal);
        s.push_str(&"0".repeat(point.unsigned_abs() as usize));
        s.push_str(&digit_text(&digits));
        return s;
    }
    let p = point as usize;
    if digits.len() <= p {
        s.push_str(&digit_text(&digits));
        s.push_str(&"0".repeat(p - digits.len()));
    } else {
        let (a, b) = digits.split_at(p);
        s.push_str(&digit_text(a));
        s.push(culture.decimal);
        s.push_str(&digit_text(b));
    }
    s
}

/// .NET exponential format with `p` decimals (`E3` → `1.235E+017`): decimals rounded half
/// away from zero from their exact digits.
fn decimal_exponential(d: Dec, p: usize, lower: bool, culture: &CultureInfo) -> String {
    let p = p.min(60);
    let (digits, point) = number_digits(Num::D(d));
    let (mut digits, point) = if digits.is_empty() {
        (vec![0], 1)
    } else {
        round_digits(digits, point, p + 1)
    };
    digits.resize(p + 1, 0);
    let exp = if d.is_zero() { 0 } else { point - 1 };
    let mut s = String::new();
    if d.is_negative() {
        s.push('-');
    }
    for (i, c) in digits.iter().enumerate() {
        if i == 1 {
            s.push(culture.decimal);
        }
        s.push(char::from(b'0' + c));
    }
    s.push(if lower { 'e' } else { 'E' });
    s.push(if exp < 0 { '-' } else { '+' });
    s.push_str(&format!("{:03}", exp.unsigned_abs()));
    s
}

/// A whole number for the `D` and `X` formats.
fn whole_number(n: Num) -> Option<i128> {
    match n {
        Num::D(d) => d.to_i128(),
        Num::F(x) => super::eval::whole(x).map(i128::from),
    }
}

/// `Number.ToText(n, format)`: standard formats `G`, `R`, `F`, `N`, `P`, `D`, `E`, `X` (with
/// precision) and simple custom patterns (`0`, `#`, `.`, `,`, `%`). Decimals format from their
/// exact digits, doubles from 15 significant digits.
pub(crate) fn format_number(n: Num, fmt: &str, culture: &CultureInfo) -> Option<String> {
    let mut chars = fmt.chars();
    let first = chars.next()?;
    let rest: String = chars.collect();
    if first.is_ascii_alphabetic() && (rest.is_empty() || rest.bytes().all(|b| b.is_ascii_digit())) {
        let prec: Option<usize> = if rest.is_empty() { None } else { rest.parse().ok() };
        return Some(match first.to_ascii_uppercase() {
            'G' => match n {
                Num::D(d) => match prec.filter(|p| *p > 0) {
                    None => d.to_text(culture.decimal),
                    Some(p) => decimal_general(d, p, culture),
                },
                Num::F(x) => format_general(x, prec.filter(|p| *p > 0).unwrap_or(15), culture),
            },
            'R' => match n {
                Num::D(d) => d.to_text(culture.decimal),
                Num::F(x) => {
                    let s = format!("{x}");
                    s.replace('.', &culture.decimal.to_string())
                }
            },
            'F' => fixed(n, prec.unwrap_or(2), culture, false),
            'N' => fixed(n, prec.unwrap_or(2), culture, true),
            'C' => currency_text(n, prec, culture),
            'P' => {
                let digits = fixed(times_100(n), prec.unwrap_or(2), culture, true);
                let p = culture.loc.percent;
                // The sign stays in front: "-25,6 %".
                match digits.strip_prefix('-') {
                    Some(d) => format!("-{}{d}{}", p.prefix, p.suffix),
                    None => format!("{}{digits}{}", p.prefix, p.suffix),
                }
            }
            'D' => {
                let i = whole_number(n)?;
                let width = prec.unwrap_or(1).min(100);
                let digits = format!("{:0width$}", i.unsigned_abs());
                if i < 0 { format!("-{digits}") } else { digits }
            }
            'E' => match n {
                Num::D(d) => decimal_exponential(d, prec.unwrap_or(6).min(99), first == 'e', culture),
                Num::F(x) if prec.unwrap_or(6) < 15 && x.is_finite() && x != 0.0 => {
                    match Dec::parse(&format!("{x:.14e}")) {
                        Some(d) => decimal_exponential(d, prec.unwrap_or(6).min(99), first == 'e', culture),
                        None => {
                            // Below the decimal range: digits as they are.
                            let p = prec.unwrap_or(6).min(99);
                            let s = format!("{:.*e}", p, x);
                            let (m, e) = s.split_once('e')?;
                            let e: i32 = e.parse().ok()?;
                            let m = m.replace('.', &culture.decimal.to_string());
                            let case = if first == 'e' { 'e' } else { 'E' };
                            format!(
                                "{m}{case}{}{:03}",
                                if e < 0 { '-' } else { '+' },
                                e.unsigned_abs()
                            )
                        }
                    }
                }
                Num::F(x) => {
                    let p = prec.unwrap_or(6).min(99);
                    let s = format!("{:.*e}", p, x);
                    let (m, e) = s.split_once('e')?;
                    let e: i32 = e.parse().ok()?;
                    let m = m.replace('.', &culture.decimal.to_string());
                    let case = if first == 'e' { 'e' } else { 'E' };
                    format!(
                        "{m}{case}{}{:03}",
                        if e < 0 { '-' } else { '+' },
                        e.unsigned_abs()
                    )
                }
            },
            'X' => {
                let i = whole_number(n)?;
                let s = match i64::try_from(i) {
                    Ok(v) if first == 'x' => format!("{v:x}"),
                    Ok(v) => format!("{v:X}"),
                    Err(_) if first == 'x' => format!("{i:x}"),
                    Err(_) => format!("{i:X}"),
                };
                format!("{:0>width$}", s, width = prec.unwrap_or(1).min(100))
            }
            _ => return None,
        });
    }
    custom_number(n, fmt, culture)
}

fn custom_number(n: Num, fmt: &str, culture: &CultureInfo) -> Option<String> {
    let section = fmt.split(';').next().unwrap_or(fmt);
    let mut prefix = String::new();
    let mut suffix = String::new();
    let mut int_zeros = 0usize;
    let mut dec_zeros = 0usize;
    let mut dec_hashes = 0usize;
    let mut grouped = false;
    let mut percent = false;
    let mut in_number = false;
    let mut after_number = false;
    let mut in_dec = false;
    let mut quote: Option<char> = None;
    for c in section.chars() {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else if after_number {
                suffix.push(c);
            } else {
                prefix.push(c);
            }
            continue;
        }
        match c {
            '\'' | '"' => quote = Some(c),
            '0' | '#' if !after_number => {
                in_number = true;
                if in_dec {
                    if c == '0' {
                        dec_zeros += 1 + dec_hashes;
                        dec_hashes = 0;
                    } else {
                        dec_hashes += 1;
                    }
                } else if c == '0' {
                    int_zeros += 1;
                }
            }
            '.' if !after_number => {
                in_number = true;
                in_dec = true;
            }
            ',' if in_number && !in_dec => grouped = true,
            '%' => {
                percent = true;
                if in_number {
                    after_number = true;
                    suffix.push('%');
                } else {
                    prefix.push('%');
                }
            }
            c => {
                if in_number {
                    after_number = true;
                    suffix.push(c);
                } else {
                    prefix.push(c);
                }
            }
        }
    }
    if !in_number {
        return Some(section.to_string());
    }
    let v = if percent { times_100(n) } else { n };
    let total = dec_zeros + dec_hashes;
    let (int, frac) = fixed_digits(v, total);
    let mut frac = frac;
    while frac.len() > dec_zeros && frac.ends_with('0') {
        frac.pop();
    }
    let int = int.trim_start_matches('0');
    let int = if int.len() < int_zeros {
        format!("{}{int}", "0".repeat(int_zeros - int.len()))
    } else {
        int.to_string()
    };
    let mut out = String::new();
    let all_zero = int.chars().chain(frac.chars()).all(|c| c == '0');
    if is_negative(v) && !all_zero {
        out.push('-');
    }
    out.push_str(&prefix);
    out.push_str(&if grouped { group_in(&int, culture) } else { int });
    if !frac.is_empty() {
        out.push(culture.decimal);
        out.push_str(&frac);
    }
    out.push_str(&suffix);
    Some(out)
}

// ---------------------------------------------------------------------------
// Dates to text.

fn date_parts(day: i64, t: i64) -> DateParts {
    let mut p = DateParts::from_days_ms(day, t / TICKS_PER_MS);
    p.ticks = u32::try_from(t.rem_euclid(TICKS_PER_SECOND)).unwrap_or(0);
    p
}

/// The culture's short date (`1/5/2026`, `05/01/2026`, `05.01.2026`).
fn short_date(day: i64, c: &CultureInfo) -> String {
    datefmt::format_pattern(&date_parts(day, 0), c.loc.short_date, &c.loc.names())
}

/// The culture's long time (`1:04:05 PM`, `13:04:05`); fractions of a second are not shown.
pub(super) fn long_time(ticks: i64, c: &CultureInfo) -> String {
    datefmt::format_pattern(&date_parts(0, ticks), c.loc.long_time, &c.loc.names())
}

/// The culture's short time (`9:05 AM`, `09:05`), Desktop's default text for `time` values.
fn short_time(ticks: i64, c: &CultureInfo) -> String {
    datefmt::format_pattern(&date_parts(0, ticks), c.loc.short_time, &c.loc.names())
}

fn offset_text(o: i32) -> String {
    let sign = if o < 0 { '-' } else { '+' };
    let a = o.unsigned_abs();
    format!("{sign}{:02}:{:02}", a / 60, a % 60)
}

pub(crate) fn duration_text(t: i64) -> String {
    let neg = t < 0;
    let a = t.unsigned_abs();
    let days = a / TICKS_PER_DAY as u64;
    let rest = a % TICKS_PER_DAY as u64;
    let (h, mi, s, f) = (
        rest / TICKS_PER_HOUR as u64,
        rest / TICKS_PER_MINUTE as u64 % 60,
        rest / TICKS_PER_SECOND as u64 % 60,
        rest % TICKS_PER_SECOND as u64,
    );
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if days > 0 {
        out.push_str(&format!("{days}."));
    }
    out.push_str(&format!("{h:02}:{mi:02}:{s:02}"));
    if f > 0 {
        out.push_str(&format!(".{f:07}"));
    }
    out
}

/// Default text of a value (`Text.From`); `None` for null.
pub(crate) fn to_text(v: &Value, c: &CultureInfo) -> Option<String> {
    Some(match v {
        Value::Null => return None,
        Value::Text(t) => t.to_string(),
        Value::Logical(b) => if *b { "true" } else { "false" }.into(),
        Value::Number(n) => number_to_text(*n, c),
        Value::Date(d) => short_date(*d, c),
        Value::DateTime(ticks) => {
            let (d, t) = split_ticks(*ticks);
            format!("{} {}", short_date(d, c), long_time(t, c))
        }
        Value::DateTimeZone(ticks, o) => {
            let (d, t) = split_ticks(*ticks);
            format!("{} {} {}", short_date(d, c), long_time(t, c), offset_text(*o))
        }
        Value::Time(t) => short_time(*t, c),
        Value::Duration(d) => duration_text(*d),
        _ => return None,
    })
}

/// .NET custom date/time format strings (`yyyy-MM-dd`, `dddd`, `HH:mm:ss.fff`, `tt`, …)
/// and the standard ones (`d`, `D`, `t`, `T`, `f`, `F`, `g`, `G`, `M`, `Y`, `s`, `u`, `o`) in
/// the culture (`bicraft_locale::datefmt`).
pub(crate) fn format_datetime(v: &Value, fmt: &str, c: &CultureInfo) -> Option<String> {
    let (day, ticks, offset) = match v {
        Value::Date(d) => (*d, 0, None),
        Value::DateTime(t) => {
            let (d, ticks) = split_ticks(*t);
            (d, ticks, None)
        }
        Value::DateTimeZone(t, o) => {
            let (d, ticks) = split_ticks(*t);
            (d, ticks, Some(*o))
        }
        Value::Time(t) => (0, *t, None),
        _ => return None,
    };
    let mut p = date_parts(day, ticks);
    p.offset = offset;
    if matches!(fmt, "o" | "O") {
        // the round-trip format is ISO 8601: a Gregorian year in every culture
        let mut names = c.loc.names();
        names.year_offset = 0;
        let mut s = datefmt::format_pattern(&p, "yyyy'-'MM'-'dd'T'HH':'mm':'ss'.'fffffff", &names);
        if let Some(o) = offset {
            s.push_str(&offset_text(o));
        }
        return Some(s);
    }
    // the sortable formats are the invariant culture's
    if c.hijri && !matches!(fmt, "s" | "u") {
        let (y, m, d) = hijri::from_serial(day)?;
        p.year = y;
        p.month = u32::try_from(m).ok()?;
        p.day = u32::try_from(d).ok()?;
        let mut names = c.loc.names();
        names.months = &hijri::MONTHS;
        names.months_genitive = &hijri::MONTHS;
        names.months_abbr = &hijri::MONTHS;
        names.months_abbr_genitive = &hijri::MONTHS;
        let pattern = datefmt::standard_pattern(fmt, c.loc);
        return Some(datefmt::format_pattern(
            &p,
            pattern.as_deref().unwrap_or(fmt),
            &names,
        ));
    }
    Some(datefmt::format(&p, fmt, c.loc))
}

// ---------------------------------------------------------------------------
// Text to values.

/// `Number.FromText`: sign, digits with optional group separators, the culture's
/// decimal separator, an exponent, surrounding blanks, the culture's currency symbol before or
/// after the number (`$2.675`, `1 234,50 €`); a trailing `%` divides by 100. The result is a
/// decimal when the value fits one (see [`Num::parse`]).
pub(crate) fn number_from_text(s: &str, c: &CultureInfo) -> Option<Num> {
    let plain = c.forms.number(s).and_then(Written::num);
    plain.or_else(|| any_number(s, c))
}

/// [`number_from_text`] of a text of any form.
pub(super) fn any_number(s: &str, c: &CultureInfo) -> Option<Num> {
    let sym = c.loc.pq.currency.symbol;
    let (mut t, mut neg) = (s, false);
    // each sign before a symbol, or pair of parentheses, turns the sign of the number inside
    let pct = loop {
        t = t.trim().trim_matches('\u{a0}');
        t = bicraft_locale::parse::strip_symbol(t, sym).unwrap_or(t);
        if let Some(r) = t.strip_prefix('-')
            && let Some(inner) = bicraft_locale::parse::strip_symbol(r, sym)
        {
            (t, neg) = (inner, !neg);
            continue;
        }
        let pct = t.strip_suffix('%');
        t = pct.map_or(t, str::trim_end);
        // `(2.5)` is negative.
        match t.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
            Some(inner) => (t, neg) = (inner, !neg),
            None => break pct.is_some(),
        }
    };
    let signed = |n: Num| if neg { n.neg() } else { n };
    if t.eq_ignore_ascii_case("nan") {
        return Some(signed(Num::F(f64::NAN)));
    }
    let mut norm = String::with_capacity(t.len());
    let mut seen_dec = false;
    let mut seen_exp = false;
    let mut digits = 0usize;
    let mut prev_digit = false;
    for (i, ch) in t.chars().enumerate() {
        if ch.is_ascii_digit() {
            norm.push(ch);
            digits += 1;
            prev_digit = true;
            continue;
        }
        let at_start = i == 0 || norm.ends_with('e');
        if (ch == '-' || ch == '+') && at_start {
            norm.push(ch);
        } else if (ch == c.decimal || ch == c.loc.pq.currency.decimal) && !seen_dec && !seen_exp {
            seen_dec = true;
            norm.push('.');
        } else if (ch == c.group || ch == c.loc.pq.currency.group || (c.group == '\u{a0}' && ch == ' '))
            && prev_digit
            && !seen_dec
            && !seen_exp
        {
            // Group separators are accepted between digits of the integer part; a culture whose
            // separator is U+00A0 also takes a plain space (as .NET does; U+202F does not).
        } else if (ch == 'e' || ch == 'E') && digits > 0 && !seen_exp {
            seen_exp = true;
            norm.push('e');
        } else {
            return None;
        }
        prev_digit = false;
    }
    if digits == 0 {
        return None;
    }
    if pct {
        // a hundredth in the text itself: `12.3%` is the double nearest 0.123
        let (digits, exp) = norm.split_once('e').unwrap_or((&norm, "0"));
        let exp = exp.parse::<i32>().ok()?.checked_sub(2)?;
        norm = format!("{digits}e{exp}");
    }
    Num::parse(&norm).map(signed)
}

fn month_from_name(word: &str, c: &CultureInfo) -> Option<i64> {
    let w = word.trim_end_matches('.');
    if w.chars().count() < 3 {
        return None;
    }
    // the lower case of a word beyond ASCII depends on its letters' places
    let lower = (!w.is_ascii()).then(|| w.to_lowercase());
    let starts = |m: &str| match &lower {
        None => m
            .as_bytes()
            .get(..w.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(w.as_bytes())),
        Some(w) => m.trim_end_matches('.').to_lowercase().starts_with(w),
    };
    let names = [&c.months, &c.loc.months_genitive, &c.loc.months_abbr, &EN_MONTHS];
    let place = names
        .iter()
        .find_map(|names| names.iter().position(|m| starts(m)))?;
    i64::try_from(place).ok()?.checked_add(1)
}

/// Dates with a month name: `5 January 2026`, `January 5, 2026`, `05-Jan-2026`, and with the words
/// the culture's long date has between them (`5 de janeiro de 2026`).
fn named_month_date(s: &str, c: &CultureInfo) -> Option<i64> {
    // the quoted parts of the pattern
    let joins = |w: &str| {
        let mut quoted = c.loc.long_date.split('\'').skip(1).step_by(2);
        quoted.any(|q| q.trim().eq_ignore_ascii_case(w))
    };
    let words: Vec<&str> = s
        .split([' ', ',', '-', '/', '.'])
        .filter(|w| !w.is_empty() && !joins(w))
        .collect();
    if words.len() != 3 {
        return None;
    }
    let mut month = None;
    let mut nums = Vec::new();
    for w in &words {
        if let Some(m) = month_from_name(w, c) {
            month = Some(m);
        } else if w.bytes().all(|b| b.is_ascii_digit()) && w.len() <= 4 {
            nums.push((w.parse::<i64>().ok()?, w.len()));
        } else {
            return None;
        }
    }
    let m = month?;
    let [(a, la), (b, lb)] = nums.as_slice() else {
        return None;
    };
    let (d, y) = if *la == 4 {
        (*b, c.loc.gregorian_year(*a))
    } else if *lb == 4 {
        (*a, c.loc.gregorian_year(*b))
    } else {
        (*a, c.loc.two_digit_year(*b))
    };
    cv::ole_date(y, m, d).ok()
}

/// The ticks of an OLE date read from `text`, whose seconds may have digits below the millisecond
/// the date holds.
fn ole_to_ticks(v: f64, text: &str) -> Option<i64> {
    let (d, ms) = cv::split_ole(v)?;
    let below = text
        .rsplit_once(':')
        .and_then(|(_, sec)| sec.split_once(['.', ',']))
        .map_or(0, |(_, f)| fraction_ticks(f) % TICKS_PER_MS);
    d.checked_mul(TICKS_PER_DAY)?
        .checked_add(ms.checked_mul(TICKS_PER_MS)?)?
        .checked_add(below)
}

/// The ticks of a second's decimal digits; digits after the seventh are dropped.
pub(crate) fn fraction_ticks(digits: &str) -> i64 {
    let mut b = digits.bytes().take_while(u8::is_ascii_digit);
    (0..7).fold(0, |t, _| t * 10 + b.next().map_or(0, |c| i64::from(c - b'0')))
}

/// Validated time of day → ticks; `24:00:00` is accepted (end of day).
pub(crate) fn time_ticks(h: i64, mi: i64, s: i64, fraction: i64) -> Result<i64, String> {
    // a fraction below the millisecond still refuses hour 24
    let ms = fraction.div_euclid(TICKS_PER_MS) + i64::from(h == 24 && fraction > 0);
    let ms = cv::time_ms(h, mi, s, ms)?;
    Ok(ms * TICKS_PER_MS + fraction % TICKS_PER_MS)
}

/// `DateTime.FromText`/`Date.FromText`: ISO 8601, the culture's short date
/// (with optional time and AM/PM), or a date with a month name, and an offset after the time.
/// Returns ticks since OLE day 0, plus the offset when one was written.
pub(crate) fn datetime_from_text(s: &str, c: &CultureInfo) -> Option<(i64, Option<i32>)> {
    match c.forms.moment(s) {
        Some(m) => {
            let day = m.day.checked_mul(TICKS_PER_DAY)?;
            Some((day.checked_add(m.time.unwrap_or(0))?, m.offset))
        }
        None => any_datetime(s, c),
    }
}

/// [`datetime_from_text`] as a datetime: an HTTP date (`Thu, 16 Oct 2025 06:29:20 GMT`) is the local time then, whatever
/// the culture (Power BI Desktop for Report Server, January 2026: later by the offset of each date's season); `None` for
/// one when the caller gave no time zone.
pub(crate) fn local_from_text(s: &str, c: &CultureInfo) -> Option<i64> {
    let (ticks, offset) = datetime_from_text(s, c)?;
    match offset {
        Some(o) if http_date(s.trim()).is_some() => c.local_ticks(ticks, o),
        _ => Some(ticks),
    }
}

/// The date of an HTTP header (RFC 1123): English names, and the time in GMT.
fn http_date(t: &str) -> Option<i64> {
    let (day, rest) = t.strip_suffix(" GMT")?.split_once(", ")?;
    let [d, m, y, time] = rest.split(' ').collect::<Vec<_>>().try_into().ok()?;
    let digits = |x: &str, n: usize| x.len() == n && x.bytes().all(|b| b.is_ascii_digit());
    if !digits(d, 2) || !digits(y, 4) || time.len() != 8 {
        return None;
    }
    let month = EN_MONTHS.iter().position(|x| x.get(..3) == Some(m))?;
    let month = i64::try_from(month).ok()?.checked_add(1)?;
    let date = cv::ole_date(y.parse().ok()?, month, d.parse().ok()?).ok()?;
    let named = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    if named.get(usize::try_from(weekday(date)).ok()?) != Some(&day) {
        return None;
    }
    date.checked_mul(TICKS_PER_DAY)?
        .checked_add(time_from_text_24(time)?)
}

/// [`datetime_from_text`] of a text of any form.
pub(super) fn any_datetime(s: &str, c: &CultureInfo) -> Option<(i64, Option<i32>)> {
    let t = s.trim();
    if let Some(ticks) = http_date(t) {
        return Some((ticks, Some(0)));
    }
    if let Some(read) = iso_datetime(t).or_else(|| culture_datetime(t, c)) {
        return Some(read);
    }
    // `13/08/2025 15:43:00 -03:00`: the sign after the time's first colon starts the offset
    let colon = t.find(':')?;
    let sign = colon + t.get(colon..)?.find(['+', '-'])?;
    let (local, offset) = t.split_at_checked(sign)?;
    let offset = offset.contains(':').then(|| offset_minutes(offset))??;
    let (ticks, _) = culture_datetime(local.trim_end(), c)?;
    Some((ticks, Some(offset)))
}

/// [`datetime_from_text`] of a text that is not ISO 8601 and has no offset.
fn culture_datetime(t: &str, c: &CultureInfo) -> Option<(i64, Option<i32>)> {
    if let Some(told) = other_half_day(t, c) {
        return culture_datetime(&told, c);
    }
    // (the signs of the culture's own long date)
    if c.loc.long_date.contains(['年', '년'])
        && let Some(iso) = cv::signed_date(t)
    {
        return iso_datetime(&iso);
    }
    if let Some(longer) = cv::with_century(t, &c.parse_culture()) {
        return culture_datetime(&longer, c);
    }
    if let Some(v) = cv::parse_datetime(t, c.parse_culture()) {
        return Some((ole_to_ticks(v, t)?, None));
    }
    // Year-first cultures read a date with the year last month first (ja-JP, sv-SE, en-CA:
    // "05/03/2024" is 3 May, observed in Desktop).
    if c.order == DateOrder::Ymd
        && let Some(v) = cv::parse_datetime(
            t,
            crate::Culture {
                date_order: DateOrder::Mdy,
                ..c.parse_culture()
            },
        )
    {
        return Some((ole_to_ticks(v, t)?, None));
    }
    // Dates in an order other than the culture's, with a 4-digit year first.
    if c.order != DateOrder::Ymd
        && let Some(v) = cv::parse_datetime(
            t,
            crate::Culture {
                date_order: DateOrder::Ymd,
                ..c.parse_culture()
            },
        )
    {
        return Some((ole_to_ticks(v, t)?, None));
    }
    if let Some(day) = named_month_date(t, c) {
        return Some((day.checked_mul(TICKS_PER_DAY)?, None));
    }
    // a month name, then a time: the time starts at the blank before its first colon
    let (date, time) = t.split_at_checked(t.get(..t.find(':')?)?.rfind(' ')?)?;
    let day = named_month_date(date, c)?.checked_mul(TICKS_PER_DAY)?;
    Some((day.checked_add(time_from_text(time, c)?)?, None))
}

/// ISO 8601 `yyyy-MM-dd[(T| )HH:mm[:ss[.fff]]][Z|±hh:mm]`, keeping the offset, or `yyyyMMdd` alone.
fn iso_datetime(s: &str) -> Option<(i64, Option<i32>)> {
    let b = s.as_bytes();
    if b.len() == 8 && b.iter().all(u8::is_ascii_digit) {
        let v: i64 = s.parse().ok()?;
        let day = cv::ole_date(v / 10_000, v / 100 % 100, v % 100).ok()?;
        return Some((day.checked_mul(TICKS_PER_DAY)?, None));
    }
    if b.len() < 10 || b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') {
        return None;
    }
    let num = |r: std::ops::Range<usize>| -> Option<i64> {
        let p = s.get(r)?;
        if p.bytes().all(|c| c.is_ascii_digit()) {
            p.parse().ok()
        } else {
            None
        }
    };
    let day = cv::ole_date(num(0..4)?, num(5..7)?, num(8..10)?).ok()?;
    let mut ticks = 0i64;
    let mut rest = s.get(10..)?;
    if let Some(r) = rest.strip_prefix(['T', ' ']) {
        let end = r.find(['Z', '+', '-']).unwrap_or(r.len());
        let time = r.get(..end)?;
        ticks = time_from_text_24(time)?;
        rest = r.get(end..)?;
    }
    let offset = if rest.is_empty() {
        None
    } else if rest == "Z" {
        Some(0)
    } else {
        Some(offset_minutes(rest)?)
    };
    Some((day.checked_mul(TICKS_PER_DAY)?.checked_add(ticks)?, offset))
}

/// The minutes of an offset: `+01:00`, `-0330`, `+2`.
fn offset_minutes(s: &str) -> Option<i32> {
    let sign = if s.starts_with('-') { -1 } else { 1 };
    let body = s.get(1..)?;
    let (h, m) = match body.split_once(':') {
        Some((h, m)) => (h, m),
        None if body.len() == 4 => (body.get(..2)?, body.get(2..)?),
        None => (body, "0"),
    };
    let (h, m) = (h.parse::<u8>().ok()?, m.parse::<u8>().ok()?);
    (h <= 14 && m <= 59).then(|| sign * (i32::from(h) * 60 + i32::from(m)))
}

fn time_from_text_24(t: &str) -> Option<i64> {
    let mut parts = t.split(':');
    let h: i64 = parts.next()?.trim().parse().ok()?;
    let mi: i64 = parts.next()?.trim().parse().ok()?;
    let (s, fraction) = match parts.next() {
        None => (0, 0),
        Some(p) => {
            let (w, f) = p.split_once(['.', ',']).unwrap_or((p, ""));
            let s: i64 = w.trim().parse().ok()?;
            if !f.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            (s, fraction_ticks(f))
        }
    };
    if parts.next().is_some() {
        return None;
    }
    time_ticks(h, mi, s, fraction).ok()
}

/// `Time.FromText`: `13:45`, `13:45:30.5`, `1:45 PM`, and digits alone, the hour (`13`) or the hour
/// and the minutes (`1345`).
pub(crate) fn time_from_text(s: &str, c: &CultureInfo) -> Option<i64> {
    let read = super::written::time(s).or_else(|| any_time(s));
    read.or_else(|| any_time(&other_half_day(s, c)?))
}

/// `s` whose time ends with the culture's own words for the halves of the day (`1:45 p. m.` in es-MX), written
/// `AM` and `PM`; `None` for any other text.
fn other_half_day(s: &str, c: &CultureInfo) -> Option<String> {
    let known = c.loc.am.eq_ignore_ascii_case("am") || c.loc.am.is_empty() || !s.contains(':');
    if known || s.trim_end().ends_with("AM") || s.trim_end().ends_with("PM") {
        return None;
    }
    cv::half_day(s, c.loc.am, c.loc.pm)
}

/// [`time_from_text`] of a text of any form.
pub(super) fn any_time(s: &str) -> Option<i64> {
    let t = s.trim();
    let upper = t.to_ascii_uppercase();
    let (body, pm) = if let Some(b) = upper.strip_suffix("PM") {
        (b.trim_end().to_string(), Some(true))
    } else if let Some(b) = upper.strip_suffix("AM") {
        (b.trim_end().to_string(), Some(false))
    } else {
        (upper.clone(), None)
    };
    let ticks = match body.len() {
        1 | 2 if body.bytes().all(|b| b.is_ascii_digit()) => time_from_text_24(&format!("{body}:00"))?,
        4 if body.bytes().all(|b| b.is_ascii_digit()) => {
            let (h, m) = body.split_at_checked(2)?;
            time_from_text_24(&format!("{h}:{m}"))?
        }
        _ => time_from_text_24(&body)?,
    };
    match pm {
        None => Some(ticks),
        Some(pm) => {
            let h = ticks / TICKS_PER_HOUR;
            if !(1..=12).contains(&h) {
                return None;
            }
            let h24 = if pm { h % 12 + 12 } else { h % 12 };
            Some(ticks - h * TICKS_PER_HOUR + h24 * TICKS_PER_HOUR)
        }
    }
}

/// `Duration.FromText`: `[-][d.]hh:mm[:ss[.fffffff]]` or `[-]d`.
pub(crate) fn duration_from_text(s: &str) -> Option<i64> {
    let t = s.trim();
    let (neg, t) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t),
    };
    let (days, time) = match t.split_once(':') {
        None => (t.parse::<i64>().ok()?, "0:0"),
        Some(_) => match t.split_once('.') {
            Some((d, rest)) if rest.contains(':') && !d.contains(':') => (d.parse::<i64>().ok()?, rest),
            _ => (0, t),
        },
    };
    let mut parts = time.split(':');
    let h: i64 = parts.next()?.parse().ok()?;
    let mi: i64 = parts.next()?.parse().ok()?;
    let (sec, fraction) = match parts.next() {
        None => (0, 0),
        Some(p) => {
            let (w, f) = p.split_once('.').unwrap_or((p, ""));
            (w.parse::<i64>().ok()?, fraction_ticks(f))
        }
    };
    if h > 23 || mi > 59 || sec > 59 {
        return None;
    }
    let total = days
        .checked_mul(TICKS_PER_DAY)?
        .checked_add(((h * 60 + mi) * 60 + sec) * TICKS_PER_SECOND + fraction)?;
    Some(if neg { -total } else { total })
}

// ---------------------------------------------------------------------------
// Type conversion.

/// The error of a value that does not convert to `kind`: one of a type that does, a text most
/// often, is not of the format (`DataFormat.Error`, the value its detail); any other type never does.
fn no_conversion<T>(kind: Kind, v: &Value) -> Res<T> {
    let to = super::lib::kind_title(kind);
    let numbers = !matches!(kind, Kind::Binary);
    if !matches!(v, Value::Text(_)) && !(numbers && matches!(v, Value::Number(_))) {
        return super::lib::conv_err(v, to);
    }
    let message = match kind {
        Kind::Date | Kind::DateTime | Kind::DateTimeZone | Kind::Time => {
            format!("We couldn't parse the input provided as a {to} value.")
        }
        _ => format!("We couldn't convert to {to}."),
    };
    err_about("DataFormat.Error", message, v.clone())
}

/// Converts a value to a number (`Number.From`).
pub(crate) fn to_number(v: &Value, c: &CultureInfo) -> Res<Value> {
    Ok(match v {
        Value::Null => Value::Null,
        Value::Number(_) => v.clone(),
        Value::Logical(b) => Value::num(if *b { 1.0 } else { 0.0 }),
        Value::Text(t) if t.is_empty() => Value::Null,
        Value::Text(t) => match number_from_text(t, c) {
            Some(n) => Value::Number(n),
            None => return no_conversion(Kind::Number, v),
        },
        Value::Date(d) => Value::num(*d as f64),
        // an OLE Automation date, which holds milliseconds
        Value::DateTime(t) => Value::num(ole_date(*t)),
        Value::DateTimeZone(t, o) => {
            let t = c.local_ticks(*t, *o).unwrap_or_else(|| utc_ticks(*t, *o));
            Value::num(ole_date(t))
        }
        Value::Time(t) | Value::Duration(t) => Value::num(ticks_to_days(*t)),
        _ => return no_conversion(Kind::Number, v),
    })
}

/// Rounds a decimal to `digits` places, half to even (`digits` at most 28).
pub(crate) fn dec_round_even(d: Dec, digits: u32) -> Option<Dec> {
    if d.scale() <= digits {
        return Some(d);
    }
    let p = Dec::pow10(i32::try_from(digits).ok()?)?;
    let scaled = d.mul(p).ok()?;
    let r = if scaled.is_half() {
        let t = scaled.trunc();
        if t.to_i128().is_some_and(|i| i % 2 == 0) {
            t
        } else {
            scaled.away()
        }
    } else {
        scaled.round_nearest()
    };
    r.div(p).ok()
}

fn decimal_range_err<T>() -> Res<T> {
    err("Expression.Error", "The number is out of the range of a decimal.")
}

/// Applies a number facet: integer types round half to even (exactly), currency to 4 places,
/// `Decimal.Type` converts to a decimal, `Double.Type` and `Single.Type` to a double.
pub(crate) fn apply_facet(n: Num, facet: Facet) -> Res<Num> {
    Ok(match facet {
        Facet::Int64 | Facet::Int32 | Facet::Int16 | Facet::Int8 | Facet::Byte => {
            let (lo, hi): (i128, i128) = match facet {
                Facet::Int32 => (i32::MIN.into(), i32::MAX.into()),
                Facet::Int16 => (i16::MIN.into(), i16::MAX.into()),
                Facet::Int8 => (i8::MIN.into(), i8::MAX.into()),
                Facet::Byte => (0, 255),
                _ => (i64::MIN.into(), i64::MAX.into()),
            };
            let r = n.dec().and_then(|d| dec_round_even(d, 0)).and_then(Dec::to_i128);
            match r {
                Some(i) if (lo..=hi).contains(&i) => match Dec::from_i128(i) {
                    Some(d) => Num::D(d),
                    None => Num::F(i as f64),
                },
                _ => {
                    return err(
                        "Expression.Error",
                        format!("The number {} is out of range for the integer type.", n.f()),
                    );
                }
            }
        }
        // four digits after the point in a 64-bit integer
        Facet::Currency => match n.dec().and_then(|d| dec_round_even(d, 4)) {
            Some(d) if d.to_f64().abs() <= i64::MAX as f64 / 1e4 => Num::D(d),
            _ => {
                return err(
                    "Expression.Error",
                    "The number is out of the range of a currency.",
                );
            }
        },
        Facet::Decimal => match n.dec() {
            Some(d) => Num::D(d),
            None => return decimal_range_err(),
        },
        Facet::Double => Num::F(n.f()),
        Facet::Single => match n.f() as f32 {
            x if x.is_infinite() && n.f().is_finite() => {
                return err("Expression.Error", "The number is out of the range of a single.");
            }
            x => Num::F(f64::from(x)),
        },
        _ => n,
    })
}

/// Whether a conversion to `t` rounds numbers to whole ones.
pub(super) fn rounds(t: &MType) -> bool {
    let whole = matches!(
        t.facet,
        Facet::Int64 | Facet::Int32 | Facet::Int16 | Facet::Int8 | Facet::Byte
    );
    t.kind == Kind::Number && whole
}

/// Where the type step to `ty` of the column `name` notes what it changes, when it makes numbers or dates and the
/// caller keeps what the evaluation meets.
pub(super) fn losing(trace: Option<&Trace>, name: &str, ty: &MType) -> Option<Losing> {
    match ty.kind {
        Kind::Date => trace?.timed(name),
        Kind::Number => Some(trace?.losing(name, rounds(ty))),
        _ => None,
    }
}

/// Notes `v` when the type step it goes through drops its decimals, its time of day or the zeros in front of it, or reads
/// it past separators that are not where thousands are.
pub(super) fn note_changed(losing: Option<&Losing>, v: &Value, c: &CultureInfo) {
    let Some(l) = losing else { return };
    if l.times() {
        if let Some(x) = with_time(v, c) {
            l.note(x);
        }
        return;
    }
    if l.rounds()
        && let Some(x) = with_decimals(v, c)
    {
        l.note(x);
    }
    if let Value::Text(t) = v {
        l.note_zeros(t.as_bytes());
        if let Some(x) = misgrouped(t, c) {
            l.note_grouped(x);
        }
    }
}

/// [`note_changed`] of a text read plainly, looked at only when it can lose something.
#[inline]
pub(super) fn note_text(losing: Option<&Losing>, s: &str, c: &CultureInfo) {
    let Some(l) = losing else { return };
    l.note_zeros(s.as_bytes());
    if ((l.rounds() || l.times()) && !s.bytes().all(|b| b.is_ascii_digit())) || s.contains(c.group) {
        note_changed(losing, &Value::text(s), c);
    }
}

/// The moment `v` is read as, in days, when it has a time of day.
fn with_time(v: &Value, c: &CultureInfo) -> Option<f64> {
    let ticks = match v {
        Value::DateTime(t) => *t,
        Value::DateTimeZone(t, o) => c.local_ticks(*t, *o).unwrap_or(*t),
        Value::Number(n) => return Some(n.f()).filter(|x| x.fract() != 0.0),
        // (a type of dates takes no such text: the load says that it is blank)
        Value::Text(s) if s.contains(':') => datetime_from_text(s, c)?.0,
        _ => return None,
    };
    (split_ticks(ticks).1 != 0).then(|| ticks_to_days(ticks))
}

/// The number `t` is read as, when a separator between thousands is in it elsewhere (`1,5`: 15).
fn misgrouped(t: &str, c: &CultureInfo) -> Option<f64> {
    let grouped = |x: char| x == c.group && !x.is_whitespace();
    if !t.contains(grouped) || crate::textforms::number(t, &c.texts).is_some() {
        return None;
    }
    let x = number_from_text(t, c)?.f();
    // an exponent, which that reader leaves, moves nothing
    let bare: String = t.chars().filter(|x| !grouped(*x)).collect();
    (!t.contains(['e', 'E']) || number_from_text(&bare, c)?.f() != x).then_some(x)
}

/// The number `v` is read as, when it has decimals that [`convert_to`] a type that [`rounds`] drops.
pub(super) fn with_decimals(v: &Value, c: &CultureInfo) -> Option<f64> {
    let n = match v {
        Value::Number(n) => *n,
        Value::Text(t) => number_from_text(t, c)?,
        _ => return None,
    };
    if n.f().fract() == 0.0 && matches!(n, Num::F(_)) {
        return None;
    }
    let d = n.dec()?.normalize();
    (d.scale() > 0).then(|| n.f())
}

/// Whether an empty text is a null once converted to `kind`, not an error: an empty cell of a CSV file
/// (docs/formats/data-sources.md, *Everyday queries*).
pub(super) fn empty_is_null(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Number
            | Kind::Logical
            | Kind::Date
            | Kind::DateTime
            | Kind::DateTimeZone
            | Kind::Time
            | Kind::Duration
    )
}

/// What [`convert_to`] makes of a text, `Some(Ok(None))` when it is not one of `t`; `None` for a type
/// whose texts are read there.
pub(super) fn text_to(s: &str, t: &MType, c: &CultureInfo) -> Option<Res<Option<Value>>> {
    if s.is_empty() && empty_is_null(t.kind) {
        return Some(Ok(Some(Value::Null)));
    }
    let date = |time: fn(i64) -> Value| datetime_from_text(s, c).map(|(ticks, _)| time(ticks));
    Some(Ok(match t.kind {
        Kind::Number => match number_from_text(s, c).map(|n| apply_facet(n, t.facet)) {
            Some(Err(e)) => return Some(Err(e)),
            read => read.and_then(Result::ok).map(Value::Number),
        },
        Kind::Logical => cv::parse_bool(s.trim()).map(Value::Logical),
        // A time part makes the text a datetime, not a date.
        Kind::Date if s.contains(':') => None,
        Kind::Date => date(|ticks| Value::Date(split_ticks(ticks).0)),
        Kind::DateTime => local_from_text(s, c).map(Value::DateTime),
        Kind::Time => match time_from_text(s, c) {
            Some(ticks) => Some(Value::Time(ticks)),
            None => date(|ticks| Value::Time(split_ticks(ticks).1)),
        },
        Kind::Duration => duration_from_text(s).map(Value::Duration),
        _ => return None,
    }))
}

/// Converts a value to `t` the way `Table.TransformColumnTypes` does.
/// Unconvertible values are `DataFormat.Error`s.
pub(crate) fn convert_to(v: &Value, t: &MType, c: &CultureInfo) -> Res<Value> {
    if v.is_null() {
        return Ok(Value::Null);
    }
    let bad = || no_conversion(t.kind, v);
    if let Value::Text(s) = v
        && let Some(read) = text_to(s, t, c)
    {
        return read?.map_or_else(bad, Ok);
    }
    Ok(match t.kind {
        Kind::Any | Kind::AnyNonNull => v.clone(),
        Kind::Text => match v {
            Value::Text(_) => v.clone(),
            Value::Logical(b) => Value::text(if *b { "TRUE" } else { "FALSE" }),
            other => match to_text(other, c) {
                Some(s) => Value::text(s),
                None => return bad(),
            },
        },
        Kind::Number => {
            let n = match to_number(v, c)? {
                Value::Number(n) => n,
                _ => return bad(),
            };
            Value::Number(apply_facet(n, t.facet)?)
        }
        Kind::Logical => match v {
            Value::Logical(_) => v.clone(),
            Value::Number(n) => Value::Logical(n.f() != 0.0),
            _ => return bad(),
        },
        Kind::Date => match v {
            Value::Date(_) => v.clone(),
            Value::DateTime(t) => Value::Date(split_ticks(*t).0),
            Value::DateTimeZone(t, o) => Value::Date(split_ticks(c.local_ticks(*t, *o).unwrap_or(*t)).0),
            Value::Number(n) => match super::eval::whole(n.f().trunc()) {
                Some(d) if (-657_434..=2_958_465).contains(&d) => Value::Date(d),
                _ => return bad(),
            },
            _ => return bad(),
        },
        Kind::DateTime => match v {
            Value::DateTime(_) => v.clone(),
            Value::Date(d) => Value::DateTime(super::eval::date_ticks(*d)?),
            // a time is on the day 0 of OLE Automation dates, which ticks count from
            Value::Time(t) => Value::DateTime(*t),
            Value::DateTimeZone(t, o) => {
                super::eval::in_range(Value::DateTime(c.local_ticks(*t, *o).unwrap_or(*t)))?
            }
            Value::Number(n) => match ole_date_ticks(n.f()) {
                Some(ticks) => super::eval::in_range(Value::DateTime(ticks))?,
                None => return bad(),
            },
            _ => return bad(),
        },
        Kind::DateTimeZone => match v {
            Value::DateTimeZone(..) => v.clone(),
            // a value without an offset has the caller's local one, as in `DateTimeZone.From`
            _ => {
                let (ticks, offset) = match v {
                    Value::Text(s) => match datetime_from_text(s, c) {
                        Some(read) => read,
                        None => return bad(),
                    },
                    Value::Date(d) => (super::eval::date_ticks(*d)?, None),
                    Value::DateTime(t) => (*t, None),
                    // a time is on the day 0 of OLE Automation dates, which ticks count from
                    Value::Time(t) => (*t, None),
                    Value::Number(n) => match ole_date_ticks(n.f()) {
                        Some(ticks) => (ticks, None),
                        None => return bad(),
                    },
                    _ => return bad(),
                };
                let Some(offset) = offset.or_else(|| c.offset_of_local(ticks)) else {
                    return super::value::unsupported(
                        "a conversion to datetimezone without an explicit offset (depends on the machine's time zone)",
                    );
                };
                super::eval::in_range(Value::DateTimeZone(ticks, offset))?
            }
        },
        Kind::Time => match v {
            Value::Time(_) => v.clone(),
            Value::DateTime(t) => Value::Time(split_ticks(*t).1),
            Value::DateTimeZone(t, o) => Value::Time(split_ticks(c.local_ticks(*t, *o).unwrap_or(*t)).1),
            Value::Number(n) if (0.0..1.0).contains(&n.f()) => match ole_ticks(n.f()) {
                Some(ticks) => Value::Time(ticks),
                None => return bad(),
            },
            _ => return bad(),
        },
        Kind::Duration => match v {
            Value::Duration(_) => v.clone(),
            Value::Number(n) => match ole_ticks(n.f()) {
                Some(ticks) => Value::Duration(ticks),
                None => return bad(),
            },
            _ => return bad(),
        },
        Kind::Binary => match v {
            Value::Binary(_) => v.clone(),
            _ => return bad(),
        },
        k => {
            if v.kind() == k {
                v.clone()
            } else {
                return bad();
            }
        }
    })
}

/// OLE days (fractional) → ticks, to the nearest millisecond (as .NET documents for
/// `TimeSpan.FromDays`).
pub(crate) fn ole_ticks(n: f64) -> Option<i64> {
    let ms = (n * cv::MS_PER_DAY as f64).round();
    (ms.is_finite() && ms.abs() < 9.0e14).then(|| ms as i64 * TICKS_PER_MS)
}

/// The ticks of an OLE Automation date: before its day 0 the days count down and the time of a day
/// still counts up, so -1.25 is 06:00 on 1899-12-29 (learn.microsoft.com/powerquery-m/date-from).
fn ole_date_ticks(n: f64) -> Option<i64> {
    let time = ole_ticks(n.fract().abs())?;
    ole_ticks(n.trunc())?.checked_add(time)
}

/// The OLE Automation date of `ticks`, which holds milliseconds ([`ole_date_ticks`]).
fn ole_date(ticks: i64) -> f64 {
    let ticks = ticks - ticks.rem_euclid(TICKS_PER_MS);
    let (day, time) = split_ticks(ticks);
    if day < 0 && time > 0 {
        day as f64 - ticks_to_days(time)
    } else {
        ticks_to_days(ticks)
    }
}

/// The UTC clock of a datetimezone `offset` minutes ahead of it.
pub(crate) fn utc_ticks(t: i64, offset: i32) -> i64 {
    t.saturating_sub(i64::from(offset).saturating_mul(TICKS_PER_MINUTE))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A number is written as the general form writes it, however short the way there.
    #[test]
    fn short_numbers_are_written_as_the_others_are() {
        let dot = CultureInfo::from_name("");
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut short = 0;
        for i in 0..60_000u32 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let whole = (state >> (i % 50 + 14)) as f64;
            let n = whole / 10f64.powi((i % 7) as i32) * if i % 2 == 0 { 1.0 } else { -1.0 };
            // and the doubles beside it, which take more digits
            for n in [
                n,
                f64::from_bits(n.to_bits() + 1),
                f64::from_bits(n.to_bits().saturating_sub(1)),
            ] {
                if n.fract() != 0.0
                    && let Some(s) = short_text(n, '.')
                {
                    short += 1;
                    assert_eq!(s, general_text(n, &dot), "{n:?}");
                }
            }
            // and any double there is, a tiny one of few bits, one of fifteen digits
            let bits = f64::from_bits(state);
            for n in [
                bits,
                f64::from_bits(state >> 14),
                format!("{bits:.14e}").parse().unwrap(),
                n * 1e-9,
            ] {
                if n.fract() != 0.0 && n != 0.0 {
                    let comma = CultureInfo::from_name("fr-FR");
                    assert_eq!(
                        number_to_text(Num::F(n), &comma),
                        general_text(n, &comma),
                        "{n:?}"
                    );
                }
            }
        }
        assert!(short > 20_000, "{short}");
    }
}
