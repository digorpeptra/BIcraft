//! The distinct texts of a column of many, left in the buffers they were read into: a column of ten million
//! names keeps no allocation a name, and what reads it (a query, an encoder) shares the buffers instead of
//! copying the texts.
//!
//! Role: store text column

use bicraft_env::seams::Seam;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use crate::coded::{same_folded, text_tag};
use crate::encode::{Runner, on_threads};
use crate::growing::{gather, unfinished};
use crate::texts::{TextBlock, TextRows, is_kept_whole};
use crate::{CellValue, CodedColumn, Error};

/// The places a step of [`TextPool::near`] stands for (few in tests).
const STEP: Seam = Seam::new("vertipaq::textpool::STEP", if cfg!(test) { 4 } else { 1 << 10 }).or(1 << 10);
/// Texts copied, written out or shared out by a thread at once.
const BLOCK: Seam = Seam::new("vertipaq::textpool::BLOCK", if cfg!(test) { 32 } else { 1 << 16 }).or(1 << 16);
/// Repeated texts among those of a buffer, one in so many, from which the others are copied out of it.
const HOLES: Seam = Seam::new("vertipaq::textpool::HOLES", if cfg!(test) { 8 } else { 64 }).or(64);
/// The texts of a share looked at together ([`all_apart`]): their table stays in a core's own cache.
const SHARE: Seam = Seam::new("vertipaq::textpool::SHARE", if cfg!(test) { 16 } else { 1 << 14 }).or(1 << 14);
const MOST_SHARES: usize = 1 << 10;
/// The shares a thread looks at one after the other.
const SHARES: Seam = Seam::new("vertipaq::textpool::SHARES", if cfg!(test) { 3 } else { 16 }).or(16);

/// Texts one after the other from `start` on, each after `gap` bytes that are no part of it.
#[derive(Debug, Default)]
pub(crate) struct Buffer {
    pub bytes: String,
    pub ends: Vec<u32>,
    pub start: u32,
    pub gap: u32,
}

impl Buffer {
    #[inline]
    fn text(&self, place: usize) -> Option<&str> {
        let to = *self.ends.get(place)?;
        let from = match place.checked_sub(1) {
            Some(before) => *self.ends.get(before)?,
            None => self.start,
        };
        self.bytes
            .get(from.saturating_add(self.gap) as usize..to as usize)
    }

    fn heap_bytes(&self) -> usize {
        let ends = self.ends.capacity().saturating_mul(4);
        self.bytes.capacity().saturating_add(ends)
    }
}

/// Texts of a buffer that follow one another in the pool too.
#[derive(Debug, Clone)]
struct Part {
    buffer: Arc<Buffer>,
    /// The place in the buffer of the first.
    from: usize,
    /// Its place in the pool.
    first: usize,
}

/// The texts of [`TextRows`] a pool takes: runs of places in one buffer.
pub(crate) struct Taken {
    buffer: Arc<Buffer>,
    /// The first place of each run, and how many places it has.
    runs: Vec<(usize, usize)>,
    /// Whether every text is stored as it is ([`is_kept_whole`]).
    whole: bool,
    pub tags: Vec<u32>,
}

/// Distinct texts by place, in the order the rows first have them.
#[derive(Debug, Clone, Default)]
pub struct TextPool {
    parts: Vec<Part>,
    /// The part that holds each [`STEP`]th place.
    near: Vec<u32>,
    len: usize,
    /// Bytes of the texts.
    bytes: usize,
    heap: usize,
    /// No two of them are the same but for the case of ASCII letters.
    apart: bool,
    /// Some text may lose characters when it is stored ([`is_kept_whole`]).
    odd: bool,
}

impl TextPool {
    /// How many there are.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Bytes of the texts themselves.
    pub fn text_bytes(&self) -> usize {
        self.bytes
    }

    /// Bytes held, about.
    pub fn heap_bytes(&self) -> usize {
        let parts = self.parts.capacity().saturating_mul(size_of::<Part>());
        self.heap
            .saturating_add(parts)
            .saturating_add(self.near.capacity().saturating_mul(4))
    }

    /// The text at `place`.
    #[inline]
    pub fn get(&self, place: usize) -> Option<&str> {
        if place >= self.len {
            return None;
        }
        let step = place / STEP.get();
        let low = *self.near.get(step)? as usize;
        let high = self
            .near
            .get(step.saturating_add(1))
            .map_or(self.parts.len(), |p| *p as usize + 1);
        let parts = self.parts.get(low..high)?;
        // (one part, most of the time)
        let after = match parts {
            [_] => 1,
            _ => parts.partition_point(|p| p.first <= place),
        };
        let part = parts.get(after.checked_sub(1)?)?;
        part.buffer
            .text(place.checked_sub(part.first)?.checked_add(part.from)?)
    }

    /// The texts at `places`, where they are: those of each buffer together.
    pub fn blocks(&self, places: std::ops::Range<usize>) -> impl Iterator<Item = TextBlock<'_>> + '_ {
        let to = places.end.min(self.len);
        let from = places.start.min(to);
        let first = self.parts.partition_point(|p| p.first <= from).saturating_sub(1);
        let mut parts = self.parts.get(first..).unwrap_or(&[]).iter().peekable();
        std::iter::from_fn(move || {
            loop {
                let part = parts.next().filter(|p| p.first < to)?;
                let end = parts.peek().map_or(self.len, |next| next.first).min(to);
                let (Some(low), Some(high)) = (
                    from.max(part.first).checked_sub(part.first),
                    end.checked_sub(part.first),
                ) else {
                    continue;
                };
                let (low, high) = (low.checked_add(part.from)?, high.checked_add(part.from)?);
                // (a part of no text)
                if low >= high {
                    continue;
                }
                let buffer = part.buffer.as_ref();
                let start = match low.checked_sub(1) {
                    Some(before) => *buffer.ends.get(before)?,
                    None => buffer.start,
                };
                return Some(TextBlock {
                    all: buffer.bytes.as_bytes(),
                    ends: buffer.ends.get(low..high)?,
                    start,
                    gap: buffer.gap,
                });
            }
        })
    }

    /// Each text in capital letters, or in small ones, at its place: `ascii` of those of a block that are all ASCII, whose
    /// lengths it leaves, `other` of each of the others. `None`: they are too long for one buffer a block.
    pub fn recased(
        &self,
        ascii: impl Fn(&mut [u8]) + Sync,
        other: impl Fn(&str, &mut String) + Sync,
    ) -> Option<TextPool> {
        let made = on_threads(self.len.div_ceil(BLOCK.get()), |b| {
            let from = b.saturating_mul(BLOCK.get());
            let to = from.saturating_add(BLOCK.get()).min(self.len);
            let texts = || (from..to).filter_map(|place| self.get(place));
            let bytes = self
                .blocks(from..to)
                .map(|b| b.ends.last().map_or(0, |e| e.saturating_sub(b.start) as usize));
            let mut out = Vec::with_capacity(bytes.fold(0, usize::saturating_add));
            let mut ends: Vec<u32> = Vec::with_capacity(to.saturating_sub(from));
            for block in self.blocks(from..to) {
                let last = *block.ends.last()?;
                if block.gap == 0 {
                    // (side by side: all at once)
                    let moved = u32::try_from(out.len()).ok()?;
                    out.extend_from_slice(block.all.get(block.start as usize..last as usize)?);
                    u32::try_from(out.len()).ok()?;
                    ends.extend(
                        block
                            .ends
                            .iter()
                            .map(|e| e.wrapping_sub(block.start).wrapping_add(moved)),
                    );
                    continue;
                }
                let mut start = block.start;
                for end in block.ends {
                    let first = start.saturating_add(block.gap);
                    out.extend_from_slice(block.all.get(first as usize..*end as usize)?);
                    ends.push(u32::try_from(out.len()).ok()?);
                    start = *end;
                }
            }
            let plain = out.is_ascii();
            if plain {
                ascii(&mut out);
                return Some((String::from_utf8(out).ok()?, ends, plain));
            }
            let mut out = String::with_capacity(out.len());
            ends.clear();
            for text in texts() {
                other(text, &mut out);
                ends.push(u32::try_from(out.len()).ok()?);
            }
            Some((out, ends, plain))
        });
        let (mut pool, mut plain) = (TextPool::default(), true);
        for block in made {
            let (bytes, ends, ascii) = block?;
            plain &= ascii;
            let runs = vec![(0, ends.len())];
            // (no letter in another case is lost, nor one that is lost kept)
            let whole = !self.odd;
            pool.push(Taken {
                buffer: Arc::new(Buffer {
                    bytes,
                    ends,
                    start: 0,
                    gap: 0,
                }),
                runs,
                whole,
                tags: Vec::new(),
            });
        }
        // (what differs by more than case still does)
        pool.apart = self.apart && plain;
        Some(pool)
    }

    /// The texts in the order of their places.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &str> + Clone + '_ {
        (0..self.len).map(|place| self.get(place).unwrap_or_default())
    }

    /// A blank, then each text as a cell of its own, made on several threads.
    pub fn cells(&self) -> Vec<CellValue> {
        let made = on_threads(self.len.div_ceil(BLOCK.get()), |b| {
            let from = b.saturating_mul(BLOCK.get());
            let places = from..from.saturating_add(BLOCK.get()).min(self.len);
            let cell = |place| CellValue::Text(self.get(place).unwrap_or_default().to_string());
            places.map(cell).collect::<Vec<_>>()
        });
        let mut cells = Vec::with_capacity(self.len.saturating_add(1));
        cells.push(CellValue::Null);
        cells.extend(made.into_iter().flatten());
        cells
    }

    /// Whether every text is known to differ from the others by more than the case of ASCII letters.
    pub(crate) fn is_apart(&self) -> bool {
        self.apart
    }

    /// Whether some text may lose characters when it is stored.
    pub(crate) fn is_odd(&self) -> bool {
        self.odd
    }

    pub(crate) fn set_apart(&mut self, apart: bool) {
        self.apart = apart;
    }

    /// The texts of `cells`, a column's distinct values from the first that is no blank on; `None` when one
    /// is no text, or they are too long for one buffer a block.
    pub(crate) fn of_cells(cells: &[CellValue]) -> Option<(TextPool, Vec<Vec<u32>>)> {
        let made = on_threads(cells.len().div_ceil(BLOCK.get()), |b| {
            let cells = cells.chunks(BLOCK.get()).nth(b).unwrap_or_default();
            let mut rows = TextRows::kept_apart(cells.len());
            let all = cells.iter().all(|v| match v {
                CellValue::Text(t) => rows.push_tagged(text_tag(t.as_bytes()), t),
                _ => false,
            });
            all.then(|| Taken::all(rows))
        });
        let mut pool = TextPool::default();
        let mut tags = Vec::with_capacity(made.len());
        for taken in made {
            let mut taken = taken?;
            tags.push(std::mem::take(&mut taken.tags));
            pool.push(taken);
        }
        Some((pool, tags))
    }

    /// The distinct values `cells`, the blank's first; `None` when one is no text.
    pub fn of_distinct(cells: &[CellValue]) -> Option<TextPool> {
        TextPool::of_cells(cells.get(1..)?).map(|(pool, _)| pool)
    }

    /// The distinct texts held in `blocks`, one block after the other: the texts of each, joined, and where
    /// each ends there. `None` when an end is not that of a text.
    pub fn of_blocks(blocks: Vec<(String, Vec<u32>)>) -> Option<TextPool> {
        let mut pool = TextPool::default();
        for (bytes, ends) in blocks {
            let mut from = 0usize;
            let mut whole = true;
            for end in &ends {
                let text = bytes.get(from..*end as usize)?;
                whole = whole && is_kept_whole(text.as_bytes());
                from = *end as usize;
            }
            if from != bytes.len() {
                return None;
            }
            let runs = vec![(0, ends.len())];
            pool.push(Taken {
                buffer: Arc::new(Buffer {
                    bytes,
                    ends,
                    start: 0,
                    gap: 0,
                }),
                runs,
                whole,
                tags: Vec::new(),
            });
        }
        Some(pool)
    }

    /// The distinct values of `column` as a pool: its own, or a copy of its cells when they are texts.
    pub fn of_column(column: &CodedColumn) -> Option<Arc<TextPool>> {
        if let Some(pool) = column.pool() {
            return Some(Arc::clone(pool));
        }
        let (pool, _) = TextPool::of_cells(column.distinct().get(1..)?)?;
        Some(Arc::new(pool))
    }

    /// The texts at `places`, in that order, copied next to one another; `None`: one is not there, or they are too long.
    pub(crate) fn some(&self, places: impl ExactSizeIterator<Item = usize>) -> Option<TextPool> {
        let mut out = TextPool::default();
        let mut texts = places.map(|place| self.get(place));
        while texts.len() > 0 {
            let some: Vec<&str> = texts.by_ref().take(BLOCK.get()).collect::<Option<_>>()?;
            out.push(Taken::all(TextRows::of_distinct(some.into_iter())?));
        }
        out.apart = self.apart;
        Some(out)
    }

    /// The [`text_tag`] of each text.
    pub(crate) fn tags(&self, run: Runner<'_>) -> Result<Vec<Vec<u32>>, Error> {
        gather(self.len.div_ceil(BLOCK.get()), run, |b| {
            let from = b.saturating_mul(BLOCK.get());
            let places = from..from.saturating_add(BLOCK.get()).min(self.len);
            let tag = |place| text_tag(self.get(place).unwrap_or_default().as_bytes());
            places.map(tag).collect()
        })
    }

    /// Adds the texts of `other` after those there are, in the buffers they are in.
    pub(crate) fn append(&mut self, other: &TextPool) {
        let mut parts = other.parts.iter().peekable();
        while let Some(part) = parts.next() {
            let end = |next: Option<&&Part>| next.map_or(other.len, |p| p.first);
            let mut runs = vec![(part.from, end(parts.peek()).saturating_sub(part.first))];
            // (a buffer with texts left out is one of several parts, and is counted once)
            while let Some(more) = parts.next_if(|p| Arc::ptr_eq(&p.buffer, &part.buffer)) {
                runs.push((more.from, end(parts.peek()).saturating_sub(more.first)));
            }
            self.push(Taken {
                buffer: Arc::clone(&part.buffer),
                runs,
                whole: !other.odd,
                tags: Vec::new(),
            });
        }
    }

    /// Adds texts after those there are.
    pub(crate) fn push(&mut self, taken: Taken) {
        self.apart = false;
        self.odd |= !taken.whole;
        self.heap = self.heap.saturating_add(taken.buffer.heap_bytes());
        for (from, n) in taken.runs {
            if n == 0 {
                continue;
            }
            let part = self.parts.len() as u32;
            self.parts.push(Part {
                buffer: Arc::clone(&taken.buffer),
                from,
                first: self.len,
            });
            let ends = &taken.buffer.ends;
            let end = |place: usize| ends.get(place).map_or(0, |e| *e as usize);
            let start = from.checked_sub(1).map_or(taken.buffer.start as usize, end);
            let bytes = end(from.saturating_add(n).saturating_sub(1)).saturating_sub(start);
            let gaps = n.saturating_mul(taken.buffer.gap as usize);
            self.bytes = self.bytes.saturating_add(bytes.saturating_sub(gaps));
            self.len = self.len.saturating_add(n);
            // the steps that start in this part
            while self.near.len().saturating_mul(STEP.get()) < self.len {
                self.near.push(part);
            }
        }
    }
}

impl Taken {
    /// Every text of `rows`.
    pub fn all(rows: TextRows) -> Taken {
        let n = rows.kept();
        let (buffer, tags, whole) = rows.into_buffer();
        Taken {
            buffer: Arc::new(buffer),
            runs: vec![(0, n)],
            whole,
            tags,
        }
    }

    /// The texts of `rows` whose code is new: the first is given `next`, each other one more than the one
    /// before it. Few left out, they stay in their buffer; many, the others are copied out of it.
    pub fn new(rows: TextRows, codes: &[&[u32]], next: usize) -> Taken {
        let texts = rows.kept();
        let mut runs: Vec<(usize, usize)> = Vec::new();
        let mut given = next;
        for (place, code) in codes.iter().copied().flatten().enumerate() {
            if *code as usize != given {
                continue;
            }
            given = given.saturating_add(1);
            match runs.last_mut() {
                Some((from, n)) if from.saturating_add(*n) == place => *n += 1,
                _ => runs.push((place, 1)),
            }
        }
        let new = given.saturating_sub(next);
        if new == texts {
            return Taken::all(rows);
        }
        let places = || runs.iter().flat_map(|(from, n)| *from..from.saturating_add(*n));
        if texts.saturating_sub(new) <= texts / HOLES.get() {
            let tags = rows.tags();
            let tags = places().filter_map(|p| tags.get(p).copied()).collect();
            let (buffer, _, whole) = rows.into_buffer();
            return Taken {
                buffer: Arc::new(buffer),
                runs,
                whole,
                tags,
            };
        }
        let bytes = places()
            .filter_map(|p| rows.text_bytes_at(p))
            .map(<[u8]>::len)
            .sum();
        let mut out = Buffer {
            bytes: String::with_capacity(bytes),
            ends: Vec::with_capacity(new),
            start: 0,
            gap: 0,
        };
        let (mut tags, mut whole) = (Vec::with_capacity(new), true);
        for place in places() {
            let text = rows.text(place).unwrap_or_default();
            whole = whole && (rows.is_whole() || is_kept_whole(text.as_bytes()));
            out.bytes.push_str(text);
            // (no longer than the buffer they come from, whose places are counted in 32 bits)
            out.ends.push(out.bytes.len() as u32);
            tags.push(rows.tags().get(place).copied().unwrap_or(0));
        }
        Taken {
            buffer: Arc::new(out),
            runs: vec![(0, new)],
            whole,
            tags,
        }
    }
}

/// Whether no two texts are the same but for the case of ASCII letters: `tags`, one list after the other, has
/// the [`text_tag`] of each, and `text` the bytes of the one at a place. Only texts whose tags are the same
/// are read. `false` when two are the same, and when too many tags are for the texts to be compared.
pub(crate) fn all_apart<'t>(
    tags: &[&[u32]],
    text: impl Fn(usize) -> Option<&'t [u8]> + Sync,
    run: Runner<'_>,
) -> Result<bool, Error> {
    let all = tags.iter().fold(0usize, |n, t| n.saturating_add(t.len()));
    if u32::try_from(all).is_err() {
        return Ok(false);
    }
    let shares = (all / SHARE.get()).next_power_of_two().clamp(1, MOST_SHARES);
    let bits = shares.trailing_zeros();
    let share_of = |tag: u32| ((u64::from(tag) << bits) >> 32) as usize;
    let mut blocks: Vec<(usize, &[u32])> = Vec::new();
    let mut from = 0usize;
    for list in tags {
        for block in list.chunks(BLOCK.get()) {
            blocks.push((from, block));
            from = from.saturating_add(block.len());
        }
    }
    // the tag and the place of each text, those of a share side by side
    let sorted = gather(blocks.len(), run, |b| {
        let (from, tags) = blocks.get(b).copied().unwrap_or_default();
        let mut next = vec![0u32; shares];
        for tag in tags {
            if let Some(n) = next.get_mut(share_of(*tag)) {
                *n += 1;
            }
        }
        let (mut at, mut ends) = (0u32, Vec::with_capacity(shares));
        for n in &mut next {
            let count = std::mem::replace(n, at);
            at += count;
            ends.push(at);
        }
        let mut out = vec![0u64; tags.len()];
        for (place, tag) in (from as u64..).zip(tags) {
            if let Some(at) = next.get_mut(share_of(*tag)) {
                if let Some(slot) = out.get_mut(*at as usize) {
                    *slot = u64::from(*tag) << 32 | place;
                }
                *at += 1;
            }
        }
        (out, ends)
    })?;
    let same = AtomicBool::new(false);
    let done = run(shares.div_ceil(SHARES.get()), &|some| {
        let mut held = Vec::new();
        let from = some.saturating_mul(SHARES.get());
        for share in from..from.saturating_add(SHARES.get()).min(shares) {
            if same.load(Relaxed) {
                return;
            }
            let own = sorted.iter().map(|(all, ends)| {
                let end = |s: usize| ends.get(s).map_or(0, |e| *e as usize);
                all.get(share.checked_sub(1).map_or(0, end)..end(share))
                    .unwrap_or_default()
            });
            if !share_apart(own, bits, &text, &mut held) {
                same.store(true, Relaxed);
            }
        }
    });
    if done {
        Ok(!same.into_inner())
    } else {
        Err(unfinished())
    }
}

/// [`all_apart`] of the texts of a share, each given by its tag and its place; `bits`: how many of a tag's
/// highest bits say the share. `held`: room to work in.
fn share_apart<'a, 't>(
    own: impl Iterator<Item = &'a [u64]> + Clone,
    bits: u32,
    text: impl Fn(usize) -> Option<&'t [u8]>,
    held: &mut Vec<u64>,
) -> bool {
    let count = own.clone().map(<[u64]>::len).fold(0, usize::saturating_add);
    let slots = count.saturating_mul(2).next_power_of_two();
    held.clear();
    held.resize(slots, u64::MAX);
    let mut room = count.saturating_mul(16).saturating_add(1 << 10);
    for item in own.flatten() {
        let tag = (item >> 32) as u32;
        // (the bits after those that say the share)
        let mut at = ((u64::from(tag << bits.min(31)) * slots as u64) >> 32) as usize;
        while let Some(slot) = held.get_mut(at) {
            if *slot == u64::MAX {
                *slot = *item;
                break;
            }
            if (*slot >> 32) as u32 == tag {
                room = room.saturating_sub(1);
                let (a, b) = (text(*slot as u32 as usize), text(*item as u32 as usize));
                let alike = !matches!((a, b), (Some(a), Some(b)) if !same_folded(a, b));
                if alike || room == 0 {
                    return false;
                }
            }
            at = (at + 1) & (slots - 1);
        }
    }
    true
}

#[cfg(test)]
#[path = "textpool_tests.rs"]
mod tests;
