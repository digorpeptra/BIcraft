//! The texts of consecutive rows of a column, coded apart from the others on any thread: the
//! distinct ones one after the other in a buffer, a code per row. No text of a row is allocated, and
//! the hash each is looked up by is made once: by the thread that reads it when it looks it up, else when somebody first
//! tells the texts apart, never for a column nobody reads;
//! [`CodedColumn::append_texts`](crate::CodedColumn::append_texts) puts such rows after a column's.
//!
//! Role: store text column

use bicraft_env::seams::Seam;
use std::sync::OnceLock;

use crate::CellValue;
use crate::coded::{BEYOND_ASCII, Index, MAY_LOSE, NOT_UTF8, same_text, text_tag};
use crate::textpool::Buffer;
use crate::utf8::Utf8;

/// The rows of a dictionary read together.
const BLOCK: usize = if cfg!(test) { 8 } else { 256 };
/// Rows after which the distinct texts met are first counted (few in tests).
const COUNTED: Seam =
    Seam::new("vertipaq::texts::COUNTED", if cfg!(test) { 16 } else { 1 << 12 }).or(1 << 12);

/// Texts looked at to tell whether half of them come again ([`TextRows::shared`]).
const SOME: Seam = Seam::new("vertipaq::texts::SOME", if cfg!(test) { 64 } else { 1 << 12 })
    .or(1 << 12)
    .of(2);

/// A page of [`TextRows::shared_pages`]: its bytes, where its first text's gap starts, and where each text ends.
type PageTexts<'t> = (&'t [u8], u32, &'t [u32]);

/// Whether nothing of a text is lost when it is stored, as its bytes tell at once for most: no character
/// below the space, none of U+FFFE and U+FFFF, no blank at its end.
#[inline]
pub(crate) fn is_kept_whole(text: &[u8]) -> bool {
    let (kept, some) = (text.iter()).fold((true, false), |(kept, some), c| {
        (kept & (*c >= b' '), some | (*c == 0xef))
    });
    // (full-width and half-width characters start as those two do)
    kept && text.last() != Some(&b' ') && !(some && crate::utf8::has_lost(text))
}

/// Texts one after the other in a buffer, to be searched together.
#[derive(Debug, Clone, Copy, Default)]
pub struct TextBlock<'a> {
    /// They are UTF-8, seen to be so when they were read.
    pub all: &'a [u8],
    /// Where each ends in `all`.
    pub ends: &'a [u32],
    /// Where the first starts, with the bytes before it.
    pub start: u32,
    /// The bytes of `all` before each that are no part of it.
    pub gap: u32,
}

impl<'a> TextBlock<'a> {
    /// The bytes of each text, in turn.
    pub fn each(self) -> impl Iterator<Item = &'a [u8]> {
        let mut before = self.start;
        self.ends.iter().map(move |end| {
            let from = before.saturating_add(self.gap);
            before = *end;
            self.all.get(from as usize..*end as usize).unwrap_or_default()
        })
    }
}

/// Texts by row. A text met twice is kept once while that saves enough: once more than three
/// quarters of the rows had a text of their own, the texts that follow are kept as they come.
#[derive(Debug, Clone, Default)]
pub struct TextRows {
    /// The texts kept, one after the other.
    bytes: Utf8,
    /// Where each ends in `bytes`.
    ends: Vec<u32>,
    /// Where the first starts, with the bytes before it.
    start: u32,
    /// The bytes of `bytes` before each text that are no part of it.
    gap: u32,
    /// The [`text_tag`] of each; none yet of texts that came all together and that nobody told apart.
    tags: OnceLock<Vec<u32>>,
    /// Per row: 0 for a blank, else 1 + the text's place.
    codes: RowCodes,
    index: Index,
    /// Texts are no longer looked up.
    apart: bool,
    /// Some text may lose characters when it is stored ([`is_kept_whole`]).
    odd: bool,
}

/// The code of each row of a [`TextRows`]. The rows of a page of texts have each its own, one after the other: the list is made
/// when somebody asks for it.
#[derive(Debug, Clone, Default)]
struct RowCodes {
    list: Vec<u32>,
    /// The rows of which each has the text of its place: there is nothing in `list` then, and `made` is what it would be.
    each: usize,
    made: OnceLock<Vec<u32>>,
}

impl From<Vec<u32>> for RowCodes {
    fn from(list: Vec<u32>) -> Self {
        Self {
            list,
            ..Self::default()
        }
    }
}

impl RowCodes {
    /// Those of `rows` rows, as many as 32 bits count, each of its own text.
    fn one_each(rows: usize) -> Self {
        Self {
            each: rows,
            ..Self::default()
        }
    }

    fn len(&self) -> usize {
        self.list.len().max(self.each)
    }

    /// The code of row `row`.
    #[inline]
    fn get(&self, row: usize) -> Option<u32> {
        match self.each {
            0 => self.list.get(row).copied(),
            each => u32::try_from(row.checked_add(1)?).ok().filter(|_| row < each),
        }
    }

    #[inline]
    fn last(&self) -> Option<u32> {
        self.get(self.len().checked_sub(1)?)
    }

    fn list(&self) -> &[u32] {
        match self.each {
            0 => &self.list,
            each => self.made.get_or_init(|| one_each(each)),
        }
    }

    #[inline]
    fn list_mut(&mut self) -> &mut Vec<u32> {
        if self.each > 0 {
            *self = std::mem::take(self).into_list().into();
        }
        &mut self.list
    }

    fn into_list(self) -> Vec<u32> {
        match self.each {
            0 => self.list,
            each => self.made.into_inner().unwrap_or_else(|| one_each(each)),
        }
    }

    /// Codes held in memory.
    fn held(&self) -> usize {
        self.list.len().max(self.made.get().map_or(0, Vec::len))
    }
}

fn one_each(rows: usize) -> Vec<u32> {
    (0..u32::try_from(rows).unwrap_or(0)).map(|row| row + 1).collect()
}

impl TextRows {
    /// No row, with room for `rows`.
    pub fn with_capacity(rows: usize) -> Self {
        Self {
            codes: Vec::with_capacity(rows).into(),
            ..Self::default()
        }
    }

    /// No row, with room for `rows`, whose texts are kept as they come.
    pub(crate) fn kept_apart(rows: usize) -> Self {
        Self {
            apart: true,
            ..Self::with_capacity(rows)
        }
    }

    /// The rows whose texts follow one another in `text`, row `i` from `offsets[i]` to `offsets[i + 1]`,
    /// or blank where `valid` says it has none: each text is kept as it comes, where it is. Both back when
    /// a row is out of the buffer.
    pub fn of_buffer(
        mut text: Utf8,
        mut offsets: Vec<u32>,
        valid: impl Fn(usize) -> bool,
    ) -> Result<Self, (Utf8, Vec<u32>)> {
        let rows = offsets.len().saturating_sub(1);
        let mut codes = Vec::with_capacity(rows);
        let (mut from, mut odd, mut held) = (0u32, false, 0usize);
        for (row, &to) in offsets.iter().enumerate() {
            let Some(row) = row.checked_sub(1) else {
                if to != 0 {
                    return Err((text, offsets));
                }
                continue;
            };
            if valid(row) {
                let whole = text.is_char_boundary(from as usize) && text.is_char_boundary(to as usize);
                let t = text.as_bytes().get(from as usize..to as usize);
                let Some(t) = t.filter(|_| whole) else {
                    return Err((text, offsets));
                };
                held = held.saturating_add(1);
                odd |= !is_kept_whole(t);
                // (no more texts than offsets, which are counted in 32 bits)
                codes.push(u32::try_from(held).unwrap_or(0));
            } else if to == from {
                codes.push(0);
            } else {
                return Err((text, offsets));
            }
            from = to;
        }
        if u32::try_from(rows).is_err() {
            return Err((text, offsets));
        }
        // (a text pushed later starts where the last one ends)
        text.truncate(from as usize);
        let blanks = held < rows;
        let mut row = 0;
        // the end of each text: the first offset ends none, nor does that of a blank
        offsets.retain(|_| {
            row += 1;
            row > 1 && (!blanks || valid(row - 2))
        });
        Ok(Self {
            bytes: text,
            ends: offsets,
            start: 0,
            gap: 0,
            tags: OnceLock::new(),
            codes: codes.into(),
            index: Index::default(),
            apart: true,
            odd,
        })
    }

    /// The rows whose texts are in `text` from `start` on, each after `gap` bytes that are no part of it and up
    /// to its place among `ends`, a text for each of the `rows` rows that `valid` does not say is blank: each is kept as it
    /// comes, where it is. `marks`: what [`text_marks`](crate::text_marks) says of all of them. The buffer and the
    /// ends back when a text is out of the buffer or cuts a character, or there is another number of them.
    pub fn of_pages(
        text: Utf8,
        (ends, marks): (Vec<u32>, u8),
        (start, gap): (u32, u32),
        rows: usize,
        valid: impl Fn(usize) -> bool,
    ) -> Result<Self, (Utf8, Vec<u32>)> {
        let whole = ends.last().map_or(0, |end| *end as usize) == text.len();
        let counted = ends.len() <= rows && u32::try_from(rows).is_ok();
        // (with the last one the buffer's, no text ends past it)
        let (mut from, odd) = (start, marks & MAY_LOSE != 0);
        // (no byte but ASCII ones: a text starts and ends anywhere)
        let plain = marks & BEYOND_ASCII == 0;
        let is_cut = |at: u32| plain || text.is_char_boundary(at as usize);
        let apart = ends.iter().all(|&to| {
            let start = from.saturating_add(gap);
            from = to;
            start <= to && is_cut(start) && is_cut(to)
        });
        if !whole || !counted || !apart {
            return Err((text, ends));
        }
        let mut held = 0u32;
        let codes = if ends.len() == rows {
            RowCodes::one_each(rows)
        } else {
            let code = |row| {
                let has = valid(row);
                held += u32::from(has);
                if has { held } else { 0 }
            };
            (0..rows).map(code).collect::<Vec<u32>>().into()
        };
        if ends.len() < rows && held as usize != ends.len() {
            return Err((text, ends));
        }
        Ok(Self {
            bytes: text,
            ends,
            start,
            gap,
            tags: OnceLock::new(),
            codes,
            index: Index::default(),
            apart: true,
            odd,
        })
    }

    /// Rows given by the places in a dictionary of `entries` texts, blank where `valid` says they have none;
    /// each entry is kept once, when a row first has it. `None` when a row names no entry, or the texts are
    /// too long to be held so.
    pub fn of_dictionary<'t>(
        entries: usize,
        text: impl Fn(usize) -> Option<&'t str>,
        rows: &[u32],
        valid: impl Fn(usize) -> bool,
    ) -> Option<Self> {
        let mut out = Self {
            codes: Vec::with_capacity(rows.len()).into(),
            apart: true,
            ..Self::default()
        };
        // the code of each entry met
        let mut codes = vec![0u32; entries];
        for (at, block) in rows.chunks(BLOCK).enumerate() {
            // most have no entry met for the first time: they are read without a way out for each
            let rows = at.saturating_mul(BLOCK)..;
            let mut known = true;
            out.codes
                .list_mut()
                .extend(rows.clone().zip(block).map(|(row, place)| {
                    let code = codes.get(*place as usize).copied().unwrap_or(0);
                    let held = valid(row);
                    known &= code != 0 || !held;
                    if held { code } else { 0 }
                }));
            if known {
                continue;
            }
            out.codes.list_mut().truncate(rows.start);
            for (row, &place) in rows.zip(block) {
                if !valid(row) {
                    out.codes.list_mut().push(0);
                    continue;
                }
                let code = codes.get_mut(place as usize)?;
                if *code != 0 {
                    out.codes.list_mut().push(*code);
                    continue;
                }
                let t = text(place as usize)?;
                // (their tags are made when somebody tells them apart)
                if !out.keep(t) {
                    return None;
                }
                *code = u32::try_from(out.ends.len()).ok()?;
            }
        }
        Some(out)
    }

    /// `texts`, each once, that no row has yet; `None` when they are too long to be held so.
    pub(crate) fn of_distinct<'t>(texts: impl Iterator<Item = &'t str>) -> Option<Self> {
        let mut out = Self {
            apart: true,
            ..Self::default()
        };
        for text in texts {
            if !out.keep(text) {
                return None;
            }
        }
        out.take_codes();
        Some(out)
    }

    /// The same rows, each text kept once when half of those kept or more are met again. The first rows of a
    /// chunk may not say so: a few thousand texts in no order are nearly all new at first.
    pub fn shared(self) -> Self {
        let texts = self.ends.len();
        let some = |place| self.text(place).map(str::as_bytes);
        let apart = || self.tags.get().is_none() && look_apart(texts, 1, some);
        if !self.apart || texts < COUNTED.get() || apart() || self.told_apart() > texts / 2 {
            return self;
        }
        let mut out = Self {
            apart: true,
            odd: self.odd,
            ..Self::default()
        };
        let mut tags: Vec<u32> = Vec::new();
        // the code of each text, a blank's first
        let mut of: Vec<u32> = Vec::with_capacity(texts.saturating_add(1));
        of.push(0);
        let mut last = 0u32;
        for (place, &tag) in self.tags().iter().enumerate() {
            let t = self.text(place).unwrap_or_default();
            let again = |held: u32| out.is_at(held as usize, t);
            // (a text on several rows in a row is found without the index)
            let before = last
                .checked_sub(1)
                .filter(|&held| tags.get(held as usize) == Some(&tag) && again(held));
            last = match before.or_else(|| out.index.find(tag, again)) {
                Some(held) => held.saturating_add(1),
                None => {
                    let held = out.ends.len() as u32;
                    out.bytes.push_str(t);
                    // (no longer than the buffer the texts come from, whose places are counted in 32 bits)
                    out.ends.push(out.bytes.len() as u32);
                    tags.push(tag);
                    out.index.add(tag, held);
                    held.saturating_add(1)
                }
            };
            of.push(last);
        }
        out.index = Index::default();
        out.tags = OnceLock::from(tags);
        let mut codes = self.codes.into_list();
        for code in &mut codes {
            *code = of.get(*code as usize).copied().unwrap_or(0);
        }
        out.codes = codes.into();
        out
    }

    /// The rows of the pages `parts` of one column, which follow one another, each text kept once; `None` when fewer than half
    /// of them come again in any of the pages, or when a text is not UTF-8 or out of its page.
    /// Of each page: its bytes, its first text being `gap` bytes after the first number, and where each of its texts ends, as
    /// for [`TextRows::of_pages`]. `marks`: what [`page_marks`](crate::page_marks) says of all of them. A text for each of the
    /// `rows` rows that `valid` does not say is blank.
    pub fn shared_pages(
        (parts, marks): (&[PageTexts<'_>], u8),
        gap: u32,
        rows: usize,
        valid: impl Fn(usize) -> bool,
    ) -> Option<Self> {
        let texts = parts.iter().map(|(_, _, ends)| ends.len()).sum::<usize>();
        if !(COUNTED.get()..=rows).contains(&texts) || u32::try_from(rows).is_err() || marks & NOT_UTF8 != 0 {
            return None;
        }
        // (the places grow: the page of each is that of the one before, or comes after it)
        let (mut left, mut before) = (parts.iter().peekable(), 0usize);
        let some = |place: usize| {
            while let Some((_, _, ends)) = left.next_if(|(_, _, ends)| place - before >= ends.len()) {
                before += ends.len();
            }
            in_page(left.peek()?, gap, place - before)
        };
        // (texts in no order of which half are new give some six eighths: with fewer, looking them up would be for nothing)
        if look_apart(texts, 6, some) {
            return None;
        }
        // (as many as may be kept: their room is not touched until they are)
        let most = texts / 2;
        let held = parts.iter().map(|(bytes, _, _)| bytes.len()).sum::<usize>();
        let mut out = Self {
            bytes: Utf8::with_capacity(held / 2),
            ends: Vec::with_capacity(most),
            index: Index::with_room(most),
            apart: true,
            ..Self::default()
        };
        let mut tags: Vec<u32> = Vec::with_capacity(most);
        // the code of each text
        let mut of: Vec<u32> = Vec::with_capacity(texts);
        for part in parts {
            for from in (0..part.2.len()).step_by(BLOCK) {
                // the tags of some, and where the index has each: that much is read of all of them at once
                let mut some = [(&[][..], 0u32, u32::MAX); BLOCK];
                let block = from..part.2.len().min(from.saturating_add(BLOCK));
                let count = block.len();
                for (one, place) in some.iter_mut().zip(block) {
                    let t = in_page(part, gap, place)?;
                    // (a page that is UTF-8 may have a text that is not, cut from the bytes beside it)
                    let end = part.2.get(place).map_or(0, |end| *end as usize);
                    if [t.first(), part.0.get(end)]
                        .into_iter()
                        .flatten()
                        .any(|b| b & 0xc0 == 0x80)
                    {
                        return None;
                    }
                    let tag = text_tag(t);
                    *one = (t, tag, out.index.first(tag));
                }
                for (t, tag, first) in some.into_iter().take(count) {
                    // (bytes that are those of a text are a text)
                    let again = |held: u32| out.text_bytes_at(held as usize) == Some(t);
                    let first = Some(first).filter(|&held| again(held));
                    if let Some(held) = first.or_else(|| out.index.find(tag, again)) {
                        of.push(held.saturating_add(1));
                        continue;
                    }
                    if out.ends.len() >= most {
                        return None;
                    }
                    let held = u32::try_from(out.ends.len()).ok()?;
                    out.bytes.push_marked(t, marks);
                    out.ends.push(u32::try_from(out.bytes.len()).ok()?);
                    out.odd |= !is_kept_whole(t);
                    tags.push(tag);
                    out.index.add(tag, held);
                    of.push(held.saturating_add(1));
                }
            }
        }
        if texts == rows {
            out.codes = of.into();
        } else {
            let mut of = of.into_iter();
            let mut codes = Vec::with_capacity(rows);
            for row in 0..rows {
                codes.push(if valid(row) { of.next()? } else { 0 });
            }
            out.codes = codes.into();
            if of.next().is_some() {
                return None;
            }
        }
        // (the room left is memory that other buffers used before: it would stay with the column)
        out.bytes.shrink_to_fit();
        out.ends.shrink_to_fit();
        tags.shrink_to_fit();
        out.index = Index::default();
        out.tags = OnceLock::from(tags);
        Some(out)
    }

    /// The different tags among those of the texts, about: never more than there are.
    fn told_apart(&self) -> usize {
        // eight bits for each text: a sixteenth of the tags at most fall on the bit of another
        let tags = self.tags();
        let words = (tags.len() / 8).next_power_of_two();
        let mut met = vec![0u64; words];
        for tag in tags {
            let bit = tag.wrapping_mul(0x9e37_79b1);
            let word = (bit >> 6) as usize & (words - 1);
            if let Some(word) = met.get_mut(word) {
                *word |= 1 << (bit & 63);
            }
        }
        met.iter().map(|word| word.count_ones() as usize).sum()
    }

    /// Whether so many rows had a text of their own that the texts are kept as they come.
    pub fn is_apart(&self) -> bool {
        self.apart
    }

    /// Makes room for `rows` more, whose texts take what those of the rows held do.
    pub fn reserve(&mut self, rows: usize) {
        let held = self.codes.len();
        self.codes.list_mut().reserve(rows);
        let more = |n: usize| (n as u128 * rows as u128 / held.max(1) as u128) as usize;
        self.bytes.reserve(more(self.bytes.len()));
        self.ends.reserve(more(self.ends.len()));
        let tags = more(self.ends.len());
        if let Some(own) = self.tags.get_mut() {
            own.reserve(tags);
        }
    }

    /// Rows.
    pub fn len(&self) -> usize {
        self.codes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.codes.len() == 0
    }

    /// The texts kept: at least the distinct ones, in the order the rows first have them.
    pub fn texts(&self) -> impl ExactSizeIterator<Item = &str> {
        (0..self.ends.len()).map(|place| self.text(place).unwrap_or_default())
    }

    /// The bytes of the texts kept.
    pub fn text_bytes(&self) -> usize {
        let gaps = self.ends.len().saturating_mul(self.gap as usize);
        let gaps = gaps.saturating_add(self.start as usize);
        self.bytes.len().saturating_sub(gaps)
    }

    /// The texts kept, where they are.
    pub(crate) fn block(&self) -> TextBlock<'_> {
        TextBlock {
            all: self.bytes.as_bytes(),
            ends: &self.ends,
            start: self.start,
            gap: self.gap,
        }
    }

    /// The code of each row: 0 for a blank, else 1 + the place of its text among
    /// [`TextRows::texts`].
    pub fn codes(&self) -> &[u32] {
        self.codes.list()
    }

    /// The codes of the rows, taken out until [`TextRows::put_codes`] gives them back: there is no row meanwhile.
    pub(crate) fn take_codes(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.codes).into_list()
    }

    pub(crate) fn put_codes(&mut self, codes: Vec<u32>) {
        self.codes = codes.into();
    }

    /// Bytes held, about.
    pub(crate) fn heap_bytes(&self) -> usize {
        let tags = self.tags.get().map_or(0, Vec::len);
        let words = self.ends.len().saturating_add(tags);
        let words = words.saturating_add(self.codes.held());
        self.bytes.len().saturating_add(words.saturating_mul(4))
    }

    /// The [`text_tag`] of each text kept, made now where nobody asked for them yet.
    pub(crate) fn tags(&self) -> &[u32] {
        self.tags.get_or_init(|| {
            (0..self.ends.len())
                .map(|place| text_tag(self.text_bytes_at(place).unwrap_or_default()))
                .collect()
        })
    }

    /// Makes the tags of the texts kept, with room for others.
    #[inline]
    fn start_tags(&mut self) {
        if self.tags.get().is_none() {
            let mut tags = self.tags().to_vec();
            tags.reserve(self.codes.list_mut().capacity());
            self.tags = OnceLock::from(tags);
        }
    }

    /// How many texts are kept.
    pub(crate) fn kept(&self) -> usize {
        self.ends.len()
    }

    /// Whether every text is surely stored as it is ([`is_kept_whole`]).
    pub(crate) fn is_whole(&self) -> bool {
        !self.odd
    }

    /// The texts, the tag of each, and [`TextRows::is_whole`].
    pub(crate) fn into_buffer(mut self) -> (Buffer, Vec<u32>, bool) {
        self.tags();
        let tags = self.tags.take().unwrap_or_default();
        // (room for texts to come, which there are none of)
        if self.bytes.capacity() / 8 > self.bytes.len() / 7 {
            self.bytes.shrink_to_fit();
        }
        self.ends.shrink_to_fit();
        let buffer = Buffer {
            bytes: self.bytes.into_string(),
            ends: self.ends,
            start: self.start,
            gap: self.gap,
        };
        (buffer, tags, !self.odd)
    }

    /// The text at `place`.
    #[inline]
    pub(crate) fn text(&self, place: usize) -> Option<&str> {
        let to = *self.ends.get(place)?;
        let from = match place.checked_sub(1) {
            Some(before) => *self.ends.get(before)?,
            None => self.start,
        };
        self.bytes
            .get(from.saturating_add(self.gap) as usize..to as usize)
    }

    /// Whether each row has the text of its place, and none is blank.
    pub(crate) fn has_one_each(&self) -> bool {
        self.codes.each > 0
    }

    /// The places of the texts whose bytes `is` says so of, in their order.
    pub(crate) fn places_where(&self, is: impl Fn(&[u8]) -> bool) -> impl Iterator<Item = u32> {
        let all = self.bytes.as_bytes();
        let mut before = self.start;
        (0u32..).zip(&self.ends).filter_map(move |(place, &to)| {
            let from = before.saturating_add(self.gap) as usize;
            before = to;
            all.get(from..to as usize).filter(|text| is(text)).map(|_| place)
        })
    }

    /// The bytes of the text at `place`, not checked to be whole characters.
    #[inline]
    pub(crate) fn text_bytes_at(&self, place: usize) -> Option<&[u8]> {
        let to = *self.ends.get(place)?;
        let from = match place.checked_sub(1) {
            Some(before) => *self.ends.get(before)?,
            None => self.start,
        };
        let from = from.saturating_add(self.gap);
        self.bytes.as_bytes().get(from as usize..to as usize)
    }

    /// Whether the text at `place` is `t`.
    #[inline]
    fn is_at(&self, place: usize, t: &str) -> bool {
        self.text(place).is_some_and(|held| same_text(held, t))
    }

    /// The value of row `row`.
    pub fn get(&self, row: usize) -> Option<CellValue> {
        let code = self.codes.get(row)? as usize;
        Some(match code.checked_sub(1).and_then(|place| self.text(place)) {
            Some(t) => CellValue::Text(t.to_string()),
            None => CellValue::Null,
        })
    }

    /// The values row by row.
    pub fn to_vec(&self) -> Vec<CellValue> {
        (0..self.len()).filter_map(|row| self.get(row)).collect()
    }

    /// Appends a blank row.
    pub fn push_blank(&mut self) {
        self.codes.list_mut().push(0);
    }

    /// Appends a row of the text an earlier row has: `code` is that row's ([`TextRows::codes`]).
    pub fn push_again(&mut self, code: u32) {
        // a code no row has would name no text: a blank
        self.codes
            .list_mut()
            .push(if code as usize <= self.ends.len() { code } else { 0 });
    }

    /// Appends a row; `false` when it cannot be held (texts of 4 GiB in all): it is not added.
    #[inline]
    pub fn push(&mut self, t: &str) -> bool {
        // a run of equal texts skips the index
        if let Some(code) = self.codes.last()
            && let Some(place) = (code as usize).checked_sub(1)
            && self.is_at(place, t)
        {
            self.codes.list_mut().push(code);
            return true;
        }
        self.push_tagged(text_tag(t.as_bytes()), t)
    }

    /// [`TextRows::push`] of a text whose [`text_tag`] is known.
    #[inline]
    pub fn push_tagged(&mut self, tag: u32, t: &str) -> bool {
        // (the tag of the row before first: it tells most texts apart without reading them)
        if let Some(code) = self.codes.last()
            && let Some(place) = (code as usize).checked_sub(1)
            && self.tags().get(place) == Some(&tag)
            && self.is_at(place, t)
        {
            self.codes.list_mut().push(code);
            return true;
        }
        let same = |place: u32| self.is_at(place as usize, t);
        if !self.apart
            && let Some(place) = self.index.find(tag, same)
        {
            self.codes.list_mut().push(place.saturating_add(1));
            return true;
        }
        self.add(tag, t)
    }

    /// Appends a row whose text is kept again whether or not it was met.
    fn add(&mut self, tag: u32, t: &str) -> bool {
        // (the tags there are, then its own once it is kept)
        self.start_tags();
        if !self.keep(t) {
            return false;
        }
        if let Some(tags) = self.tags.get_mut() {
            tags.push(tag);
        }
        let code = self.ends.len() as u32;
        if !self.apart {
            self.index.add(tag, code - 1);
        }
        let rows = self.codes.len();
        if !self.apart && rows >= COUNTED.get() && self.ends.len() > rows / 4 * 3 {
            self.apart = true;
            self.index = Index::default();
        }
        true
    }

    /// The same, nothing being said of its tag: only before any was asked for.
    fn keep(&mut self, t: &str) -> bool {
        let start = self.bytes.len().saturating_add(self.gap as usize);
        let end = start.saturating_add(t.len());
        let (Ok(end), Ok(code)) = (u32::try_from(end), u32::try_from(self.ends.len() + 1)) else {
            return false;
        };
        self.odd = self.odd || !is_kept_whole(t.as_bytes());
        for _ in 0..self.gap {
            self.bytes.push_str("\0");
        }
        self.bytes.push_str(t);
        self.ends.push(end);
        self.codes.list_mut().push(code);
        true
    }

    /// Keeps the first `rows` rows.
    pub fn truncate(&mut self, rows: usize) {
        self.codes.list_mut().truncate(rows);
        // the texts met first come first: those no row is left for are the last ones
        let kept = self.codes.list().iter().max().map_or(0, |code| *code as usize);
        if kept < self.ends.len() {
            self.ends.truncate(kept);
            if let Some(tags) = self.tags.get_mut() {
                tags.truncate(kept);
            }
            let end = self.ends.last().map_or(self.start, |end| *end) as usize;
            self.bytes.truncate(end);
            self.index = Index::default();
            if !self.apart {
                self.tags();
                for (place, tag) in (0u32..).zip(self.tags.get().into_iter().flatten()) {
                    self.index.add(*tag, place);
                }
            }
        }
    }
}

/// The text at `place` of a page ([`TextRows::shared_pages`]).
#[inline]
fn in_page<'t>((bytes, start, ends): &PageTexts<'t>, gap: u32, place: usize) -> Option<&'t [u8]> {
    let from = match place.checked_sub(1) {
        Some(before) => ends.get(before)?,
        None => start,
    };
    bytes.get(from.saturating_add(gap) as usize..*ends.get(place)? as usize)
}

/// Whether some texts taken from everywhere, no two from one place, say that fewer than half of all come again: of
/// `s` among `n` of which each has another like it, `s² / 2n` pairs are expected. Texts that follow one another are
/// among them, for those that come again at once. They say it with fewer than `eighths` eighths of `s² / n`. `text`: the one at each
/// of the `texts` places, asked for in their order.
fn look_apart<'t>(texts: usize, eighths: usize, mut text: impl FnMut(usize) -> Option<&'t [u8]>) -> bool {
    // (two from each stretch)
    let stretch = texts / (SOME.get() / 2);
    if stretch < 8 {
        return false;
    }
    let mut drawn = 0u64;
    let mut some: Vec<u32> = Vec::with_capacity(SOME.get());
    for k in 0..SOME.get() / 2 {
        drawn = drawn
            .wrapping_mul(0x5851_f42d_4c95_7f2d)
            .wrapping_add(0x1405_7b7e_f767_814f);
        let place = k
            .saturating_mul(stretch)
            .saturating_add((drawn >> 33) as usize % (stretch - 1));
        for t in [place, place.saturating_add(1)] {
            some.push(text_tag(text(t).unwrap_or_default()));
        }
    }
    some.sort_unstable();
    let again = some.windows(2).filter(|two| two.first() == two.last()).count();
    again <= SOME.get().saturating_mul(SOME.get()).saturating_mul(eighths) / texts.saturating_mul(8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CodedColumn;

    /// Rows of texts appended to a column are the rows pushed: the same distinct values in the same
    /// order, the same codes, whether few texts are met again or most, rows cut off, blanks, and
    /// columns that already hold other values.
    #[test]
    fn rows_of_texts_make_the_pushed_column() {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut below = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            ((seed >> 20) % n as u64) as usize
        };
        let (mut apart, mut looked) = (0, 0);
        for round in 0..300 {
            let distinct = [2, 30, 100_000][round % 3];
            let (mut got, mut want) = (CodedColumn::default(), CodedColumn::default());
            for _ in 0..1 + below(4) {
                let mut rows = TextRows::with_capacity(8);
                let mut values = Vec::new();
                // a start shared by texts of more than one word of the hash
                let start = ["", "é", "a start of more than 8 bytes "][below(3)];
                for _ in 0..below(300) {
                    if below(9) == 0 {
                        rows.push_blank();
                        values.push(CellValue::Null);
                        continue;
                    }
                    let t = match below(distinct) {
                        0 => String::new(),
                        n => format!("{start}{n}"),
                    };
                    assert!(rows.push(&t));
                    values.push(CellValue::Text(t));
                }
                if below(3) == 0 {
                    let kept = below(values.len() + 5);
                    rows.truncate(kept);
                    values.truncate(kept);
                    // it goes on as before
                    for t in ["", "x", "é1"] {
                        assert!(rows.push(t));
                        values.push(CellValue::Text(t.into()));
                    }
                }
                apart += usize::from(rows.apart);
                looked += usize::from(!rows.apart && rows.len() > COUNTED.get());
                assert_eq!(rows.len(), values.len());
                assert_eq!(rows.to_vec(), values);
                assert_eq!(rows.get(values.len()), None);
                got.append_texts(&rows).unwrap();
                if below(3) == 0 {
                    values.push(CellValue::Int(below(3) as i64));
                    got.push(values[values.len() - 1].clone()).unwrap();
                }
                want.extend(values).unwrap();
            }
            assert_eq!(got.codes(), want.codes(), "round {round}");
            assert_eq!(got.distinct(), want.distinct());
        }
        assert!(apart > 50 && looked > 50, "{apart} {looked}");
    }

    /// Texts that come again are kept once when half of them do, and nobody hashes those of a chunk where few do.
    #[test]
    fn a_few_texts_tell_whether_they_come_again() {
        let rows = |distinct: usize, together: bool| {
            let (mut text, mut offsets) = (String::new(), vec![0u32]);
            for i in 0..4_000usize {
                let of = if together {
                    i / (4_000 / distinct)
                } else {
                    i * 7919 % distinct
                };
                text.push_str(&format!("a{of}"));
                offsets.push(text.len() as u32);
            }
            TextRows::of_buffer(text.into(), offsets, |_| true).unwrap()
        };
        for (distinct, together) in [
            (4_000, false),
            (3_900, false),
            (40, false),
            (500, true),
            (4_000, true),
        ] {
            let given = rows(distinct, together);
            let made = given.clone().shared();
            assert_eq!(made.to_vec(), given.to_vec());
            let few = distinct <= 2_000;
            assert_eq!(made.kept() == distinct, few || distinct == 4_000, "{distinct}");
            if distinct == 4_000 {
                assert!(made.tags.get().is_none(), "nobody asked for them");
            }
        }
    }

    /// The rows of a buffer of texts are those pushed one by one, with the same tags; a buffer whose
    /// offsets are not its texts' is given back.
    #[test]
    fn a_buffer_of_texts_holds_the_rows_pushed() {
        let given: Vec<Option<String>> = (0..500)
            .map(|i| {
                (i % 7 != 3).then(|| {
                    if i % 11 == 0 {
                        String::new()
                    } else {
                        format!("é{}", i % 90)
                    }
                })
            })
            .collect();
        for blanks in [true, false] {
            let given: Vec<_> = given.iter().filter(|t| blanks || t.is_some()).cloned().collect();
            let (mut text, mut offsets, mut want) = (String::new(), vec![0u32], TextRows::default());
            want.apart = true;
            for t in &given {
                match t {
                    Some(t) => {
                        text.push_str(t);
                        assert!(want.push(t));
                    }
                    None => want.push_blank(),
                }
                offsets.push(text.len() as u32);
            }
            let valid = |row: usize| given[row].is_some();
            let got = TextRows::of_buffer(text.clone().into(), offsets.clone(), valid).unwrap();
            assert_eq!(got.to_vec(), want.to_vec());
            assert_eq!(
                (got.len(), got.texts().len()),
                (given.len(), given.iter().flatten().count())
            );
            let (mut a, mut b) = (CodedColumn::default(), CodedColumn::default());
            a.append_texts(&got).unwrap();
            b.append_texts(&want).unwrap();
            assert_eq!((a.codes(), a.distinct()), (b.codes(), b.distinct()));
            // the same rows after four bytes each, and what is pushed or cut after them
            let (mut paged, mut ends) = (String::new(), Vec::new());
            for t in given.iter().flatten() {
                paged.push_str("\0\0\0\0");
                paged.push_str(t);
                ends.push(paged.len() as u32);
            }
            let pages = |ends: &[u32]| {
                TextRows::of_pages(
                    paged.clone().into(),
                    (ends.to_vec(), 3),
                    (0, 4),
                    given.len(),
                    valid,
                )
            };
            let mut rows = pages(&ends).unwrap();
            assert_eq!((rows.to_vec(), rows.tags()), (want.to_vec(), want.tags()));
            assert_eq!(rows.text_bytes(), want.text_bytes());
            let mut cut = want.clone();
            for kept in [given.len(), 300, 299] {
                for rows in [&mut rows, &mut cut] {
                    rows.truncate(kept);
                    assert!(rows.push("one more") && rows.push(""));
                }
                assert_eq!(rows.to_vec(), cut.to_vec());
                assert_eq!(rows.text_bytes(), cut.text_bytes());
            }
            // the first of them further on
            let from = |start: u32| {
                let shifted = ends.iter().map(|end| end + start).collect();
                let text = format!("{}{paged}", " ".repeat(start as usize));
                TextRows::of_pages(text.into(), (shifted, 3), (start, 4), given.len(), valid).unwrap()
            };
            let mut far = from(9);
            assert_eq!(
                (far.to_vec(), far.text_bytes()),
                (want.to_vec(), want.text_bytes())
            );
            far.truncate(0);
            assert!(far.push("a") && far.text(0) == Some("a"));
            for (at, to) in [(1, 1), (ends.len() - 1, 1 << 20), (300, 0), (0, 2)] {
                let mut wrong = ends.clone();
                wrong[at] = to;
                assert_eq!(pages(&wrong).unwrap_err(), (paged.clone().into(), wrong));
            }
            assert!(pages(&ends[1..]).is_err() && pages(&ends[..9]).is_err());
            // the same rows given by their places in a dictionary in another order, some of it not used
            let mut entries: Vec<&str> = given.iter().flatten().map(String::as_str).collect();
            entries.sort_unstable_by(|a, b| b.cmp(a));
            entries.dedup();
            entries.insert(1, "not used");
            let place = |t: &Option<String>| entries.iter().position(|e| Some(*e) == t.as_deref());
            let rows = given.iter().enumerate();
            // (a blank row may be given the place of a text others have)
            let mut rows: Vec<u32> = rows.map(|(i, t)| place(t).unwrap_or(i % 2) as u32).collect();
            let read = |rows: &[u32]| {
                TextRows::of_dictionary(entries.len(), |at| entries.get(at).copied(), rows, valid)
            };
            let mut c = CodedColumn::default();
            let made = read(&rows).unwrap();
            assert!(made.tags.get().is_none(), "nobody asked for them");
            c.append_texts(&made).unwrap();
            assert_eq!((c.codes(), c.distinct()), (b.codes(), b.distinct()));
            rows[0] = entries.len() as u32;
            assert!(read(&rows).is_none());
            // in the middle of a letter, past the end, backwards, not from the start
            for (at, to) in [(1, 1), (500, 1 << 20), (300, 0), (0, 2)] {
                let mut wrong = offsets.clone();
                let at = at.min(wrong.len() - 1);
                wrong[at] = to;
                let back = TextRows::of_buffer(text.clone().into(), wrong.clone(), valid).unwrap_err();
                assert_eq!(back, (text.clone().into(), wrong));
            }
        }
    }

    /// Texts met again on rows far apart are kept once, and the rows are the same.
    #[test]
    fn texts_met_again_are_kept_once() {
        for (texts, blanks) in [(40, 0), (40, 5), (170, 0), (170, 9), (100_000, 0)] {
            let (mut seed, mut rows) = (
                9u64,
                TextRows {
                    apart: true,
                    ..TextRows::default()
                },
            );
            let mut below = |n: u64| {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                (seed >> 33) % n
            };
            for _ in 0..600 {
                if blanks > 0 && below(blanks) == 0 {
                    rows.push_blank();
                    continue;
                }
                // (some twice in a row, and an empty one)
                let n = below(texts);
                let t = if n == 0 { String::new() } else { format!("é{n}") };
                (0..=below(2)).for_each(|_| assert!(rows.push(&t)));
            }
            let kept = rows.texts().len();
            let distinct: std::collections::HashSet<String> = rows.texts().map(str::to_string).collect();
            let once = rows.clone().shared();
            assert_eq!(once.to_vec(), rows.to_vec(), "{texts} texts");
            let want = if texts < 1000 { distinct.len() } else { kept };
            assert_eq!(once.texts().len(), want, "{texts} texts");
            let (mut a, mut b) = (CodedColumn::default(), CodedColumn::default());
            a.append_texts(&once).unwrap();
            b.append_texts(&rows).unwrap();
            assert_eq!((a.codes(), a.distinct()), (b.codes(), b.distinct()));
            // in the pages of a file, none of which says it alone, one of them without a text
            let all = rows.to_vec();
            let mut pages: Vec<(Vec<u8>, Vec<u32>)> = vec![(vec![7; 3], Vec::new())];
            for some in all.chunks(60) {
                let (mut bytes, mut ends) = (vec![7; 3], Vec::new());
                for t in some {
                    if let CellValue::Text(t) = t {
                        bytes.extend([0; 4]);
                        bytes.extend(t.as_bytes());
                        ends.push(bytes.len() as u32);
                    }
                }
                pages.push((bytes, ends));
            }
            let read = |pages: &[(Vec<u8>, Vec<u32>)], rows: usize| {
                let pages: Vec<_> = pages
                    .iter()
                    .map(|(b, e)| (b.as_slice(), 3, e.as_slice()))
                    .collect();
                let marks = (pages.iter()).fold(0, |all, (bytes, ..)| all | crate::page_marks(bytes, false));
                TextRows::shared_pages((&pages, marks), 4, rows, |row| {
                    all.get(row) != Some(&CellValue::Null)
                })
            };
            let once = read(&pages, all.len());
            assert_eq!(once.is_some(), texts < 1000, "{texts} texts");
            let Some(once) = once else { continue };
            assert_eq!(once.to_vec(), all, "{texts} texts");
            assert_eq!(once.texts().len(), distinct.len(), "{texts} texts");
            // another number of rows, a text that is none, one out of its page
            assert!(read(&pages, all.len() - 9).is_none() && read(&pages, all.len() + 1).is_none());
            let whole = pages[2].clone();
            let last = whole.0.len() - 1;
            pages[2].0[last] = 0xff;
            assert!(read(&pages, all.len()).is_none());
            pages[2] = whole;
            pages[2].0.pop();
            assert!(read(&pages, all.len()).is_none());
        }
    }

    /// The marks of a text say what its bytes do, wherever in it a character is: beyond ASCII, or one that
    /// may be lost.
    #[test]
    fn marks_say_what_a_text_holds() {
        use crate::coded::text_marks;
        for n in 0..70usize {
            let plain = "aZ9 ~".chars().cycle().take(n).collect::<String>();
            let plain = format!("{}x", plain);
            assert_eq!(text_marks(plain.as_bytes()), 0);
            for at in 0..n {
                let both = BEYOND_ASCII | MAY_LOSE;
                for (c, want) in [
                    ("é", BEYOND_ASCII),
                    ("\u{3ff}\u{10ffff}", BEYOND_ASCII),
                    ("é\n", both),
                    ("\u{ffff}", both),
                    ("\t", MAY_LOSE),
                    ("\u{1f}", MAY_LOSE),
                ] {
                    let text = format!("{}{c}{}", &plain[..at], &plain[at + 1..]);
                    assert_eq!(text_marks(text.as_bytes()), want, "{text:?}");
                }
            }
            assert_eq!(text_marks(format!("{plain} ").as_bytes()), MAY_LOSE);
            // the case of a letter says nothing
            let other = plain.to_ascii_uppercase();
            assert_eq!(text_tag(other.as_bytes()), text_tag(plain.as_bytes()));
        }
        assert_eq!(text_marks(b""), 0);
    }

    /// Two texts whose hashes have the same tag are two values, however they come to a column: the
    /// tag only says where to look.
    #[test]
    fn texts_of_one_tag_stay_apart() {
        let mut seed = 0x2545_F491_4F6C_DD1D_u64;
        // all of one length and one end, so that nothing but the whole text tells two apart
        let text = |n: u64| format!("{n:010x}z");
        let mut tagged: Vec<(u32, u64)> = (0..400_000)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                (text_tag(text(seed >> 24).as_bytes()), seed >> 24)
            })
            .collect();
        tagged.sort_unstable();
        tagged.dedup();
        let pairs = tagged.windows(2).filter(|w| w[0].0 == w[1].0);
        let pairs: Vec<[String; 2]> = pairs.map(|w| [text(w[0].1), text(w[1].1)]).collect();
        assert!(pairs.len() > 3, "{} pairs", pairs.len());
        for [a, b] in &pairs {
            let (a, b) = (a.as_str(), b.as_str());
            let rows = [a, b, a, b, b];
            let values = rows.map(|t| CellValue::Text(t.to_string()));
            let codes = [1, 2, 1, 2, 2];
            let mut texts = TextRows::default();
            assert!(rows.iter().all(|t| texts.push(t)));
            assert_eq!(texts.codes(), codes);
            // each text after a column that holds the other one, looked up in every way
            for first in [a, b] {
                let start = || CodedColumn::from_values(vec![CellValue::Text(first.to_string())]).unwrap();
                let mut want = vec![CellValue::Text(first.to_string())];
                want.extend(values.clone());
                let (mut by_rows, mut by_text, mut by_value) = (start(), start(), start());
                by_rows.append_texts(&texts).unwrap();
                rows.iter().for_each(|t| by_text.push_str(t).unwrap());
                by_value.extend(values.clone()).unwrap();
                for column in [by_rows, by_text, by_value] {
                    assert_eq!(column.to_vec(), want);
                    assert_eq!(column.distinct().len(), 3);
                }
            }
            let mut block = crate::CodedBlock::with_capacity(5);
            values.iter().for_each(|v| block.push(v.into()));
            let mut column = CodedColumn::default();
            column.append_block(&block).unwrap();
            assert_eq!(column.codes().to_vec(), codes);
        }
    }
}
