//! The texts of consecutive rows of a column, coded apart from the others on any thread: the
//! distinct ones one after the other in a buffer, a code per row. No text of a row is allocated, and
//! the hash each is looked up by is made once, by the thread that reads it;
//! [`CodedColumn::append_texts`](crate::CodedColumn::append_texts) puts such rows after a column's.
//!
//! Role: store text column

use crate::CellValue;
use crate::coded::{Index, hash_text, same_text, tag_of};

/// The rows of a dictionary read together.
const BLOCK: usize = if cfg!(test) { 8 } else { 256 };
/// Rows after which the distinct texts met are first counted (few in tests).
const COUNTED: usize = if cfg!(test) { 16 } else { 1 << 12 };

/// The tag of the hash of a text's bytes, by which it is looked up.
pub fn text_tag(text: &[u8]) -> u32 {
    tag_of(hash_text(text))
}

/// Texts by row. A text met twice is kept once while that saves enough: once more than three
/// quarters of the rows had a text of their own, the texts that follow are kept as they come.
#[derive(Debug, Clone, Default)]
pub struct TextRows {
    /// The texts kept, one after the other.
    bytes: String,
    /// Where each ends in `bytes`.
    ends: Vec<u32>,
    /// The bytes of `bytes` before each text that are no part of it.
    gap: u32,
    /// The tag of each one's hash ([`tag_of`]).
    tags: Vec<u32>,
    /// Per row: 0 for a blank, else 1 + the text's place.
    codes: Vec<u32>,
    index: Index,
    /// Texts are no longer looked up.
    apart: bool,
}

impl TextRows {
    /// No row, with room for `rows`.
    pub fn with_capacity(rows: usize) -> Self {
        Self {
            codes: Vec::with_capacity(rows),
            ..Self::default()
        }
    }

    /// The rows whose texts follow one another in `text`, row `i` from `offsets[i]` to `offsets[i + 1]`,
    /// or blank where `valid` says it has none: each text is kept as it comes, where it is. Both back when
    /// a row is out of the buffer.
    pub fn of_buffer(
        text: String,
        mut offsets: Vec<u32>,
        valid: impl Fn(usize) -> bool,
    ) -> Result<Self, (String, Vec<u32>)> {
        let rows = offsets.len().saturating_sub(1);
        let mut tags = Vec::with_capacity(rows);
        let mut codes = Vec::with_capacity(rows);
        let mut from = 0u32;
        for (row, &to) in offsets.iter().enumerate() {
            let Some(row) = row.checked_sub(1) else {
                if to != 0 {
                    return Err((text, offsets));
                }
                continue;
            };
            if valid(row) {
                let Some(t) = text.get(from as usize..to as usize) else {
                    return Err((text, offsets));
                };
                tags.push(text_tag(t.as_bytes()));
                // (no more texts than offsets, which are counted in 32 bits)
                codes.push(u32::try_from(tags.len()).unwrap_or(0));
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
        let blanks = tags.len() < rows;
        let mut row = 0;
        // the end of each text: the first offset ends none, nor does that of a blank
        offsets.retain(|_| {
            row += 1;
            row > 1 && (!blanks || valid(row - 2))
        });
        Ok(Self {
            bytes: text,
            ends: offsets,
            gap: 0,
            tags,
            codes,
            index: Index::default(),
            apart: true,
        })
    }

    /// The rows whose texts are in `text`, each after `gap` bytes that are no part of it and up to its place
    /// among `ends`, a text for each of the `rows` rows that `valid` does not say is blank: each is kept as it
    /// comes, where it is. `tags`: the [`text_tag`] of each. The buffer and the ends back when a text is out of
    /// the buffer, or there is another number of them; one that cuts a character reads as an empty text.
    pub fn of_pages(
        text: String,
        (ends, tags): (Vec<u32>, Vec<u32>),
        gap: u32,
        rows: usize,
        valid: impl Fn(usize) -> bool,
    ) -> Result<Self, (String, Vec<u32>)> {
        let whole = ends.last().map_or(0, |end| *end as usize) == text.len();
        let counted = ends.len() <= rows && tags.len() == ends.len() && u32::try_from(rows).is_ok();
        // (with the last one the buffer's, no text ends past it)
        let mut from = 0u32;
        let apart = ends.iter().all(|&to| {
            let after = from.saturating_add(gap) <= to;
            from = to;
            after
        });
        if !whole || !counted || !apart {
            return Err((text, ends));
        }
        let mut held = 0u32;
        let codes: Vec<u32> = if ends.len() == rows {
            (1..=rows as u32).collect()
        } else {
            let code = |row| {
                let has = valid(row);
                held += u32::from(has);
                if has { held } else { 0 }
            };
            (0..rows).map(code).collect()
        };
        if ends.len() < rows && held as usize != ends.len() {
            return Err((text, ends));
        }
        Ok(Self {
            bytes: text,
            ends,
            gap,
            tags,
            codes,
            index: Index::default(),
            apart: true,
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
            codes: Vec::with_capacity(rows.len()),
            apart: true,
            ..Self::default()
        };
        // the code of each entry met
        let mut codes = vec![0u32; entries];
        for (at, block) in rows.chunks(BLOCK).enumerate() {
            // most have no entry met for the first time: they are read without a way out for each
            let rows = at.saturating_mul(BLOCK)..;
            let mut known = true;
            out.codes.extend(rows.clone().zip(block).map(|(row, place)| {
                let code = codes.get(*place as usize).copied().unwrap_or(0);
                let held = valid(row);
                known &= code != 0 || !held;
                if held { code } else { 0 }
            }));
            if known {
                continue;
            }
            out.codes.truncate(rows.start);
            for (row, &place) in rows.zip(block) {
                if !valid(row) {
                    out.codes.push(0);
                    continue;
                }
                let code = codes.get_mut(place as usize)?;
                if *code != 0 {
                    out.codes.push(*code);
                    continue;
                }
                let t = text(place as usize)?;
                if !out.add(text_tag(t.as_bytes()), t) {
                    return None;
                }
                *code = u32::try_from(out.ends.len()).ok()?;
            }
        }
        Some(out)
    }

    /// The same rows, each text kept once when half of those kept or more are met again. The first rows of a
    /// chunk may not say so: a few thousand texts in no order are nearly all new at first.
    pub fn shared(self) -> Self {
        let texts = self.tags.len();
        if !self.apart || texts < COUNTED || self.told_apart() > texts / 2 {
            return self;
        }
        let mut out = Self {
            apart: true,
            ..Self::default()
        };
        // the code of each text, a blank's first
        let mut of: Vec<u32> = Vec::with_capacity(texts.saturating_add(1));
        of.push(0);
        let mut last = 0u32;
        for (place, &tag) in self.tags.iter().enumerate() {
            let t = self.text(place).unwrap_or_default();
            let again = |held: u32| out.is_at(held as usize, t);
            // (a text on several rows in a row is found without the index)
            let before = last
                .checked_sub(1)
                .filter(|&held| out.tags.get(held as usize) == Some(&tag) && again(held));
            last = match before.or_else(|| out.index.find(tag, again)) {
                Some(held) => held.saturating_add(1),
                None => {
                    let held = out.ends.len() as u32;
                    out.bytes.push_str(t);
                    // (no longer than the buffer the texts come from, whose places are counted in 32 bits)
                    out.ends.push(out.bytes.len() as u32);
                    out.tags.push(tag);
                    out.index.add(tag, held);
                    held.saturating_add(1)
                }
            };
            of.push(last);
        }
        out.index = Index::default();
        out.codes = self.codes;
        for code in &mut out.codes {
            *code = of.get(*code as usize).copied().unwrap_or(0);
        }
        out
    }

    /// The different tags among those of the texts, about: never more than there are.
    fn told_apart(&self) -> usize {
        // eight bits for each text: a sixteenth of the tags at most fall on the bit of another
        let words = (self.tags.len() / 8).next_power_of_two();
        let mut met = vec![0u64; words];
        for tag in &self.tags {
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
        self.codes.reserve(rows);
        let held = self.codes.len();
        let more = |n: usize| (n as u128 * rows as u128 / held.max(1) as u128) as usize;
        self.bytes.reserve(more(self.bytes.len()));
        self.ends.reserve(more(self.ends.len()));
        self.tags.reserve(more(self.tags.len()));
    }

    /// Rows.
    pub fn len(&self) -> usize {
        self.codes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.codes.is_empty()
    }

    /// The texts kept: at least the distinct ones, in the order the rows first have them.
    pub fn texts(&self) -> impl ExactSizeIterator<Item = &str> {
        (0..self.ends.len()).map(|place| self.text(place).unwrap_or_default())
    }

    /// The bytes of the texts kept.
    pub fn text_bytes(&self) -> usize {
        let gaps = self.ends.len().saturating_mul(self.gap as usize);
        self.bytes.len().saturating_sub(gaps)
    }

    /// The code of each row: 0 for a blank, else 1 + the place of its text among
    /// [`TextRows::texts`].
    pub fn codes(&self) -> &[u32] {
        &self.codes
    }

    /// Bytes held, about.
    pub(crate) fn heap_bytes(&self) -> usize {
        let words = self.ends.len().saturating_add(self.tags.len());
        let words = words.saturating_add(self.codes.len());
        self.bytes.len().saturating_add(words.saturating_mul(4))
    }

    pub(crate) fn tags(&self) -> &[u32] {
        &self.tags
    }

    /// The text at `place`.
    #[inline]
    pub(crate) fn text(&self, place: usize) -> Option<&str> {
        let to = *self.ends.get(place)?;
        let from = match place.checked_sub(1) {
            Some(before) => *self.ends.get(before)?,
            None => 0,
        };
        self.bytes
            .get(from.saturating_add(self.gap) as usize..to as usize)
    }

    /// The bytes of the text at `place`, not checked to be whole characters.
    #[inline]
    pub(crate) fn text_bytes_at(&self, place: usize) -> Option<&[u8]> {
        let to = *self.ends.get(place)?;
        let from = match place.checked_sub(1) {
            Some(before) => *self.ends.get(before)?,
            None => 0,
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
        let code = *self.codes.get(row)? as usize;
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
        self.codes.push(0);
    }

    /// Appends a row of the text an earlier row has: `code` is that row's ([`TextRows::codes`]).
    pub fn push_again(&mut self, code: u32) {
        // a code no row has would name no text: a blank
        self.codes
            .push(if code as usize <= self.ends.len() { code } else { 0 });
    }

    /// Appends a row; `false` when it cannot be held (texts of 4 GiB in all): it is not added.
    #[inline]
    pub fn push(&mut self, t: &str) -> bool {
        // a run of equal texts skips the index
        if let Some(&code) = self.codes.last()
            && let Some(place) = (code as usize).checked_sub(1)
            && self.is_at(place, t)
        {
            self.codes.push(code);
            return true;
        }
        self.push_tagged(text_tag(t.as_bytes()), t)
    }

    /// [`TextRows::push`] of a text whose [`text_tag`] is known.
    #[inline]
    pub fn push_tagged(&mut self, tag: u32, t: &str) -> bool {
        // (the tag of the row before first: it tells most texts apart without reading them)
        if let Some(&code) = self.codes.last()
            && let Some(place) = (code as usize).checked_sub(1)
            && self.tags.get(place) == Some(&tag)
            && self.is_at(place, t)
        {
            self.codes.push(code);
            return true;
        }
        let same = |place: u32| self.is_at(place as usize, t);
        if !self.apart
            && let Some(place) = self.index.find(tag, same)
        {
            self.codes.push(place.saturating_add(1));
            return true;
        }
        self.add(tag, t)
    }

    /// Appends a row whose text is kept again whether or not it was met.
    fn add(&mut self, tag: u32, t: &str) -> bool {
        let start = self.bytes.len().saturating_add(self.gap as usize);
        let end = start.saturating_add(t.len());
        let (Ok(end), Ok(code)) = (u32::try_from(end), u32::try_from(self.ends.len() + 1)) else {
            return false;
        };
        if !self.apart {
            self.index.add(tag, code - 1);
        }
        self.bytes.extend((0..self.gap).map(|_| '\0'));
        self.bytes.push_str(t);
        self.ends.push(end);
        self.tags.push(tag);
        self.codes.push(code);
        let rows = self.codes.len();
        if !self.apart && rows >= COUNTED && self.ends.len() > rows / 4 * 3 {
            self.apart = true;
            self.index = Index::default();
        }
        true
    }

    /// Keeps the first `rows` rows.
    pub fn truncate(&mut self, rows: usize) {
        self.codes.truncate(rows);
        // the texts met first come first: those no row is left for are the last ones
        let kept = self.codes.iter().max().map_or(0, |code| *code as usize);
        if kept < self.ends.len() {
            self.ends.truncate(kept);
            self.tags.truncate(kept);
            let end = self.ends.last().map_or(0, |end| *end as usize);
            self.bytes.truncate(end);
            self.index = Index::default();
            if !self.apart {
                for (place, tag) in (0u32..).zip(&self.tags) {
                    self.index.add(*tag, place);
                }
            }
        }
    }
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
                looked += usize::from(!rows.apart && rows.len() > COUNTED);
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
            let got = TextRows::of_buffer(text.clone(), offsets.clone(), valid).unwrap();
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
                let tags = want.tags()[..ends.len()].to_vec();
                TextRows::of_pages(paged.clone(), (ends.to_vec(), tags), 4, given.len(), valid)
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
            for (at, to) in [(1, 1), (ends.len() - 1, 1 << 20), (300, 0), (0, 2)] {
                let mut wrong = ends.clone();
                wrong[at] = to;
                assert_eq!(pages(&wrong).unwrap_err(), (paged.clone(), wrong));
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
            c.append_texts(&read(&rows).unwrap()).unwrap();
            assert_eq!((c.codes(), c.distinct()), (b.codes(), b.distinct()));
            rows[0] = entries.len() as u32;
            assert!(read(&rows).is_none());
            // in the middle of a letter, past the end, backwards, not from the start
            for (at, to) in [(1, 1), (500, 1 << 20), (300, 0), (0, 2)] {
                let mut wrong = offsets.clone();
                let at = at.min(wrong.len() - 1);
                wrong[at] = to;
                let back = TextRows::of_buffer(text.clone(), wrong.clone(), valid).unwrap_err();
                assert_eq!(back, (text.clone(), wrong));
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
        }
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
