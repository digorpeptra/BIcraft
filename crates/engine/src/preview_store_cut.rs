//! A column of many values held in parts, beside the column: a text cut at the mark that nearly all of them have (a
//! satellite, a level, a place, a day), its length, a moment in its day and its second. Each part has its own numbers, a few bits a
//! row, and for each number a value of the column that has it: a function that reads only that part is computed for
//! these values alone (`preview_eval_batch_parts.rs`). What does not follow (a text without as many marks, or that is
//! not ASCII, a moment whose fraction leads to the next day) has a number of its own in every part.
//!
//! Role: index column value (fast-path)

use bicraft_env::seams::Seam;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use bicraft_scan::pool::Once as _;
use bicraft_scan::{Packed, Segment, configured_threads, pool};
use bicraft_vertipaq::CellValue;

use super::super::seam;
use super::{Codes, ColData, Values};

/// Fewest values of a column that is cut: a function of fewer is computed for each of them as soon.
const LEAST: Seam = seam("store::cut::LEAST", 1 << 17, 8);

/// Values looked at to tell whether a column has parts.
const SAMPLE: Seam = seam("store::cut::SAMPLE", 1 << 13, 64);

/// Most different values of a piece of a text, and most parts between marks.
const MOST: Seam = seam("store::cut::MOST", (1 << 16) - 2, 60).among(&[1, 2, 3, 7, 33, 60, 200]);
const PARTS: usize = 16;

/// Characters held apart at each end of a part of more values, at most, and the values these may have.
const ENDS: usize = 12;
const FEW: Seam = seam("store::cut::FEW", 1 << 12, 20);

/// Texts of a hundred that may not follow the others.
const APART: Seam = seam("store::cut::APART", 1, 40);

/// Different lengths of the parts together that are held.
const SHAPES: Seam = seam("store::cut::SHAPES", 1 << 12, 64);

/// Values read at once.
const READ: usize = 1 << 13;

/// The number, in a task, of a text that does not follow.
const ODD: u16 = u16::MAX;

/// A part of the values of a column.
#[derive(Debug)]
pub(crate) struct CutPart {
    /// The number of each row's value of the part; 0: a blank.
    codes: Packed,
    /// A value of the column, by its code there, for each number.
    of: Vec<u32>,
}

impl CutPart {
    pub fn col(&self) -> bicraft_scan::Col<'_> {
        bicraft_scan::Col::Packed(&self.codes)
    }

    /// The code in the column of a value that has each number.
    pub fn of(&self) -> &[u32] {
        &self.of
    }

    fn bytes(&self) -> usize {
        self.codes.bytes().saturating_add(self.of.len().saturating_mul(4))
    }
}

/// The texts of a column in pieces.
#[derive(Debug)]
pub(crate) struct Pieces {
    pub layout: Layout,
    /// `None`: a piece of too many values, which only the text gives.
    parts: Vec<Option<CutPart>>,
}

/// Which part of a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Which {
    /// Of the texts cut at the mark they have most, or (`true`) at the first other one that was asked for.
    Piece(bool, usize),
    /// The number of characters of a text, which no mark is needed for.
    Length,
    Day,
    Second,
}

/// The parts of a column, each kind made when it is first asked for; `None`: it has none.
#[derive(Debug, Default)]
pub(crate) struct Cuts {
    texts: CutTexts,
    /// The first mark asked for that is another one, and the texts cut there.
    other: OnceLock<u8>,
    others: CutTexts,
    lengths: OnceLock<Option<CutPart>>,
    days: OnceLock<Option<CutPart>>,
    seconds: OnceLock<Option<CutPart>>,
}

/// The texts of a column cut in one way.
#[derive(Debug, Default)]
struct CutTexts {
    /// What a sample says of the texts.
    seen: OnceLock<Option<Layout>>,
    pieces: OnceLock<Option<Pieces>>,
}

/// The number of a day and that of a second in it, when all that is read of a moment is told by these.
pub(crate) type Told = fn(f64) -> Option<(u32, u32)>;

impl Cuts {
    /// Whether a column may have parts, and bytes that making them takes for the time it does.
    pub fn making_bytes(d: &ColData) -> Option<usize> {
        let lazy = matches!(&d.codes, Codes::Packed { packed, .. } if packed.is_lazy());
        let (n, rows) = (d.values.len(), d.codes.len());
        (n >= LEAST.get() && !lazy && u32::try_from(rows).is_ok())
            .then(|| n.saturating_mul(12).saturating_add(rows.saturating_mul(4)))
    }

    fn cut(&self, other: bool) -> &CutTexts {
        if other { &self.others } else { &self.texts }
    }

    /// Which cut of the texts of `d` has `mark` (`None`: any will do), and how it is made, by some of them. `None`: they have no such
    /// parts, or another mark was asked for before.
    pub fn seen(&self, d: &ColData, mark: Option<u8>) -> Option<(bool, &Layout)> {
        if !d.values.texts() {
            return None;
        }
        let most = self.texts.seen.once(|| Layout::of(&d.values, None)).as_ref();
        let Some(mark) = mark else {
            return most.map(|l| (false, l));
        };
        if let Some(l) = most.filter(|l| l.mark == Some(mark)) {
            return Some((false, l));
        }
        if *self.other.once(|| mark) != mark {
            return None;
        }
        let other = self.others.seen.once(|| Layout::of(&d.values, Some(mark)));
        other.as_ref().map(|l| (true, l))
    }

    /// The texts of `d` cut as [`Cuts::seen`] says.
    pub fn texts(&self, d: &ColData, other: bool) -> Option<&Pieces> {
        let of = self.cut(other);
        let layout = of.seen.get()?.as_ref()?;
        of.pieces.once(|| Pieces::of(d, layout)).as_ref()
    }

    /// How many characters the texts of `d` have, as `length` counts them.
    pub fn lengths(&self, d: &ColData, length: fn(&str) -> usize) -> Option<&CutPart> {
        self.lengths.once(|| lengths(d, length)).as_ref()
    }

    /// The days of the moments of `d` (`day`), or their seconds.
    pub fn moments(&self, d: &ColData, day: bool, told: Told) -> Option<&CutPart> {
        let held = if day { &self.days } else { &self.seconds };
        held.once(|| moments(d, day, told)).as_ref()
    }

    /// A part that was made; `None`: it was not, or there is none.
    pub fn held(&self, which: Which) -> Option<&CutPart> {
        match which {
            Which::Piece(other, p) => self.cut(other).pieces.get()?.as_ref()?.parts.get(p)?.as_ref(),
            Which::Length => self.lengths.get()?.as_ref(),
            Which::Day => self.days.get()?.as_ref(),
            Which::Second => self.seconds.get()?.as_ref(),
        }
    }

    /// Bytes the parts take.
    pub fn bytes(&self) -> usize {
        let texts = [&self.texts, &self.others];
        let texts = texts.iter().filter_map(|t| t.pieces.get()?.as_ref());
        let texts = texts.flat_map(|t| t.parts.iter().flatten());
        let others = [&self.lengths, &self.days, &self.seconds];
        let others = others.iter().filter_map(|m| m.get()?.as_ref());
        texts
            .chain(others)
            .map(CutPart::bytes)
            .fold(0, usize::saturating_add)
    }

    /// Whether the texts, or a part of the moments, were cut, whatever came of it.
    pub fn made(&self, which: Which) -> bool {
        match which {
            Which::Piece(other, _) => self.cut(other).pieces.get().is_some(),
            Which::Length => self.lengths.get().is_some(),
            Which::Day => self.days.get().is_some(),
            Which::Second => self.seconds.get().is_some(),
        }
    }
}

/// Different texts, numbered from 1 in the order they are met.
struct Numbered {
    bytes: Vec<u8>,
    /// Where the text of each number ends.
    ends: Vec<u32>,
    /// The first value of the column that has it.
    of: Vec<u32>,
    /// Numbers by the hash of their text; 0: free. A power of two, at most half of it taken.
    places: Vec<u32>,
    last: u32,
}

impl Numbered {
    fn new() -> Numbered {
        Numbered {
            bytes: Vec::new(),
            ends: vec![0],
            of: vec![0],
            places: vec![0; 256],
            last: 0,
        }
    }

    fn text(&self, k: u32) -> &[u8] {
        let end = |k: u32| self.ends.get(k as usize).map_or(0, |e| *e as usize);
        self.bytes
            .get(end(k.saturating_sub(1))..end(k))
            .unwrap_or_default()
    }

    fn hash(t: &[u8]) -> usize {
        const MIX: u64 = 0x9E37_79B9_7F4A_7C15;
        let (whole, rest) = t.as_chunks::<8>();
        let mut last = [0u8; 8];
        if let Some(to) = last.get_mut(..rest.len()) {
            to.copy_from_slice(rest);
        }
        let mut h = t.len() as u64;
        for w in whole.iter().chain([&last]) {
            h = (h ^ u64::from_le_bytes(*w)).wrapping_mul(MIX);
            h ^= h >> 29;
        }
        (h.wrapping_mul(MIX) >> 24) as usize
    }

    /// The number of `t`, which the value `of` has; `None`: too many are different.
    #[inline]
    fn number(&mut self, t: &[u8], of: u32) -> Option<u32> {
        // (values that follow one another often share a part)
        if self.last != 0 && self.text(self.last) == t {
            return Some(self.last);
        }
        let mask = self.places.len().wrapping_sub(1);
        let mut at = Numbered::hash(t) & mask;
        loop {
            match *self.places.get(at)? {
                0 => break,
                k if self.text(k) == t => {
                    self.last = k;
                    return Some(k);
                }
                _ => at = at.wrapping_add(1) & mask,
            }
        }
        if self.of.len() > MOST.get() {
            return None;
        }
        let k = u32::try_from(self.of.len()).ok()?;
        self.bytes.extend_from_slice(t);
        self.ends.push(u32::try_from(self.bytes.len()).ok()?);
        self.of.push(of);
        *self.places.get_mut(at)? = k;
        self.last = k;
        if self.of.len().saturating_mul(2) > self.places.len() {
            let mut places = vec![0u32; self.places.len().saturating_mul(4)];
            let mask = places.len().wrapping_sub(1);
            for k in 1..=k {
                let mut at = Numbered::hash(self.text(k)) & mask;
                while places.get(at).is_some_and(|p| *p != 0) {
                    at = at.wrapping_add(1) & mask;
                }
                *places.get_mut(at)? = k;
            }
            self.places = places;
        }
        Some(k)
    }
}

/// Gives `f` the texts of the codes `from..to` in turn (`None`: a blank); `false`: some value is no text.
fn each_text(values: &Values, (from, to): (usize, usize), f: &mut dyn FnMut(u32, Option<&str>)) -> bool {
    let decoded = values.decoded(from..to, None);
    for (at, code) in (from..to).enumerate() {
        let Ok(k) = u32::try_from(code) else { return false };
        if let Some(all) = &decoded {
            f(k, all.text(at));
        } else if let Some(t) = values.text_in_place(code) {
            f(k, Some(t));
        } else {
            match values.cell(code).as_ref() {
                CellValue::Text(t) => f(k, Some(t)),
                CellValue::Null => f(k, None),
                _ => return false,
            }
        }
    }
    true
}

/// How the texts of a column are cut: at a mark, into parts, and a part of too many values into its first characters,
/// its last ones and the rest.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Layout {
    /// `None`: the texts have no mark in common.
    pub mark: Option<u8>,
    /// Of each part between two marks, the first and the last characters held apart; `None`: it is held whole.
    split: Vec<Option<(usize, usize)>>,
    /// For each piece this makes, whether it is held, and whether a mark follows it.
    pub held: Vec<bool>,
    pub marked: Vec<bool>,
    /// The characters of the shortest and of the longest value of each piece, the texts apart aside.
    pub ends: Vec<(u32, u32)>,
    /// The lengths the pieces have together, each different set once; `None`: too many sets.
    pub shapes: Option<Vec<Vec<u32>>>,
    /// Whether every text that follows is ASCII. Where not, those that follow have, beside ASCII characters, letters and digits
    /// alone that a search takes for no mark ([`stands_apart`]): a mark is where `SEARCH` finds it and nowhere else.
    ascii: bool,
}

/// Whether `again` values met again among `kept` drawn say that few are different: drawn among N, they come again about
/// kept²/2N times.
fn few(kept: usize, different: usize) -> bool {
    let again = kept.saturating_sub(different);
    again.saturating_mul(MOST.get()).saturating_mul(2) >= kept.saturating_mul(kept)
}

/// The characters of `t`, when each is one of the units that DAX counts.
fn characters(t: &str) -> Option<usize> {
    match t.is_ascii() {
        true => Some(t.len()),
        false => t
            .chars()
            .try_fold(0usize, |n, c| (c.len_utf16() == 1).then_some(n.saturating_add(1))),
    }
}

/// Whether `c` is surely found as no mark by a search, which looks for a character of any case and width.
pub(crate) fn stands_apart(c: char) -> bool {
    c.is_ascii() || c.is_alphanumeric() && !('\u{FF00}'..='\u{FFEF}').contains(&c)
}

/// Whether a text may follow the others, and says where a mark is.
fn searched(t: &str) -> bool {
    t.is_ascii() || characters(t).is_some() && t.chars().all(stands_apart)
}

/// The first `n` characters of `t`, and what follows them.
fn after(t: &str, n: usize) -> (&str, &str) {
    let at = match t.is_ascii() {
        true => n.min(t.len()),
        false => t.char_indices().nth(n).map_or(t.len(), |(at, _)| at),
    };
    t.split_at_checked(at).unwrap_or((t, ""))
}

impl Layout {
    /// `asked`: the mark they are to be cut at. `None`: the values are not texts, or no part of them has few values.
    fn of(values: &Values, asked: Option<u8>) -> Option<Layout> {
        let n = values.len();
        let some = SAMPLE.get().min(n.saturating_sub(1));
        let step = n.checked_div(some)?.max(1);
        let mut sample: Vec<String> = Vec::with_capacity(some);
        for k in 0..some {
            let code = k.saturating_mul(step).saturating_add(1);
            match values.cell(code).as_ref() {
                CellValue::Text(t) if characters(t).is_some() => sample.push(t.clone()),
                CellValue::Text(_) | CellValue::Null => {}
                _ => return None,
            }
        }
        let follows = |rows: usize| {
            let most = some.saturating_mul(100_usize.saturating_sub(APART.get()));
            rows > 0 && rows.saturating_mul(100) >= most
        };
        if !follows(sample.len()) {
            return None;
        }
        let marks_of = |t: &str, mark: u8| t.bytes().filter(|b| *b == mark).count();
        let mut best: Option<(u8, usize)> = None;
        for mark in (b'!'..=b'~').filter(|b| !b.is_ascii_alphanumeric() && asked.is_none_or(|a| a == *b)) {
            let mut met = [0usize; PARTS];
            for t in &sample {
                if let Some(m) = met.get_mut(marks_of(t, mark)) {
                    *m = m.saturating_add(1);
                }
            }
            let most = met.iter().enumerate().skip(1).max_by_key(|(_, rows)| **rows);
            if let Some((marks, rows)) = most
                && follows(*rows)
                && best.is_none_or(|(_, b)| marks > b)
            {
                best = Some((mark, marks));
            }
        }
        if asked.is_some() && best.is_none() {
            return None;
        }
        if let Some((mark, marks)) = best {
            sample.retain(|t| marks_of(t, mark) == marks);
            if !follows(sample.iter().filter(|t| searched(t)).count()) {
                return None;
            }
            sample.retain(|t| searched(t));
        }
        // (where nearly all are ASCII the few others are texts apart, so that a mark can be looked for in the rest)
        let ascii = follows(sample.iter().filter(|t| t.is_ascii()).count());
        if ascii {
            sample.retain(|t| t.is_ascii());
        }
        let mut parts: Vec<Vec<&str>> = vec![Vec::new(); best.map_or(1, |(_, k)| k.saturating_add(1))];
        for t in &sample {
            match best {
                Some((mark, _)) => {
                    parts
                        .iter_mut()
                        .zip(t.split(char::from(mark)))
                        .for_each(|(all, p)| all.push(p));
                }
                None => parts.iter_mut().for_each(|all| all.push(t)),
            }
        }
        let mut out = Layout {
            mark: best.map(|b| b.0),
            split: Vec::with_capacity(parts.len()),
            held: Vec::new(),
            marked: Vec::new(),
            ends: Vec::new(),
            shapes: None,
            ascii,
        };
        let last = parts.len().saturating_sub(1);
        for (p, all) in parts.iter().enumerate() {
            let whole = few(all.len(), all.iter().collect::<HashSet<_>>().len());
            let split = (!whole).then(|| Layout::ends_of(all));
            let mut piece = |held: bool| {
                out.held.push(held);
                out.marked.push(false);
            };
            match split {
                None => piece(true),
                Some((first, end)) => {
                    if first > 0 {
                        piece(true);
                    }
                    piece(false);
                    if end > 0 {
                        piece(true);
                    }
                }
            }
            if let (true, Some(m)) = (p < last, out.marked.last_mut()) {
                *m = true;
            }
            out.split.push(split);
        }
        if !out.held.contains(&true) {
            return None;
        }
        // (what the sample says of the lengths, before all the texts do)
        let task = Task::of(
            &out,
            |f| {
                sample.iter().for_each(|t| f(0, Some(t)));
                true
            },
            sample.len(),
        )?;
        out.told(vec![task.lengths]);
        Some(out)
    }

    /// The first and the last characters, as many as have few values, of nearly all of `all`.
    fn ends_of(all: &[&str]) -> (usize, usize) {
        let mut lens: Vec<usize> = all.iter().map(|t| characters(t).unwrap_or(0)).collect();
        lens.sort_unstable();
        // (half of the texts that may be apart may be so for being shorter)
        let shortest = lens
            .get(lens.len().saturating_mul(APART.get()) / 200)
            .copied()
            .unwrap_or(0);
        let most = |shortest: usize, of: &dyn Fn(&str, usize) -> String| {
            let few = |n: &usize| {
                let met: HashSet<String> = all.iter().map(|t| of(t, *n)).collect();
                met.len() <= FEW.get() && few(all.len(), met.len())
            };
            (1..=shortest.min(ENDS)).take_while(few).last().unwrap_or(0)
        };
        let first = most(shortest, &|t, n| after(t, n).0.to_string());
        let end = most(shortest.saturating_sub(first), &|t, n| {
            after(t, characters(t).unwrap_or(0).saturating_sub(n))
                .1
                .to_string()
        });
        (first, end)
    }

    /// Gives `to` the pieces of `t`; `false`: it does not follow.
    fn cut<'t>(&self, t: &'t str, to: &mut Vec<&'t str>) -> bool {
        to.clear();
        let mut left = Some(t);
        for (p, split) in self.split.iter().enumerate() {
            let Some(rest) = left else { return false };
            let part = match self.mark {
                Some(mark) if p.saturating_add(1) < self.split.len() => {
                    let Some(at) = rest.bytes().position(|b| b == mark) else {
                        return false;
                    };
                    left = rest.get(at.saturating_add(1)..);
                    rest.get(..at).unwrap_or_default()
                }
                // (a mark in the last part is one too many)
                Some(mark) if rest.bytes().any(|b| b == mark) => return false,
                _ => {
                    left = None;
                    rest
                }
            };
            match split {
                None => to.push(part),
                Some((first, end)) => {
                    let len = characters(part).unwrap_or(0);
                    let Some(middle) = len.checked_sub(first.saturating_add(*end)) else {
                        return false;
                    };
                    let (a, rest) = after(part, *first);
                    let (b, c) = after(rest, middle);
                    if *first > 0 {
                        to.push(a);
                    }
                    to.push(b);
                    if *end > 0 {
                        to.push(c);
                    }
                }
            }
        }
        true
    }

    /// Notes the lengths of all the texts.
    fn told(&mut self, all: Vec<Lengths>) {
        self.ends = vec![(u32::MAX, 0); self.held.len()];
        let mut shapes = Some(HashSet::new());
        for l in all {
            for (a, b) in self.ends.iter_mut().zip(&l.ends) {
                *a = (a.0.min(b.0), a.1.max(b.1));
            }
            shapes = match (shapes, l.shapes) {
                (Some(mut all), Some(own)) => {
                    all.extend(own);
                    (all.len() <= SHAPES.get()).then_some(all)
                }
                _ => None,
            };
        }
        self.shapes = shapes.map(|s| {
            let mut all: Vec<Vec<u32>> = s.into_iter().collect();
            all.sort_unstable();
            all
        });
    }
}

/// The lengths of the pieces of some texts.
struct Lengths {
    ends: Vec<(u32, u32)>,
    shapes: Option<HashSet<Vec<u32>>>,
}

/// What a task tells of its texts.
struct Task {
    /// For each piece that is held, its texts and their numbers by value.
    pieces: Vec<Option<(Numbered, Vec<u16>)>>,
    lengths: Lengths,
    /// The values that do not follow.
    odd: Vec<u32>,
}

impl Task {
    /// The `len` texts that `each` gives in turn, with their codes; `None`: too many do not follow, or no piece has few
    /// values.
    fn of(
        layout: &Layout,
        each: impl FnOnce(&mut dyn FnMut(u32, Option<&str>)) -> bool,
        len: usize,
    ) -> Option<Task> {
        let count = layout.held.len();
        let held = |held: &bool| held.then(|| (Numbered::new(), Vec::with_capacity(len)));
        let mut out = Task {
            pieces: layout.held.iter().map(held).collect(),
            lengths: Lengths {
                ends: vec![(u32::MAX, 0); count],
                shapes: Some(HashSet::new()),
            },
            odd: Vec::new(),
        };
        let (mut shape, mut last) = (Vec::with_capacity(count), Vec::new());
        let mut room: Vec<&'static str> = Vec::with_capacity(count);
        let fine = each(&mut |code, t| {
            // (the memory of the pieces is used again, whatever text they were of)
            let mut pieces: Vec<&str> = std::mem::take(&mut room).into_iter().map(|_| "").collect();
            let ascii = t.is_none_or(str::is_ascii);
            let whole = t.filter(|t| {
                ascii
                    || !layout.ascii
                        && match layout.mark {
                            Some(_) => searched(t),
                            None => characters(t).is_some(),
                        }
            });
            let follows = whole.is_some_and(|t| u32::try_from(t.len()).is_ok() && layout.cut(t, &mut pieces));
            if !follows {
                if t.is_some() {
                    out.odd.push(code);
                }
                let k = if t.is_some() { ODD } else { 0 };
                out.pieces.iter_mut().flatten().for_each(|(_, all)| all.push(k));
                return;
            }
            shape.clear();
            for ((held, piece), size) in out.pieces.iter_mut().zip(&pieces).zip(&mut out.lengths.ends) {
                let len = if ascii {
                    piece.len()
                } else {
                    characters(piece).unwrap_or(0)
                } as u32;
                *size = (size.0.min(len), size.1.max(len));
                shape.push(len);
                if let Some((known, all)) = held {
                    match known
                        .number(piece.as_bytes(), code)
                        .and_then(|k| u16::try_from(k).ok())
                    {
                        Some(k) => all.push(k),
                        None => *held = None,
                    }
                }
            }
            if shape != last {
                if let Some(met) = &mut out.lengths.shapes
                    && !met.contains(&shape)
                {
                    met.insert(shape.clone());
                    if met.len() > SHAPES.get() {
                        out.lengths.shapes = None;
                    }
                }
                last.clone_from(&shape);
            }
            pieces.clear();
            room = pieces.into_iter().map(|_| "").collect();
        });
        let most = (len / 100).saturating_mul(APART.get()).saturating_add(READ);
        (fine && out.odd.len() <= most && out.pieces.iter().any(Option::is_some)).then_some(out)
    }

    fn of_values(values: &Values, layout: &Layout, (from, to): (usize, usize)) -> Option<Task> {
        let each = |f: &mut dyn FnMut(u32, Option<&str>)| {
            let mut starts = (from..to).step_by(READ);
            starts.all(|at| each_text(values, (at, at.saturating_add(READ).min(to)), &mut *f))
        };
        Task::of(layout, each, to.saturating_sub(from))
    }
}

/// The ranges of `n` things that `threads` tasks share.
fn shares(n: usize) -> Vec<(usize, usize)> {
    let each = n.div_ceil(configured_threads().max(1)).max(READ);
    let from = (0..n).step_by(each);
    from.map(|a| (a, a.saturating_add(each).min(n))).collect()
}

fn mapped<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    pool::map(n, &f).unwrap_or_else(|| (0..n).map(f).collect())
}

/// The numbers `of` gives the codes of the rows of `d`, below `card`, a few bits each.
fn packed(d: &ColData, card: usize, of: impl Fn(&[u32], &mut Vec<u32>) + Sync) -> Packed {
    /// Rows of a segment, as the columns of a file have them.
    const ROWS: usize = 1 << 20;
    /// Rows whose codes are in a core's own cache.
    const SOME: usize = 1 << 12;
    let rows = d.codes.len();
    let segs = mapped(rows.div_ceil(ROWS), |s| {
        let from = s.saturating_mul(ROWS);
        let to = from.saturating_add(ROWS).min(rows);
        let mut ids = Vec::with_capacity(to.saturating_sub(from));
        let mut held = Vec::new();
        for at in (from..to).step_by(SOME) {
            let col = d.codes.col();
            of(
                col.block(at, SOME.min(to.saturating_sub(at)), &mut held),
                &mut ids,
            );
        }
        Segment::of_ids(&ids)
    });
    Packed::new(segs, pool::table(card, |k| k as u32))
}

/// `of` with a value for the blank's number that is no blank, when no row is one: a function of a blank is an error for
/// some, which no row has.
fn unless_blank(d: &ColData, codes: &Packed, mut of: Vec<u32>) -> Vec<u32> {
    let blank = d.codes.known_blank() != Some(false)
        && (0..codes.segments().len()).any(|s| codes.segments().get(s).is_some_and(|s| s.min_id == 0));
    if let (false, Some(other)) = (blank, of.get(1).copied())
        && let Some(slot) = of.first_mut()
    {
        *slot = other;
    }
    of
}

impl Pieces {
    fn of(d: &ColData, layout: &Layout) -> Option<Pieces> {
        let values = &d.values;
        let shares = shares(values.len());
        let made = mapped(shares.len(), |s| Task::of_values(values, layout, *shares.get(s)?));
        let mut tasks = made.into_iter().collect::<Option<Vec<Task>>>()?;
        let odd: Vec<u32> = tasks.iter().flat_map(|t| t.odd.iter().copied()).collect();
        if odd.len()
            > (values.len() / 100)
                .saturating_mul(APART.get())
                .saturating_add(SAMPLE.get())
        {
            return None;
        }
        // the pieces of the tasks, by piece
        type Own = Option<Vec<(Numbered, Vec<u16>)>>;
        let mut by_piece: Vec<Own> = Vec::with_capacity(layout.held.len());
        for p in 0..layout.held.len() {
            let own = tasks
                .iter_mut()
                .map(|t| t.pieces.get_mut(p).and_then(Option::take));
            by_piece.push(own.collect());
        }
        let mut layout = layout.clone();
        layout.told(tasks.into_iter().map(|t| t.lengths).collect());
        let joined = |own: &Vec<(Numbered, Vec<u16>)>| -> Option<(Vec<u16>, Vec<u32>)> {
            let mut all = Numbered::new();
            let mut each: Vec<Vec<u16>> = Vec::with_capacity(own.len());
            for (known, _) in own {
                let mut to = vec![0u16; known.of.len()];
                for (k, slot) in (0u32..).zip(to.iter_mut()).skip(1) {
                    let of = known.of.get(k as usize).copied()?;
                    *slot = u16::try_from(all.number(known.text(k), of)?).ok()?;
                }
                each.push(to);
            }
            let numbers: Vec<Vec<u16>> = mapped(own.len(), |t| {
                let (Some((_, codes)), Some(to)) = (own.get(t), each.get(t)) else {
                    return Vec::new();
                };
                // (one that does not follow has no text among them)
                let number = |k: &u16| to.get(usize::from(*k)).copied().unwrap_or(ODD);
                codes.iter().map(number).collect()
            });
            Some((pool::joined(numbers), all.of))
        };
        let mut parts: Vec<Option<CutPart>> = Vec::with_capacity(by_piece.len());
        for own in by_piece {
            let Some((numbers, mut of)) = own.as_ref().and_then(joined) else {
                parts.push(None);
                continue;
            };
            drop(own);
            let first = u32::try_from(of.len()).ok()?;
            of.extend(&odd);
            let codes = packed(d, of.len(), |rows, out| {
                out.extend(rows.iter().map(|c| match numbers.get(*c as usize) {
                    Some(&ODD) => {
                        let at = odd.binary_search(c).unwrap_or(0);
                        first.saturating_add(at as u32)
                    }
                    k => k.copied().map_or(0, u32::from),
                }));
            });
            parts.push(Some(CutPart {
                of: unless_blank(d, &codes, of),
                codes,
            }));
        }
        layout.held = parts.iter().map(Option::is_some).collect();
        parts
            .iter()
            .any(Option::is_some)
            .then_some(Pieces { layout, parts })
    }
}

/// The most characters of a text that a column's lengths are held of.
const LONGEST: usize = 1 << 16;

fn lengths(d: &ColData, length: fn(&str) -> usize) -> Option<CutPart> {
    if !d.values.texts() {
        return None;
    }
    // (of a text its length and one; 0: a blank)
    let numbers: Vec<u32> = d.values.each(|v| match v {
        CellValue::Text(t) => u32::try_from(length(t).saturating_add(1)).unwrap_or(u32::MAX),
        _ => 0,
    });
    let mut met = vec![u32::MAX; LONGEST];
    for (k, code) in numbers.iter().zip(0u32..) {
        let slot = met.get_mut(*k as usize)?;
        *slot = (*slot).min(code);
    }
    let mut of = vec![0u32];
    let mut small = vec![0u32; LONGEST];
    for (slot, code) in small.iter_mut().zip(met).skip(1).filter(|(_, c)| *c != u32::MAX) {
        *slot = u32::try_from(of.len()).ok()?;
        of.push(code);
    }
    let codes = packed(d, of.len(), |rows, out| {
        let own = |c: &u32| numbers.get(*c as usize).and_then(|k| small.get(*k as usize));
        out.extend(rows.iter().map(|c| own(c).copied().unwrap_or(0)));
    });
    Some(CutPart {
        of: unless_blank(d, &codes, of),
        codes,
    })
}

/// Days of the calendar a moment may be in, and seconds of a day, each beside whether its fraction is rounded up.
const DAYS: usize = 1 << 22;

fn moments(d: &ColData, day: bool, told: Told) -> Option<CutPart> {
    let values = &d.values;
    let n = values.len();
    let mut first = [0.0f64];
    if values.texts() || !values.numbers(0, &mut first) {
        return None;
    }
    // the first value that has each number, and the values that do not follow
    let places = if day { DAYS } else { 2 * 86_400 };
    let met: Vec<AtomicU32> = (0..places).map(|_| AtomicU32::new(u32::MAX)).collect();
    let blanks = values.blank_codes();
    let fine = std::sync::atomic::AtomicBool::new(true);
    let odd = std::sync::Mutex::new(Vec::new());
    let mut numbers: Vec<u32> = pool::filled(n, |from, out: &mut [u32]| {
        let mut x = vec![0.0f64; READ.min(out.len())];
        for (from, out) in (from..).step_by(READ).zip(out.chunks_mut(READ)) {
            let Some(x) = x.get_mut(..out.len()) else { return };
            if !values.numbers(from, x) {
                fine.store(false, Ordering::Relaxed);
                return;
            }
            let mut own = Vec::new();
            for ((o, x), code) in out.iter_mut().zip(x.iter()).zip(from..) {
                let place = told(*x).map(|t| if day { t.0 } else { t.1 });
                match place.and_then(|p| Some((p, met.get(p as usize)?))) {
                    Some((p, slot)) => {
                        *o = p;
                        let code = code as u32;
                        if slot.load(Ordering::Relaxed) > code
                            && blanks.binary_search(&(code as usize)).is_err()
                        {
                            slot.fetch_min(code, Ordering::Relaxed);
                        }
                    }
                    None => {
                        *o = u32::MAX;
                        own.push(code as u32);
                    }
                }
            }
            if !own.is_empty()
                && let Ok(mut all) = odd.lock()
            {
                all.extend(own);
            }
        }
    });
    let mut odd = odd.into_inner().ok()?;
    odd.retain(|c| blanks.binary_search(&(*c as usize)).is_err());
    if !fine.into_inner() || odd.len() > (n / 100).saturating_mul(APART.get()).saturating_add(SAMPLE.get()) {
        return None;
    }
    odd.sort_unstable();
    // (the numbers that some value has, from 1 on)
    let mut of = vec![0u32];
    let mut small = vec![0u32; places];
    for (slot, met) in small.iter_mut().zip(&met) {
        let code = met.load(Ordering::Relaxed);
        if code != u32::MAX {
            *slot = u32::try_from(of.len()).ok()?;
            of.push(code);
        }
    }
    drop(met);
    let first = u32::try_from(of.len()).ok()?;
    for b in blanks {
        if let Some(slot) = numbers.get_mut(b) {
            *slot = u32::MAX - 1;
        }
    }
    of.extend(&odd);
    let apart: HashMap<u32, u32> = odd.iter().copied().zip(first..).collect();
    let codes = packed(d, of.len(), |rows, out| {
        out.extend(rows.iter().map(|c| match numbers.get(*c as usize) {
            Some(&u32::MAX) => apart.get(c).copied().unwrap_or(0),
            Some(p) => small.get(*p as usize).copied().unwrap_or(0),
            None => 0,
        }));
    });
    Some(CutPart {
        of: unless_blank(d, &codes, of),
        codes,
    })
}

#[cfg(test)]
mod tests {
    use bicraft_vertipaq::CellValue;

    use super::super::super::fuzz::smoke;
    use super::*;

    /// The value each number of `part` stands for is the row's own as far as `same` looks.
    fn stands_for(d: &ColData, part: &CutPart, same: impl Fn(&CellValue, &CellValue) -> bool) {
        let mut held = Vec::new();
        let codes = part.col().block(0, d.codes.len(), &mut held).to_vec();
        assert_eq!(codes.len(), d.codes.len());
        for (row, (k, code)) in codes.iter().zip(d.codes.iter()).enumerate() {
            let own = d.values.cell(*code as usize);
            if matches!(*own, CellValue::Null) {
                assert_eq!(*k, 0, "row {row}");
                continue;
            }
            assert_ne!(*k, 0, "row {row}");
            let of = d.values.cell(part.of()[*k as usize] as usize);
            assert!(same(&own, &of), "row {row}: {own:?} by {of:?}");
        }
    }

    /// Lines of text, an empty one a blank, each on two rows: whatever they are, a part of a column gives each row a
    /// value that has the same piece, or the same length, as its own.
    fn texts(data: &[u8]) {
        let line = |l: &[u8]| match l {
            [] => CellValue::Null,
            l => CellValue::Text(String::from_utf8_lossy(l).into_owned()),
        };
        let mut rows: Vec<CellValue> = data.split(|b| *b == b'\n').take(600).map(line).collect();
        rows.extend_from_within(..);
        let d = ColData::from_kept(rows).unwrap();
        let cuts = Cuts::default();
        if Cuts::making_bytes(&d).is_none() {
            return;
        }
        let characters = |v: &CellValue| match v {
            CellValue::Text(t) => t.chars().count(),
            _ => 0,
        };
        if let Some(part) = cuts.lengths(&d, |t| t.chars().count()) {
            stands_for(&d, part, |a, b| characters(a) == characters(b));
        }
        for mark in [None, Some(b'_'), Some(b'-')] {
            let Some((other, layout)) = cuts.seen(&d, mark) else {
                continue;
            };
            assert!(mark.is_none() || layout.mark == mark);
            let Some(pieces) = cuts.texts(&d, other) else {
                continue;
            };
            for (p, part) in pieces.parts.iter().enumerate() {
                let Some(part) = part else { continue };
                stands_for(&d, part, |a, b| {
                    let (CellValue::Text(a), CellValue::Text(b)) = (a, b) else {
                        return false;
                    };
                    let (mut of_a, mut of_b) = (Vec::new(), Vec::new());
                    let both = pieces.layout.cut(a, &mut of_a) && pieces.layout.cut(b, &mut of_b);
                    a == b || both && of_a[p] == of_b[p]
                });
            }
        }
    }

    /// Doubles as moments, each on two rows, and what a part of them gives.
    fn numbers(data: &[u8]) {
        let of = |b: &[u8; 8]| CellValue::DateTime(f64::from_le_bytes(*b));
        let mut rows: Vec<CellValue> = data.as_chunks::<8>().0.iter().take(600).map(of).collect();
        rows.push(CellValue::Null);
        rows.extend_from_within(..);
        let d = ColData::from_kept(rows).unwrap();
        if Cuts::making_bytes(&d).is_none() {
            return;
        }
        fn told(x: f64) -> Option<(u32, u32)> {
            let ms = (0.0..3e6).contains(&x).then_some((x * 86_400_000.0) as u64)?;
            Some(((ms / 86_400_000) as u32, (ms / 500 % 172_800) as u32))
        }
        let cuts = Cuts::default();
        for day in [true, false] {
            let Some(part) = cuts.moments(&d, day, told) else {
                continue;
            };
            stands_for(&d, part, |a, b| {
                let (CellValue::DateTime(a), CellValue::DateTime(b)) = (a, b) else {
                    return false;
                };
                let of = |x: f64| told(x).map(|t| if day { t.0 } else { t.1 });
                a.to_bits() == b.to_bits() || of(*a).is_some() && of(*a) == of(*b)
            });
        }
    }

    #[test]
    fn column_parts() {
        let lines =
            |of: &dyn Fn(usize) -> String| (0..90).map(of).collect::<Vec<_>>().join("\n").into_bytes();
        let texts_of = [
            lines(&|i| format!("L{}_{}_x{i}", i % 7, ["GT", "T1", "é"][i % 3])),
            lines(&|i| format!("{}-{i}_{}", ["ab", "né"][i % 2], i % 5)),
            lines(&|i| format!("S{:05}{}", i * 7919 % 100_000, "a".repeat(i % 2))),
            lines(&|i| {
                if i % 9 == 0 {
                    String::new()
                } else {
                    format!("{}/ｗ{i}/é", i % 4)
                }
            }),
        ];
        let moments: Vec<u8> = (0..90)
            .flat_map(|i| (f64::from(45_000 + i % 5) + f64::from(i % 11) / 86_400.3).to_le_bytes())
            .collect();
        let mut seeds: Vec<Vec<u8>> = texts_of.iter().map(|t| [&[0], &t[..]].concat()).collect();
        seeds.push([&[1], &moments[..]].concat());
        let marks: &[&[u8]] = &[
            b"_",
            b"-",
            b"\n",
            "é".as_bytes(),
            "－".as_bytes(),
            "😀".as_bytes(),
        ];
        smoke::run("column_parts", &seeds, marks, 300, |data| {
            match data.split_first() {
                Some((0, rest)) => texts(rest),
                Some((_, rest)) => numbers(rest),
                None => {}
            }
        });
    }
}
