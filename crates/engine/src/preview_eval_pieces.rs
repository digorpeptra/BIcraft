//! The functions of texts, said once: the evaluator (`preview_eval_text.rs`), an expression of one column
//! (`preview_eval_ofone.rs`) and the plan by blocks (`preview_eval_batch_text.rs`) call these. A piece of a text
//! that is borrowed is a piece of the same bytes, not a text of its own; characters are counted in UTF-16 units,
//! as DAX counts them.
//!
//! Role: evaluate text function

use std::borrow::Cow;

use bicraft_locale::calendar::fast::civil_from_serial;

use super::super::Fail;
use super::dax_error;
use super::text::{LAST_MS, MAX_TEXT, from_units, seconds_into, units};

/// Longest text `REPT` makes, in characters.
const MAX_REPEATED: usize = 32_767;

/// The number of characters of `t`.
pub(super) fn length(t: &str) -> usize {
    match t.is_ascii() {
        true => t.len(),
        false => t.encode_utf16().count(),
    }
}

/// The bytes of `t` where its characters `from` and `to` are, or its end; `None`: one is the second half of a
/// character written in two units.
fn places(t: &str, from: usize, to: usize) -> Option<(usize, usize)> {
    let (mut at, mut start, mut last) = (0usize, None, from);
    for (byte, c) in t.char_indices() {
        if at >= last {
            if at > last {
                return None;
            }
            match start {
                Some(start) => return Some((start, byte)),
                None if to == from => return Some((byte, byte)),
                None => (start, last) = (Some(byte), to),
            }
        }
        at = at.saturating_add(c.len_utf16());
    }
    // (an end past the last character is the end of the text; one inside it is not)
    if at > last {
        return None;
    }
    Some((start.unwrap_or(t.len()), t.len()))
}

/// The characters `from..to` of `t`.
pub(super) fn part(t: Cow<'_, str>, from: usize, to: usize) -> Cow<'_, str> {
    let to = to.max(from);
    let bytes = t.as_bytes();
    let end = to.min(bytes.len());
    // (one byte each before the first character that is no ASCII one)
    let cut = match bytes.get(..end).is_some_and(<[u8]>::is_ascii) {
        true => Some((from.min(end), end)),
        false => places(&t, from, to),
    };
    if let Some((a, b)) = cut {
        return match t {
            Cow::Borrowed(t) => Cow::Borrowed(t.get(a..b).unwrap_or_default()),
            Cow::Owned(mut t) => {
                t.truncate(b);
                t.drain(..a.min(t.len()));
                Cow::Owned(t)
            }
        };
    }
    let all = units(&t);
    let to = to.min(all.len());
    Cow::Owned(from_units(all.get(from.min(to)..to).unwrap_or(&[])))
}

/// The characters, or the position, that the number `x` asks of `LEFT`, `RIGHT` and `MID`: the nearest whole number, as Power BI
/// Desktop has it (docs/formats/dax-functions.md, "Every function at its edges"). The other functions of texts cut theirs.
pub(super) fn nearest(x: f64) -> f64 {
    x.round()
}

/// `LEFT(t, n)`.
pub(super) fn left(t: Cow<'_, str>, n: i64) -> Result<Cow<'_, str>, Fail> {
    match usize::try_from(n) {
        Ok(n) => Ok(part(t, 0, n)),
        Err(_) => dax_error("LEFT(): the number of characters must not be negative"),
    }
}

/// `RIGHT(t, n)`.
pub(super) fn right(t: Cow<'_, str>, n: i64) -> Result<Cow<'_, str>, Fail> {
    match usize::try_from(n) {
        Ok(n) => {
            let len = length(&t);
            Ok(part(t, len.saturating_sub(n), len))
        }
        Err(_) => dax_error("RIGHT(): the number of characters must not be negative"),
    }
}

/// `MID(t, start, n)`.
pub(super) fn mid(t: Cow<'_, str>, start: i64, n: i64) -> Result<Cow<'_, str>, Fail> {
    match (usize::try_from(start.saturating_sub(1)), usize::try_from(n)) {
        (Ok(from), Ok(n)) => Ok(part(t, from, from.saturating_add(n))),
        _ => dax_error("MID(): the start must be at least 1 and the length not negative"),
    }
}

/// Adds `t` in capital (small) letters to `out`.
pub(super) fn push_cased(upper: bool, t: &str, out: &mut String) {
    if !t.is_ascii() {
        out.push_str(&if upper { t.to_uppercase() } else { t.to_lowercase() });
        return;
    }
    let from = out.len();
    out.push_str(t);
    if let Some(own) = out.get_mut(from..) {
        match upper {
            true => own.make_ascii_uppercase(),
            false => own.make_ascii_lowercase(),
        }
    }
}

/// `UPPER(t)` or `LOWER(t)`.
pub(crate) fn cased(upper: bool, t: &str) -> String {
    let mut out = String::with_capacity(t.len());
    push_cased(upper, t, &mut out);
    out
}

/// `TRIM(t)`: its words, one space between two.
pub(super) fn trimmed(t: Cow<'_, str>) -> Cow<'_, str> {
    if !(t.starts_with(' ') || t.ends_with(' ') || t.contains("  ")) {
        return t;
    }
    let mut out = String::with_capacity(t.len());
    for word in t.split(' ').filter(|w| !w.is_empty()) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    Cow::Owned(out)
}

/// Why a text past the longest there is has no value.
pub(super) fn too_long() -> Fail {
    Fail::dax(format!("a text value longer than {MAX_TEXT} bytes"))
}

/// `t`, when it is no longer than a text may be.
pub(super) fn capped(t: String) -> Result<String, Fail> {
    if t.len() > MAX_TEXT {
        return Err(too_long());
    }
    Ok(t)
}

/// `SUBSTITUTE(t, old, new)`, of every instance.
pub(super) fn substituted<'t>(t: Cow<'t, str>, old: &str, new: &str) -> Result<Cow<'t, str>, Fail> {
    if old.is_empty() || !t.contains(old) {
        return Ok(t);
    }
    // (checked before it is made: each instance may bring a text as long)
    if new.len() > old.len() {
        let n = t.matches(old).count();
        let len = t
            .len()
            .saturating_sub(n.saturating_mul(old.len()))
            .saturating_add(n.saturating_mul(new.len()));
        if len > MAX_TEXT {
            return Err(too_long());
        }
    }
    Ok(Cow::Owned(t.replace(old, new)))
}

/// `SUBSTITUTE(t, old, new, k)`, of the `k`-th instance alone.
pub(super) fn substituted_at<'t>(
    t: Cow<'t, str>,
    old: &str,
    new: &str,
    k: i64,
) -> Result<Cow<'t, str>, Fail> {
    let Some(k) = k.checked_sub(1).and_then(|k| usize::try_from(k).ok()) else {
        return dax_error("SUBSTITUTE(): the instance must be at least 1");
    };
    let Some((at, _)) = t.match_indices(old).nth(k) else {
        return Ok(t);
    };
    let before = t.get(..at).unwrap_or_default();
    let after = t.get(at.saturating_add(old.len())..).unwrap_or_default();
    capped([before, new, after].concat()).map(Cow::Owned)
}

/// `REPLACE(t, start, n, new)`.
pub(super) fn replaced(t: &str, start: i64, n: i64, new: &str) -> Result<String, Fail> {
    let (Ok(from), Ok(n)) = (usize::try_from(start.saturating_sub(1)), usize::try_from(n)) else {
        return dax_error("REPLACE(): the start must be at least 1 and the length not negative");
    };
    let to = from.saturating_add(n);
    // (halves of characters may come together: they are joined as units)
    let mut out: Vec<u16> = Vec::with_capacity(t.len().saturating_add(new.len()));
    out.extend(t.encode_utf16().take(from));
    out.extend(new.encode_utf16());
    out.extend(t.encode_utf16().skip(to));
    capped(from_units(&out))
}

/// `REPT(t, n)`: an empty text for no time.
pub(super) fn repeated(t: &str, n: i64) -> Result<String, Fail> {
    let Ok(n) = usize::try_from(n) else {
        return dax_error("REPT(): the count must not be negative");
    };
    if length(t).saturating_mul(n) > MAX_REPEATED {
        return dax_error(format!("REPT(): a text longer than {MAX_REPEATED} characters"));
    }
    Ok(t.repeat(n))
}

/// A part of a moment or a date, a whole number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Moment {
    Hour,
    Minute,
    Second,
    Year,
    Quarter,
    Month,
    Day,
}

impl Moment {
    pub(super) fn of(up: &str) -> Option<Moment> {
        Some(match up {
            "HOUR" => Moment::Hour,
            "MINUTE" => Moment::Minute,
            "SECOND" => Moment::Second,
            "YEAR" => Moment::Year,
            "QUARTER" => Moment::Quarter,
            "MONTH" => Moment::Month,
            "DAY" => Moment::Day,
            _ => return None,
        })
    }

    /// That of each of the serial numbers `v`, `blank` among them staying so; `None`: they are told one by one.
    pub(super) fn of_all(self, v: &[f64], blank: u64) -> Option<Vec<f64>> {
        // (an array at a time, in operations the compiler makes vectors of)
        // (in doubles alone: a conversion to a whole number that saturates costs more than the rest)
        #[inline(always)]
        fn seconds(v: &[f64], out: &mut [f64], blank: u64, of: impl Fn(f64) -> f64) -> bool {
            let mut fine = true;
            for (o, x) in out.iter_mut().zip(v) {
                let none = x.to_bits() == blank;
                fine &= none | ((*x >= 0.0) & (*x < 1.0e9));
                let ms = (x - x.floor()) * 86_400_000.0;
                let whole = ms.floor();
                let all = whole + if ms - whole >= 0.5 { 1.0 } else { 0.0 };
                let all = if all > LAST_MS as f64 { LAST_MS as f64 } else { all };
                *o = if none {
                    f64::from_bits(blank)
                } else {
                    of((all / 1000.0).floor())
                };
            }
            fine
        }
        #[inline(always)]
        fn days(v: &[f64], out: &mut [f64], blank: u64, of: impl Fn((i64, i64, i64)) -> i64) -> bool {
            let mut fine = true;
            for (o, x) in out.iter_mut().zip(v) {
                let none = x.to_bits() == blank;
                let known = x.abs() < 3_000_000.0;
                fine &= none | known;
                let day = if known { x.floor() as i64 } else { 0 };
                let n = of(civil_from_serial(day)) as f64;
                *o = if none { f64::from_bits(blank) } else { n };
            }
            fine
        }
        let mut out = vec![0.0; v.len()];
        let fine = bicraft_scan::wide(
            #[inline(always)]
            || match self {
                Moment::Hour => seconds(v, &mut out, blank, |s| (s / 3600.0).floor()),
                Moment::Minute => seconds(v, &mut out, blank, |s| {
                    let all = (s / 60.0).floor();
                    all - (all / 60.0).floor() * 60.0
                }),
                Moment::Second => seconds(v, &mut out, blank, |s| s - (s / 60.0).floor() * 60.0),
                Moment::Year => days(v, &mut out, blank, |d| d.0),
                Moment::Quarter => days(v, &mut out, blank, |d| (d.1 - 1) / 3 + 1),
                Moment::Month => days(v, &mut out, blank, |d| d.1),
                Moment::Day => days(v, &mut out, blank, |d| d.2),
            },
        );
        fine.then_some(out)
    }

    /// [`Moment::from`] of a number that is no date: below 0, the time is its fraction without the sign, so that -0.25 is 06:00 (Power
    /// BI Desktop 2.161.851.0, 2027-01-01). Of a date before 1899-12-30 nobody asked: it has the time it was made with.
    #[inline]
    pub(super) fn of_number(self, x: f64) -> Option<f64> {
        match self {
            Moment::Hour | Moment::Minute | Moment::Second => self.from(x.abs()),
            _ => self.from(x),
        }
    }

    /// That of the serial number `x`; `None`: a day past those there are.
    #[inline]
    pub(super) fn from(self, x: f64) -> Option<f64> {
        let day = || (x.abs() < 3_000_000.0).then(|| civil_from_serial(x.floor() as i64));
        let n = match self {
            Moment::Hour => seconds_into(x) / 3600,
            Moment::Minute => seconds_into(x) / 60 % 60,
            Moment::Second => seconds_into(x) % 60,
            Moment::Year => day()?.0,
            Moment::Quarter => (day()?.1 - 1) / 3 + 1,
            Moment::Month => day()?.1,
            Moment::Day => day()?.2,
        };
        Some(n as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parts of many moments at once are those of each alone, next to where a second, a minute or a day turns too.
    #[test]
    fn parts_of_moments_at_once_are_those_of_each() {
        let blank = 0x7FF4_0000_0000_0009;
        let halves = (0..=172_800u32).map(|k| f64::from(k) / 172_800.0);
        let mut v: Vec<f64> = halves
            .flat_map(|x| {
                [
                    x,
                    45_678.0 + x,
                    (45_678.0 + x).next_up(),
                    (45_678.0 + x).next_down(),
                ]
            })
            .collect();
        v.push(f64::from_bits(blank));
        for name in ["HOUR", "MINUTE", "SECOND", "YEAR", "QUARTER", "MONTH", "DAY"] {
            let part = Moment::of(name).unwrap();
            for (x, got) in v.iter().zip(part.of_all(&v, blank).unwrap()) {
                match x.to_bits() == blank {
                    true => assert_eq!(got.to_bits(), blank),
                    false => assert_eq!(Some(got), part.from(*x), "{name} {x:?}"),
                }
            }
        }
    }

    /// A piece is the one the units say, borrowed when the text is, whatever its characters take: two halves of
    /// a character apart are no character.
    #[test]
    fn a_piece_is_cut_where_its_units_are() {
        for t in ["", "abc", "aéb€c", "é", "a😀b", "😀😀", "日本語x"] {
            let all = units(t);
            for from in 0..all.len() + 2 {
                for to in from..all.len() + 3 {
                    let end = to.min(all.len());
                    let want = from_units(&all[from.min(end)..end]);
                    let borrowed = part(Cow::Borrowed(t), from, to);
                    assert_eq!(borrowed, want, "{t} {from}..{to}");
                    assert_eq!(
                        part(Cow::Owned(t.to_string()), from, to),
                        want,
                        "{t} {from}..{to}"
                    );
                    let whole = !want.is_empty() && !want.contains('\u{FFFD}');
                    assert!(!whole || matches!(borrowed, Cow::Borrowed(_)), "{t} {from}..{to}");
                }
            }
        }
    }
}
