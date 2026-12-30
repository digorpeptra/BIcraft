//! What a [`Finder`] looks for, searched in the bytes of many texts at once. A character is met under a few
//! spellings: its two cases, its full-width form, a kana of either kind. A few characters of the piece that follow one
//! another then have few spellings in UTF-8 together, which are looked for all at once, many bytes at a time,
//! whatever the letters around are; what surrounds one that is met is read character by character.
//!
//! [`Finder`]: super::Finder
//!
//! Role: find text (fast-path)

use std::sync::{LazyLock, OnceLock};

use aho_corasick::packed::{Config, MatchKind, Searcher};
use bicraft_scan::pool::Once as _;
use bicraft_vertipaq::TextBlock;
use memchr::memmem;

use super::super::text::fold_unit;
use super::{FOLDED, folded_char};

/// Most spellings looked for at once.
const MOST: usize = 64;

/// Most characters of the piece they are of: more tell nothing more apart.
const LONG: usize = 4;

/// Bytes of the first texts that tell which characters are rare.
const SAMPLED: usize = 1 << 12;

/// Texts after the one something was met in that are looked at one by one before the others are shared in two.
const NEXT: usize = 8;

/// The characters beyond ASCII that are found as another one, or as which another one is, by what they are found
/// as, in order.
static ALIKE: LazyLock<Vec<(u16, u16)>> = LazyLock::new(|| {
    let mut all: Vec<(u16, u16)> = (0x80..=u16::MAX)
        .filter_map(|c| Some((fold_unit(c, true), c)).filter(|(as_found, c)| as_found != c))
        .collect();
    all.sort_unstable();
    all
});

/// The spellings of the character `c`, which is as a search finds it; `wide`: those beyond ASCII too.
fn spellings(c: char, wide: bool) -> Vec<char> {
    let mut all = Vec::with_capacity(4);
    // (one that is itself found as another is never what a text's is found as)
    if (wide || c.is_ascii()) && folded_char(FOLDED.as_slice(), c) == u32::from(c) {
        all.push(c);
    }
    if c.is_ascii_lowercase() {
        all.push(c.to_ascii_uppercase());
    }
    if let (true, Ok(unit)) = (wide, u16::try_from(u32::from(c))) {
        let from = ALIKE.partition_point(|(as_found, _)| *as_found < unit);
        let same = ALIKE
            .iter()
            .skip(from)
            .take_while(|(as_found, _)| *as_found == unit);
        all.extend(same.filter_map(|(_, c)| char::from_u32(u32::from(*c))));
    }
    all
}

/// What looks for the spellings of some characters.
#[derive(Clone)]
enum How {
    One(Box<memmem::Finder<'static>>),
    Many(Box<Searcher>),
    /// The first bytes of the spellings, where the processor has nothing for many.
    Starts(Vec<Vec<u8>>, u8, u8, u8),
    /// None can be there.
    Never,
}

impl How {
    /// `None`: they start in too many ways.
    fn of(all: Vec<String>) -> Option<How> {
        match all.as_slice() {
            [] => return Some(How::Never),
            [one] => {
                return Some(How::One(Box::new(
                    memmem::Finder::new(one.as_bytes()).into_owned(),
                )));
            }
            _ => {}
        }
        let mut starts: Vec<u8> = all.iter().filter_map(|s| s.bytes().next()).collect();
        starts.sort_unstable();
        starts.dedup();
        // (one byte is met too often for what starts and ends a look at many, unless there is nothing else)
        if starts.len() > 3 || all.iter().all(|s| s.len() > 1) {
            let mut many = Config::new().match_kind(MatchKind::LeftmostFirst).builder();
            many.extend(all.iter());
            if let Some(many) = many.build() {
                return Some(How::Many(Box::new(many)));
            }
        }
        let (a, b, c) = match *starts.as_slice() {
            [a] => (a, a, a),
            [a, b] => (a, b, b),
            [a, b, c] => (a, b, c),
            _ => return None,
        };
        let all = all.into_iter().map(String::into_bytes).collect();
        Some(How::Starts(all, a, b, c))
    }

    /// Where the first one from `from` on is, and its length.
    #[inline]
    fn next(&self, all: &[u8], from: usize) -> Option<(usize, usize)> {
        let rest = all.get(from..)?;
        let (at, len) = match self {
            How::Never => return None,
            How::One(one) => (one.find(rest)?, one.needle().len()),
            How::Many(many) => {
                let m = many.find(rest)?;
                (m.start(), m.end().saturating_sub(m.start()))
            }
            How::Starts(each, a, b, c) => memchr::memchr3_iter(*a, *b, *c, rest).find_map(|at| {
                let here = rest.get(at..)?;
                let one = each.iter().find(|s| here.starts_with(s))?;
                Some((at, one.len()))
            })?,
        };
        Some((at.saturating_add(from), len))
    }
}

/// Some characters of the piece, one after the other: how many come before them, how many they are, and what
/// looks for them.
#[derive(Clone)]
struct Window {
    before: usize,
    chars: usize,
    how: How,
}

impl Window {
    /// The characters of `piece` that tell the most, by how often they are met in `some`; `None`: a piece of
    /// nothing, or characters of too many spellings.
    fn of(piece: &[char], fold: bool, wide: bool, some: &[u8]) -> Option<Window> {
        let each: Vec<Vec<char>> = piece
            .iter()
            .map(|c| match fold {
                true => spellings(*c, wide),
                false if wide || c.is_ascii() => vec![*c],
                false => Vec::new(),
            })
            .collect();
        if each.iter().any(Vec::is_empty) {
            let how = How::Never;
            return (!piece.is_empty()).then_some(Window {
                before: 0,
                chars: 1,
                how,
            });
        }
        if each.iter().all(|s| s.len() == 1) {
            // (the whole piece: what looks for one text chooses its bytes itself)
            let how = How::of(vec![piece.iter().collect()])?;
            return (!piece.is_empty()).then_some(Window {
                before: 0,
                chars: piece.len(),
                how,
            });
        }
        let met = |spelt: &Vec<char>| -> f64 {
            let count = |c: &char| {
                let mut bytes = [0u8; 4];
                // (the last byte tells the letters of an alphabet apart)
                let last = c.encode_utf8(&mut bytes).bytes().next_back().unwrap_or(0);
                memchr::memchr_iter(last, some).count()
            };
            let all: usize = spelt.iter().map(count).sum();
            (all as f64 + 0.5) / (some.len() as f64 + 1.0)
        };
        let often: Vec<f64> = each.iter().map(met).collect();
        let mut best: Option<(f64, usize, usize)> = None;
        for before in 0..each.len() {
            let (mut ways, mut share) = (1usize, 1.0f64);
            for (n, (spelt, often)) in each.iter().zip(&often).skip(before).take(LONG).enumerate() {
                ways = ways.saturating_mul(spelt.len());
                share *= often;
                if ways > MOST {
                    break;
                }
                if best.is_none_or(|(least, ..)| share < least) {
                    best = Some((share, before, n.saturating_add(1)));
                }
            }
        }
        let (_, before, chars) = best?;
        let mut all = vec![String::new()];
        for spelt in each.iter().skip(before).take(chars) {
            let longer = |s: &String| -> Vec<String> { spelt.iter().map(|c| format!("{s}{c}")).collect() };
            all = all.iter().flat_map(longer).collect();
        }
        let how = How::of(all)?;
        Some(Window { before, chars, how })
    }
}

/// What is looked for by bytes, made from the first texts searched.
#[derive(Clone, Default)]
pub(super) struct Sought {
    ascii: OnceLock<Option<Window>>,
    wide: OnceLock<Option<Window>>,
}

/// (what it has made says nothing of what is looked for, whose text may name a condition)
impl std::fmt::Debug for Sought {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sought")
    }
}

impl Sought {
    /// `mark` of each text of `block` that holds `piece`, by its place, once each, in order; `whole` says of a text that
    /// holds a part of what is looked for whether it holds the rest too (`None`: `piece` is all of it). `false`, and
    /// nothing is marked: it is not looked for so.
    pub(super) fn in_texts(
        &self,
        piece: &[char],
        fold: bool,
        block: TextBlock<'_>,
        whole: Option<&dyn Fn(&str) -> bool>,
        mut mark: impl FnMut(usize),
    ) -> bool {
        let TextBlock {
            all,
            ends,
            start,
            gap,
        } = block;
        let last = ends.last().map_or(start, |e| *e);
        let Some(bytes) = all.get(..last as usize) else {
            return false;
        };
        let part = |from: usize, to: usize| std::str::from_utf8(bytes.get(from..to)?).ok();
        let from = start as usize;
        let Some(texts) = bytes.get(from..) else {
            return ends.is_empty();
        };
        let ascii = texts.is_ascii();
        // (a half-width voicing mark makes one character with the one before it)
        if fold
            && !ascii
            && ["\u{FF9E}", "\u{FF9F}"]
                .iter()
                .any(|m| memmem::find(texts, m.as_bytes()).is_some())
        {
            return false;
        }
        let some = texts.get(..texts.len().min(SAMPLED)).unwrap_or(texts);
        let slot = if ascii { &self.ascii } else { &self.wide };
        let Some(window) = slot.once(|| Window::of(piece, fold, !ascii, some)) else {
            return false;
        };
        let end_of = |k: usize| ends.get(k).map(|e| *e as usize);
        let start_of = |k: usize| match k.checked_sub(1) {
            Some(before) => end_of(before),
            None => Some(from),
        };
        let is_all = whole.is_none() && window.chars == piece.len();
        let (before, after) = (
            piece.get(..window.before).unwrap_or(&[]),
            piece
                .get(window.before.saturating_add(window.chars)..)
                .unwrap_or(&[]),
        );
        let table = FOLDED.as_slice();
        let same = |c: Option<char>, p: &char| match (c, fold) {
            (Some(c), true) => folded_char(table, c) == u32::from(*p),
            (c, _) => c == Some(*p),
        };
        let (mut at, mut text) = (from, 0usize);
        while let Some((met, len)) = window.how.next(bytes, at) {
            // the text it starts in: the first one that ends after it
            let near = ends.get(text..).unwrap_or(&[]).iter().take(NEXT);
            text = match near.enumerate().find(|(_, e)| **e as usize > met) {
                Some((k, _)) => text.saturating_add(k),
                None => {
                    let left = ends.get(text..).unwrap_or(&[]);
                    text.saturating_add(left.partition_point(|e| *e as usize <= met))
                }
            };
            let (Some(first), Some(end)) = (start_of(text), end_of(text)) else {
                break;
            };
            let (first, past) = (first.saturating_add(gap as usize), met.saturating_add(len));
            let found = met >= first
                && past <= end
                && (is_all || {
                    let (head, tail) = (part(first, met), part(past, end));
                    let mut head = head.unwrap_or("").chars().rev();
                    let mut tail = tail.unwrap_or("").chars();
                    before.iter().rev().all(|p| same(head.next(), p))
                        && after.iter().all(|p| same(tail.next(), p))
                });
            if !found {
                // (after the first byte of a character: no other starts within it)
                at = met.saturating_add(1);
                continue;
            }
            if whole.is_none_or(|whole| part(first, end).is_some_and(whole)) {
                mark(text);
            }
            at = end;
        }
        true
    }
}
