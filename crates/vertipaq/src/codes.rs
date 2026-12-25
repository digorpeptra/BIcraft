//! The code of each row of a column being loaded, in as few bits as the codes need: blocks of
//! [`BLOCK`] rows, each packed over its smallest code once it is full, then the rows of the block being
//! filled as they come. A column of a few hundred values takes about a byte a row, one of keys that
//! grow less than two.
//!
//! Role: pack row

/// Rows of a packed block.
const BLOCK: usize = 1 << 14;

/// The code of each row of a column.
#[derive(Clone, Default)]
pub struct Codes {
    blocks: Vec<Block>,
    /// The blocks' codes, one block after the other: one buffer, that of a long column given back to the
    /// system once it is let go of, where as many small ones would stay with the process.
    words: Vec<u64>,
    /// The last code of the last block.
    sealed: u32,
    /// The rows after the blocks', fewer than [`BLOCK`].
    tail: Vec<u32>,
}

/// [`BLOCK`] codes, each its difference from `least` in `width` bits, from the lowest bit of word
/// `start` on.
#[derive(Clone, Copy)]
struct Block {
    least: u32,
    width: u32,
    start: usize,
}

impl Block {
    /// Packs `codes` after `words`.
    fn of(codes: &[u32], words: &mut Vec<u64>) -> Block {
        let (least, most) = codes
            .iter()
            .fold((u32::MAX, 0), |(lo, hi), &c| (lo.min(c), hi.max(c)));
        let width = u32::BITS - most.saturating_sub(least).leading_zeros();
        let start = words.len();
        let (mut word, mut used) = (0u64, 0u32);
        if width > 0 {
            for &c in codes {
                let c = u64::from(c.saturating_sub(least));
                word |= c << used;
                used += width;
                if used >= 64 {
                    words.push(word);
                    used -= 64;
                    // the bits of `c` left out of the word, none when it ends there
                    word = c.checked_shr(width - used).unwrap_or(0);
                }
            }
            if used > 0 {
                words.push(word);
            }
        }
        Block { least, width, start }
    }

    fn mask(&self) -> u64 {
        (1u64 << self.width) - 1
    }

    /// The code of row `row` of the block.
    fn get(&self, row: usize, words: &[u64]) -> u32 {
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
        let mask = self.mask();
        let mut words = words.get(self.start..).unwrap_or_default().iter().copied();
        let (mut word, mut left) = (0u64, 0u32);
        for o in out {
            let v = if left >= self.width {
                let v = word;
                word >>= self.width;
                left -= self.width;
                v
            } else {
                let next = words.next().unwrap_or(0);
                let v = word | next << left;
                let taken = self.width - left;
                word = next >> taken;
                left = 64 - taken;
                v
            };
            *o = self.least.wrapping_add((v & mask) as u32);
        }
    }
}

impl Codes {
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
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty() && self.tail.is_empty()
    }

    /// The code of the last row.
    #[inline]
    pub fn last(&self) -> Option<u32> {
        match self.tail.last() {
            Some(c) => Some(*c),
            None => (!self.blocks.is_empty()).then_some(self.sealed),
        }
    }

    /// The code of row `row`.
    pub fn get(&self, row: usize) -> Option<u32> {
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
        let mut block = Vec::new();
        let mut at = from;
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
            // (room reserved for the rows to come is not used yet)
            .saturating_add(self.tail.len().saturating_mul(4))
    }

    pub fn shrink_to_fit(&mut self) {
        self.blocks.shrink_to_fit();
        self.words.shrink_to_fit();
        self.tail.shrink_to_fit();
    }
}

/// The codes of a [`Codes`], a block unpacked at a time.
pub struct Iter<'c> {
    codes: &'c Codes,
    /// The block after the one in `rows`.
    next: usize,
    rows: Vec<u32>,
    at: usize,
}

impl Iterator for Iter<'_> {
    type Item = u32;

    #[inline]
    fn next(&mut self) -> Option<u32> {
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
        let begun = self.next.saturating_mul(BLOCK).min(self.codes.len());
        let left = self.codes.len() - begun + self.rows.len().saturating_sub(self.at);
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
            let cut = next(&mut seed) as usize % (rows + 1);
            many.extend(want[..cut].iter().copied());
            many.shrink_to_fit();
            many.extend(want[cut..].iter().copied());
            assert!(pushed == many);
            assert_eq!((pushed.len(), pushed.last()), (rows, want.last().copied()));
            assert_eq!(pushed.iter().len(), rows);
            assert!(pushed.iter().eq(want.iter().copied()), "width {width}");
            assert!(many.to_vec() == want);
            for _ in 0..50 {
                let a = next(&mut seed) as usize % (rows + 1);
                let b = a + next(&mut seed) as usize % (rows + 1 - a);
                assert_eq!(pushed.range(a, b).as_deref(), Some(&want[a..b]));
                assert_eq!(pushed.get(a), want.get(a).copied());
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
