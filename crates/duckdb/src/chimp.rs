//! DuckDB's two XOR float compressions, Chimp and Patas, for FLOAT and DOUBLE segments that
//! releases up to v0.9 wrote: groups of 1024 values, each value XORed with an earlier one, with
//! each group's metadata written backward from the end the segment's first word gives
//! (docs/formats/duckdb.md, *Chimp* and *Patas*).
//!
//! Role: decompress duckdb column

use crate::alp::Float;
use crate::compress::raw_at;
use crate::{Result, corrupt};

/// Values per group.
const GROUP: usize = 1024;
/// A segment's header: the metadata end.
const HEADER: usize = 4;
/// Earlier values a value can refer to.
const RING: usize = 128;
/// The most leading-zero blocks a group holds (eight 3-bit codes each).
const MAX_LEADING_BLOCKS: usize = GROUP / 8;
/// The leading-zero count each 3-bit code stands for.
const LEADING: [u32; 8] = [0, 8, 12, 16, 18, 20, 22, 24];

fn damaged(kind: &str, what: impl std::fmt::Display) -> crate::Error {
    corrupt(format!("a {kind} segment with {what}"))
}

/// The metadata end the segment's first word gives, inside the segment.
fn metadata_end(b: &[u8], kind: &str) -> Result<usize> {
    let end = raw_at(b, 0, 4).map_err(|_| damaged(kind, "no header"))? as usize;
    if end < HEADER || end > b.len() {
        return Err(damaged(
            kind,
            format!("its metadata end at {end}, outside the segment"),
        ));
    }
    Ok(end)
}

/// Moves the metadata cursor `by` bytes down, staying past the header.
fn down(meta: usize, by: usize, kind: &str) -> Result<usize> {
    meta.checked_sub(by)
        .filter(|&m| m >= HEADER)
        .ok_or_else(|| damaged(kind, "more groups than its metadata holds"))
}

fn byte(b: &[u8], at: usize, kind: &str) -> Result<u8> {
    b.get(at)
        .copied()
        .ok_or_else(|| damaged(kind, "metadata past its end"))
}

fn word16(b: &[u8], at: usize, kind: &str) -> Result<u16> {
    raw_at(b, at, 2)
        .map(|v| v as u16)
        .map_err(|_| damaged(kind, "metadata past its end"))
}

/// A bit stream read most significant bit first.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    /// The next `n` bits (at most 64).
    fn read(&mut self, n: u32) -> Result<u64> {
        if n == 0 {
            return Ok(0);
        }
        let n = n.min(64) as usize;
        let end = self
            .at
            .checked_add(n)
            .filter(|&e| e <= self.data.len().saturating_mul(8))
            .ok_or_else(|| damaged("Chimp", "values past its end"))?;
        let first = self.at / 8;
        let last = end.div_ceil(8);
        let mut acc = 0u128;
        for &x in self.data.get(first..last).unwrap_or_default() {
            acc = acc << 8 | u128::from(x);
        }
        let loaded = (last - first) * 8;
        let shift = loaded - (self.at % 8) - n;
        self.at = end;
        Ok(((acc >> shift) & ((1u128 << n) - 1)) as u64)
    }
}

/// A Chimp segment's values as raw bit patterns. `block_offset` is the segment's offset in its
/// block: DuckDB aligns each group's packed words on an even address of the block.
pub(crate) fn chimp(b: &[u8], block_offset: u64, count: usize, float: Float) -> Result<Vec<u128>> {
    const K: &str = "Chimp";
    let bits = float.bits();
    let mut meta = metadata_end(b, K)?;
    let mut input = Bits {
        data: b.get(HEADER..).unwrap_or_default(),
        at: 0,
    };
    let mut ring = [0u64; RING];
    let mut out = Vec::with_capacity(count);
    while out.len() < count {
        let n = (count - out.len()).min(GROUP);
        // The group's data offset, used by DuckDB for point reads only.
        meta = down(meta, 4, K)?;
        meta = down(meta, 1, K)?;
        let blocks = usize::from(byte(b, meta, K)?);
        if blocks > MAX_LEADING_BLOCKS {
            return Err(damaged(K, format!("{blocks} leading-zero blocks in a group")));
        }
        meta = down(meta, 3 * blocks, K)?;
        let leading_at = meta;
        // The first value of a group has no flag; four 2-bit flags per byte, high bits first.
        let flag_count = n - 1;
        meta = down(meta, flag_count.div_ceil(4), K)?;
        let mut flags = Vec::with_capacity(n);
        flags.push(0u8);
        for i in 0..flag_count {
            let f = byte(b, meta + i / 4, K)?;
            flags.push((f >> (6 - 2 * (i % 4))) & 3);
        }
        let mut leading = Vec::with_capacity(blocks * 8);
        for i in 0..blocks * 8 {
            let w =
                raw_at(b, leading_at + 3 * (i / 8), 3).map_err(|_| damaged(K, "metadata past its end"))?;
            let code = (w >> (3 * (i % 8))) & 7;
            leading.push(LEADING.get(code as usize).copied().unwrap_or_default());
        }
        let packed_count = flags.iter().skip(1).filter(|&&f| f == 1).count();
        meta = down(meta, 2 * packed_count, K)?;
        if (block_offset.wrapping_add(meta as u64)) & 1 == 1 {
            meta = down(meta, 1, K)?;
        }
        let mut packed = Vec::with_capacity(packed_count);
        for k in 0..packed_count {
            packed.push(word16(b, meta + 2 * k, K)?);
        }
        let (mut leading_next, mut packed_next) = (0usize, 0usize);
        let mut zeros: u32 = u32::from(u8::MAX);
        let mut reference = 0u64;
        let mut index = 0usize;
        for (i, &flag) in flags.iter().enumerate() {
            if i == 0 {
                let v = input.read(bits)?;
                if let Some(slot) = ring.get_mut(0) {
                    *slot = v;
                }
                reference = v;
                out.push(u128::from(v));
                continue;
            }
            let v = {
                match flag {
                    0 => {
                        let at = input.read(7)? as usize;
                        ring.get(at).copied().unwrap_or_default()
                    }
                    1 => {
                        let p = packed
                            .get(packed_next)
                            .copied()
                            .ok_or_else(|| damaged(K, "fewer packed words than flags"))?;
                        packed_next += 1;
                        let at = usize::from((p >> 9) & 0x7f);
                        zeros = LEADING
                            .get(usize::from((p >> 6) & 7))
                            .copied()
                            .unwrap_or_default();
                        let mask = if bits == 64 { 63 } else { 31 };
                        let significant = match u32::from(p) & mask {
                            0 => bits,
                            s => s,
                        };
                        let trailing = bits.checked_sub(significant + zeros).ok_or_else(|| {
                            damaged(K, format!("{significant} significant bits after {zeros} zeros"))
                        })?;
                        let x = input.read(significant)?.checked_shl(trailing).unwrap_or(0);
                        x ^ ring.get(at).copied().unwrap_or_default()
                    }
                    f => {
                        if f == 3 {
                            zeros = leading
                                .get(leading_next)
                                .copied()
                                .ok_or_else(|| damaged(K, "fewer leading-zero codes than flags"))?;
                            leading_next += 1;
                        }
                        let width = bits
                            .checked_sub(zeros)
                            .ok_or_else(|| damaged(K, "a value that reuses leading zeros not yet set"))?;
                        input.read(width)? ^ reference
                    }
                }
            };
            reference = v;
            index += 1;
            if let Some(slot) = ring.get_mut(index % RING) {
                *slot = v;
            }
            out.push(u128::from(v));
        }
    }
    Ok(out)
}

/// A Patas segment's values as raw bit patterns.
pub(crate) fn patas(b: &[u8], count: usize, float: Float) -> Result<Vec<u128>> {
    const K: &str = "Patas";
    let (size, bits) = (float.size(), float.bits());
    let width_mask = if bits == 64 { u64::MAX } else { u64::from(u32::MAX) };
    let mut meta = metadata_end(b, K)?;
    let mut out = Vec::with_capacity(count);
    while out.len() < count {
        let n = (count - out.len()).min(GROUP);
        meta = down(meta, 4, K)?;
        let mut pos = raw_at(b, meta, 4).map_err(|_| damaged(K, "metadata past its end"))? as usize;
        if pos >= b.len() {
            return Err(damaged(
                K,
                format!("a group's data at {pos}, outside the segment"),
            ));
        }
        meta = down(meta, 2 * n, K)?;
        let mut values: Vec<u64> = Vec::with_capacity(n);
        for i in 0..n {
            let p = word16(b, meta + 2 * i, K)?;
            let back = usize::from((p >> 9) & 0x7f);
            let bytes = usize::from((p >> 6) & 7);
            let trailing = u32::from(p) & if bits == 64 { 63 } else { 31 };
            if back > i || (back == 0 && i > 0) {
                return Err(damaged(K, format!("value {i} referring {back} values back")));
            }
            if bytes > size {
                return Err(damaged(K, format!("{bytes} bytes for a {size}-byte value")));
            }
            let previous = match i.checked_sub(back) {
                Some(j) if i > 0 => values.get(j).copied().unwrap_or_default(),
                _ => 0,
            };
            let len = match bytes {
                0 if trailing < 8 => size,
                k => k,
            };
            let raw = raw_at(b, pos, len).map_err(|_| damaged(K, "values past its end"))? as u64;
            pos += len;
            values.push((raw.checked_shl(trailing).unwrap_or(0) & width_mask) ^ previous);
        }
        out.extend(values.into_iter().map(u128::from));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bits_read_most_significant_bit_first_across_bytes() {
        let mut r = Bits {
            data: &[0b1010_0000, 0b1111_0000],
            at: 1,
        };
        assert_eq!(r.read(3).ok(), Some(0b010));
        assert_eq!(r.read(6).ok(), Some(0b00_0011));
        assert!(r.read(8).is_err());
    }

    #[test]
    fn hostile_segments_are_errors() {
        // A metadata end past the segment, then groups the metadata cannot hold.
        for b in [&[0xff, 0xff, 0, 0][..], &[8, 0, 0, 0, 0, 0, 0, 0], &[4, 0, 0, 0]] {
            assert!(chimp(b, 0, 3, Float::Double).is_err());
            assert!(patas(b, 3, Float::Single).is_err());
        }
        // A Patas value referring to itself.
        let mut b = vec![0u8; 16];
        b[0] = 16;
        b[12] = 4; // data at 4
        b[10] = 0; // value 1: back 0
        b[8] = 0;
        assert!(patas(&b, 2, Float::Double).is_err());
    }
}
