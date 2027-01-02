//! Text, conversion and date-part functions of the preview evaluator ([`super`]), used by
//! calculated tables and columns (gap G21): `UPPER`, `LOWER`, `LEN`, `LEFT`, `RIGHT`, `MID`,
//! `TRIM`, `SUBSTITUTE`, `REPLACE`, `REPT`, `CONCATENATE`, `EXACT`, `FIND`, `SEARCH`,
//! `CONTAINSSTRING`, `CONTAINSSTRINGEXACT`, `UNICHAR`, `UNICODE`, `VALUE`, `FORMAT`, `WEEKDAY`,
//! `WEEKNUM`, `HOUR`, `MINUTE`, `SECOND`, `TRUNC`, `ROUNDUP`, `ROUNDDOWN`, `SQRT`, `POWER`, `MOD`.
//!
//! Role: evaluate dax-expression text date
//!
//! Semantics follow the public DAX reference; what it leaves open was checked against the
//! Analysis Services engine of Power BI Desktop 2.158 (`tests/calc_tables/expected.json`):
//! - a blank text argument is the empty string; text functions return text, never blank;
//! - positions are 1-based and count UTF-16 code units, as .NET strings do;
//! - `FIND` is case-sensitive, `SEARCH` and `CONTAINSSTRING` are not; in those two, `?` matches
//!   any one character (UTF-16 unit), `*` any run of characters (none included) and `~` before
//!   `?`, `*` or `~` makes it literal (a `~` before anything else is a literal `~`, unconfirmed);
//!   `SEARCH` returns the first position from which the pattern matches (a leading `*` matches
//!   at the start position);
//! - `FORMAT` covers the named formats and the custom number and date/time format strings in the
//!   model's culture or the culture argument (`bicraft_locale::vb`, checked against the engine
//!   in 59 of its 64 cultures); a culture whose language bicraft has no data for is refused, not guessed;
//! - `VALUE` reads numbers with the model culture's separators and currency symbol.

use std::borrow::Cow;

use bicraft_dax::ast::Expr;
use bicraft_locale::{Locale, parse, vb};

use super::super::Fail;
use super::super::whole::Round;
use super::values::Reads;
use super::{Engine, Scope, V, arg, currency, dax_error, need, num, pieces, text_of, unsupported, ymd};

/// Longest text a function builds.
pub(super) const MAX_TEXT: usize = 1 << 20;

/// Functions this module evaluates.
pub(super) fn handles(up: &str) -> bool {
    matches!(
        up,
        "UPPER"
            | "LOWER"
            | "LEN"
            | "LEFT"
            | "RIGHT"
            | "MID"
            | "TRIM"
            | "SUBSTITUTE"
            | "REPLACE"
            | "REPT"
            | "CONCATENATE"
            | "EXACT"
            | "FIND"
            | "SEARCH"
            | "CONTAINSSTRING"
            | "CONTAINSSTRINGEXACT"
            | "UNICHAR"
            | "UNICODE"
            | "VALUE"
            | "FORMAT"
            | "WEEKDAY"
            | "WEEKNUM"
            | "HOUR"
            | "MINUTE"
            | "SECOND"
            | "TRUNC"
            | "ROUNDUP"
            | "ROUNDDOWN"
            | "SQRT"
            | "POWER"
            | "MOD"
    )
}

pub(super) fn units(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub(super) fn from_units(u: &[u16]) -> String {
    String::from_utf16_lossy(u)
}

/// One element of a `SEARCH`/`CONTAINSSTRING` pattern.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Pat {
    Unit(u16),
    One,
    Any,
}

/// The pattern of `find`: `?` and `*` are wildcards, `~` makes the next `?`, `*` or `~` literal.
pub(super) fn pattern(find: &[u16]) -> Vec<Pat> {
    let (q, star, tilde) = (u16::from(b'?'), u16::from(b'*'), u16::from(b'~'));
    let mut out = Vec::with_capacity(find.len());
    let mut i = 0usize;
    while let Some(&c) = find.get(i) {
        i = i.saturating_add(1);
        if c == tilde
            && let Some(&n) = find.get(i)
            && (n == q || n == star || n == tilde)
        {
            out.push(Pat::Unit(n));
            i = i.saturating_add(1);
        } else if c == q {
            out.push(Pat::One);
        } else if c == star {
            out.push(Pat::Any);
        } else {
            out.push(Pat::Unit(c));
        }
    }
    out
}

/// Whether XML 1.0 has the character (`UNICHAR` gives no other: the engine refuses 1).
fn is_xml(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | ' '..='\u{FFFD}' | '\u{10000}'..)
}

/// Whether `c` is a half-width voicing mark, which makes one full-width kana with the character before it.
fn is_voicing(c: u16) -> bool {
    matches!(c, 0xFF9E | 0xFF9F)
}

/// Whether `s` holds a half-width voicing mark ([`voiced`]).
pub(super) fn has_voicing(s: &[u16]) -> bool {
    s.iter().any(|c| is_voicing(*c))
}

/// `s` with each half-width kana and its voicing mark (`ｶﾞ`) as the full-width one character they write
/// (`ガ`), and where each character of it starts in `s`.
fn voiced(s: &[u16]) -> (Vec<u16>, Vec<usize>) {
    let (mut out, mut starts) = (Vec::with_capacity(s.len()), Vec::with_capacity(s.len()));
    let mut i = 0usize;
    while let Some(&c) = s.get(i) {
        let mark = s.get(i.saturating_add(1)).copied().filter(|m| is_voicing(*m));
        let full = matches!(c, 0xFF66..=0xFF9D).then(|| half_width_kana(c));
        let one = match (full, mark) {
            (Some(0x30A6), Some(0xFF9E)) => Some(0x30F4),
            // カ to ト, and ハ to ホ, whose voiced form is the next character
            (Some(k), Some(0xFF9E)) if matches!(k, 0x30AB..=0x30C8 | 0x30CF..=0x30DB) => k.checked_add(1),
            (Some(k), Some(0xFF9F)) if matches!(k, 0x30CF..=0x30DB) => k.checked_add(2),
            _ => None,
        };
        // (a small ッ takes none)
        let one = one.filter(|_| full != Some(0x30C3));
        out.push(one.unwrap_or(c));
        starts.push(i);
        i = i.saturating_add(if one.is_some() { 2 } else { 1 });
    }
    (out, starts)
}

/// A character as `SEARCH` compares it: of any case, width and kana. A half-width voiced kana is two
/// characters, matched with its full-width one by [`voiced`].
pub(super) fn fold_unit(c: u16, fold: bool) -> u16 {
    if !fold {
        return c;
    }
    if let Ok(b) = u8::try_from(c)
        && b.is_ascii()
    {
        return u16::from(b.to_ascii_lowercase());
    }
    let c = match c {
        // full-width signs, digits and letters
        0xFF01..=0xFF5E => c - 0xFEE0,
        0x3000 => 0x20,
        0xFF66..=0xFF9D => half_width_kana(c),
        _ => c,
    };
    // katakana as hiragana
    let c = if matches!(c, 0x30A1..=0x30F6) { c - 0x60 } else { c };
    char::from_u32(u32::from(c))
        .map(|ch| {
            let mut l = ch.to_lowercase();
            match (l.next(), l.next()) {
                (Some(x), None) if (x as u32) < 0x1_0000 => x as u32 as u16,
                _ => c,
            }
        })
        .unwrap_or(c)
}

/// A half-width katakana as its full-width one.
fn half_width_kana(c: u16) -> u16 {
    const FULL: &str = "ヲァィゥェォャュョッーアイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワン";
    let at = usize::from(c.saturating_sub(0xFF66));
    FULL.encode_utf16().nth(at).unwrap_or(c)
}

/// Whether the segment `seg` (no `*`) matches `within` at `at`.
fn segment_at(within: &[u16], seg: &[Pat], at: usize, fold: bool) -> bool {
    within.get(at..at.saturating_add(seg.len())).is_some_and(|w| {
        w.len() == seg.len()
            && w.iter().zip(seg).all(|(a, p)| match p {
                Pat::Unit(b) => fold_unit(*a, fold) == fold_unit(*b, fold),
                Pat::One => true,
                Pat::Any => false,
            })
    })
}

/// The first position of `seg` in `within` from `from`. `work` is told the positions tried as they
/// go by, the more often the longer `seg` is: two long texts are compared position by position.
fn segment_from(
    within: &[u16],
    seg: &[Pat],
    from: usize,
    fold: bool,
    work: &mut dyn FnMut(usize) -> Result<(), Fail>,
) -> Result<Option<usize>, Fail> {
    let Some(last) = within.len().checked_sub(seg.len()) else {
        return Ok(None);
    };
    let stride = (1usize << 16).checked_div(seg.len()).unwrap_or(1).max(1);
    for i in from..=last {
        if i.saturating_sub(from) % stride == stride - 1 {
            work(stride)?;
        }
        if segment_at(within, seg, i, fold) {
            return Ok(Some(i));
        }
    }
    Ok(None)
}

/// Position (0-based, in UTF-16 units) from which the wildcard pattern of `find` matches
/// `within`, searching from `start`. The pattern is segments between `*`s: the first one must
/// match at the position, each later one anywhere after the previous one (leftmost is enough);
/// when the later segments do not fit after the first possible position they fit after no later
/// one either, so the search is linear in the number of positions tried.
pub(super) fn wild_position(
    within: &[u16],
    find: &[u16],
    start: usize,
    fold: bool,
    work: &mut dyn FnMut(usize) -> Result<(), Fail>,
) -> Result<Option<usize>, Fail> {
    if start > within.len() {
        return Ok(None);
    }
    if fold && (has_voicing(within) || has_voicing(find)) {
        let ((within, starts), (find, _)) = (voiced(within), voiced(find));
        let from = starts.partition_point(|s| *s < start);
        let at = wild_position_in(&within, &find, from, fold, work)?;
        return Ok(at.map(|i| starts.get(i).copied().unwrap_or(start)));
    }
    wild_position_in(within, find, start, fold, work)
}

/// [`wild_position`] of texts without half-width voicing marks.
fn wild_position_in(
    within: &[u16],
    find: &[u16],
    start: usize,
    fold: bool,
    work: &mut dyn FnMut(usize) -> Result<(), Fail>,
) -> Result<Option<usize>, Fail> {
    let pat = pattern(find);
    let mut segs = pat.split(|p| *p == Pat::Any);
    let first = segs.next().unwrap_or_default();
    let rest: Vec<&[Pat]> = segs.collect();
    let at = if rest.is_empty() {
        // no `*`: the segment itself
        return segment_from(within, first, start, fold, work);
    } else if first.is_empty() {
        start
    } else {
        match segment_from(within, first, start, fold, work)? {
            Some(at) => at,
            None => return Ok(None),
        }
    };
    let mut pos = at.saturating_add(first.len());
    for seg in rest {
        if seg.is_empty() {
            continue;
        }
        let Some(found) = segment_from(within, seg, pos, fold, work)? else {
            return Ok(None);
        };
        pos = found.saturating_add(seg.len());
    }
    Ok(Some(at))
}

/// Position (0-based, in UTF-16 units) of `find` in `within` from `start`.
pub(super) fn position(
    within: &[u16],
    find: &[u16],
    start: usize,
    work: &mut dyn FnMut(usize) -> Result<(), Fail>,
) -> Result<Option<usize>, Fail> {
    if find.is_empty() {
        return Ok((start <= within.len()).then_some(start));
    }
    let seg: Vec<Pat> = find.iter().map(|u| Pat::Unit(*u)).collect();
    segment_from(within, &seg, start, false, work)
}

/// `VALUE` of `v` in a model of the culture `loc`: of a text a number, else a date
/// (`VALUE("2024-03-05")` is 45356; Desktop 2.159).
pub(super) fn value_of(v: &V, loc: &'static Locale) -> Result<V, Fail> {
    match v {
        V::Blank => Ok(V::Blank),
        V::Text(t) => match parse::value(t, loc).or_else(|| super::math::text_date(t, loc)) {
            Some(x) => Ok(V::Num(x)),
            None => dax_error(format!("cannot convert value '{t}' of type Text to type Number")),
        },
        other => Ok(V::Num(num(other)?.unwrap_or(0.0))),
    }
}

/// The last millisecond of a day.
pub(super) const LAST_MS: i64 = 86_399_999;

/// Milliseconds of the day of a date/time serial: the nearest one, which a moment written to the millisecond is, though the
/// double that holds it may lie under it.
#[inline]
pub(super) fn millis_into(x: f64) -> i64 {
    // (from day 0 on, without a call: its fraction is exact)
    let day = if (0.0..1.0e9).contains(&x) {
        (x as i64) as f64
    } else {
        x.floor()
    };
    let ms = (x - day) * 86_400_000.0;
    let whole = ms as i64;
    (whole + i64::from(ms - whole as f64 >= 0.5)).clamp(0, LAST_MS)
}

/// Seconds of the day of a date/time serial, the fraction of the last one cut off, as `HOUR`, `MINUTE` and `SECOND` read them
/// (docs/formats/dax-functions.md, "Moments with a fraction of a second").
#[inline]
pub(super) fn seconds_into(x: f64) -> i64 {
    millis_into(x) / 1000
}

/// The moment `x` to the nearest second, as `FORMAT` writes it: that of the next day in the last half second of one.
fn to_the_second(x: f64) -> f64 {
    if !(-1.0e9..1.0e9).contains(&x) {
        return x;
    }
    x.floor() + ((millis_into(x) + 500) / 1000) as f64 / 86_400.0
}

/// Weekday index of a day serial, 0 = Sunday (1899-12-30 was a Saturday).
fn weekday0(day: i64) -> i64 {
    bicraft_locale::calendar::weekday_of_serial(day)
}

impl Engine<'_, '_> {
    /// The model's culture (`en-US` when unset); `None` for a language bicraft has no data for.
    pub(super) fn culture(&self, name: Option<&str>) -> Result<&'static Locale, Fail> {
        let name = name.or(self.model.culture.as_deref()).unwrap_or("en-US");
        match Locale::find(name) {
            Some(l) => Ok(l),
            None => unsupported(format!("the culture {name}")),
        }
    }

    /// Counts a text of `len` bytes as work, when it is long enough to be some.
    pub(super) fn tick_text(&mut self, len: usize) -> Result<(), Fail> {
        match len / 64 {
            0..4 => Ok(()),
            n => self.tick(n),
        }
    }
}

fn text_arg<'c, 'a: 'c>(r: &mut impl Reads<'c, 'a>, e: &Expr, s: &Scope) -> Result<String, Fail> {
    let t = text_of(&r.scalar(e, s)?);
    r.eng().tick_text(t.len())?;
    Ok(t)
}

fn count_arg<'c, 'a: 'c>(
    r: &mut impl Reads<'c, 'a>,
    args: &[Option<Expr>],
    i: usize,
    default: i64,
    s: &Scope,
) -> Result<i64, Fail> {
    let Some(e) = arg(args, i) else {
        return Ok(default);
    };
    let x = num(&r.scalar(e, s)?)?.unwrap_or(0.0);
    if !x.is_finite() || x.abs() > 1.0e9 {
        return dax_error("a number out of range");
    }
    Ok(x.trunc() as i64)
}

/// [`count_arg`] of `LEFT`, `RIGHT` and `MID` ([`pieces::nearest`]).
fn nearest_arg<'c, 'a: 'c>(
    r: &mut impl Reads<'c, 'a>,
    args: &[Option<Expr>],
    i: usize,
    default: i64,
    s: &Scope,
) -> Result<i64, Fail> {
    let Some(e) = arg(args, i) else {
        return Ok(default);
    };
    let x = num(&r.scalar(e, s)?)?.unwrap_or(0.0);
    if !x.is_finite() || x.abs() > 1.0e9 {
        return dax_error("a number out of range");
    }
    Ok(pieces::nearest(x) as i64)
}

/// Evaluates a function [`handles`] accepts.
pub(super) fn function<'c, 'a: 'c, R: Reads<'c, 'a>>(
    r: &mut R,
    up: &str,
    args: &[Option<Expr>],
    s: &Scope,
) -> Result<V, Fail> {
    // A blank text gives blank, not "" (Desktop 2.158); "" stays "".
    let mut first = None;
    if matches!(
        up,
        "UPPER" | "LOWER" | "LEN" | "LEFT" | "RIGHT" | "MID" | "TRIM" | "SUBSTITUTE" | "REPT"
    ) && let Some(e) = arg(args, 0)
    {
        match r.scalar(e, s)? {
            V::Blank => return Ok(V::Blank),
            v => first = Some(v),
        }
    }
    // (evaluated once: functions of functions would take twice as long at each level)
    let mut text = |r: &mut R| match first.take() {
        Some(v) => {
            let t = text_of(&v);
            r.eng().tick_text(t.len())?;
            Ok(t)
        }
        None => text_arg(r, need(args, 0, up)?, s),
    };
    match up {
        "UPPER" | "LOWER" => Ok(V::Text(pieces::cased(up == "UPPER", &text(r)?))),
        "LEN" => Ok(V::Num(pieces::length(&text(r)?) as f64)),
        "LEFT" | "RIGHT" => {
            let t = Cow::Owned(text(r)?);
            let n = nearest_arg(r, args, 1, 1, s)?;
            let cut = if up == "LEFT" { pieces::left } else { pieces::right };
            Ok(V::Text(cut(t, n)?.into_owned()))
        }
        "MID" => {
            let t = Cow::Owned(text(r)?);
            let start = nearest_arg(r, args, 1, 1, s)?;
            let n = nearest_arg(r, args, 2, 0, s)?;
            Ok(V::Text(pieces::mid(t, start, n)?.into_owned()))
        }
        "TRIM" => Ok(V::Text(pieces::trimmed(Cow::Owned(text(r)?)).into_owned())),
        "SUBSTITUTE" => {
            let t: Cow<'_, str> = Cow::Owned(text(r)?);
            let old = text_arg(r, need(args, 1, up)?, s)?;
            let new = text_arg(r, need(args, 2, up)?, s)?;
            if old.is_empty() {
                return Ok(V::Text(t.into_owned()));
            }
            let made = match arg(args, 3) {
                None => pieces::substituted(t, &old, &new)?,
                Some(_) => pieces::substituted_at(t, &old, &new, count_arg(r, args, 3, 1, s)?)?,
            };
            Ok(V::Text(made.into_owned()))
        }
        "REPLACE" => {
            let t = text_arg(r, need(args, 0, up)?, s)?;
            let start = count_arg(r, args, 1, 1, s)?;
            let n = count_arg(r, args, 2, 0, s)?;
            let new = text_arg(r, need(args, 3, up)?, s)?;
            Ok(V::Text(pieces::replaced(&t, start, n, &new)?))
        }
        "REPT" => {
            let t = text(r)?;
            let n = count_arg(r, args, 1, 0, s)?;
            let made = pieces::repeated(&t, n)?;
            r.eng().tick_text(made.len())?;
            Ok(V::Text(made))
        }
        "CONCATENATE" => {
            let a = r.scalar(need(args, 0, up)?, s)?;
            let b = r.scalar(need(args, 1, up)?, s)?;
            if matches!((&a, &b), (V::Blank, V::Blank)) {
                return Ok(V::Blank);
            }
            Ok(V::Text(pieces::capped(text_of(&a) + &text_of(&b))?))
        }
        "EXACT" => {
            let a = text_arg(r, need(args, 0, up)?, s)?;
            let b = text_arg(r, need(args, 1, up)?, s)?;
            Ok(V::Bool(a == b))
        }
        "FIND" | "SEARCH" => {
            let find = text_arg(r, need(args, 0, up)?, s)?;
            let within = text_arg(r, need(args, 1, up)?, s)?;
            let fold = up == "SEARCH";
            let start = count_arg(r, args, 2, 1, s)?;
            let w = units(&within);
            let from = usize::try_from(start.saturating_sub(1))
                .ok()
                .filter(|_| start >= 1);
            let mut work = |n| r.eng().tick(n);
            let found = match from {
                None => None,
                Some(st) if fold => wild_position(&w, &units(&find), st, true, &mut work)?,
                Some(st) => position(&w, &units(&find), st, &mut work)?,
            };
            match found {
                Some(i) => Ok(V::Num(i.saturating_add(1) as f64)),
                None => match arg(args, 3) {
                    Some(e) => r.scalar(e, s),
                    None => dax_error(format!("{up}(): the text was not found")),
                },
            }
        }
        "CONTAINSSTRING" | "CONTAINSSTRINGEXACT" => {
            let within = text_arg(r, need(args, 0, up)?, s)?;
            let find = text_arg(r, need(args, 1, up)?, s)?;
            let (w, f) = (units(&within), units(&find));
            let mut work = |n| r.eng().tick(n);
            Ok(V::Bool(if up == "CONTAINSSTRING" {
                wild_position(&w, &f, 0, true, &mut work)?.is_some()
            } else {
                position(&w, &f, 0, &mut work)?.is_some()
            }))
        }
        "UNICHAR" => {
            let n = count_arg(r, args, 0, 0, s)?;
            match u32::try_from(n)
                .ok()
                .and_then(char::from_u32)
                .filter(|c| is_xml(*c))
            {
                Some(c) => Ok(V::Text(c.to_string())),
                None => dax_error("UNICHAR(): not a character code"),
            }
        }
        "UNICODE" => {
            let t = text_arg(r, need(args, 0, up)?, s)?;
            match t.chars().next() {
                Some(c) => Ok(V::Num(f64::from(u32::from(c)))),
                None => dax_error("UNICODE(): the text is empty"),
            }
        }
        "VALUE" => {
            let v = r.scalar(need(args, 0, up)?, s)?;
            match v {
                V::Text(_) => value_of(&v, r.eng().culture(None)?),
                v => value_of(&v, Locale::en_us()),
            }
        }
        "FORMAT" => {
            let v = r.scalar(need(args, 0, up)?, s)?;
            let f = text_arg(r, need(args, 1, up)?, s)?;
            let locale = match arg(args, 2) {
                Some(e) => Some(text_arg(r, e, s)?),
                None => None,
            };
            let loc = r.eng().culture(locale.as_deref())?;
            match format_value(&v, &f, loc) {
                Some(t) => Ok(V::Text(pieces::capped(t)?)),
                None => unsupported(format!("FORMAT() with the format string \"{f}\"")),
            }
        }
        "WEEKDAY" | "WEEKNUM" => {
            let Some(x) = num(&r.scalar(need(args, 0, up)?, s)?)? else {
                return Ok(V::Blank);
            };
            if !x.is_finite() || x.abs() > 3.0e6 {
                return dax_error("date out of range");
            }
            week_part(up, x.floor() as i64, count_arg(r, args, 1, 1, s)?)
        }
        "HOUR" | "MINUTE" | "SECOND" => time_part(up, &r.scalar(need(args, 0, up)?, s)?),
        "TRUNC" | "ROUNDUP" | "ROUNDDOWN" => {
            let v = r.scalar(need(args, 0, up)?, s)?;
            num(&v)?;
            let digits = match arg(args, 1) {
                Some(d) => r.scalar(d, s)?,
                None => V::Blank,
            };
            round_towards(up, &v, &digits)
        }
        "SQRT" => sqrt(&r.scalar(need(args, 0, up)?, s)?),
        "POWER" => {
            let a = r.scalar(need(args, 0, up)?, s)?;
            power(&a, &r.scalar(need(args, 1, up)?, s)?)
        }
        "MOD" => {
            let a = r.scalar(need(args, 0, up)?, s)?;
            let b = r.scalar(need(args, 1, up)?, s)?;
            let whole = r.eng().whole_args(&a, &b, args, s);
            modulo(&a, &b, whole)
        }
        _ => unsupported(format!("{up}() is not evaluated by the preview")),
    }
}

/// `SQRT(v)`.
pub(super) fn sqrt(v: &V) -> Result<V, Fail> {
    match num(v)? {
        None => Ok(V::Blank),
        Some(x) if x < 0.0 => dax_error("SQRT() of a negative number"),
        Some(x) => Ok(V::Num(x.sqrt())),
    }
}

/// `POWER(a, b)`.
pub(super) fn power(a: &V, b: &V) -> Result<V, Fail> {
    let r = num(a)?.unwrap_or(0.0).powf(num(b)?.unwrap_or(0.0));
    // POWER(BLANK(), 2) is blank (Desktop 2.159)
    if a.is_blank() && r == 0.0 {
        return Ok(V::Blank);
    }
    if r.is_finite() {
        Ok(V::Num(r))
    } else {
        dax_error("POWER(): the result is not a number")
    }
}

/// `MOD(a, b)`, of the sign of `b`; `whole`: both as whole numbers ([`super::whole_pair`]).
pub(super) fn modulo(a: &V, b: &V, whole: Option<(i64, i64)>) -> Result<V, Fail> {
    let (x, y) = (num(a)?.unwrap_or(0.0), num(b)?.unwrap_or(0.0));
    if y == 0.0 {
        return dax_error("MOD(): division by zero");
    }
    // n - d * INT(n / d), its page says: every term is blank
    if a.is_blank() {
        return Ok(V::Blank);
    }
    if let Some((x, y)) = whole {
        let (x, y) = (i128::from(x), i128::from(y));
        let r = x.checked_rem(y).unwrap_or(0);
        let over = r != 0 && (r < 0) != (y < 0);
        return Ok(V::whole_result(if over { r.saturating_add(y) } else { r }));
    }
    // (an amount no double holds)
    if let Some(n) = a.units().filter(|n| !currency::is_exact(*n))
        && let Some(by) = super::side_of(b).and_then(currency::Side::wide_units)
        && let Some(r) = n.checked_rem(by)
    {
        let over = r != 0 && (r < 0) != (by < 0);
        return Ok(V::amount(if over { r.saturating_add(by) } else { r }));
    }
    let r = x - y * (x / y).floor();
    // (Currency stays Currency)
    Ok(match a {
        V::Cur(_) | V::Large(_) => currency::wide_from_f64(r).map_or(V::Num(r), V::amount),
        _ => V::Num(r),
    })
}

/// `WEEKDAY(day, kind)` or `WEEKNUM(day, kind)`, as `up` says.
pub(super) fn week_part(up: &str, day: i64, kind: i64) -> Result<V, Fail> {
    if up == "WEEKDAY" {
        let w = weekday0(day);
        return Ok(V::Num(match kind {
            1 => w + 1,
            2 => (w + 6).rem_euclid(7) + 1,
            3 => (w + 6).rem_euclid(7),
            _ => return dax_error("WEEKDAY(): the return type must be 1, 2 or 3"),
        } as f64));
    }
    Ok(V::Num(weeknum(day, kind)? as f64))
}

/// `HOUR(v)`, `MINUTE(v)` or `SECOND(v)`, as `up` says.
pub(super) fn time_part(up: &str, v: &V) -> Result<V, Fail> {
    let Some(x) = num(v)? else {
        return Ok(V::Blank);
    };
    // (of a number, no date: `Moment::of_number`)
    let secs = seconds_into(if matches!(v, V::Date(_)) { x } else { x.abs() });
    Ok(V::Num(match up {
        "HOUR" => secs / 3600,
        "MINUTE" => secs / 60 % 60,
        _ => secs % 60,
    } as f64))
}

/// `TRUNC(v, digits)`, `ROUNDUP(v, digits)` or `ROUNDDOWN(v, digits)`, as `up` says.
pub(super) fn round_towards(up: &str, v: &V, digits: &V) -> Result<V, Fail> {
    let x = num(v)?.unwrap_or(0.0);
    let d = num(digits)?.unwrap_or(0.0);
    if v.is_blank() {
        return Ok(V::Blank);
    }
    let how = if up == "ROUNDUP" { Round::Up } else { Round::Down };
    super::to_places(v, x, d, how)
}

/// `WEEKNUM` return types: 1 (weeks start on Sunday), 2 and 11 (Monday), 12–17 (Tuesday …
/// Sunday), 21 (ISO 8601).
fn weeknum(day: i64, kind: i64) -> Result<i64, Fail> {
    let (y, _, _) = ymd(day);
    if kind == 21 {
        // ISO: the week holding the year's first Thursday is week 1.
        return Ok(bicraft_locale::calendar::iso_week(day));
    }
    let first = match kind {
        1 | 17 => 0,
        2 | 11 => 1,
        12..=16 => kind - 10,
        _ => return dax_error("WEEKNUM(): unsupported return type"),
    };
    let jan1 = super::serial(y, 1, 1);
    let offset = (weekday0(jan1) - first).rem_euclid(7);
    Ok((day - jan1 + offset) / 7 + 1)
}

/// `FORMAT(value, format)` in culture `loc`, a moment to the nearest second; `None` for a format string this does not
/// cover.
pub(super) fn format_value(v: &V, f: &str, loc: &Locale) -> Option<String> {
    let value = match v {
        V::Blank => vb::Value::Blank,
        V::Text(t) => vb::Value::Text(t),
        V::Bool(b) => vb::Value::Bool(*b),
        V::Cur(n) => vb::Value::Number(currency::to_f64(*n)),
        V::Large(n) => vb::Value::Number(currency::wide_to_f64(**n)),
        V::Num(x) => vb::Value::Number(*x),
        V::Whole(n) => vb::Value::Whole(*n),
        V::Date(x) => vb::Value::Date(*x),
    };
    // (as a visual writes it: a deviation of one row has this value)
    if matches!(v, V::Num(x) if x.is_nan()) {
        return Some("NaN".into());
    }
    let value = match value {
        vb::Value::Date(x) if f.trim().is_empty() || vb::writes_moment(f) => {
            vb::Value::Date(to_the_second(x))
        }
        vb::Value::Number(x) if vb::writes_moment(f) => vb::Value::Number(to_the_second(x)),
        other => other,
    };
    vb::format(value, f, loc)
}

#[cfg(test)]
mod tests {
    use super::{Locale, V, format_value, weeknum};

    fn f(v: V, s: &str) -> String {
        format_value(&v, s, Locale::get("en-US")).unwrap_or_else(|| "<none>".into())
    }

    #[test]
    fn number_formats() {
        assert_eq!(f(V::Num(1234.5678), "0.00"), "1234.57");
        assert_eq!(f(V::Num(1234.5678), "#,0.00"), "1,234.57");
        assert_eq!(f(V::Num(1234.5), "#,##0"), "1,235");
        assert_eq!(f(V::Num(0.125), "0.00"), "0.13");
        assert_eq!(f(V::Num(-0.001), "0.00"), "0.00");
        assert_eq!(f(V::Num(0.256), "0.0%"), "25.6%");
        assert_eq!(f(V::Num(-5.0), "0;(0)"), "(5)");
        assert_eq!(f(V::Num(0.0), "0;(0);\"zero\""), "zero");
        assert_eq!(f(V::Num(1234.5), "Currency"), "$1,234.50");
        assert_eq!(f(V::Num(-1234.5), "Currency"), "($1,234.50)");
        // the engine keeps the decimal point of `#.##`
        assert_eq!(f(V::Num(3.0), "#.##"), "3.");
        assert_eq!(f(V::Num(1_500_000.0), "#,0,,\"M\""), "2M");
        assert_eq!(f(V::Blank, "0.00"), "");
        assert_eq!(f(V::Num(12.0), ""), "12");
        assert_eq!(f(V::Cur(12_345), "0.00"), "1.23");
    }

    #[test]
    fn date_formats() {
        // 2024-03-05 14:07:09
        let x = 45_356.0 + (14.0 * 3600.0 + 7.0 * 60.0 + 9.0) / 86_400.0;
        assert_eq!(f(V::Date(x), "yyyy-mm-dd"), "2024-03-05");
        assert_eq!(f(V::Date(x), "yyyy-MM"), "2024-03");
        assert_eq!(f(V::Date(x), "MMMM"), "March");
        assert_eq!(f(V::Date(x), "mmm yy"), "Mar 24");
        assert_eq!(f(V::Date(x), "dddd d"), "Tuesday 5");
        assert_eq!(f(V::Date(x), "hh:mm:ss"), "14:07:09");
        assert_eq!(f(V::Date(x), "h:nn AM/PM"), "2:07 PM");
        assert_eq!(f(V::Date(x), "\"Q\"q yyyy"), "Q1 2024");
        assert_eq!(f(V::Date(x), "Short Date"), "3/5/2024");
        assert_eq!(f(V::Date(x), "Long Date"), "Tuesday, March 5, 2024");
        let fr = Locale::get("fr-FR");
        assert_eq!(
            format_value(&V::Date(x), "Long Date", fr).as_deref(),
            Some("mardi 5 mars 2024")
        );
        assert_eq!(
            format_value(&V::Num(1234.5), "Currency", fr).as_deref(),
            Some("1\u{202f}234,50 €")
        );
    }

    #[test]
    fn weeks() {
        // 2024-01-01 is a Monday.
        let jan1 = 45_292;
        assert_eq!(weeknum(jan1, 1).ok(), Some(1));
        assert_eq!(weeknum(jan1 + 6, 1).ok(), Some(2)); // Sunday the 7th
        assert_eq!(weeknum(jan1 + 6, 2).ok(), Some(1));
        assert_eq!(weeknum(45_291, 21).ok(), Some(52)); // 2023-12-31
    }
}
