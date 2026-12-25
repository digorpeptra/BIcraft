//! DEFLATE (RFC 1951) in a GZIP member (RFC 1952), into a buffer of the page's announced size.
//!
//! Role: decompress page (fast-path)
//!
//! A page is one member whose size is known, so the whole of it is read and written in two loops: one
//! that looks at eight bytes ahead of both ends and asks nothing else, and one for the last bytes. What
//! is not that (several members, a damaged one, another size) is `None`: `flate2` has the last word on
//! it ([`crate::codec`]).

use crate::wild;

/// The bits of a code looked up at once; the rest of a longer code is looked up in a table of its own.
const FIRST: u32 = 10;
/// The longest code.
const LONGEST: usize = 15;

/// What a code stands for: in an entry of a table, the bits it takes (the low byte), then the extra bits
/// that follow it, its kind and its value.
const LITERAL: u32 = 0;
const LENGTH: u32 = 1 << 12;
const END: u32 = 2 << 12;
/// The rest of the code is in the table at the value, of as many bits as the entry has extra ones.
const MORE: u32 = 3 << 12;
const NONE: u32 = 4 << 12;
const KIND: u32 = 7 << 12;

const LENGTHS: [(u16, u8); 29] = [
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 0),
    (11, 1),
    (13, 1),
    (15, 1),
    (17, 1),
    (19, 2),
    (23, 2),
    (27, 2),
    (31, 2),
    (35, 3),
    (43, 3),
    (51, 3),
    (59, 3),
    (67, 4),
    (83, 4),
    (99, 4),
    (115, 4),
    (131, 5),
    (163, 5),
    (195, 5),
    (227, 5),
    (258, 0),
];

/// The entry of a literal, a length or the end of a block, but for the bits of its code.
fn literal(symbol: usize) -> u32 {
    match symbol {
        0..=255 => (symbol as u32) << 16 | LITERAL,
        256 => END,
        _ => match LENGTHS.get(symbol - 257) {
            Some((base, extra)) => u32::from(*base) << 16 | u32::from(*extra) << 8 | LENGTH,
            None => NONE,
        },
    }
}

/// The entry of a distance, but for the bits of its code.
fn distance(symbol: usize) -> u32 {
    match symbol as u32 {
        s @ 0..=3 => (s + 1) << 16 | LENGTH,
        s @ 4..=29 => {
            let extra = s / 2 - 1;
            (((2 + s % 2) << extra) + 1) << 16 | extra << 8 | LENGTH
        }
        _ => NONE,
    }
}

/// A table of the codes of `lens` bits each (0: no code), `entry` giving what each stands for. A code in
/// which some patterns stand for nothing is taken only when it has one symbol, as a block without
/// matches may write its distances.
fn table(lens: &[u8], entry: impl Fn(usize) -> u32, out: &mut Vec<u32>) -> Option<()> {
    let mut counts = [0u32; LONGEST + 1];
    for len in lens {
        *counts.get_mut(usize::from(*len))? += 1;
    }
    counts[0] = 0;
    let used: u32 = counts.iter().sum();
    let mut codes = [0u32; LONGEST + 2];
    let mut code = 0u32;
    for len in 1..=LONGEST {
        code = (code + counts.get(len - 1)?) << 1;
        *codes.get_mut(len)? = code;
    }
    // patterns no code has, in codes of the longest length
    let taken: u32 = (1..=LONGEST)
        .map(|len| counts.get(len).copied().unwrap_or(0) << (LONGEST - len))
        .sum();
    if taken > 1 << LONGEST || taken < 1 << LONGEST && used > 1 {
        return None;
    }
    out.clear();
    out.resize(1 << FIRST, NONE);
    // the longest code of each table of the rest of codes
    let mut rest = [0u8; 1 << FIRST];
    let mut each = codes;
    for (symbol, len) in lens.iter().enumerate().filter(|(_, len)| **len > 0) {
        let next = each.get_mut(usize::from(*len))?;
        // the first bit of a code is the lowest of the stream
        let bits = next.reverse_bits() >> (32 - u32::from(*len));
        *next += 1;
        let entry = entry(symbol);
        if u32::from(*len) <= FIRST {
            let slots = out
                .iter_mut()
                .take(1 << FIRST)
                .skip(bits as usize)
                .step_by(1 << len);
            slots.for_each(|slot| *slot = entry | u32::from(*len));
        } else {
            let first = rest.get_mut(bits as usize & ((1 << FIRST) - 1))?;
            *first = (*first).max(*len - FIRST as u8);
        }
    }
    for (first, more) in rest.iter().enumerate().filter(|(_, more)| **more > 0) {
        let at = out.len();
        *out.get_mut(first)? = (at as u32) << 16 | MORE | u32::from(*more) << 8 | FIRST;
        out.resize(at + (1 << more), NONE);
    }
    let mut each = codes;
    for (symbol, len) in lens.iter().enumerate().filter(|(_, len)| **len > 0) {
        let next = each.get_mut(usize::from(*len))?;
        let bits = next.reverse_bits() >> (32 - u32::from(*len));
        *next += 1;
        if u32::from(*len) > FIRST {
            let first = *out.get(bits as usize & ((1 << FIRST) - 1))?;
            let (at, more) = ((first >> 16) as usize, first >> 8 & 15);
            let own = u32::from(*len) - FIRST;
            let slots = out.get_mut(at..at + (1 << more))?;
            let slots = slots.iter_mut().skip((bits >> FIRST) as usize).step_by(1 << own);
            slots.for_each(|slot| *slot = entry(symbol) | own);
        }
    }
    Some(())
}

/// The bits of a stream, the lowest of each byte first.
struct Bits<'a> {
    input: &'a [u8],
    at: usize,
    bits: u64,
    /// How many are in `bits`, below 64.
    have: u32,
    /// Zeros given after the last byte, in bytes.
    past: usize,
}

impl Bits<'_> {
    /// Brings at least 56 bits; past the end of the input they are zeros.
    #[inline(always)]
    fn fill(&mut self) {
        if let Some(word) = self.input.get(self.at..).and_then(<[u8]>::first_chunk::<8>) {
            self.bits |= u64::from_le_bytes(*word) << self.have;
            let bytes = (63 - self.have) >> 3;
            self.at += bytes as usize;
            self.have += bytes * 8;
            return;
        }
        while self.have < 56 {
            match self.input.get(self.at) {
                Some(b) => {
                    self.bits |= u64::from(*b) << self.have;
                    self.at += 1;
                }
                None => self.past += 1,
            }
            self.have += 8;
        }
    }

    #[inline(always)]
    fn skip(&mut self, n: u32) {
        self.bits >>= n;
        self.have -= n;
    }

    /// The next `n` bits (at most 32 of those brought).
    #[inline(always)]
    fn take(&mut self, n: u32) -> u32 {
        let v = self.bits & ((1 << n) - 1);
        self.skip(n);
        v as u32
    }

    /// What the next code stands for.
    #[inline(always)]
    fn code(&mut self, table: &[u32]) -> u32 {
        let entry = table
            .get(self.bits as usize & ((1 << FIRST) - 1))
            .copied()
            .unwrap_or(NONE);
        if entry & KIND != MORE {
            self.skip(entry & 0xff);
            return entry;
        }
        self.skip(FIRST);
        let more = self.bits as usize & ((1 << (entry >> 8 & 15)) - 1);
        let entry = table.get((entry >> 16) as usize + more).copied().unwrap_or(NONE);
        self.skip(entry & 0xff);
        entry
    }

    /// Goes to the next whole byte: where it is in the input.
    fn byte(&mut self) -> Option<usize> {
        let held = (self.have / 8) as usize;
        let at = self.at.checked_add(self.past)?.checked_sub(held)?;
        (at <= self.input.len()).then_some(at)
    }
}

/// The code lengths of a block's two alphabets.
fn lengths(bits: &mut Bits<'_>, codes: &mut Vec<u32>) -> Option<([u8; 320], usize, usize)> {
    const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
    bits.fill();
    let literals = bits.take(5) as usize + 257;
    let distances = bits.take(5) as usize + 1;
    let given = bits.take(4) as usize + 4;
    let mut own = [0u8; 19];
    for place in ORDER.iter().take(given) {
        bits.fill();
        *own.get_mut(*place)? = bits.take(3) as u8;
    }
    table(&own, |symbol| (symbol as u32) << 16, codes)?;
    let all = literals + distances;
    let mut lens = [0u8; 320];
    let mut at = 0;
    while at < all {
        bits.fill();
        let entry = bits.code(codes);
        if entry & KIND != LITERAL {
            return None;
        }
        let (value, times) = match entry >> 16 {
            len @ 0..=15 => (len as u8, 1),
            16 => (*lens.get(at.checked_sub(1)?)?, 3 + bits.take(2) as usize),
            17 => (0, 3 + bits.take(3) as usize),
            _ => (0, 11 + bits.take(7) as usize),
        };
        lens.get_mut(at..at + times)
            .filter(|_| at + times <= all)?
            .fill(value);
        at += times;
    }
    Some((lens, literals, distances))
}

/// Where the compressed data of a GZIP member starts.
fn member(input: &[u8]) -> Option<usize> {
    let [0x1f, 0x8b, 8, flags, ..] = input else {
        return None;
    };
    // a checksum of the header is not checked here
    if flags & 0b1110_0010 != 0 {
        return None;
    }
    let mut at = 10usize;
    if flags & 4 != 0 {
        let len = input.get(at..)?.first_chunk::<2>()?;
        at += 2 + usize::from(u16::from_le_bytes(*len));
    }
    for text in [8, 16] {
        if flags & text != 0 {
            at += input.get(at..)?.iter().position(|b| *b == 0)? + 1;
        }
    }
    Some(at)
}

/// The bytes past the end of `out` that a match may be written over.
const ROOM: usize = 258 + wild::SPARE;

/// The bytes of the only member of `input`, `size` of them, written in `spare`; `None` when it is not
/// one such member, or a damaged one.
pub(crate) fn gzip(input: &[u8], size: usize, spare: Vec<u8>) -> Option<Vec<u8>> {
    let start = member(input)?;
    let mut out = wild::buffer(spare, size, ROOM)?;
    let mut bits = Bits {
        input,
        at: start,
        bits: 0,
        have: 0,
        past: 0,
    };
    let mut to = 0usize;
    let (mut literals, mut distances, mut codes) = (Vec::new(), Vec::new(), Vec::new());
    loop {
        bits.fill();
        let last = bits.take(1) == 1;
        match bits.take(2) {
            0 => {
                let at = {
                    let odd = bits.have % 8;
                    bits.skip(odd);
                    bits.byte()?
                };
                let len = input.get(at..)?.first_chunk::<4>()?;
                let [a, b, c, d] = *len;
                let len = u16::from_le_bytes([a, b]);
                if len != !u16::from_le_bytes([c, d]) {
                    return None;
                }
                let from = at + 4;
                let end = from + usize::from(len);
                let stored = input.get(from..end)?;
                if to + stored.len() > size {
                    return None;
                }
                out.get_mut(to..to + stored.len())?.copy_from_slice(stored);
                to += stored.len();
                bits = Bits {
                    input,
                    at: end,
                    bits: 0,
                    have: 0,
                    past: 0,
                };
            }
            kind @ (1 | 2) => {
                if kind == 1 {
                    let lens: [u8; 288] = std::array::from_fn(|symbol| match symbol {
                        0..=143 => 8,
                        144..=255 => 9,
                        256..=279 => 7,
                        _ => 8,
                    });
                    table(&lens, literal, &mut literals)?;
                    table(&[5; 32], distance, &mut distances)?;
                } else {
                    let (lens, l, d) = lengths(&mut bits, &mut codes)?;
                    table(lens.get(..l)?, literal, &mut literals)?;
                    table(lens.get(l..l + d)?, distance, &mut distances)?;
                }
                to = block(&mut bits, (&literals, &distances), &mut out, to, size)?;
            }
            _ => return None,
        }
        // bits past the end were read
        if bits.past * 8 > bits.have as usize {
            return None;
        }
        if last {
            break;
        }
    }
    let odd = bits.have % 8;
    bits.skip(odd);
    let end = bits.byte()?;
    // the checksum and the length, then nothing
    let [a, b, c, d, e, f, g, h] = *input.get(end..)?.first_chunk::<8>()?;
    let whole = to == size && input.len() == end + 8 && u32::from_le_bytes([e, f, g, h]) == size as u32;
    if !whole {
        return None;
    }
    out.truncate(size);
    let mut sum = flate2::Crc::new();
    sum.update(&out);
    (sum.sum() == u32::from_le_bytes([a, b, c, d])).then_some(out)
}

/// The rest of a block of codes, written from `to` on; where it ends.
fn block(
    bits: &mut Bits<'_>,
    (literals, distances): (&[u32], &[u32]),
    out: &mut [u8],
    mut to: usize,
    size: usize,
) -> Option<usize> {
    // the table of a block always has the first codes, whose place needs no check
    let first = literals.first_chunk::<{ 1 << FIRST }>()?;
    loop {
        if to > size {
            return None;
        }
        bits.fill();
        let mut entry = *first.get(bits.bits as usize & ((1 << FIRST) - 1))?;
        // three short literals fit the bits brought, and what follows them is looked up again
        let mut written = 0;
        while entry & KIND == LITERAL && written < 4 {
            bits.skip(entry & 0xff);
            *out.get_mut(to)? = (entry >> 16) as u8;
            to += 1;
            written += 1;
            entry = *first.get(bits.bits as usize & ((1 << FIRST) - 1))?;
        }
        if written == 4 {
            continue;
        }
        if written > 0 {
            bits.fill();
        }
        let entry = bits.code(literals);
        match entry & KIND {
            LITERAL => {
                *out.get_mut(to)? = (entry >> 16) as u8;
                to += 1;
            }
            LENGTH => {
                let len = (entry >> 16) + bits.take(entry >> 8 & 15);
                bits.fill();
                let back = bits.code(distances);
                if back & KIND != LENGTH {
                    return None;
                }
                let back = (back >> 16) + bits.take(back >> 8 & 15);
                if to >= size {
                    return None;
                }
                to = wild::repeat(out, to, back as usize, len as usize)?;
            }
            END => return (to <= size).then_some(to),
            _ => return None,
        }
        if bits.past > 8 {
            return None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    /// Members of every level are read as `flate2` reads them, whatever the buffer held: stored, fixed and
    /// dynamic blocks, codes longer than the first table, matches of every distance; changed or cut, they
    /// are refused, or what `flate2` reads.
    #[test]
    fn members_are_read_as_another_decoder_reads_them() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut below = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            ((seed >> 20) % n.max(1) as u64) as usize
        };
        let (mut long, mut read) = (0, 0);
        for round in 0..250u32 {
            let size = [0, 1, 20, 500, 9000, 70_000][below(6)];
            let kind = below(4);
            let mut page: Vec<u8> = Vec::new();
            while page.len() < size {
                match kind {
                    0 => page.push(below(256) as u8),
                    // bytes some of which are rare, so that their codes are long
                    1 => page.push((below(1 << 16) as u64 + 1).ilog2() as u8 * 3 + below(2) as u8),
                    2 => page.extend(format!("{};", below(3000)).as_bytes()),
                    _ => {
                        page.push(below(256) as u8);
                        let far = 1 + below(40_000);
                        let from = page.len() - 1 - below(page.len().min(far));
                        for k in 0..below(300) {
                            page.push(page[from + k]);
                        }
                    }
                }
            }
            let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::new(round % 10));
            packed.write_all(&page).unwrap();
            let packed = packed.finish().unwrap();
            let got = gzip(&packed, page.len(), vec![0xAA; below(100)]);
            assert!(
                got.as_ref() == Some(&page),
                "round {round}, kind {kind}, {size} bytes"
            );
            assert_eq!(gzip(&packed, page.len() + 1, Vec::new()), None);
            long += usize::from(kind == 1 && size > 5000 && round % 10 > 0);
            for _ in 0..12 {
                let mut bytes = packed.clone();
                let at = below(bytes.len());
                bytes[at] = below(256) as u8;
                bytes.truncate(if below(4) == 0 {
                    below(bytes.len())
                } else {
                    bytes.len()
                });
                if let Some(got) = gzip(&bytes, page.len(), Vec::new()) {
                    let mut want = Vec::new();
                    let mut other = flate2::read::MultiGzDecoder::new(&bytes[..]);
                    other.read_to_end(&mut want).unwrap();
                    assert!(got == want);
                    read += 1;
                }
            }
        }
        assert!(long > 5 && read > 50, "{long} {read}");
        // a name, a comment and an extra field before the data
        let mut named = flate2::GzBuilder::new()
            .filename("page")
            .comment("of a test")
            .extra(vec![1, 2, 3])
            .write(Vec::new(), flate2::Compression::fast());
        named.write_all(b"parquet").unwrap();
        let named = named.finish().unwrap();
        assert_eq!(gzip(&named, 7, Vec::new()).as_deref(), Some(&b"parquet"[..]));
        // two members are `flate2`'s to read
        assert_eq!(gzip(&[&named[..], &named[..]].concat(), 14, Vec::new()), None);
    }
}
