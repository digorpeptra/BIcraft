//! The checksum of a block, in its match state: XPress9 has one of a block's header alone. Original bicraft code.
//! Role: verify xpress9
//!
//! A block starts with the distances of the four matches before it, for the matches that repeat one. The first block
//! of a session, or one compressed as if it were, has none before it: whatever these distances say, a decoder reads
//! it the same, for the encoder takes a match at one of them only where the bytes are alike. A chunk compressed on
//! its own ([`crate::datamodel::CompressionMode::Fast`]) says there the CRC-32 of the bytes it decodes to, beside
//! [`MARK`], which tells such a block from one that has distances: 80 bits in four numbers of 21, the first of which is
//! set. What a block says is a matter of its bytes alone, so it stays true of one copied to another place.
//!
//! It tells of damage, as a CRC-32 does, not of a file made to deceive.

use crate::BLOCK_HEADER_SIZE;
use crate::dec_fast::BlockRef;
use crate::misc::BitReader;

/// Bits of each distance beside its first one.
const EACH: u32 = 20;

/// Tells a block that has a checksum: one block in 2^48 with four such distances has it by chance.
const MARK: u64 = 0x4249_6372_6166; // "BIcraf"

/// The four distances that say `sum`.
pub(crate) fn distances(sum: u32) -> [usize; 4] {
    let bits = u128::from(MARK) << 32 | u128::from(sum);
    [0, 1, 2, 3].map(|i| 1usize << EACH | (bits >> (EACH * i)) as usize & ((1 << EACH) - 1))
}

/// The checksum that four distances say; `None`: they are distances.
pub(crate) fn said(distances: &[usize; 4]) -> Option<u32> {
    let mut bits = 0u128;
    for (d, i) in distances.iter().zip(0u32..) {
        if d >> EACH != 1 {
            return None;
        }
        bits |= ((d & ((1 << EACH) - 1)) as u128) << (EACH * i);
    }
    (bits >> 32 == u128::from(MARK)).then_some(bits as u32)
}

/// The checksum that a block says.
pub(crate) fn of_block(block: &BlockRef<'_>) -> Option<u32> {
    if block.header.mtf_entry_count() != 4 {
        return None;
    }
    let mut bits = BitReader::new(block.bytes.get(BLOCK_HEADER_SIZE..)?);
    let _repeats = bits.load(1);
    let mut read = [0; 4];
    for d in &mut read {
        let msb = bits.load(5);
        *d = usize::try_from(bits.load(msb)).ok()? | 1usize.checked_shl(msb)?;
    }
    said(&read)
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
            let d = distances(sum);
            assert_eq!(said(&d), Some(sum));
            for i in 0..4 {
                for bit in 0..22 {
                    let mut other = d;
                    other[i] ^= 1 << bit;
                    assert_ne!(said(&other), Some(sum));
                }
            }
        }
        assert_eq!(said(&[1; 4]), None);
        assert_eq!(said(&[1 << EACH; 4]), None);
    }
}
