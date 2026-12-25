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

use bicraft_dax::ast::Expr;
use bicraft_locale::{Locale, parse, vb};

use super::super::Fail;
use super::super::whole::Round;
use super::{Engine, Scope, V, arg, currency, dax_error, need, num, text_of, unsupported, ymd};

/// Longest text a function builds.
pub(super) const MAX_TEXT: usize = 1 << 20;

/// Longest text `REPT` gives, in characters.
const MAX_REPEATED: usize = 32_767;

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

fn capped(s: String) -> Result<V, Fail> {
    if s.len() > MAX_TEXT {
        return dax_error(format!("a text value longer than {MAX_TEXT} bytes"));
    }
    Ok(V::Text(s))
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

/// A character as `SEARCH` compares it: of any case, width and kana. (A half-width voiced kana is two
/// characters, its full-width one: they are not matched.)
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

/// Seconds of the day of a date/time serial, rounded to the second.
fn seconds_of_day(x: f64) -> i64 {
    let frac = x - x.floor();
    ((frac * 86_400.0).round() as i64).clamp(0, 86_399)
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

    fn text_arg(&mut self, e: &Expr, s: &Scope) -> Result<String, Fail> {
        let t = text_of(&self.scalar(e, s)?);
        self.tick_text(t.len())?;
        Ok(t)
    }

    fn count_arg(&mut self, args: &[Option<Expr>], i: usize, default: i64, s: &Scope) -> Result<i64, Fail> {
        let Some(e) = arg(args, i) else {
            return Ok(default);
        };
        let x = num(&self.scalar(e, s)?)?.unwrap_or(0.0);
        if !x.is_finite() || x.abs() > 1.0e9 {
            return dax_error("a number out of range");
        }
        Ok(x.trunc() as i64)
    }

    /// Evaluates a function [`handles`] accepts.
    pub(super) fn text_function(&mut self, up: &str, args: &[Option<Expr>], s: &Scope) -> Result<V, Fail> {
        // A blank text gives blank, not "" (Desktop 2.158); "" stays "".
        let mut first = None;
        if matches!(
            up,
            "UPPER" | "LOWER" | "LEN" | "LEFT" | "RIGHT" | "MID" | "TRIM" | "SUBSTITUTE" | "REPT"
        ) && let Some(e) = arg(args, 0)
        {
            match self.scalar(e, s)? {
                V::Blank => return Ok(V::Blank),
                v => first = Some(v),
            }
        }
        // (evaluated once: functions of functions would take twice as long at each level)
        let mut text = |eng: &mut Self| match first.take() {
            Some(v) => {
                let t = text_of(&v);
                eng.tick_text(t.len())?;
                Ok(t)
            }
            None => eng.text_arg(need(args, 0, up)?, s),
        };
        match up {
            "UPPER" | "LOWER" => {
                let t = text(self)?;
                Ok(V::Text(if up == "UPPER" {
                    t.to_uppercase()
                } else {
                    t.to_lowercase()
                }))
            }
            "LEN" => {
                let t = text(self)?;
                Ok(V::Num(t.encode_utf16().count() as f64))
            }
            "LEFT" | "RIGHT" => {
                let t = units(&text(self)?);
                let n = self.count_arg(args, 1, 1, s)?;
                let Ok(n) = usize::try_from(n) else {
                    return dax_error(format!("{up}(): the number of characters must not be negative"));
                };
                let n = n.min(t.len());
                let part = if up == "LEFT" {
                    t.get(..n)
                } else {
                    t.get(t.len().saturating_sub(n)..)
                };
                Ok(V::Text(from_units(part.unwrap_or(&[]))))
            }
            "MID" => {
                let t = units(&text(self)?);
                let start = self.count_arg(args, 1, 1, s)?;
                let n = self.count_arg(args, 2, 0, s)?;
                if start < 1 || n < 0 {
                    return dax_error("MID(): the start must be at least 1 and the length not negative");
                }
                let from = usize::try_from(start.saturating_sub(1))
                    .unwrap_or(usize::MAX)
                    .min(t.len());
                let to = from.saturating_add(usize::try_from(n).unwrap_or(0)).min(t.len());
                Ok(V::Text(from_units(t.get(from..to).unwrap_or(&[]))))
            }
            "TRIM" => {
                let t = text(self)?;
                Ok(V::Text(
                    t.split(' ')
                        .filter(|w| !w.is_empty())
                        .collect::<Vec<_>>()
                        .join(" "),
                ))
            }
            "SUBSTITUTE" => {
                let t = text(self)?;
                let old = self.text_arg(need(args, 1, up)?, s)?;
                let new = self.text_arg(need(args, 2, up)?, s)?;
                if old.is_empty() {
                    return Ok(V::Text(t));
                }
                match arg(args, 3) {
                    None => {
                        // checked before it is made: each instance may bring a text as long
                        let n = t.matches(&old).count();
                        let len = t
                            .len()
                            .saturating_sub(n.saturating_mul(old.len()))
                            .saturating_add(n.saturating_mul(new.len()));
                        if len > MAX_TEXT {
                            return dax_error(format!("a text value longer than {MAX_TEXT} bytes"));
                        }
                        Ok(V::Text(t.replace(&old, &new)))
                    }
                    Some(_) => {
                        let k = self.count_arg(args, 3, 1, s)?;
                        if k < 1 {
                            return dax_error("SUBSTITUTE(): the instance must be at least 1");
                        }
                        let Some((at, _)) = t.match_indices(&old).nth(usize::try_from(k - 1).unwrap_or(0))
                        else {
                            return Ok(V::Text(t));
                        };
                        let mut out = String::with_capacity(t.len());
                        out.push_str(t.get(..at).unwrap_or(""));
                        out.push_str(&new);
                        out.push_str(t.get(at.saturating_add(old.len())..).unwrap_or(""));
                        capped(out)
                    }
                }
            }
            "REPLACE" => {
                let t = units(&self.text_arg(need(args, 0, up)?, s)?);
                let start = self.count_arg(args, 1, 1, s)?;
                let n = self.count_arg(args, 2, 0, s)?;
                let new = units(&self.text_arg(need(args, 3, up)?, s)?);
                if start < 1 || n < 0 {
                    return dax_error("REPLACE(): the start must be at least 1 and the length not negative");
                }
                let from = usize::try_from(start - 1).unwrap_or(usize::MAX).min(t.len());
                let to = from.saturating_add(usize::try_from(n).unwrap_or(0)).min(t.len());
                let mut out: Vec<u16> = t.get(..from).unwrap_or(&[]).to_vec();
                out.extend_from_slice(&new);
                out.extend_from_slice(t.get(to..).unwrap_or(&[]));
                capped(from_units(&out))
            }
            "REPT" => {
                let t = text(self)?;
                let n = self.count_arg(args, 1, 0, s)?;
                let Ok(n) = usize::try_from(n) else {
                    return dax_error("REPT(): the count must not be negative");
                };
                if n == 0 {
                    return Ok(V::Blank);
                }
                if t.encode_utf16().count().saturating_mul(n) > MAX_REPEATED {
                    return dax_error(format!("REPT(): a text longer than {MAX_REPEATED} characters"));
                }
                self.tick_text(t.len().saturating_mul(n))?;
                Ok(V::Text(t.repeat(n)))
            }
            "CONCATENATE" => {
                let a = self.scalar(need(args, 0, up)?, s)?;
                let b = self.scalar(need(args, 1, up)?, s)?;
                if matches!((&a, &b), (V::Blank, V::Blank)) {
                    return Ok(V::Blank);
                }
                capped(text_of(&a) + &text_of(&b))
            }
            "EXACT" => {
                let a = self.text_arg(need(args, 0, up)?, s)?;
                let b = self.text_arg(need(args, 1, up)?, s)?;
                Ok(V::Bool(a == b))
            }
            "FIND" | "SEARCH" => {
                let find = self.text_arg(need(args, 0, up)?, s)?;
                let within = self.text_arg(need(args, 1, up)?, s)?;
                let fold = up == "SEARCH";
                let start = self.count_arg(args, 2, 1, s)?;
                let w = units(&within);
                let from = usize::try_from(start.saturating_sub(1))
                    .ok()
                    .filter(|_| start >= 1);
                let mut work = |n| self.tick(n);
                let found = match from {
                    None => None,
                    Some(st) if fold => wild_position(&w, &units(&find), st, true, &mut work)?,
                    Some(st) => position(&w, &units(&find), st, &mut work)?,
                };
                match found {
                    Some(i) => Ok(V::Num(i.saturating_add(1) as f64)),
                    None => match arg(args, 3) {
                        Some(e) => self.scalar(e, s),
                        None => dax_error(format!("{up}(): the text was not found")),
                    },
                }
            }
            "CONTAINSSTRING" | "CONTAINSSTRINGEXACT" => {
                let within = self.text_arg(need(args, 0, up)?, s)?;
                let find = self.text_arg(need(args, 1, up)?, s)?;
                let (w, f) = (units(&within), units(&find));
                let mut work = |n| self.tick(n);
                Ok(V::Bool(if up == "CONTAINSSTRING" {
                    wild_position(&w, &f, 0, true, &mut work)?.is_some()
                } else {
                    position(&w, &f, 0, &mut work)?.is_some()
                }))
            }
            "UNICHAR" => {
                let n = self.count_arg(args, 0, 0, s)?;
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
                let t = self.text_arg(need(args, 0, up)?, s)?;
                match t.chars().next() {
                    Some(c) => Ok(V::Num(f64::from(u32::from(c)))),
                    None => dax_error("UNICODE(): the text is empty"),
                }
            }
            "VALUE" => {
                let v = self.scalar(need(args, 0, up)?, s)?;
                match v {
                    V::Text(_) => value_of(&v, self.culture(None)?),
                    v => value_of(&v, Locale::en_us()),
                }
            }
            "FORMAT" => {
                let v = self.scalar(need(args, 0, up)?, s)?;
                let f = self.text_arg(need(args, 1, up)?, s)?;
                let locale = match arg(args, 2) {
                    Some(e) => Some(self.text_arg(e, s)?),
                    None => None,
                };
                let loc = self.culture(locale.as_deref())?;
                match format_value(&v, &f, loc) {
                    Some(t) => capped(t),
                    None => unsupported(format!("FORMAT() with the format string \"{f}\"")),
                }
            }
            "WEEKDAY" | "WEEKNUM" => {
                let Some(x) = num(&self.scalar(need(args, 0, up)?, s)?)? else {
                    return Ok(V::Blank);
                };
                if !x.is_finite() || x.abs() > 3.0e6 {
                    return dax_error("date out of range");
                }
                let day = x.floor() as i64;
                let kind = self.count_arg(args, 1, 1, s)?;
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
            "HOUR" | "MINUTE" | "SECOND" => time_part(up, &self.scalar(need(args, 0, up)?, s)?),
            "TRUNC" | "ROUNDUP" | "ROUNDDOWN" => {
                let v = self.scalar(need(args, 0, up)?, s)?;
                num(&v)?;
                let digits = match arg(args, 1) {
                    Some(d) => self.scalar(d, s)?,
                    None => V::Blank,
                };
                round_towards(up, &v, &digits)
            }
            "SQRT" => sqrt(&self.scalar(need(args, 0, up)?, s)?),
            "POWER" => {
                let a = self.scalar(need(args, 0, up)?, s)?;
                power(&a, &self.scalar(need(args, 1, up)?, s)?)
            }
            "MOD" => {
                let a = self.scalar(need(args, 0, up)?, s)?;
                let b = self.scalar(need(args, 1, up)?, s)?;
                let whole = self.whole_args(&a, &b, args, s);
                modulo(&a, &b, whole)
            }
            _ => unsupported(format!("{up}() is not evaluated by the preview")),
        }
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
    let r = x - y * (x / y).floor();
    // (Currency stays Currency)
    Ok(match a {
        V::Cur(_) => currency::from_f64(r).map_or(V::Num(r), V::Cur),
        _ => V::Num(r),
    })
}

/// `HOUR(v)`, `MINUTE(v)` or `SECOND(v)`, as `up` says.
pub(super) fn time_part(up: &str, v: &V) -> Result<V, Fail> {
    let Some(x) = num(v)? else {
        return Ok(V::Blank);
    };
    let secs = seconds_of_day(x);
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

/// `FORMAT(value, format)` in culture `loc`; `None` for a format string this does not cover.
pub(super) fn format_value(v: &V, f: &str, loc: &Locale) -> Option<String> {
    let value = match v {
        V::Blank => vb::Value::Blank,
        V::Text(t) => vb::Value::Text(t),
        V::Bool(b) => vb::Value::Bool(*b),
        V::Cur(n) => vb::Value::Number(currency::to_f64(*n)),
        V::Num(x) => vb::Value::Number(*x),
        V::Whole(n) => vb::Value::Whole(*n),
        V::Date(x) => vb::Value::Date(*x),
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
