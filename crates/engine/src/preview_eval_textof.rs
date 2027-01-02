//! Functions of a column's text whose other arguments are constants ([`TextOf`]), for the conditions
//! read off a column's values (`preview_eval_pred.rs`): each gives what [`Engine::text_function`] gives,
//! for the worker threads, from the text where it is stored. What is looked for is prepared once: a text
//! that is all ASCII is searched as its bytes, another one character by character unless a wildcard is
//! looked for.
//!
//! [`Engine::text_function`]: super::Engine::text_function
//!
//! Role: evaluate text function (fast-path)

use std::borrow::Cow;
use std::cell::Cell;
use std::sync::LazyLock;

use bicraft_vertipaq::TextBlock;

use super::super::Fail;
use super::text::{Pat, fold_unit, has_voicing, pattern, units, wild_position};
use super::{V, num, pieces, text_of};

/// Longest text looked for: a search takes its length times the text's.
const MAX_FIND: usize = 64;

/// The first byte of the characters beyond ASCII that may be found as an ASCII one (`K` the unit, the ideographic space,
/// the full-width forms), and of all those after U+1FFF.
const FOUND_AS_ASCII: u8 = 0xE2;

/// Largest text whose memory a thread keeps for the next one.
const KEPT_UNITS: usize = 1 << 12;

thread_local! {
    /// The characters of the last text searched, whose memory the next one takes.
    static UNITS: Cell<Vec<u16>> = const { Cell::new(Vec::new()) };
}

/// [`fold_unit`] of the first characters, which most texts are made of.
static FOLDED: LazyLock<Vec<u16>> = LazyLock::new(|| (0..0x250).map(|c| fold_unit(c, true)).collect());

/// A character as [`folded`] gives its UTF-16 units: those of a pair are kept.
#[inline]
fn folded_char(table: &[u16], c: char) -> u32 {
    let c = u32::from(c);
    match (table.get(c as usize), u16::try_from(c)) {
        (Some(f), _) => u32::from(*f),
        (None, Ok(unit)) => u32::from(fold_unit(unit, true)),
        (None, Err(_)) => c,
    }
}

fn folded(c: u16) -> u16 {
    match FOLDED.get(usize::from(c)) {
        Some(f) => *f,
        None => fold_unit(c, true),
    }
}

/// A text looked for in many others, as `SEARCH` and `CONTAINSSTRING` (`fold`: of any case and width,
/// with wildcards) or `FIND` and `CONTAINSSTRINGEXACT` look for it.
#[derive(Debug, Clone)]
pub(super) struct Finder {
    /// The parts between the `*`s, their characters folded.
    parts: Vec<Vec<Pat>>,
    /// The bytes of a text of one part without a wildcard, in small letters when folded.
    bytes: Option<Vec<u8>>,
    /// The characters of a text of one part without a wildcard, folded as its units are; empty: none.
    chars: Vec<u32>,
    /// Whether some part holds a character no ASCII text has.
    beyond_ascii: bool,
    fold: bool,
    /// What is looked for, as written: a half-width kana and its voicing mark are looked for as one
    /// character.
    find: Vec<u16>,
    /// The longest run of its characters without a wildcard, folded: a text that has it not does not hold it. Empty: there is
    /// none, or a text may write it otherwise.
    piece: Vec<char>,
    sought: Box<Sought>,
}

/// The first of the longest runs of characters of `parts` without a wildcard, all of them characters.
fn longest_piece(parts: &[Vec<Pat>]) -> Vec<char> {
    let mut best: Vec<char> = Vec::new();
    for run in parts.iter().flat_map(|p| p.split(|p| *p == Pat::One)) {
        let units = run.iter().filter_map(|p| match p {
            Pat::Unit(c) => Some(*c),
            _ => None,
        });
        // (a wildcard may take half a pair)
        let chars: Result<Vec<char>, _> = char::decode_utf16(units).collect();
        if let Ok(chars) = chars
            && chars.len() > best.len()
        {
            best = chars;
        }
    }
    best
}

#[path = "preview_eval_sought.rs"]
mod sought;
use sought::Sought;

impl Finder {
    /// `None`: a text too long to be looked for without counting the work.
    pub(super) fn new(find: &str, fold: bool) -> Option<Finder> {
        let find = units(find);
        if find.len() > MAX_FIND {
            return None;
        }
        let written = find.clone();
        let all: Vec<Pat> = if fold {
            let one = |p| match p {
                Pat::Unit(c) => Pat::Unit(folded(c)),
                other => other,
            };
            pattern(&find).into_iter().map(one).collect()
        } else {
            find.into_iter().map(Pat::Unit).collect()
        };
        let byte = |p: &Pat| match p {
            Pat::Unit(c) => u8::try_from(*c).ok().filter(u8::is_ascii),
            _ => None,
        };
        let unit = |p: &Pat| match p {
            Pat::Unit(c) => Some(*c),
            _ => None,
        };
        let plain: Option<Vec<u16>> = all.iter().map(unit).collect();
        let chars = char::decode_utf16(plain.unwrap_or_default()).map(|c| c.ok().map(u32::from));
        let parts: Vec<Vec<Pat>> = all.split(|p| *p == Pat::Any).map(<[Pat]>::to_vec).collect();
        let piece = match fold && has_voicing(&written) {
            true => Vec::new(),
            false => longest_piece(&parts),
        };
        Some(Finder {
            piece,
            sought: Box::default(),
            chars: chars.collect::<Option<_>>().unwrap_or_default(),
            bytes: all.iter().map(byte).collect(),
            beyond_ascii: all.iter().any(|p| matches!(p, Pat::Unit(c) if *c > 0x7f)),
            parts,
            fold,
            find: written,
        })
    }

    /// The position (from 0, in UTF-16 units) from which it is in `within`, not before `start`.
    pub(super) fn position(&self, within: &str, start: usize) -> Option<usize> {
        if within.is_ascii() {
            if self.beyond_ascii {
                return None;
            }
            if let Some(find) = &self.bytes {
                return self.byte_position(within.as_bytes(), find, start);
            }
        }
        // a half-width kana and its voicing mark: rare, and searched as one character
        if self.fold && (has_voicing(&self.find) || within.contains(['\u{FF9E}', '\u{FF9F}'])) {
            let at = wild_position(&units(within), &self.find, start, true, &mut |_| Ok(()));
            return at.ok().flatten();
        }
        if let Some(find) = &self.bytes
            && within.bytes().fold(true, |plain, b| plain & (b < FOUND_AS_ASCII))
        {
            // (each character but ASCII ones is two bytes and one unit)
            let units = |bytes: &[u8]| bytes.iter().filter(|b| **b & 0xC0 != 0x80).count();
            let from = match start {
                0 => 0,
                _ => match within.char_indices().nth(start) {
                    Some((from, _)) => from,
                    None if units(within.as_bytes()) == start => within.len(),
                    None => return None,
                },
            };
            let at = self.byte_position(within.as_bytes(), find, from)?;
            return within.as_bytes().get(..at).map(units);
        }
        if let Some((first, rest)) = self.chars.split_first() {
            return match self.fold {
                true => {
                    let table = FOLDED.as_slice();
                    char_position(within, *first, rest, start, |c| folded_char(table, c))
                }
                false => char_position(within, *first, rest, start, u32::from),
            };
        }
        let mut text = UNITS.try_with(Cell::take).unwrap_or_default();
        text.clear();
        if self.fold {
            text.extend(within.encode_utf16().map(folded));
        } else {
            text.extend(within.encode_utf16());
        }
        let at = self.unit_position(&text, start);
        if text.capacity() <= KEPT_UNITS {
            let _ = UNITS.try_with(|t| t.set(text));
        }
        at
    }

    /// The one ASCII character it is, and its other case where that is the same; `None`: something else.
    pub(super) fn one(&self) -> Option<(u8, Option<u8>)> {
        let [c] = self.bytes.as_deref()? else {
            return None;
        };
        let other = (self.fold && c.is_ascii_alphabetic()).then(|| c.to_ascii_uppercase());
        Some((*c, other))
    }

    /// Whether [`Finder::in_texts`] looks for it.
    pub(super) fn is_sought(&self) -> bool {
        !self.piece.is_empty()
    }

    /// Whether it is in a text or not whichever way the letters of the text are written, small or capital.
    pub(super) fn in_any_case(&self) -> bool {
        self.fold || !self.piece.iter().any(char::is_ascii_alphabetic)
    }

    /// The characters it is made of, folded, without its wildcards; `None`: some are halves of one, or the case of a letter counts.
    pub(super) fn letters(&self) -> Option<Vec<char>> {
        let mut all = Vec::new();
        for run in self.parts.iter().flat_map(|p| p.split(|p| *p == Pat::One)) {
            let units = run.iter().filter_map(|p| match p {
                Pat::Unit(c) => Some(*c),
                _ => None,
            });
            for c in char::decode_utf16(units) {
                all.push(c.ok()?);
            }
        }
        let caseless = |c: &char| c.is_ascii() && !c.is_ascii_alphabetic();
        (self.fold || all.iter().all(caseless)).then_some(all)
    }

    /// `mark` of each text of `block` that holds it, by its place. They are searched at once by their bytes: which text an
    /// occurrence is in matters where there is one. `false`, and nothing is marked: they are to be searched one by one.
    pub(super) fn in_texts(&self, block: TextBlock<'_>, mark: impl FnMut(usize)) -> bool {
        let whole = |t: &str| self.position(t, 0).is_some();
        let whole: Option<&dyn Fn(&str) -> bool> = match self.chars.is_empty() {
            // (a part of what has wildcards)
            true => Some(&whole),
            false => None,
        };
        self.is_sought() && self.sought.in_texts(&self.piece, self.fold, block, whole, mark)
    }

    fn byte_position(&self, within: &[u8], find: &[u8], start: usize) -> Option<usize> {
        let rest = within.get(start..)?;
        let Some(first) = find.first() else {
            return Some(start);
        };
        let last = rest.len().checked_sub(find.len())?;
        let same = |at: &usize| {
            let end = at.saturating_add(find.len());
            rest.get(*at..end).is_some_and(|w| match self.fold {
                true => w.eq_ignore_ascii_case(find),
                false => w == find,
            })
        };
        let starts = rest.get(..=last)?;
        let at = match self.fold {
            true => memchr::memchr2_iter(*first, first.to_ascii_uppercase(), starts).find(same),
            false => memchr::memchr_iter(*first, starts).find(same),
        };
        at.map(|at| at.saturating_add(start))
    }

    /// [`Finder::position`] in a text whose characters are folded: the first part from `start` on, each
    /// other one anywhere after the one before it (`wild_position`).
    fn unit_position(&self, within: &[u16], start: usize) -> Option<usize> {
        if start > within.len() {
            return None;
        }
        let (mut at, mut from) = (None, start);
        for part in &self.parts {
            let found = part_from(within, part, from)?;
            at = at.or(Some(found));
            from = found.saturating_add(part.len());
        }
        at
    }
}

/// The position (from 0, in UTF-16 units), not before `start`, from which the characters of `within`, each
/// as `of` gives it, are `first` then `rest`.
fn char_position(
    within: &str,
    first: u32,
    rest: &[u32],
    start: usize,
    of: impl Fn(char) -> u32,
) -> Option<usize> {
    let mut at = 0usize;
    let mut left = within.chars();
    while let Some(c) = left.next() {
        if of(c) == first && at >= start {
            let mut next = left.clone();
            if rest.iter().all(|r| next.next().is_some_and(|c| of(c) == *r)) {
                return Some(at);
            }
        }
        at = at.saturating_add(c.len_utf16());
    }
    None
}

/// The first position of `part` in `within` from `from` on (`from` itself for an empty one).
fn part_from(within: &[u16], part: &[Pat], from: usize) -> Option<usize> {
    if part.is_empty() {
        return Some(from);
    }
    let rest = within.get(from..)?;
    let same = |(c, p): (&u16, &Pat)| match p {
        Pat::Unit(x) => c == x,
        Pat::One => true,
        Pat::Any => false,
    };
    let at = rest
        .windows(part.len())
        .position(|w| w.iter().zip(part).all(same))?;
    Some(from.saturating_add(at))
}

/// A function of a text whose other arguments are constants, as [`Engine::text_function`] computes
/// it, for the worker threads.
///
/// [`Engine::text_function`]: super::Engine::text_function
#[derive(Debug, Clone)]
pub(super) enum TextOf {
    /// `CONTAINSSTRING` or `CONTAINSSTRINGEXACT`.
    Contains(Finder),
    /// `SEARCH` or `FIND`: from which position (`None`: one before the text), and the value of a text
    /// that does not hold it (`None`: an error).
    Position(Finder, Option<usize>, Option<V>),
    Left(usize),
    Right(usize),
    /// `MID`: from which position, how many characters.
    Mid(usize, usize),
    Len,
    Upper,
    Lower,
}

/// The number of characters `v` gives, or a position; `None`: left to the evaluator.
fn count(v: &V) -> Option<i64> {
    let x = num(v).ok()?.unwrap_or(0.0);
    (x.is_finite() && x.abs() <= 1.0e9).then_some(x.trunc() as i64)
}

/// [`count`] of `LEFT`, `RIGHT` and `MID` ([`pieces::nearest`]).
fn nearest(v: &V) -> Option<i64> {
    let x = num(v).ok()?.unwrap_or(0.0);
    (x.is_finite() && x.abs() <= 1.0e9).then_some(pieces::nearest(x) as i64)
}

impl TextOf {
    /// The position in the arguments of `up` of the text it reads, when the others may be constants.
    pub(super) fn text_at(up: &str, args: usize) -> Option<usize> {
        match (up, args) {
            ("CONTAINSSTRING" | "CONTAINSSTRINGEXACT", 2)
            | ("LEFT" | "RIGHT", 1 | 2)
            | ("MID", 3)
            | ("LEN" | "UPPER" | "LOWER", 1) => Some(0),
            ("SEARCH" | "FIND", 2..=4) => Some(1),
            _ => None,
        }
    }

    /// `up` with the constants `with`, one for each argument (`None` where the text is, or one left out);
    /// `None`: left to the evaluator.
    pub(super) fn new(up: &str, with: &[Option<V>]) -> Option<TextOf> {
        let at = |i: usize| with.get(i).and_then(Option::as_ref);
        let size = |v: Option<&V>| v.map_or(Some(1), nearest).and_then(|n| usize::try_from(n).ok());
        Some(match up {
            "CONTAINSSTRING" => TextOf::Contains(Finder::new(&text_of(at(1)?), true)?),
            "CONTAINSSTRINGEXACT" => TextOf::Contains(Finder::new(&text_of(at(1)?), false)?),
            "SEARCH" | "FIND" => {
                let find = Finder::new(&text_of(at(0)?), up == "SEARCH")?;
                let start = at(2).map_or(Some(1), count)?;
                let start = start.checked_sub(1).and_then(|s| usize::try_from(s).ok());
                TextOf::Position(find, start, at(3).cloned())
            }
            "LEFT" => TextOf::Left(size(at(1))?),
            "RIGHT" => TextOf::Right(size(at(1))?),
            "MID" => {
                let from = nearest(at(1)?)?.checked_sub(1)?;
                TextOf::Mid(
                    usize::try_from(from).ok()?,
                    usize::try_from(nearest(at(2)?)?).ok()?,
                )
            }
            "LEN" => TextOf::Len,
            "UPPER" => TextOf::Upper,
            "LOWER" => TextOf::Lower,
            _ => return None,
        })
    }

    /// The function of the value `v`.
    pub(super) fn of(&self, v: &V) -> Result<V, Fail> {
        match (self, v) {
            (_, V::Text(t)) => self.of_text(t),
            (TextOf::Contains(_) | TextOf::Position(..), _) => self.of_text(&text_of(v)),
            (_, V::Blank) => Ok(V::Blank),
            _ => self.of_text(&text_of(v)),
        }
    }

    /// The function of the text `t`.
    pub(super) fn of_text(&self, t: &str) -> Result<V, Fail> {
        let part = |from: usize, to: usize| pieces::part(Cow::Borrowed(t), from, to).into_owned();
        Ok(match self {
            TextOf::Contains(find) => V::Bool(find.position(t, 0).is_some()),
            TextOf::Position(find, start, other) => {
                match (start.and_then(|s| find.position(t, s)), other) {
                    (Some(at), _) => V::Num(at.saturating_add(1) as f64),
                    (None, Some(v)) => v.clone(),
                    // (the evaluator says so)
                    (None, None) => return super::internal(),
                }
            }
            TextOf::Left(n) => V::Text(part(0, *n)),
            TextOf::Right(n) => {
                let len = pieces::length(t);
                V::Text(part(len.saturating_sub(*n), len))
            }
            TextOf::Mid(from, n) => V::Text(part(*from, from.saturating_add(*n))),
            TextOf::Len => V::Num(pieces::length(t) as f64),
            TextOf::Upper => V::Text(pieces::cased(true, t)),
            TextOf::Lower => V::Text(pieces::cased(false, t)),
        })
    }
}

#[cfg(test)]
#[path = "preview_eval_textof_tests.rs"]
mod tests;
