//! The code of each row of a column being loaded, in as few bits as the codes need: blocks of
//! [`BLOCK`] rows, each packed over its smallest code once it is full, then the rows of the block being
//! filled as they come. A column of a few hundred values takes about a byte a row, one of keys that
//! grow less than two.
//!
//! Role: pack row

use bicraft_env::seams::Seam;
use std::sync::{Mutex, PoisonError};

use crate::Error;
use crate::encode::Runner;
use crate::growing::{gather, unfinished};

/// Rows of a packed block.
const BLOCK: usize = 1 << 14;
/// The greatest code from which codes made together are held as they are: packed they would take half as much or
/// more, and what loads the column wants them so, for no more than [`FLAT_ROWS`] rows.
const FLAT: Seam = Seam::new("vertipaq::codes::FLAT", if cfg!(test) { 1 << 9 } else { 1 << 16 }).or(1 << 16);
/// The rows past which what loads a column packs its codes anyway: as they are, they would only take memory.
const FLAT_ROWS: Seam = Seam::new("vertipaq::codes::FLAT_ROWS", 1 << 20);
/// The rows of a column whose codes are held as they are until something else packs them: 128 MB.
const LOOSE_ROWS: Seam = Seam::new("vertipaq::codes::LOOSE_ROWS", 1 << 25);
/// The blocks a thread packs at once.
const TASK: Seam = Seam::new("vertipaq::codes::TASK", 8);

/// The code of each row of a column.
#[derive(Clone, Default)]
pub struct Codes {
    /// Those of the first rows, one after the other, when they were made together and are of so many values that
    /// packing them would save little; the blocks come after them.
    flat: Vec<u32>,
    blocks: Vec<Block>,
    /// The blocks' codes, one block after the other: one buffer, that of a long column given back to the
    /// system once it is let go of, where as many small ones would stay with the process.
    words: Vec<u64>,
    /// The last code of the last block.
    sealed: u32,
    /// The rows after the blocks', fewer than [`BLOCK`].
    tail: Vec<u32>,
    /// Codes that come together are held as they are ([`Codes::hold_loose`]).
    loose: bool,
}

/// The width of a block of codes that each are one more than the one before: keys, a text for each row.
const COUNTING: u32 = u32::MAX;

/// [`BLOCK`] codes, each its difference from `least` in `width` bits, from the lowest bit of word
/// `start` on; or [`COUNTING`] from `least` on, in no word.
#[derive(Clone, Copy)]
struct Block {
    least: u32,
    width: u32,
    start: usize,
}

impl Block {
    /// Packs `codes`, as many as a block has, after `words`.
    fn of(codes: &[u32], words: &mut Vec<u64>) -> Block {
        let (least, most) = codes
            .iter()
            .fold((u32::MAX, 0), |(lo, hi), &c| (lo.min(c), hi.max(c)));
        let width = u32::BITS - most.saturating_sub(least).leading_zeros();
        let start = words.len();
        if most.saturating_sub(least) as usize == codes.len().saturating_sub(1)
            && most > least
            && codes.iter().zip(least..=most).all(|(c, want)| *c == want)
        {
            let width = COUNTING;
            return Block { least, width, start };
        }
        /// Each 64 codes make `W` whole words.
        fn groups<const W: usize>(codes: &[[u32; 64]], least: u32, words: &mut Vec<u64>) {
            words.extend(codes.iter().flat_map(|codes| {
                let mut made = [0u64; W];
                for (i, code) in codes.iter().enumerate() {
                    let v = u64::from(code.wrapping_sub(least));
                    let (at, shift) = (i * W / 64, i * W % 64);
                    if let Some(word) = made.get_mut(at) {
                        *word |= v << shift;
                    }
                    if shift + W > 64
                        && let Some(word) = made.get_mut(at + 1)
                    {
                        *word |= v >> (64 - shift);
                    }
                }
                made
            }));
        }
        let whole = codes.as_chunks::<64>().0;
        macro_rules! of_width {
            ($($w:literal)*) => {
                match width {
                    $($w => groups::<$w>(whole, least, words),)*
                    _ => {}
                }
            };
        }
        of_width!(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32);
        Block { least, width, start }
    }

    fn mask(&self) -> u64 {
        (1u64 << self.width) - 1
    }

    /// The code of row `row` of the block.
    fn get(&self, row: usize, words: &[u64]) -> u32 {
        if self.width == COUNTING {
            return self.least.wrapping_add(row as u32);
        }
        let at = row.saturating_mul(self.width as usize);
        let shift = (at % 64) as u32;
        let word = |i: usize| words.get(self.start.saturating_add(i)).copied().unwrap_or(0);
        let mut v = word(at / 64) >> shift;
        if shift + self.width > 64 {
            v |= word(at / 64 + 1) << (64 - shift);
        }
        self.least.wrapping_add((v & self.mask()) as u32)
    }

    /// Writes every code of the block to `out`, one a row.
    fn unpack(&self, words: &[u64], out: &mut [u32]) {
        if self.width == 0 {
            out.fill(self.least);
            return;
        }
        if self.width == COUNTING {
            for (o, code) in out.iter_mut().zip(self.least..=u32::MAX) {
                *o = code;
            }
            return;
        }
        let words = words.get(self.start..).unwrap_or_default();
        /// Each 64 codes take `W` whole words, and a block is some 64 codes.
        fn groups<const W: usize>(words: &[u64], least: u32, out: &mut [u32]) {
            let mask = (1u64 << W) - 1;
            for (words, out) in words.as_chunks::<W>().0.iter().zip(out.as_chunks_mut::<64>().0) {
                for (i, o) in out.iter_mut().enumerate() {
                    let (at, shift) = (i * W / 64, i * W % 64);
                    let word = |at: usize| words.get(at).copied().unwrap_or(0);
                    let mut v = word(at) >> shift;
                    if shift + W > 64 {
                        v |= word(at + 1) << (64 - shift);
                    }
                    *o = least.wrapping_add((v & mask) as u32);
                }
            }
        }
        macro_rules! of_width {
            ($($w:literal)*) => {
                match self.width {
                    $($w => groups::<$w>(words, self.least, out),)*
                    _ => {}
                }
            };
        }
        of_width!(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32);
    }
}

impl Codes {
    /// Whether `rows` codes, all that there are to be, are not to be packed here: what they are made for packs them its
    /// own way at once. `false`: they would take too much memory.
    pub(crate) fn hold_loose(&mut self, rows: usize) -> bool {
        self.loose = rows <= LOOSE_ROWS.get();
        self.loose
    }

    /// No row yet, with room for `rows`.
    pub fn with_capacity(rows: usize) -> Self {
        Codes {
            blocks: Vec::with_capacity(rows / BLOCK),
            tail: Vec::with_capacity(rows.min(BLOCK)),
            ..Codes::default()
        }
    }

    #[inline]
    pub fn push(&mut self, code: u32) {
        self.tail.push(code);
        if self.tail.len() >= BLOCK {
            self.seal();
        }
    }

    pub fn extend_from_slice(&mut self, mut codes: &[u32]) {
        while !codes.is_empty() {
            let room = BLOCK.saturating_sub(self.tail.len()).min(codes.len());
            let (now, after) = codes.split_at_checked(room).unwrap_or((codes, &[]));
            self.tail.extend_from_slice(now);
            if self.tail.len() >= BLOCK {
                self.seal();
            }
            codes = after;
        }
    }

    pub fn extend(&mut self, codes: impl IntoIterator<Item = u32>) {
        let mut block = [0u32; 256];
        let mut codes = codes.into_iter();
        loop {
            let mut n = 0usize;
            for (slot, code) in block.iter_mut().zip(&mut codes) {
                *slot = code;
                n += 1;
            }
            self.extend_from_slice(block.get(..n).unwrap_or_default());
            if n < block.len() {
                return;
            }
        }
    }

    /// Adds the codes of `blocks`, one after the other, packed on the threads of `run`; `most`: the greatest.
    pub(crate) fn extend_from_blocks<B: AsRef<[u32]> + Sync>(
        &mut self,
        blocks: &[B],
        most: usize,
        run: Runner<'_>,
    ) -> Result<(), Error> {
        let mut starts = Vec::with_capacity(blocks.len());
        let mut rows = 0usize;
        for block in blocks {
            starts.push(rows);
            rows = rows.saturating_add(block.as_ref().len());
        }
        if self.is_empty() && (self.loose || (most >= FLAT.get() && rows <= FLAT_ROWS.get())) {
            return self.set_flat(blocks, run);
        }
        // the codes from `from` on, `n` of them, added to `out`
        let copy = |from: usize, n: usize, out: &mut Vec<u32>| {
            let end = from.saturating_add(n).min(rows);
            let mut at = from;
            while at < end {
                let b = starts.partition_point(|start| *start <= at).saturating_sub(1);
                let of = blocks.get(b).map_or(&[][..], AsRef::as_ref);
                let own = of
                    .get(at.saturating_sub(starts.get(b).copied().unwrap_or(0))..)
                    .unwrap_or_default();
                let some = own.get(..end - at).unwrap_or(own);
                if some.is_empty() {
                    return;
                }
                out.extend_from_slice(some);
                at = at.saturating_add(some.len());
            }
        };
        // what fills the block begun
        let first = (BLOCK.saturating_sub(self.tail.len()) % BLOCK).min(rows);
        let mut some = Vec::with_capacity(BLOCK);
        copy(0, first, &mut some);
        self.extend_from_slice(&some);
        let whole = rows.saturating_sub(first) / BLOCK;
        let packed = gather(whole.div_ceil(TASK.get()), run, |t| {
            let (mut words, mut made, mut codes) = (
                Vec::new(),
                Vec::with_capacity(TASK.get()),
                Vec::with_capacity(BLOCK),
            );
            let from = t.saturating_mul(TASK.get());
            let mut last = 0u32;
            for b in from..from.saturating_add(TASK.get()).min(whole) {
                codes.clear();
                copy(first.saturating_add(b.saturating_mul(BLOCK)), BLOCK, &mut codes);
                last = codes.last().copied().unwrap_or(0);
                made.push(Block::of(&codes, &mut words));
            }
            (made, words, last)
        })?;
        let words = packed.iter().map(|(_, words, _)| words.len());
        self.words.reserve_exact(words.sum());
        self.blocks.reserve_exact(whole);
        for (made, words, last) in packed {
            let at = self.words.len();
            self.blocks.extend(made.into_iter().map(|b| Block {
                start: b.start.saturating_add(at),
                ..b
            }));
            self.words.extend_from_slice(&words);
            self.sealed = last;
        }
        some.clear();
        let done = first.saturating_add(whole.saturating_mul(BLOCK));
        copy(done, rows.saturating_sub(done), &mut some);
        self.extend_from_slice(&some);
        Ok(())
    }

    /// `codes`, all that there are to be: packed on the threads of `run`, unless they are held as they are, as
    /// [`Codes::extend_from_blocks`] would (`most`) or for what packs them its own way ([`Codes::hold_loose`]).
    pub(crate) fn set(
        &mut self,
        codes: Vec<u32>,
        most: usize,
        loose: bool,
        run: Runner<'_>,
    ) -> Result<(), Error> {
        let rows = codes.len();
        if (loose && self.hold_loose(rows)) || (most >= FLAT.get() && rows <= FLAT_ROWS.get()) {
            *self = Codes::of_flat(codes);
            return Ok(());
        }
        *self = Codes::default();
        let blocks: Vec<&[u32]> = codes.chunks(BLOCK.saturating_mul(TASK.get())).collect();
        self.extend_from_blocks(&blocks, most, run)
    }

    /// The codes of `blocks`, one after the other, as they are.
    fn set_flat<B: AsRef<[u32]> + Sync>(&mut self, blocks: &[B], run: Runner<'_>) -> Result<(), Error> {
        // (memory the system gives zeroed: the threads that fill it are the first to touch it)
        let mut flat = vec![0u32; blocks.iter().map(|b| b.as_ref().len()).sum()];
        let mut rest = flat.as_mut_slice();
        let mut parts = Vec::with_capacity(blocks.len());
        for block in blocks {
            let (now, after) = rest.split_at_mut(block.as_ref().len().min(rest.len()));
            parts.push(Mutex::new(now));
            rest = after;
        }
        let done = run(blocks.len(), &|b| {
            if let (Some(part), Some(block)) = (parts.get(b), blocks.get(b)) {
                let mut part = part.lock().unwrap_or_else(PoisonError::into_inner);
                part.copy_from_slice(block.as_ref());
            }
        });
        drop(parts);
        self.flat = flat;
        if done { Ok(()) } else { Err(unfinished()) }
    }

    /// Writes the codes of the rows from `from` on to `out`, those there are.
    pub fn copy_to(&self, from: usize, out: &mut [u32]) {
        let flat = self.flat.get(from..).unwrap_or_default();
        let (now, out) = out.split_at_mut(flat.len().min(out.len()));
        now.copy_from_slice(flat.get(..now.len()).unwrap_or_default());
        let from = from.saturating_add(now.len()).saturating_sub(self.flat.len());
        let (mut at, mut out, mut room) = (from, out, Vec::new());
        while !out.is_empty() {
            let index = at / BLOCK;
            // (a whole block is unpacked where it goes)
            if let (Some(b), 0, true) = (self.blocks.get(index), at % BLOCK, out.len() >= BLOCK) {
                let (now, rest) = std::mem::take(&mut out).split_at_mut(BLOCK);
                b.unpack(&self.words, now);
                (out, at) = (rest, at.saturating_add(BLOCK));
                continue;
            }
            let rows = self.block(index, &mut room).get(at % BLOCK..).unwrap_or_default();
            let n = rows.len().min(out.len());
            if n == 0 {
                return;
            }
            let (now, rest) = std::mem::take(&mut out).split_at_mut(n);
            now.copy_from_slice(rows.get(..n).unwrap_or_default());
            (out, at) = (rest, at.saturating_add(n));
        }
    }

    /// `codes` as they are; rows that follow are packed.
    pub(crate) fn of_flat(codes: Vec<u32>) -> Codes {
        Codes {
            flat: codes,
            ..Codes::default()
        }
    }

    /// Adds the rows of `codes`, whose code `c` is `places[c]` here.
    pub(crate) fn extend_placed(&mut self, codes: &Codes, places: &[u32]) {
        let of = |c: &u32| places.get(*c as usize).copied().unwrap_or(0);
        let mut add = |rows: &[u32]| self.extend(rows.iter().map(of));
        add(&codes.flat);
        let mut room = Vec::new();
        for index in 0..=codes.blocks.len() {
            add(codes.block(index, &mut room));
        }
    }

    /// Adds the rows of `codes`, `of` telling the new code of each.
    pub fn extend_mapped(&mut self, codes: impl Iterator<Item = u32>, of: impl Fn(u32) -> u32) {
        self.extend(codes.map(of));
    }

    /// Packs the tail, a whole block.
    fn seal(&mut self) {
        let block = Block::of(&self.tail, &mut self.words);
        self.sealed = self.tail.last().copied().unwrap_or(0);
        self.blocks.push(block);
        self.tail.clear();
    }

    /// Rows.
    pub fn len(&self) -> usize {
        self.blocks
            .len()
            .saturating_mul(BLOCK)
            .saturating_add(self.tail.len())
            .saturating_add(self.flat.len())
    }

    pub fn is_empty(&self) -> bool {
        self.flat.is_empty() && self.blocks.is_empty() && self.tail.is_empty()
    }

    /// The code of the last row.
    #[inline]
    pub fn last(&self) -> Option<u32> {
        match self.tail.last() {
            Some(c) => Some(*c),
            None if self.blocks.is_empty() => self.flat.last().copied(),
            None => Some(self.sealed),
        }
    }

    /// The code of row `row`.
    pub fn get(&self, row: usize) -> Option<u32> {
        let Some(row) = row.checked_sub(self.flat.len()) else {
            return self.flat.get(row).copied();
        };
        match self.blocks.get(row / BLOCK) {
            Some(b) => Some(b.get(row % BLOCK, &self.words)),
            None => {
                let first = self.blocks.len().saturating_mul(BLOCK);
                self.tail.get(row.checked_sub(first)?).copied()
            }
        }
    }

    /// The codes row by row.
    pub fn iter(&self) -> Iter<'_> {
        Iter {
            codes: self,
            flat: self.flat.iter(),
            next: 0,
            rows: Vec::new(),
            at: 0,
        }
    }

    /// The codes of rows `start..end`; `None` past the last one.
    pub fn range(&self, start: usize, end: usize) -> Option<Vec<u32>> {
        let rows = end.checked_sub(start).filter(|_| end <= self.len())?;
        Some(self.map_range(start, rows, |c| c))
    }

    /// `f` of each code of the rows `from..from + n`, in order, those there are.
    pub fn map_range<T>(&self, from: usize, n: usize, f: impl Fn(u32) -> T) -> Vec<T> {
        let end = from.saturating_add(n).min(self.len());
        let mut out = Vec::with_capacity(end.saturating_sub(from));
        let flat = self.flat.get(from..end.min(self.flat.len()));
        out.extend(flat.unwrap_or_default().iter().map(|c| f(*c)));
        let mut block = Vec::new();
        let held = self.flat.len();
        let (mut at, end) = (from.max(held) - held, end.saturating_sub(held));
        while at < end {
            let rows = self.block(at / BLOCK, &mut block);
            let rows = rows.get(at % BLOCK..).unwrap_or_default();
            let part = rows.get(..end - at).unwrap_or(rows);
            if part.is_empty() {
                break;
            }
            out.extend(part.iter().map(|c| f(*c)));
            at += part.len();
        }
        out
    }

    /// Whether the rows `from..from + ids.len()` are there and `id` of the code of each is its number in `ids`.
    pub fn stand_for(&self, from: usize, ids: &[u32], id: impl Fn(u32) -> Option<u32>) -> bool {
        let alike =
            |rows: &[u32], ids: &[u32]| rows.iter().zip(ids).all(|(code, want)| id(*code) == Some(*want));
        let flat = self.flat.get(from..).unwrap_or_default();
        let (now, mut left) = ids.split_at(flat.len().min(ids.len()));
        if !alike(flat, now) {
            return false;
        }
        let mut block = Vec::new();
        let mut at = from.saturating_add(now.len()).saturating_sub(self.flat.len());
        while !left.is_empty() {
            let rows = self.block(at / BLOCK, &mut block);
            let rows = rows.get(at % BLOCK..).unwrap_or_default();
            let n = rows.len().min(left.len());
            let Some((now, after)) = left.split_at_checked(n).filter(|_| n > 0) else {
                return false;
            };
            if !alike(rows, now) {
                return false;
            }
            left = after;
            at = at.saturating_add(n);
        }
        true
    }

    /// The codes of block `index`, or of the tail after the last one, unpacked in `room`.
    fn block<'r>(&'r self, index: usize, room: &'r mut Vec<u32>) -> &'r [u32] {
        match self.blocks.get(index) {
            Some(b) => {
                room.resize(BLOCK, 0);
                b.unpack(&self.words, room);
                room
            }
            None if index == self.blocks.len() => &self.tail,
            None => &[],
        }
    }

    /// The codes, four bytes a row, when they are held so already; else back.
    pub fn into_flat(self) -> Result<Vec<u32>, Codes> {
        if self.blocks.is_empty() && self.tail.is_empty() {
            Ok(self.flat)
        } else {
            Err(self)
        }
    }

    /// The codes, four bytes a row.
    pub fn to_vec(&self) -> Vec<u32> {
        self.map_range(0, self.len(), |c| c)
    }

    /// Bytes the codes take, about.
    pub fn bytes(&self) -> usize {
        self.blocks
            .len()
            .saturating_mul(size_of::<Block>())
            .saturating_add(self.words.len().saturating_mul(8))
            .saturating_add(self.flat.len().saturating_mul(4))
            // (room reserved for the rows to come is not used yet)
            .saturating_add(self.tail.len().saturating_mul(4))
    }

    pub fn shrink_to_fit(&mut self) {
        self.flat.shrink_to_fit();
        self.blocks.shrink_to_fit();
        self.words.shrink_to_fit();
        self.tail.shrink_to_fit();
    }
}

/// The codes of a [`Codes`], a block unpacked at a time.
pub struct Iter<'c> {
    codes: &'c Codes,
    /// Those before the blocks still to come.
    flat: std::slice::Iter<'c, u32>,
    /// The block after the one in `rows`.
    next: usize,
    rows: Vec<u32>,
    at: usize,
}

impl Iterator for Iter<'_> {
    type Item = u32;

    #[inline]
    fn next(&mut self) -> Option<u32> {
        if let Some(code) = self.flat.next() {
            return Some(*code);
        }
        if self.at >= self.rows.len() {
            if self.next > self.codes.blocks.len() {
                return None;
            }
            match self.codes.blocks.get(self.next) {
                Some(b) => {
                    self.rows.resize(BLOCK, 0);
                    b.unpack(&self.codes.words, &mut self.rows);
                }
                None => {
                    self.rows.clear();
                    self.rows.extend_from_slice(&self.codes.tail);
                }
            }
            self.next += 1;
            self.at = 0;
        }
        let code = self.rows.get(self.at).copied();
        self.at += 1;
        code
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let after = self.codes.len().saturating_sub(self.codes.flat.len());
        let begun = self.next.saturating_mul(BLOCK).min(after);
        let left = after - begun + self.rows.len().saturating_sub(self.at) + self.flat.len();
        (left, Some(left))
    }
}

impl ExactSizeIterator for Iter<'_> {}

impl<'c> IntoIterator for &'c Codes {
    type Item = u32;
    type IntoIter = Iter<'c>;

    fn into_iter(self) -> Iter<'c> {
        self.iter()
    }
}

impl From<Vec<u32>> for Codes {
    fn from(codes: Vec<u32>) -> Self {
        let mut out = Codes::with_capacity(codes.len());
        out.extend_from_slice(&codes);
        out
    }
}

impl FromIterator<u32> for Codes {
    fn from_iter<T: IntoIterator<Item = u32>>(codes: T) -> Self {
        let mut out = Codes::default();
        out.extend(codes);
        out
    }
}

impl std::fmt::Debug for Codes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl PartialEq for Codes {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

impl<const N: usize> PartialEq<[u32; N]> for Codes {
    fn eq(&self, other: &[u32; N]) -> bool {
        self.len() == N && self.iter().eq(other.iter().copied())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(seed: &mut u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    }

    /// Codes that count up take no word, whichever they start from, and come back as given.
    #[test]
    fn codes_that_count_up_take_no_word() {
        for from in [0, 1, 77, u32::MAX - 3 * BLOCK as u32] {
            let mut want: Vec<u32> = (0..3 * BLOCK as u32).map(|i| from + i).collect();
            let mut codes = Codes::default();
            codes.extend_from_slice(&want);
            assert_eq!(codes.bytes(), 3 * size_of::<Block>());
            assert_eq!(codes.last(), want.last().copied());
            // the last of a block is another one
            let at = 2 * BLOCK - 1;
            want[at] = from;
            assert!(codes.to_vec() != want);
            let codes = Codes::from(want.clone());
            assert!(codes.bytes() > 3 * size_of::<Block>());
            assert!(codes.to_vec() == want);
            for row in [0, 1, BLOCK - 1, BLOCK, at - 1, at, at + 1, 3 * BLOCK - 1] {
                assert_eq!(codes.get(row), Some(want[row]));
            }
        }
    }

    /// `codes`, then `rows`.
    fn more_of(codes: &Codes, rows: &[u32]) -> Codes {
        let mut all = codes.clone();
        all.extend_from_slice(rows);
        all
    }

    /// Codes of every width come back as they were given, pushed or many at once, read in turn, one by
    /// one or a range, across the ends of blocks.
    #[test]
    fn codes_come_back_as_given() {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        for width in 0..=32u32 {
            let rows = [0, 1, BLOCK - 1, BLOCK, 2 * BLOCK + 77][width as usize % 5].max(width as usize);
            let mask = ((1u64 << width) - 1) as u32;
            let from = [0, 9][width as usize % 2] & !mask;
            let want: Vec<u32> = (0..rows)
                .map(|_| from | (next(&mut seed) as u32 & mask))
                .collect();
            let mut pushed = Codes::default();
            want.iter().for_each(|c| pushed.push(*c));
            let mut many = Codes::with_capacity(rows);
            let cut = if width % 3 == 0 {
                0
            } else {
                next(&mut seed) as usize % (rows + 1)
            };
            many.extend(want[..cut].iter().copied());
            many.shrink_to_fit();
            many.extend(want[cut..].iter().copied());
            assert!(pushed == many);
            assert_eq!((pushed.len(), pushed.last()), (rows, want.last().copied()));
            assert_eq!(pushed.iter().len(), rows);
            assert!(pushed.iter().eq(want.iter().copied()), "width {width}");
            assert!(many.to_vec() == want);
            // put after others in blocks of any size, packed by several threads
            let mut blocks = Codes::default();
            blocks.extend_from_slice(&want[..cut]);
            let size = [1_000, 1 << 16, BLOCK, 40_000][next(&mut seed) as usize % 4];
            let parts: Vec<Vec<u32>> = want[cut..].chunks(size).map(<[u32]>::to_vec).collect();
            let run = |n: usize, task: &(dyn Fn(usize) + Sync)| {
                std::thread::scope(|s| {
                    for lane in 0..3 {
                        s.spawn(move || (lane..n).step_by(3).for_each(task));
                    }
                });
                true
            };
            let most = want.iter().max().map_or(0, |c| *c as usize);
            blocks.extend_from_blocks(&parts, most, &run).unwrap();
            assert!(blocks == pushed, "width {width}, cut {cut}");
            assert_eq!(blocks.iter().len(), rows);
            assert_eq!(blocks.last(), pushed.last());
            // (held as they are when nothing came before them, and still a column others can follow)
            let flat = blocks.clone().into_flat();
            assert_eq!(
                flat.is_ok(),
                rows == 0 || (cut == 0 && most >= FLAT.get()),
                "width {width}"
            );
            assert!(flat.is_ok() || blocks.bytes() == pushed.bytes());
            let mut kept = blocks.clone();
            kept.extend_from_slice(&want);
            kept.push(5);
            kept.extend_from_blocks(&parts, most, &run).unwrap();
            let all = [&want[..], &want[..], &[5], &want[cut..]].concat();
            assert_eq!((kept.len(), kept.last()), (all.len(), all.last().copied()));
            assert!(kept.to_vec() == all);
            // (each code one more there, but for one no place is told of)
            if width > 0 && width < 12 {
                let places: Vec<u32> = (1..=from + mask).collect();
                let of = |c: &u32| if *c == from + mask { 0 } else { *c + 1 };
                for mut to in [Codes::default(), kept.clone()] {
                    let before = to.to_vec();
                    to.extend_placed(&more_of(&blocks, &want), &places);
                    let rows = want.iter().chain(&want).map(of);
                    assert!(to.iter().eq(before.iter().copied().chain(rows)));
                }
            }
            let more = more_of(&blocks, &want);
            assert!(more.iter().eq(want.iter().chain(&want).copied()));
            assert_eq!(more.get(rows), want.first().copied());
            assert!(rows == 0 || more.range(rows - 1, rows + 1) == Some(vec![want[rows - 1], want[0]]));
            for _ in 0..50 {
                let a = next(&mut seed) as usize % (rows + 1);
                let b = a + next(&mut seed) as usize % (rows + 1 - a);
                assert_eq!(pushed.range(a, b).as_deref(), Some(&want[a..b]));
                assert_eq!(pushed.get(a), want.get(a).copied());
                let mut out = vec![7; b - a + 1];
                blocks.copy_to(a, &mut out);
                assert_eq!(&out[..b - a], &want[a..b]);
                assert_eq!(out[b - a], want.get(b).copied().unwrap_or(7));
                // (held as they are, packed, or one after the other)
                let own: Vec<u32> = want.iter().chain(&want).skip(a).take(rows).copied().collect();
                for (codes, ids) in [(&blocks, &want[a..b]), (&more, &own)] {
                    assert!(codes.stand_for(a, ids, Some), "width {width}, cut {cut}");
                    let mut other = ids.to_vec();
                    if let Some(last) = other.last_mut() {
                        *last = last.wrapping_add(1);
                        assert!(!codes.stand_for(a, &other, Some));
                    }
                }
                // (from rows held as they are on to rows packed after them)
                let mut out = vec![7; rows];
                more.copy_to(a, &mut out);
                assert!(out.iter().eq(want.iter().chain(&want).skip(a).take(rows)));
            }
            assert!(pushed.range(0, rows + 1).is_none());
        }
    }

    /// The codes of a column of few values, or that grow, take far less than four bytes a row.
    #[test]
    fn codes_take_the_bits_they_need() {
        let bytes = |code: &dyn Fn(u32) -> u32| {
            let mut c = Codes::default();
            c.extend((0..200_000).map(code));
            c.bytes()
        };
        let plain = 200_000 * 4;
        assert!(bytes(&|i| i % 200) < plain / 3);
        assert!(bytes(&|i| i) < plain / 2);
        assert!(bytes(&|i| i.wrapping_mul(2_654_435_761)) < plain * 11 / 10);
    }

    /// Codes that pass each width at any row, one by one or by blocks, are those given.
    #[test]
    fn codes_come_back_whatever_their_width() {
        // (the odd one is in the second block of three)
        const ROWS: u32 = 2 * BLOCK as u32 + 3_000;
        const ODD: u32 = BLOCK as u32 + 1_700;
        for tops in [
            [3u32, 255],
            [255, 256],
            [200, 65_535],
            [65_535, 65_536],
            [7, 4_000_000_000],
        ] {
            let codes: Vec<u32> = (0..ROWS)
                .map(|i| {
                    if i == ODD {
                        tops[1]
                    } else {
                        i.wrapping_mul(7919) % (tops[0] + 1)
                    }
                })
                .collect();
            let mut pushed = Codes::default();
            codes.iter().for_each(|c| pushed.push(*c));
            let mut mapped = Codes::with_capacity(10);
            mapped.extend_mapped(codes.iter().map(|c| c ^ 1), |c| c ^ 1);
            let mut parts = Codes::default();
            codes.chunks(7_001).for_each(|p| parts.extend_from_slice(p));
            for got in [&pushed, &mapped, &parts, &Codes::from(codes.clone())] {
                assert_eq!(got.to_vec(), codes);
                assert_eq!(got.iter().collect::<Vec<_>>(), codes);
                assert_eq!(got.get(ODD as usize), Some(tops[1]));
                assert_eq!(got.last(), codes.last().copied());
                assert_eq!(
                    got.map_range(ODD as usize - 1, 2, |c| c),
                    codes[ODD as usize - 1..=ODD as usize]
                );
                assert!(
                    got.map_range(ROWS as usize - 1, 9, |c| c).len() == 1 && got.get(ROWS as usize).is_none()
                );
                assert_eq!(got.bytes(), pushed.bytes());
            }
            let bytes = pushed.bytes();
            assert!(bytes < 4 * codes.len() || tops[1] > 65_535);
        }
    }
}
