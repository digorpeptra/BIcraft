//! Numbers, dates and times as other programs write them into text, read from its bytes in one pass:
//! `convert::number_from_text`, `datetime_from_text` and `time_from_text` ask here first.
//!
//! Role: parse number date (fast-path, locale)
//!
//! Only plain forms are read: a sign, a currency symbol, groups, decimals, an exponent and a per cent
//! sign where they usually are; an ISO date or eight digits, a short date in the culture's order, with a
//! time, `AM` or `PM`, or an ISO offset. Any other text is `None`, and those functions read it the long
//! way, which has the last word on what is a number or a date; a text read here has the value they give
//! (`forms_read_at_once_are_those_read_the_long_way`).

use super::convert::ticks_to_ole;
use super::decimal::Dec;
use super::eval::{MIN_DAY, TICKS_PER_HOUR, TICKS_PER_MINUTE, TICKS_PER_SECOND};
use super::value::{Kind, Num};
use crate::value::{self as cv, DateOrder};
use bicraft_locale::calendar::four_digit_year;

/// What a byte is in a culture's numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Byte {
    Digit,
    Decimal,
    Group,
    Exponent,
    /// Perhaps the first of a group separator beyond ASCII.
    Lead,
    Other,
}

/// How a culture writes its numbers and dates.
#[derive(Debug, Clone)]
pub(crate) struct Forms {
    bytes: [Byte; 256],
    /// The group separators beyond ASCII.
    groups: [&'static [u8]; 2],
    symbol: &'static str,
    order: DateOrder,
    /// Whether its years are the Gregorian ones.
    gregorian: bool,
}

/// The separators beyond ASCII that the cultures group digits with: no-break space, narrow no-break
/// space and right single quotation mark.
const WIDE_GROUPS: [&str; 3] = ["\u{a0}", "\u{202f}", "\u{2019}"];

/// The spaces that may stand between a number and its symbol.
const SPACES: [&str; 3] = [" ", "\u{a0}", "\u{202f}"];

/// Powers of ten that are exact doubles.
const POW10: [f64; 23] = [
    1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16, 1e17, 1e18,
    1e19, 1e20, 1e21, 1e22,
];

/// Digits up to this whole number are an exact double.
const EXACT: u64 = 1 << 53;

/// A number read: its digits as a whole number, which `10^scale` divides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Written {
    neg: bool,
    digits: u64,
    scale: i32,
}

/// A date read, with its time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Moment {
    /// The OLE day.
    pub day: i64,
    /// Ticks since midnight, when a time was written.
    pub time: Option<i64>,
    /// Minutes ahead of UTC, when an offset was written.
    pub offset: Option<i32>,
}

fn trimmed(mut b: &[u8]) -> &[u8] {
    while let [b' ', rest @ ..] | [rest @ .., b' '] = b {
        b = rest;
    }
    b
}

/// The value of an ASCII digit.
#[inline(always)]
fn digit(c: u8) -> Option<i64> {
    let d = c.wrapping_sub(b'0');
    (d < 10).then_some(i64::from(d))
}

/// Up to four digits at the start of `b`: their value, how many they are, and what follows.
#[inline(always)]
fn few(b: &[u8]) -> (i64, usize, &[u8]) {
    let (mut v, mut n, mut rest) = (0, 0, b);
    while n < 4
        && let [c, after @ ..] = rest
        && let Some(d) = digit(*c)
    {
        v = v * 10 + d;
        n += 1;
        rest = after;
    }
    (v, n, rest)
}

/// `H:mm[:ss[.f…]]` at the start of `b` in ticks, and what follows: a `.` or `,` that is `end` ends the
/// time instead of starting a fraction. Digits after the seventh are dropped.
pub(super) fn clock(b: &[u8], end: Option<u8>) -> Option<(i64, &[u8])> {
    let (h, n, rest) = few(b);
    let [b':', rest @ ..] = rest else { return None };
    let (m, two, mut rest) = few(rest);
    if !(1..=2).contains(&n) || two != 2 || h > 23 || m > 59 {
        return None;
    }
    let mut ticks = h * TICKS_PER_HOUR + m * TICKS_PER_MINUTE;
    if let [b':', after @ ..] = rest {
        let (s, two, after) = few(after);
        if two != 2 || s > 59 {
            return None;
        }
        ticks += s * TICKS_PER_SECOND;
        rest = after;
        if let [mark @ (b'.' | b','), after @ ..] = rest
            && Some(*mark) != end
        {
            let (mut place, mut any) = (TICKS_PER_SECOND / 10, false);
            rest = after;
            while let [c, after @ ..] = rest
                && let Some(d) = digit(*c)
            {
                ticks += d * place;
                place /= 10;
                any = true;
                rest = after;
            }
            if !any {
                return None;
            }
        }
    }
    Some((ticks, rest))
}

/// `Z` or `±hh:mm`, alone.
fn offset(b: &[u8]) -> Option<i32> {
    let (sign, rest) = match b {
        b"Z" => return Some(0),
        [b'+', rest @ ..] => (1, rest),
        [b'-', rest @ ..] => (-1, rest),
        _ => return None,
    };
    let (h, two, rest) = few(rest);
    let [b':', rest @ ..] = rest else { return None };
    let (m, both, rest) = few(rest);
    if two != 2 || both != 2 || !rest.is_empty() || h > 14 || m > 59 {
        return None;
    }
    i32::try_from(sign * (h * 60 + m)).ok()
}

impl Forms {
    pub fn of(loc: &'static bicraft_locale::Locale, order: DateOrder) -> Self {
        let currency = &loc.pq.currency;
        let mut bytes = [Byte::Other; 256];
        let mut set = |c: char, kind: Byte| {
            if let Ok(c) = u8::try_from(c)
                && c.is_ascii()
                && let Some(slot) = bytes.get_mut(usize::from(c))
            {
                *slot = kind;
            }
        };
        let mut groups: [&'static [u8]; 2] = [&[]; 2];
        for (slot, c) in groups.iter_mut().zip([loc.group, currency.group]) {
            set(c, Byte::Group);
            let mut wide = WIDE_GROUPS.iter().filter(|g| g.starts_with(c));
            *slot = wide.next().map_or(&[], |g| g.as_bytes());
        }
        if loc.group == '\u{a0}' {
            // as `number_from_text`
            set(' ', Byte::Group);
        }
        // a separator that is both ends the whole part
        set(loc.decimal, Byte::Decimal);
        set(currency.decimal, Byte::Decimal);
        ('0'..='9').for_each(|c| set(c, Byte::Digit));
        set('e', Byte::Exponent);
        set('E', Byte::Exponent);
        for first in groups.iter().filter_map(|g| g.first()) {
            if let Some(slot) = bytes.get_mut(usize::from(*first)) {
                *slot = Byte::Lead;
            }
        }
        Self {
            bytes,
            groups,
            symbol: currency.symbol,
            order,
            gregorian: loc.year_offset() == 0,
        }
    }

    /// `b` without the culture's currency symbol, before it or after it, and the spaces beside that.
    fn without_symbol<'b>(&self, b: &'b [u8]) -> &'b [u8] {
        let symbol = self.symbol.as_bytes();
        if symbol.is_empty() {
            return b;
        }
        let spaces = SPACES.map(str::as_bytes);
        if let Some(mut rest) = b.strip_prefix(symbol) {
            while let Some(r) = spaces.iter().find_map(|s| rest.strip_prefix(*s)) {
                rest = r;
            }
            return rest;
        }
        let Some(mut rest) = b.strip_suffix(symbol) else {
            return b;
        };
        while let Some(r) = spaces.iter().find_map(|s| rest.strip_suffix(*s)) {
            rest = r;
        }
        rest
    }

    /// The number `text` is; one in parentheses, `(2.5)` or `$(2.5)`, is negative.
    pub fn number(&self, text: &str) -> Option<Written> {
        let b = trimmed(text.as_bytes());
        if b.last() != Some(&b')') {
            return self.signed(b);
        }
        let inner = match b {
            [b'(', inner @ .., b')'] => inner,
            _ => match self.without_symbol(b) {
                [b'(', inner @ .., b')'] => inner,
                _ => return None,
            },
        };
        let w = self.signed(trimmed(inner))?;
        Some(Written { neg: !w.neg, ..w })
    }

    /// The number `b` is, with its sign.
    fn signed(&self, mut b: &[u8]) -> Option<Written> {
        let (neg, plus) = (b.first() == Some(&b'-'), b.first() == Some(&b'+'));
        if let [b'-' | b'+', rest @ ..] = b {
            b = rest;
        }
        let ends = |b: &[u8]| {
            let digit = |c: Option<&u8>| c.is_some_and(u8::is_ascii_digit);
            digit(b.first()) && digit(b.last())
        };
        let mut hundredths = 0;
        if !ends(b) {
            if let [rest @ .., b'%'] = b {
                hundredths = 2;
                b = rest;
            } else if plus {
                // no symbol goes with it
            } else {
                b = self.without_symbol(b);
            }
        }
        let (mut digits, mut scale) = (0u64, 0i32);
        // zeros after the point count once a digit follows them
        let (mut any, mut point, mut zeros) = (false, false, 0u32);
        while let [c, rest @ ..] = b {
            match self.bytes.get(usize::from(*c))? {
                Byte::Digit => {
                    let d = u64::from(*c - b'0');
                    any = true;
                    if !point {
                        digits = digits.checked_mul(10)?.checked_add(d)?;
                    } else if d == 0 {
                        zeros += 1;
                    } else {
                        let places = 10u64.checked_pow(zeros.checked_add(1)?)?;
                        digits = digits.checked_mul(places)?.checked_add(d)?;
                        scale += i32::try_from(zeros).ok()? + 1;
                        zeros = 0;
                    }
                    b = rest;
                }
                Byte::Decimal if !point => {
                    point = true;
                    b = rest;
                }
                kind @ (Byte::Group | Byte::Lead) if any && !point => {
                    let rest = match kind {
                        Byte::Group => rest,
                        _ => {
                            let mut wide = self.groups.iter().filter(|g| !g.is_empty());
                            wide.find_map(|g| b.strip_prefix(*g))?
                        }
                    };
                    // between two digits
                    if !rest.first().is_some_and(u8::is_ascii_digit) {
                        return None;
                    }
                    b = rest;
                }
                Byte::Exponent if any => {
                    let (sign, rest) = match rest {
                        [b'-', rest @ ..] => (-1, rest),
                        [b'+', rest @ ..] => (1, rest),
                        _ => (1, rest),
                    };
                    let (e, n, rest) = few(rest);
                    if n == 0 || !rest.is_empty() {
                        return None;
                    }
                    scale -= sign * i32::try_from(e).ok()?;
                    b = rest;
                }
                _ => return None,
            }
        }
        any.then_some(Written {
            neg,
            digits,
            scale: scale + hundredths,
        })
    }

    /// The date `text` is, with its time.
    pub fn moment(&self, text: &str) -> Option<Moment> {
        let b = trimmed(text.as_bytes());
        let (first, n, rest) = few(b);
        if n == 4 && rest.first().is_some_and(u8::is_ascii_digit) {
            // `yyyyMMdd`
            let (last, m, rest) = few(rest);
            let day = cv::ole_date(first, last / 100, last % 100).ok()?;
            return (m == 4 && rest.is_empty()).then_some(Moment {
                day,
                time: None,
                offset: None,
            });
        }
        let [sep @ (b'-' | b'/' | b'.'), rest @ ..] = rest else {
            return None;
        };
        let (second, n2, rest) = few(rest);
        let [sep2, rest @ ..] = rest else { return None };
        let (third, n3, rest) = few(rest);
        if sep2 != sep || !(1..=2).contains(&n2) {
            return None;
        }
        let iso = *sep == b'-' && (n, n2, n3) == (4, 2, 2);
        if !iso && !self.gregorian {
            return None;
        }
        let (y, m, d) = match (n, n3, self.order) {
            (4, 1 | 2, _) => (first, second, third),
            (1 | 2, 4, DateOrder::Dmy) => (third, second, first),
            // a culture that writes the year first reads it last after the month
            (1 | 2, 4, _) => (third, first, second),
            (1 | 2, 2, DateOrder::Dmy) => (four_digit_year(third), second, first),
            (1 | 2, 2, DateOrder::Mdy) => (four_digit_year(third), first, second),
            _ => return None,
        };
        let day = cv::ole_date(y, m, d).ok()?;
        let dated = |time, offset| Some(Moment { day, time, offset });
        let after = match rest {
            [] => return dated(None, None),
            [b' ', after @ ..] => after,
            [b'T', after @ ..] if iso => after,
            _ => return None,
        };
        let (time, rest) = clock(after, None)?;
        if rest.is_empty() {
            return dated(Some(time), None);
        }
        if iso {
            return dated(Some(time), Some(offset(rest)?));
        }
        let half = trimmed(rest);
        let h = time / TICKS_PER_HOUR;
        let pm = half.eq_ignore_ascii_case(b"PM");
        if !(1..=12).contains(&h) || !(pm || half.eq_ignore_ascii_case(b"AM")) {
            return None;
        }
        let hours = h % 12 - h + if pm { 12 } else { 0 };
        dated(Some(time + hours * TICKS_PER_HOUR), None)
    }
}

impl Moment {
    /// The date serial a load holds of the moment in a column of dates of `kind`; `None` when the kind
    /// takes no such text.
    pub fn serial(&self, kind: Kind) -> Option<f64> {
        match kind {
            // a time makes the text a datetime, not a date
            Kind::Date if self.time.is_some() => return None,
            // the offset is the caller's, when it gave one; a year before 100 is out of range
            Kind::DateTimeZone if self.offset.is_none() || self.day < MIN_DAY => return None,
            _ => {}
        }
        Some(ticks_to_ole(self.day, self.time.unwrap_or(0)))
    }
}

/// The time of day `text` is, `H:mm[:ss[.f…]]`, in ticks.
pub(crate) fn time(text: &str) -> Option<i64> {
    match clock(trimmed(text.as_bytes()), None)? {
        (ticks, []) => Some(ticks),
        _ => None,
    }
}

impl Written {
    /// The double nearest to the number.
    fn nearest(self) -> Option<f64> {
        let place = |scale: i32| usize::try_from(scale).ok().and_then(|p| POW10.get(p));
        let x = match (place(self.scale), place(-self.scale)) {
            // both are exact doubles: their quotient or product is the nearest one
            (Some(p), _) if self.digits <= EXACT => self.digits as f64 / p,
            (_, Some(p)) if self.digits <= EXACT => self.digits as f64 * p,
            _ => {
                use std::io::Write;
                let mut text = [0u8; 40];
                let mut left = &mut text[..];
                write!(left, "{}e{}", self.digits, -self.scale).ok()?;
                let used = 40usize.checked_sub(left.len())?;
                std::str::from_utf8(text.get(..used)?).ok()?.parse().ok()?
            }
        };
        x.is_finite().then_some(if self.neg { -x } else { x })
    }

    /// `digits` when the number is a whole number of `10^-places`, the even one of the two nearest
    /// else.
    fn at(self, places: i32) -> Option<u128> {
        let digits = u128::from(self.digits);
        let Ok(more) = u32::try_from(places - self.scale) else {
            // more places dropped than there are digits: nothing is left
            let Some(unit) = 10u128.checked_pow(u32::try_from(self.scale - places).ok()?) else {
                return Some(0);
            };
            let (v, rest) = (digits / unit, digits % unit);
            // `rest` is below 2^64
            return Some(match (rest * 2).cmp(&unit) {
                std::cmp::Ordering::Less => v,
                std::cmp::Ordering::Equal => v + v % 2,
                std::cmp::Ordering::Greater => v + 1,
            });
        };
        digits.checked_mul(10u128.checked_pow(more)?)
    }

    /// The number as a decimal holds it: with 28 decimals at most. One of which that leaves nothing, or no
    /// decimal after the 15th, is left as it is: it is read as a double.
    fn held(self) -> Option<Written> {
        if self.scale <= 28 {
            return Some(self);
        }
        Some(match u64::try_from(self.at(28)?).ok()? {
            digits if digits.is_multiple_of(10_000_000_000_000) => self,
            digits => Written {
                digits,
                scale: 28,
                ..self
            },
        })
    }

    /// The double a load holds of the number ([`Num::f`] of [`Written::num`]).
    pub fn real(self) -> Option<f64> {
        self.held()?.nearest()
    }

    /// The number as Power Query holds it ([`Num::parse`]).
    pub fn num(self) -> Option<Num> {
        let held = self.held()?;
        let x = held.nearest()?;
        if held.digits < 1_000_000_000_000_000 && (0..=15).contains(&held.scale) {
            return Some(Num::F(x));
        }
        let whole = u32::try_from(-held.scale).unwrap_or(0);
        let digits = 10u128
            .checked_pow(whole)
            .and_then(|p| p.checked_mul(u128::from(held.digits)));
        let decimal = digits.and_then(|d| Dec::of_text(d, u32::try_from(held.scale).unwrap_or(0), held.neg));
        Some(match decimal {
            Some(d) => Num::classify(d, || Some(x)),
            None => Num::F(x),
        })
    }

    /// [`Written::at`] with its sign.
    fn rounded(self, places: i32) -> Option<i64> {
        let v = i64::try_from(self.held()?.at(places)?).ok()?;
        Some(if self.neg { -v } else { v })
    }

    /// The number as `Int64.Type` rounds it.
    pub fn int(self) -> Option<i64> {
        self.rounded(0)
    }

    /// The number as `Currency.Type` rounds it, in ten-thousandths.
    pub fn ten_thousandths(self) -> Option<i64> {
        self.rounded(4)
    }
}
