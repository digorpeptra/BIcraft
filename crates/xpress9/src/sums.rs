//! The checksum of a block, in its match state: XPress9 has one of a block's header alone. Original bicraft code.
//! Role: verify xpress9
//!
//! A block starts with the distances of the four matches before it, for the matches that repeat one. The first block
//! of a session, or one compressed as if it were, has none before it: whatever these distances say, a decoder reads
//! it the same, for the encoder takes a match at one of them only where the bytes are alike. A chunk compressed on
//! its own ([`crate::datamodel::CompressionMode::Fast`]) says there the CRC-32 of the bytes it decodes to, beside
//! [`MARK`], which tells such a block from one that has distances: 80 bits in four numbers of 21, the first of which is
//! set. Between the two, the first block of some says how many bytes they take in the part, so that a reader passes them
//! ([`crate::dec_cells`]): a writer puts it there last, of a block copied too.
//!
//! It tells of damage, as a CRC-32 does, not of a file made to deceive.

use crate::dec_fast::BlockRef;
use crate::misc::BitReader;
use crate::{BLOCK_HEADER_SIZE, BlockHeader};

/// Bits of each distance beside its first one.
const EACH: u32 = 20;

/// Tells a block that has a checksum: one block in 2^20 with four such distances has it by chance.
const MARK: u64 = 0x42B1C;

/// Bits of a length, after those of the checksum and before the mark.
const LENGTH: u32 = 28;

/// The mark of the blocks written before they said lengths, in the place of the length and the mark.
const MARK_ALONE: u64 = 0x4249_6372_6166; // "BIcraf"

/// Where the first distance is in a block, and the bits before its own: how many it has.
const FIRST_AT: usize = 1;
const BITS_OF: usize = 5;

/// The bytes a block starts with that hold all [`of_start`] reads.
pub(crate) const START: usize = BLOCK_HEADER_SIZE + 13;

/// What a block says of itself, and of those after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Said {
    pub sum: u32,
    /// Bytes that some chunks take in the part, from this one's envelope on ([`crate::dec_cells`]); 0: not said.
    pub takes: usize,
}

/// The four distances that say `sum`, and no length: with room for one, or as they were before there were lengths.
pub(crate) fn distances(sum: u32, room: bool) -> [usize; 4] {
    let above = if room { MARK << LENGTH } else { MARK_ALONE };
    let bits = u128::from(above) << 32 | u128::from(sum);
    [0, 1, 2, 3].map(|i| 1usize << EACH | (bits >> (EACH * i)) as usize & ((1 << EACH) - 1))
}

/// What four distances say; `None`: they are distances.
pub(crate) fn said(distances: &[usize; 4]) -> Option<Said> {
    let mut bits = 0u128;
    for (d, i) in distances.iter().zip(0u32..) {
        if d >> EACH != 1 {
            return None;
        }
        bits |= ((d & ((1 << EACH) - 1)) as u128) << (EACH * i);
    }
    let (sum, after) = (bits as u32, (bits >> 32) as u64);
    let takes = match (after >> LENGTH == MARK, after == MARK_ALONE) {
        (true, _) => usize::try_from(after & ((1 << LENGTH) - 1)).ok()?,
        (_, true) => 0,
        _ => return None,
    };
    Some(Said { sum, takes })
}

/// What the block that `bytes` start with says; [`START`] of them are enough.
pub(crate) fn of_start(header: &BlockHeader, bytes: &[u8]) -> Option<Said> {
    if header.mtf_entry_count() != 4 {
        return None;
    }
    let mut bits = BitReader::new(bytes.get(BLOCK_HEADER_SIZE..)?);
    let _repeats = bits.load(1);
    let mut read = [0; 4];
    for d in &mut read {
        let msb = bits.load(5);
        *d = usize::try_from(bits.load(msb)).ok()? | 1usize.checked_shl(msb)?;
    }
    said(&read)
}

/// The checksum that a block says.
pub(crate) fn of_block(block: &BlockRef<'_>) -> Option<u32> {
    of_start(&block.header, block.bytes).map(|s| s.sum)
}

/// Whether the block that `bytes` start with was written to have a length, said or not.
pub(crate) fn has_room(header: &BlockHeader, bytes: &[u8]) -> bool {
    of_start(header, bytes).is_some() && bits_above(bytes) >> LENGTH == MARK
}

/// Makes the one block of `payload`, which decodes to `len` bytes, say that `takes`; it says no length when it says no sum,
/// or when it then no longer decodes to the same bytes: a match may be at the distance its bits were before.
pub(crate) fn say_length(payload: &mut [u8], len: u32, takes: usize) {
    let said = |payload: &[u8]| of_start(&BlockHeader::parse(payload).ok()?, payload);
    let Some(before) = said(payload) else {
        return;
    };
    let takes = if takes >> LENGTH == 0 { takes as u64 } else { 0 };
    let above = bits_above(payload);
    let alone = above == MARK_ALONE;
    // (what the encoder wrote it with: the bytes are right with these bits, whatever its matches)
    let own = if alone { above } else { MARK << LENGTH };
    let new = if alone && takes == 0 {
        above
    } else {
        MARK << LENGTH | takes
    };
    if above == new {
        return;
    }
    put_above(payload, new);
    // (a match at such a distance is in a chunk longer than it)
    let right = len as usize <= 1 << EACH
        || crate::dec_par::decoded_alone(payload, len as usize).is_some_and(|b| of(&b) == before.sum);
    if !right {
        put_above(payload, own);
    }
}

/// Where the bits after the checksum are in a block, the lowest first: in the second, the third and the fourth distances.
fn places_above() -> impl Iterator<Item = usize> {
    let each = EACH as usize;
    (32..4 * each).map(move |at| {
        BLOCK_HEADER_SIZE * 8 + FIRST_AT + (at / each) * (BITS_OF + each) + BITS_OF + at % each
    })
}

/// These bits: a length and [`MARK`], or [`MARK_ALONE`].
fn bits_above(payload: &[u8]) -> u64 {
    let bit = |place: usize| {
        payload
            .get(place / 8)
            .map_or(0, |b| u64::from(b >> (place % 8) & 1))
    };
    places_above()
        .zip(0u32..)
        .fold(0, |bits, (place, i)| bits | bit(place) << i)
}

fn put_above(payload: &mut [u8], bits: u64) {
    for (place, i) in places_above().zip(0u32..) {
        if let Some(b) = payload.get_mut(place / 8) {
            let mask = 1u8 << (place % 8);
            *b = if bits >> i & 1 == 1 { *b | mask } else { *b & !mask };
        }
    }
}

/// The checksum of the bytes a block decodes to.
pub(crate) fn of(bytes: &[u8]) -> u32 {
    crc32fast::hash(bytes)
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn distances_say_the_sum_and_no_others_do() {
        for sum in [0, 1, u32::MAX, 0x1234_5678, 1 << 19, 1 << 20, 1 << 31] {
            assert_eq!(said(&distances(sum, false)), Some(Said { sum, takes: 0 }));
            let d = distances(sum, true);
            assert_eq!(said(&d), Some(Said { sum, takes: 0 }));
            for i in 0..4 {
                for bit in 0..22 {
                    let mut other = d;
                    other[i] ^= 1 << bit;
                    assert_ne!(said(&other), said(&d));
                }
            }
        }
        assert_eq!(said(&[1; 4]), None);
        assert_eq!(said(&[1 << EACH; 4]), None);
    }
}
