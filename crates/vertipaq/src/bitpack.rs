//! `XMRENoSplit<N>` bit packing ([MS-XLDM] §2.7.1).
//!
//! Each little-endian `u64` word holds `64 / N` values of `N` bits, the first value in the
//! lowest bits. Values never straddle two words; the unused high bits of a word are zero.

use crate::compression::BIT_WIDTHS;

/// Values held by one 64-bit word at bit width `width` (0 for an invalid width).
pub fn values_per_word(width: u8) -> usize {
    if BIT_WIDTHS.contains(&width) {
        64 / usize::from(width)
    } else {
        0
    }
}

/// Number of `u64` words needed to pack `count` values at `width` bits.
pub fn words_needed(count: usize, width: u8) -> Option<usize> {
    let per = values_per_word(width);
    if per == 0 {
        return None;
    }
    Some(count.div_ceil(per))
}

/// `$f::<bits of a value, values of a word>($arg...)` for an allowed `$width`, `$other` for another one: a loop
/// whose bounds the compiler knows.
macro_rules! of_width {
    ($width:expr, $f:ident($($arg:expr),*), $other:expr) => {
        match $width {
            1 => $f::<1, 64>($($arg),*),
            2 => $f::<2, 32>($($arg),*),
            3 => $f::<3, 21>($($arg),*),
            4 => $f::<4, 16>($($arg),*),
            5 => $f::<5, 12>($($arg),*),
            6 => $f::<6, 10>($($arg),*),
            7 => $f::<7, 9>($($arg),*),
            8 => $f::<8, 8>($($arg),*),
            9 => $f::<9, 7>($($arg),*),
            10 => $f::<10, 6>($($arg),*),
            12 => $f::<12, 5>($($arg),*),
            16 => $f::<16, 4>($($arg),*),
            21 => $f::<21, 3>($($arg),*),
            32 => $f::<32, 2>($($arg),*),
            _ => $other,
        }
    };
}

/// Unpacks the first `count` values of `words` (raw bytes, whole words only).
///
/// Returns `None` when `width` is not an allowed width or the words hold fewer values.
pub fn unpack(words: &[u8], width: u8, count: usize) -> Option<Vec<u32>> {
    let mut out = Vec::new();
    unpack_over(words, width, count, 0, &mut out).then_some(out)
}

/// [`unpack`] of values packed over `base`, added to `out`. `false`, and `out` as it was, when they are not there
/// or when some value the width allows would be over 32 bits once `base` is added.
pub fn unpack_over(words: &[u8], width: u8, count: usize, base: u32, out: &mut Vec<u32>) -> bool {
    let words = words.as_chunks::<8>().0;
    let enough = words.len().checked_mul(values_per_word(width));
    if enough.is_none_or(|n| count > n) || base > u32::MAX - largest(width) {
        return false;
    }
    out.reserve(count);
    of_width!(width, unpack_words(words, count, base, out), return count == 0);
    true
}

/// The largest value of `width` bits.
fn largest(width: u8) -> u32 {
    u32::MAX
        .checked_shr(32u32.saturating_sub(u32::from(width)))
        .unwrap_or(0)
}

fn unpack_words<const W: usize, const P: usize>(
    words: &[[u8; 8]],
    count: usize,
    base: u32,
    out: &mut Vec<u32>,
) {
    let mask = (1u64 << W) - 1;
    // (`W` ≤ 32: the masked value fits in u32)
    let values = |word: &[u8; 8]| -> [u32; P] {
        let word = u64::from_le_bytes(*word);
        std::array::from_fn(|i| ((word >> (i * W)) & mask) as u32 + base)
    };
    let (whole, last) = words.split_at_checked(count / P).unwrap_or((words, &[]));
    for word in whole {
        out.extend_from_slice(&values(word));
    }
    if let Some(word) = last.first() {
        out.extend(values(word).iter().take(count % P));
    }
}

/// Packs `values` at `width` bits (inverse of [`unpack`]); `None` if a value does not fit.
pub fn pack(values: &[u32], width: u8) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    pack_over(values, 0, width, &mut out).then_some(out)
}

/// [`pack`] of the values less `base`, added to `out`; `false` if one does not fit.
pub fn pack_over(values: &[u32], base: u32, width: u8, out: &mut Vec<u8>) -> bool {
    let Some(words) = words_needed(values.len(), width) else {
        return false;
    };
    out.reserve(words.saturating_mul(8));
    of_width!(width, pack_words(values, base, out), false)
}

fn pack_words<const W: usize, const P: usize>(values: &[u32], base: u32, out: &mut Vec<u8>) -> bool {
    // the bits of all the values: none is wider than a word allows (one below `base` has them all)
    let mut met = 0u64;
    let mut word = |values: &[u32]| {
        let mut word = 0u64;
        for (i, v) in values.iter().enumerate() {
            let v = u64::from(v.wrapping_sub(base)) | u64::from(*v < base) << 32;
            met |= v;
            word |= v << (i * W);
        }
        word.to_le_bytes()
    };
    let (whole, last) = values.as_chunks::<P>();
    for some in whole {
        out.extend_from_slice(&word(some));
    }
    if !last.is_empty() {
        out.extend_from_slice(&word(last));
    }
    met >> W == 0
}

/// Smallest allowed bit width that can hold `max_value`.
pub fn width_for(max_value: u32) -> u8 {
    let bits = (32 - max_value.leading_zeros()).max(1);
    BIT_WIDTHS
        .iter()
        .copied()
        .find(|&w| u32::from(w) >= bits)
        .unwrap_or(32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_word_counts() {
        let expected = [64, 32, 21, 16, 12, 10, 9, 8, 7, 6, 5, 4, 3, 2];
        for (w, e) in BIT_WIDTHS.iter().zip(expected) {
            assert_eq!(values_per_word(*w), e, "width {w}");
        }
        assert_eq!(values_per_word(11), 0);
        assert_eq!(values_per_word(0), 0);
    }

    #[test]
    fn known_layout_three_bits() {
        // Values 1..=5 at 3 bits: 0b101_100_011_010_001 in the low bits of word 0.
        let bytes = pack(&[1, 2, 3, 4, 5], 3).unwrap();
        assert_eq!(bytes.len(), 8);
        let w = u64::from_le_bytes(bytes[..8].try_into().unwrap());
        assert_eq!(w, 0b101_100_011_010_001);
        assert_eq!(unpack(&bytes, 3, 5).unwrap(), vec![1, 2, 3, 4, 5]);
    }

    #[test]
    fn values_do_not_straddle_words() {
        // 21 bits: 3 values per word, the 4th starts the next word.
        let vals = [0x1F_FFFF, 7, 0x10_0000, 9];
        let bytes = pack(&vals, 21).unwrap();
        assert_eq!(bytes.len(), 16);
        let w1 = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
        assert_eq!(w1, 9);
        let w0 = u64::from_le_bytes(bytes[..8].try_into().unwrap());
        assert_eq!(w0 >> 63, 0, "top bit unused");
        assert_eq!(unpack(&bytes, 21, 4).unwrap(), vals.to_vec());
    }

    #[test]
    fn round_trip_every_width() {
        for w in BIT_WIDTHS {
            let max = if w == 32 { u32::MAX } else { (1u32 << w) - 1 };
            let vals: Vec<u32> = (0..200u32).map(|i| i.wrapping_mul(2_654_435_761) & max).collect();
            let bytes = pack(&vals, w).unwrap();
            assert_eq!(bytes.len() / 8, words_needed(vals.len(), w).unwrap());
            assert_eq!(unpack(&bytes, w, vals.len()).unwrap(), vals, "width {w}");
        }
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(unpack(&[0; 8], 11, 1), None);
        assert_eq!(unpack(&[0; 8], 32, 3), None);
        assert_eq!(pack(&[8], 3), None);
        assert_eq!(width_for(0), 1);
        assert_eq!(width_for(1023), 10);
        assert_eq!(width_for(1024), 12);
        assert_eq!(width_for(70_000), 21);
        assert_eq!(width_for(u32::MAX), 32);
    }
}
