//! DuckDB's two float compressions, ALP and ALPRD (Afroozeh, Kuffó and Boncz, SIGMOD 2024), for
//! FLOAT and DOUBLE segments: vectors of 1024 values whose data offsets are written backward from
//! the metadata end the segment's first word gives (docs/formats/duckdb.md, *ALP* and *ALPRD*).
//!
//! Role: decompress duckdb column

use crate::compress::{raw_at, unpack};
use crate::{Result, corrupt};

/// Values per ALP and ALPRD vector.
const VECTOR: usize = 1024;
/// Values are bit-packed in groups of this many.
const PACK_GROUP: usize = 32;
/// The exponent byte (ALP) that says the vector's values are stored as they are.
const ALP_UNCOMPRESSED: u8 = u8::MAX;
/// The exceptions count (ALPRD) that says the vector's values are stored as they are.
const ALPRD_UNCOMPRESSED: u16 = u16::MAX;
/// An ALP segment's header: the metadata end.
const ALP_HEADER: usize = 4;
/// An ALP vector's header: exponent, factor, exceptions count, frame of reference, bit width.
const ALP_VECTOR_HEADER: usize = 1 + 1 + 2 + 8 + 1;
/// An ALPRD segment's header: the metadata end, the right and left bit widths, the dictionary size.
const ALPRD_HEADER: usize = 4 + 1 + 1 + 1;
/// The most left parts an ALPRD dictionary holds.
const ALPRD_MAX_DICTIONARY: usize = 8;

/// 10^-e for each exponent ALP allows, each the nearest value of its type.
const FRAC_F64: [f64; 19] = [
    1e0, 1e-1, 1e-2, 1e-3, 1e-4, 1e-5, 1e-6, 1e-7, 1e-8, 1e-9, 1e-10, 1e-11, 1e-12, 1e-13, 1e-14, 1e-15,
    1e-16, 1e-17, 1e-18,
];
const FRAC_F32: [f32; 11] = [1e0, 1e-1, 1e-2, 1e-3, 1e-4, 1e-5, 1e-6, 1e-7, 1e-8, 1e-9, 1e-10];

/// The float type a segment holds.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Float {
    Single,
    Double,
}

impl Float {
    pub(crate) fn size(self) -> usize {
        match self {
            Float::Single => 4,
            Float::Double => 8,
        }
    }

    pub(crate) fn bits(self) -> u32 {
        match self {
            Float::Single => 32,
            Float::Double => 64,
        }
    }

    /// ALP decodes a value as `integer × 10^factor × 10^-exponent` in the column's own type.
    fn alp_decode(self, integer: i64, exponent: usize, factor: u32) -> Option<u128> {
        let fact = 10i64.checked_pow(factor)?;
        Some(match self {
            Float::Double => {
                let v = integer as f64 * fact as f64 * *FRAC_F64.get(exponent)?;
                u128::from(v.to_bits())
            }
            Float::Single => {
                let v = integer as f32 * fact as f32 * *FRAC_F32.get(exponent)?;
                u128::from(v.to_bits())
            }
        })
    }
}

fn damaged(kind: &str, what: impl std::fmt::Display) -> crate::Error {
    corrupt(format!("an {kind} segment with {what}"))
}

fn u8_at(b: &[u8], at: usize, kind: &str) -> Result<u8> {
    b.get(at)
        .copied()
        .ok_or_else(|| damaged(kind, "a vector past its end"))
}

fn u16_at(b: &[u8], at: usize, kind: &str) -> Result<u16> {
    raw_at(b, at, 2)
        .map(|v| v as u16)
        .map_err(|_| damaged(kind, "a vector past its end"))
}

/// The bytes `n` values of `width` bits take once packed in whole groups.
fn packed_bytes(n: usize, width: usize) -> usize {
    n.div_ceil(PACK_GROUP) * PACK_GROUP * width / 8
}

/// Where each vector's data starts: offsets written backward from the metadata end, which the
/// segment's first word gives, all between the segment's header and its metadata.
fn vector_offsets(b: &[u8], count: usize, header: usize, kind: &str) -> Result<Vec<usize>> {
    let end = raw_at(b, 0, 4).map_err(|_| damaged(kind, "no header"))? as usize;
    let vectors = count.div_ceil(VECTOR);
    let data_end = end
        .checked_sub(4 * vectors)
        .filter(|&d| d >= header && end <= b.len())
        .ok_or_else(|| damaged(kind, format!("its metadata end at {end}, outside the segment")))?;
    (1..=vectors)
        .map(|i| {
            let at = raw_at(b, end - 4 * i, 4)? as usize;
            if at < header || at >= data_end {
                return Err(damaged(kind, format!("a vector at {at}, outside its data")));
            }
            Ok(at)
        })
        .collect()
}

/// `n` values stored as they are.
fn plain(b: &[u8], at: usize, n: usize, float: Float, out: &mut Vec<u128>, kind: &str) -> Result<()> {
    let size = float.size();
    for k in 0..n {
        out.push(raw_at(b, at + k * size, size).map_err(|_| damaged(kind, "a vector past its end"))?);
    }
    Ok(())
}

/// `count` values of an ALP segment, as raw bit patterns.
pub(crate) fn alp(b: &[u8], count: usize, float: Float) -> Result<Vec<u128>> {
    let mut out = Vec::with_capacity(count);
    for (i, at) in vector_offsets(b, count, ALP_HEADER, "ALP")?
        .into_iter()
        .enumerate()
    {
        let n = (count - i * VECTOR).min(VECTOR);
        alp_vector(b, at, n, float, &mut out)?;
    }
    Ok(out)
}

fn alp_vector(b: &[u8], at: usize, n: usize, float: Float, out: &mut Vec<u128>) -> Result<()> {
    const K: &str = "ALP";
    let exponent = u8_at(b, at, K)?;
    if exponent == ALP_UNCOMPRESSED {
        return plain(b, at + 1, n, float, out, K);
    }
    let factor = u8_at(b, at + 1, K)?;
    let exceptions = usize::from(u16_at(b, at + 2, K)?);
    let frame = raw_at(b, at + 4, 8).map_err(|_| damaged(K, "a vector past its end"))? as u64;
    let width = usize::from(u8_at(b, at + 12, K)?);
    let max_exponent = match float {
        Float::Single => 10,
        Float::Double => 18,
    };
    if exponent > max_exponent {
        return Err(damaged(
            K,
            format!("an exponent of {exponent}, past {max_exponent}"),
        ));
    }
    if factor > exponent {
        return Err(damaged(
            K,
            format!("a factor of {factor}, past its exponent {exponent}"),
        ));
    }
    if width > 64 {
        return Err(damaged(K, format!("a bit width of {width}")));
    }
    if exceptions > n {
        return Err(damaged(
            K,
            format!("{exceptions} exceptions in a vector of {n} values"),
        ));
    }
    let mut pos = at + ALP_VECTOR_HEADER;
    let packed = unpack(b, pos, n.div_ceil(PACK_GROUP) * PACK_GROUP, width)?;
    pos += packed_bytes(n, width);
    let start = out.len();
    for &p in packed.get(..n).unwrap_or_default() {
        let integer = p.wrapping_add(frame) as i64;
        let v = float
            .alp_decode(integer, usize::from(exponent), u32::from(factor))
            .ok_or_else(|| damaged(K, format!("an exponent of {exponent}")))?;
        out.push(v);
    }
    let size = float.size();
    let positions = pos + exceptions * size;
    for e in 0..exceptions {
        let v = raw_at(b, pos + e * size, size).map_err(|_| damaged(K, "exceptions past its end"))?;
        let p = usize::from(u16_at(b, positions + 2 * e, K)?);
        if p >= n {
            return Err(damaged(
                K,
                format!("an exception at {p} in a vector of {n} values"),
            ));
        }
        if let Some(slot) = out.get_mut(start + p) {
            *slot = v;
        }
    }
    Ok(())
}

/// `count` values of an ALPRD segment, as raw bit patterns.
pub(crate) fn alprd(b: &[u8], count: usize, float: Float) -> Result<Vec<u128>> {
    const K: &str = "ALPRD";
    let right = u8_at(b, 4, K)?;
    let left = usize::from(u8_at(b, 5, K)?);
    let dict_size = usize::from(u8_at(b, 6, K)?);
    if u32::from(right) >= float.bits() {
        return Err(damaged(
            K,
            format!("a right bit width of {right} for {}-bit values", float.bits()),
        ));
    }
    if left > 16 {
        return Err(damaged(K, format!("a left bit width of {left}")));
    }
    if dict_size > ALPRD_MAX_DICTIONARY {
        return Err(damaged(K, format!("a dictionary of {dict_size} entries")));
    }
    let dict = (0..dict_size)
        .map(|i| u16_at(b, ALPRD_HEADER + 2 * i, K))
        .collect::<Result<Vec<u16>>>()?;
    let header = ALPRD_HEADER + 2 * dict_size;
    let parts = Parts {
        right: usize::from(right),
        left,
        dict: &dict,
        mask: u64::MAX >> (64 - float.bits()),
    };
    let mut out = Vec::with_capacity(count);
    for (i, at) in vector_offsets(b, count, header, K)?.into_iter().enumerate() {
        let n = (count - i * VECTOR).min(VECTOR);
        alprd_vector(b, at, n, float, &parts, &mut out)?;
    }
    Ok(out)
}

/// What every vector of an ALPRD segment shares.
struct Parts<'d> {
    right: usize,
    left: usize,
    dict: &'d [u16],
    mask: u64,
}

impl Parts<'_> {
    fn join(&self, left: u16, right: u64) -> u128 {
        u128::from(((u64::from(left) << self.right) | right) & self.mask)
    }
}

fn alprd_vector(
    b: &[u8],
    at: usize,
    n: usize,
    float: Float,
    parts: &Parts,
    out: &mut Vec<u128>,
) -> Result<()> {
    const K: &str = "ALPRD";
    let exceptions = u16_at(b, at, K)?;
    if exceptions == ALPRD_UNCOMPRESSED {
        return plain(b, at + 2, n, float, out, K);
    }
    let exceptions = usize::from(exceptions);
    if exceptions > n {
        return Err(damaged(
            K,
            format!("{exceptions} exceptions in a vector of {n} values"),
        ));
    }
    let groups = n.div_ceil(PACK_GROUP) * PACK_GROUP;
    let mut pos = at + 2;
    let lefts = unpack(b, pos, groups, parts.left)?;
    pos += packed_bytes(n, parts.left);
    let rights = unpack(b, pos, groups, parts.right)?;
    pos += packed_bytes(n, parts.right);
    // a left part outside the dictionary must be one of the vector's exceptions
    let mut pending = vec![false; n];
    let start = out.len();
    for (k, (&l, &r)) in lefts.iter().zip(&rights).take(n).enumerate() {
        match usize::try_from(l).ok().and_then(|l| parts.dict.get(l)) {
            Some(&left) => out.push(parts.join(left, r)),
            None => {
                out.push(0);
                if let Some(p) = pending.get_mut(k) {
                    *p = true;
                }
            }
        }
    }
    let positions = pos + 2 * exceptions;
    for e in 0..exceptions {
        let left = u16_at(b, pos + 2 * e, K)?;
        let p = usize::from(u16_at(b, positions + 2 * e, K)?);
        let (Some(slot), Some(&r)) = (out.get_mut(start + p).filter(|_| p < n), rights.get(p)) else {
            return Err(damaged(
                K,
                format!("an exception at {p} in a vector of {n} values"),
            ));
        };
        *slot = parts.join(left, r);
        if let Some(q) = pending.get_mut(p) {
            *q = false;
        }
    }
    if let Some(k) = pending.iter().position(|&p| p) {
        return Err(damaged(
            K,
            format!(
                "value {k} of a vector pointing past its dictionary of {} entries",
                parts.dict.len()
            ),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Packs `values` of `width` bits least significant bit first, in whole groups of 32.
    fn pack(values: &[u64], width: usize) -> Vec<u8> {
        let mut out = vec![0u8; packed_bytes(values.len(), width)];
        for (i, &v) in values.iter().enumerate() {
            for bit in 0..width {
                if bit < 64 && v >> bit & 1 == 1 {
                    let at = i * width + bit;
                    out[at / 8] |= 1 << (at % 8);
                }
            }
        }
        out
    }

    /// A segment: the header, the vectors one after the other, then their offsets backward.
    fn segment(header: &[u8], vectors: &[Vec<u8>]) -> Vec<u8> {
        let mut b = header.to_vec();
        let mut offsets = Vec::new();
        for v in vectors {
            offsets.push(b.len() as u32);
            b.extend_from_slice(v);
        }
        for o in offsets.iter().rev() {
            b.extend_from_slice(&o.to_le_bytes());
        }
        let end = b.len() as u32;
        b[..4].copy_from_slice(&end.to_le_bytes());
        b
    }

    fn alp_vector_bytes(
        exponent: u8,
        factor: u8,
        frame: u64,
        width: u8,
        ints: &[u64],
        exceptions: &[(f64, u16)],
    ) -> Vec<u8> {
        let mut v = vec![exponent, factor];
        v.extend_from_slice(&(exceptions.len() as u16).to_le_bytes());
        v.extend_from_slice(&frame.to_le_bytes());
        v.push(width);
        v.extend(pack(ints, usize::from(width)));
        for (x, _) in exceptions {
            v.extend_from_slice(&x.to_bits().to_le_bytes());
        }
        for (_, p) in exceptions {
            v.extend_from_slice(&p.to_le_bytes());
        }
        v
    }

    fn doubles(raw: &[u128]) -> Vec<f64> {
        raw.iter().map(|&r| f64::from_bits(r as u64)).collect()
    }

    #[test]
    fn alp_adds_the_frame_scales_by_ten_and_patches_exceptions() {
        // 12.34, -0.5, 7 with exponent 2: integers 1234, -50, 700; frame -50
        let ints: Vec<u64> = [1234i64, -50, 700].iter().map(|i| (i + 50) as u64).collect();
        let v = alp_vector_bytes(2, 0, (-50i64) as u64, 11, &ints, &[(f64::NAN, 1)]);
        let b = segment(&[0; 4], &[v]);
        let got = doubles(&alp(&b, 3, Float::Double).unwrap());
        assert_eq!(got[0].to_bits(), 12.34f64.to_bits());
        assert!(got[1].is_nan());
        assert_eq!(got[2].to_bits(), 7f64.to_bits());
    }

    #[test]
    fn alp_and_alprd_read_vectors_stored_as_they_are() {
        let mut v = vec![ALP_UNCOMPRESSED];
        v.extend_from_slice(&1.5f32.to_bits().to_le_bytes());
        let b = segment(&[0; 4], &[v]);
        assert_eq!(
            alp(&b, 1, Float::Single).unwrap(),
            vec![u128::from(1.5f32.to_bits())]
        );
        let mut v = ALPRD_UNCOMPRESSED.to_le_bytes().to_vec();
        v.extend_from_slice(&0.1f64.to_bits().to_le_bytes());
        let b = segment(&[0, 0, 0, 0, 52, 1, 0], &[v]);
        assert_eq!(
            alprd(&b, 1, Float::Double).unwrap(),
            vec![u128::from(0.1f64.to_bits())]
        );
    }

    #[test]
    fn hostile_alp_segments_are_refused_by_name() {
        let refused = |b: Vec<u8>, count: usize, float: Float, what: &str| {
            let e = alp(&b, count, float).unwrap_err().to_string();
            assert!(e.contains("ALP segment") && e.contains(what), "{e}");
        };
        let ints = [0u64; 3];
        refused(
            segment(&[0; 4], &[alp_vector_bytes(2, 0, 0, 65, &ints, &[])]),
            3,
            Float::Double,
            "bit width of 65",
        );
        refused(
            segment(&[0; 4], &[alp_vector_bytes(19, 0, 0, 1, &ints, &[])]),
            3,
            Float::Double,
            "exponent of 19",
        );
        refused(
            segment(&[0; 4], &[alp_vector_bytes(11, 0, 0, 1, &ints, &[])]),
            3,
            Float::Single,
            "exponent of 11",
        );
        refused(
            segment(&[0; 4], &[alp_vector_bytes(2, 3, 0, 1, &ints, &[])]),
            3,
            Float::Double,
            "factor of 3",
        );
        let mut many = alp_vector_bytes(2, 0, 0, 1, &ints, &[]);
        many[2] = 4;
        refused(
            segment(&[0; 4], &[many]),
            3,
            Float::Double,
            "4 exceptions in a vector of 3",
        );
        refused(
            segment(&[0; 4], &[alp_vector_bytes(2, 0, 0, 1, &ints, &[(1.0, 3)])]),
            3,
            Float::Double,
            "exception at 3",
        );
        // the metadata end past the segment, and a vector offset inside the header
        let mut b = segment(&[0; 4], &[alp_vector_bytes(2, 0, 0, 1, &ints, &[])]);
        let past = b.len() as u32 + 4;
        b[..4].copy_from_slice(&past.to_le_bytes());
        refused(b, 3, Float::Double, "metadata end");
        let mut b = segment(&[0; 4], &[alp_vector_bytes(2, 0, 0, 1, &ints, &[])]);
        let n = b.len();
        b[n - 4..].copy_from_slice(&1u32.to_le_bytes());
        refused(b, 3, Float::Double, "a vector at 1");
        // more vectors than the metadata holds
        refused(
            segment(&[0; 4], &[alp_vector_bytes(2, 0, 0, 1, &ints, &[])]),
            5000,
            Float::Double,
            "outside",
        );
        // a vector cut short
        let mut b = segment(&[0; 4], &[alp_vector_bytes(2, 0, 0, 64, &ints, &[])]);
        b.truncate(30);
        assert!(alp(&b, 3, Float::Double).is_err());
    }

    fn alprd_segment(right: u8, left: u8, dict: &[u16], vectors: &[Vec<u8>]) -> Vec<u8> {
        let mut h = vec![0, 0, 0, 0, right, left, dict.len() as u8];
        for d in dict {
            h.extend_from_slice(&d.to_le_bytes());
        }
        segment(&h, vectors)
    }

    fn alprd_vector_bytes(
        right: u8,
        left: u8,
        lefts: &[u64],
        rights: &[u64],
        exceptions: &[(u16, u16)],
    ) -> Vec<u8> {
        let mut v = (exceptions.len() as u16).to_le_bytes().to_vec();
        v.extend(pack(lefts, usize::from(left)));
        v.extend(pack(rights, usize::from(right)));
        for (l, _) in exceptions {
            v.extend_from_slice(&l.to_le_bytes());
        }
        for (_, p) in exceptions {
            v.extend_from_slice(&p.to_le_bytes());
        }
        v
    }

    #[test]
    fn alprd_joins_dictionary_left_parts_to_right_parts_and_patches_exceptions() {
        let values = [1.0f64 / 3.0, -2.0 / 3.0, 1e300];
        let right = 48u8;
        let split = |x: f64| (x.to_bits() >> right, x.to_bits() & ((1 << right) - 1));
        let (l0, r0) = split(values[0]);
        let (l1, r1) = split(values[1]);
        let (l2, r2) = split(values[2]);
        let dict = [l0 as u16, l1 as u16];
        // the third value's left part is an exception; its index is the dictionary's size
        let v = alprd_vector_bytes(right, 2, &[0, 1, 2], &[r0, r1, r2], &[(l2 as u16, 2)]);
        let b = alprd_segment(right, 2, &dict, &[v]);
        let got = doubles(&alprd(&b, 3, Float::Double).unwrap());
        assert_eq!(
            got.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
            values.map(f64::to_bits)
        );
    }

    #[test]
    fn hostile_alprd_segments_are_refused_by_name() {
        let refused = |b: Vec<u8>, float: Float, what: &str| {
            let e = alprd(&b, 2, float).unwrap_err().to_string();
            assert!(e.contains("ALPRD segment") && e.contains(what), "{e}");
        };
        let ok = alprd_vector_bytes(20, 1, &[0, 0], &[1, 2], &[]);
        refused(
            alprd_segment(64, 1, &[1], std::slice::from_ref(&ok)),
            Float::Double,
            "right bit width of 64",
        );
        refused(
            alprd_segment(32, 1, &[1], std::slice::from_ref(&ok)),
            Float::Single,
            "right bit width of 32",
        );
        refused(
            alprd_segment(20, 17, &[1], std::slice::from_ref(&ok)),
            Float::Double,
            "left bit width of 17",
        );
        refused(
            alprd_segment(20, 1, &[1; 9], &[ok]),
            Float::Double,
            "dictionary of 9",
        );
        let past_dict = alprd_vector_bytes(20, 2, &[0, 3], &[1, 2], &[]);
        refused(
            alprd_segment(20, 2, &[1], &[past_dict]),
            Float::Double,
            "past its dictionary",
        );
        let bad_position = alprd_vector_bytes(20, 1, &[0, 0], &[1, 2], &[(5, 2)]);
        refused(
            alprd_segment(20, 1, &[1], &[bad_position]),
            Float::Double,
            "exception at 2",
        );
        let mut many = alprd_vector_bytes(20, 1, &[0, 0], &[1, 2], &[]);
        many[0] = 3;
        refused(
            alprd_segment(20, 1, &[1], &[many]),
            Float::Double,
            "3 exceptions in a vector of 2",
        );
    }
}
