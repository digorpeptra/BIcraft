//! Column segments decoded into values: uncompressed, constant, run-length, bit-packed,
//! dictionary, FSST, ALP and ALPRD segments, and validity masks (docs/formats/duckdb.md,
//! *Compressions*). Other compressions are refused by name.
//!
//! Role: decompress duckdb column

use crate::alp::{self, Float};
use crate::block::{Image, le_u32, le_u64};
use crate::fsst::Decoder;
use crate::value::Phys;
use crate::{Result, corrupt, unsupported};

/// Values per bit-packing metadata group.
const BP_GROUP: usize = 2048;

/// A compression's name, for refusals.
pub(crate) fn compression_name(id: u64) -> String {
    match id {
        0 => "AUTO",
        1 => "Uncompressed",
        2 => "Constant",
        3 => "RLE",
        4 => "Dictionary",
        5 => "PFOR_DELTA",
        6 => "BitPacking",
        7 => "FSST",
        8 => "Chimp",
        9 => "Patas",
        10 => "ALP",
        11 => "ALPRD",
        12 => "ZSTD",
        13 => "Roaring",
        14 => "Empty",
        15 => "DictFSST",
        _ => return format!("compression {id}"),
    }
    .into()
}

/// One segment: where its bytes start and how many rows it holds.
pub(crate) struct Segment<'a> {
    pub(crate) img: &'a Image,
    pub(crate) block: i64,
    pub(crate) offset: u64,
    pub(crate) count: usize,
    pub(crate) compression: u64,
}

impl Segment<'_> {
    /// The segment's bytes, from its offset to the end of its block.
    fn bytes(&self) -> Result<&[u8]> {
        let block = self.img.block(self.block)?;
        let at = usize::try_from(self.offset).map_err(|_| corrupt("a segment offset"))?;
        block
            .get(at..)
            .ok_or_else(|| corrupt(format!("a segment offset {at} past its block")))
    }
}

fn refuse(compression: u64, what: &str) -> crate::Error {
    unsupported(format!(
        "{} compression of {what} (BIcraft reads Uncompressed, Constant, RLE, BitPacking, Dictionary, FSST, ALP and ALPRD)",
        compression_name(compression)
    ))
}

/// The little-endian value of `size` bytes at `at`, zero-extended.
pub(crate) fn raw_at(b: &[u8], at: usize, size: usize) -> Result<u128> {
    let s = at
        .checked_add(size)
        .and_then(|end| b.get(at..end))
        .ok_or_else(|| corrupt("a value past the end of its segment"))?;
    let mut a = [0u8; 16];
    if let Some(dst) = a.get_mut(..size) {
        dst.copy_from_slice(s);
    }
    Ok(u128::from_le_bytes(a))
}

/// Fixed-size values of `phys` as raw little-endian bit patterns. `constant` is the value
/// the segment's statistics hold, used by Constant segments.
pub(crate) fn fixed(seg: &Segment, phys: Phys, constant: Option<u128>, what: &str) -> Result<Vec<u128>> {
    let size = phys
        .size()
        .ok_or_else(|| corrupt("a fixed segment of a variable type"))?;
    match seg.compression {
        1 => {
            let b = seg.bytes()?;
            (0..seg.count).map(|i| raw_at(b, i * size, size)).collect()
        }
        2 => {
            let v = constant.ok_or_else(|| corrupt("a constant segment without its value"))?;
            Ok(vec![v; seg.count])
        }
        3 => rle(seg.bytes()?, seg.count, size),
        6 if size <= 8 => bitpacked(seg.bytes()?, seg.count, size),
        6 => Err(unsupported(format!("BitPacking of 128-bit values ({what})"))),
        10 => alp::alp(seg.bytes()?, seg.count, float(phys, what)?),
        11 => alp::alprd(seg.bytes()?, seg.count, float(phys, what)?),
        c => Err(refuse(c, what)),
    }
}

/// The float type an ALP or ALPRD segment holds; DuckDB uses them for FLOAT and DOUBLE only.
fn float(phys: Phys, what: &str) -> Result<Float> {
    match phys {
        Phys::F32 => Ok(Float::Single),
        Phys::F64 => Ok(Float::Double),
        _ => Err(corrupt(format!(
            "a float compression of {what}, which is not FLOAT or DOUBLE"
        ))),
    }
}

fn rle(b: &[u8], count: usize, size: usize) -> Result<Vec<u128>> {
    let counts_at = usize::try_from(le_u64(b, 0).ok_or_else(|| corrupt("an RLE header"))?)
        .map_err(|_| corrupt("an RLE header"))?;
    if counts_at < 8 || counts_at > b.len() {
        return Err(corrupt("an RLE run table outside its segment"));
    }
    let mut out = Vec::with_capacity(count);
    let mut run = 0usize;
    while out.len() < count {
        let at = counts_at + run * 2;
        let n = b
            .get(at..at + 2)
            .and_then(|s| <[u8; 2]>::try_from(s).ok())
            .map(|s| usize::from(u16::from_le_bytes(s)))
            .ok_or_else(|| corrupt("an RLE segment ends before its rows"))?;
        if n == 0 {
            return Err(corrupt("an RLE run of no rows"));
        }
        let v = raw_at(b, 8 + run * size, size)?;
        let take = n.min(count - out.len());
        out.extend(std::iter::repeat_n(v, take));
        run += 1;
    }
    Ok(out)
}

/// `count` values of `width` bits each, packed least significant bit first from `at`.
pub(crate) fn unpack(b: &[u8], at: usize, count: usize, width: usize) -> Result<Vec<u64>> {
    if width > 64 {
        return Err(corrupt(format!("a bit width of {width}")));
    }
    let mut out = Vec::with_capacity(count);
    if width == 0 {
        out.resize(count, 0);
        return Ok(out);
    }
    let need = (count * width).div_ceil(8);
    let data = at
        .checked_add(need)
        .and_then(|end| b.get(at..end))
        .ok_or_else(|| corrupt("bit-packed values past the end of their segment"))?;
    for i in 0..count {
        let bit = i * width;
        let mut v: u128 = 0;
        let first = bit / 8;
        let last = (bit + width - 1) / 8;
        for (k, byte) in data.get(first..=last).unwrap_or_default().iter().enumerate() {
            v |= u128::from(*byte) << (8 * k);
        }
        v >>= bit % 8;
        let mask = if width == 64 {
            u64::MAX
        } else {
            (1u64 << width) - 1
        };
        out.push((v as u64) & mask);
    }
    Ok(out)
}

fn bitpacked(b: &[u8], count: usize, size: usize) -> Result<Vec<u128>> {
    let bits = size * 8;
    let mask: u64 = if bits == 64 { u64::MAX } else { (1u64 << bits) - 1 };
    let meta_end = usize::try_from(le_u64(b, 0).ok_or_else(|| corrupt("a bit-packing header"))?)
        .map_err(|_| corrupt("a bit-packing header"))?;
    let read_t = |at: usize| -> Result<u64> { Ok(raw_at(b, at, size)? as u64) };
    let mut out = Vec::with_capacity(count);
    let mut group = 0usize;
    while out.len() < count {
        let meta_at = meta_end
            .checked_sub(4 * (group + 1))
            .filter(|&m| m >= 8)
            .ok_or_else(|| corrupt("bit-packing metadata outside its segment"))?;
        let meta = le_u32(b, meta_at).ok_or_else(|| corrupt("bit-packing metadata outside its segment"))?;
        let mode = meta >> 24;
        let mut at = (meta & 0x00FF_FFFF) as usize;
        let n = (count - out.len()).min(BP_GROUP);
        match mode {
            // constant
            2 => {
                let v = read_t(at)?;
                out.extend(std::iter::repeat_n(u128::from(v), n));
            }
            // constant delta: frame of reference, then the step
            3 => {
                let base = read_t(at)?;
                let step = read_t(at + size)?;
                for i in 0..n {
                    let v = step.wrapping_mul(i as u64).wrapping_add(base) & mask;
                    out.push(u128::from(v));
                }
            }
            // frame of reference, and delta then frame of reference
            4 | 5 => {
                let base = read_t(at)?;
                at += size;
                let width = (read_t(at)? & 0xFF) as usize;
                at += size;
                if width > bits {
                    return Err(corrupt(format!("a bit width of {width} for {bits}-bit values")));
                }
                let mut prev = 0u64;
                if mode == 4 {
                    prev = read_t(at)?;
                    at += size;
                }
                // groups of 32 are packed whole
                let packed = unpack(b, at, n.div_ceil(32) * 32, width)?;
                for p in packed.into_iter().take(n) {
                    let mut v = p.wrapping_add(base) & mask;
                    if mode == 4 {
                        v = v.wrapping_add(prev) & mask;
                        prev = v;
                    }
                    out.push(u128::from(v));
                }
            }
            m => return Err(corrupt(format!("bit-packing mode {m}"))),
        }
        group += 1;
    }
    Ok(out)
}

/// A validity mask: `true` where the row holds a value.
pub(crate) fn validity(seg: &Segment, has_null: bool, what: &str) -> Result<Vec<bool>> {
    match seg.compression {
        1 => {
            let b = seg.bytes()?;
            (0..seg.count)
                .map(|i| {
                    let word =
                        le_u64(b, (i / 64) * 8).ok_or_else(|| corrupt("a validity mask past its segment"))?;
                    Ok(word >> (i % 64) & 1 == 1)
                })
                .collect()
        }
        2 => Ok(vec![!has_null; seg.count]),
        c => Err(refuse(c, &format!("the NULL mask of {what}"))),
    }
}

/// The overflow blocks of uncompressed strings longer than a block allows.
fn overflow_string(img: &Image, mut block: i64, offset: i32, max: usize) -> Result<Vec<u8>> {
    let space = img.block_size().saturating_sub(8);
    let mut at = usize::try_from(offset).map_err(|_| corrupt("an overflow string offset"))?;
    let data = img.block(block)?;
    let len = le_u32(data, at).ok_or_else(|| corrupt("an overflow string header"))? as usize;
    if len > max {
        return Err(corrupt(format!(
            "an overflow string of {len} bytes, more than the file holds"
        )));
    }
    at += 4;
    let mut out = Vec::with_capacity(len.min(1 << 20));
    let mut visited = std::collections::HashSet::new();
    visited.insert(block);
    while out.len() < len {
        let data = img.block(block)?;
        if at > space {
            return Err(corrupt("an overflow string offset past its block"));
        }
        let take = (len - out.len()).min(space - at);
        out.extend_from_slice(
            data.get(at..at + take)
                .ok_or_else(|| corrupt("an overflow string past its block"))?,
        );
        at += take;
        if out.len() < len {
            let next = le_u64(data, at).ok_or_else(|| corrupt("an overflow string chain"))? as i64;
            if !visited.insert(next) {
                return Err(corrupt("an overflow string chain loops"));
            }
            block = next;
            at = 0;
        }
    }
    Ok(out)
}

/// String segments: one byte string per row (NULL rows give empty strings; the validity
/// mask says which). `budget` is how many bytes of text the caller still accepts: a hostile
/// dictionary could repeat one long string on every row.
pub(crate) fn strings(seg: &Segment, what: &str, budget: &mut usize) -> Result<Vec<Vec<u8>>> {
    let mut spend = |len: usize| -> Result<()> {
        *budget = budget.checked_sub(len).ok_or_else(|| {
            unsupported(format!(
                "{what} holds more text in one row group than BIcraft reads at once"
            ))
        })?;
        Ok(())
    };
    match seg.compression {
        1 => uncompressed_strings(seg, &mut spend),
        4 => dictionary(seg.bytes()?, seg.count, &mut spend),
        7 => fsst(seg.bytes()?, seg.count, &mut spend),
        c => Err(refuse(c, what)),
    }
}

type Spend<'s> = &'s mut dyn FnMut(usize) -> Result<()>;

fn uncompressed_strings(seg: &Segment, spend: Spend) -> Result<Vec<Vec<u8>>> {
    let max = seg.img.len();
    let b = seg.bytes()?;
    let dict_end = le_u32(b, 4).ok_or_else(|| corrupt("a string segment header"))? as usize;
    let mut out = Vec::with_capacity(seg.count);
    let mut prev = 0i64;
    for i in 0..seg.count {
        let o = i64::from(
            le_u32(b, 8 + 4 * i).ok_or_else(|| corrupt("string offsets past their segment"))? as i32,
        );
        let len =
            usize::try_from(o.abs() - prev.abs()).map_err(|_| corrupt("string offsets go backwards"))?;
        prev = o;
        let s = if o >= 0 {
            let start = dict_end
                .checked_sub(o as usize)
                .ok_or_else(|| corrupt("a string before its segment"))?;
            b.get(start..start + len)
                .ok_or_else(|| corrupt("a string past its segment"))?
                .to_vec()
        } else if len == 0 {
            Vec::new()
        } else {
            let at = dict_end
                .checked_sub(o.unsigned_abs() as usize)
                .ok_or_else(|| corrupt("a long-string marker before its segment"))?;
            let block = le_u64(b, at).ok_or_else(|| corrupt("a long-string marker"))? as i64;
            let offset = le_u32(b, at + 8).ok_or_else(|| corrupt("a long-string marker"))? as i32;
            overflow_string(seg.img, block, offset, max)?
        };
        spend(s.len())?;
        out.push(s);
    }
    Ok(out)
}

fn dictionary(b: &[u8], count: usize, spend: Spend) -> Result<Vec<Vec<u8>>> {
    let header = |i: usize| {
        le_u32(b, 4 * i)
            .map(|v| v as usize)
            .ok_or_else(|| corrupt("a dictionary header"))
    };
    let dict_end = header(1)?;
    let index_at = header(2)?;
    let index_count = header(3)?;
    let width = header(4)?;
    if index_count > b.len() / 4 {
        return Err(corrupt("a dictionary larger than its segment"));
    }
    let index = |s: usize| -> Result<usize> {
        le_u32(b, index_at + 4 * s)
            .map(|v| v as usize)
            .ok_or_else(|| corrupt("a dictionary index past its segment"))
    };
    let selection = unpack(b, 20, count.div_ceil(32) * 32, width)?;
    let mut out = Vec::with_capacity(count);
    for &s in selection.iter().take(count) {
        let s = s as usize;
        if s == 0 {
            out.push(Vec::new());
            continue;
        }
        if s >= index_count {
            return Err(corrupt("a dictionary entry past its index"));
        }
        let end = index(s)?;
        let len = end
            .checked_sub(index(s - 1)?)
            .ok_or_else(|| corrupt("dictionary offsets go backwards"))?;
        let start = dict_end
            .checked_sub(end)
            .ok_or_else(|| corrupt("a dictionary string before its segment"))?;
        spend(len)?;
        out.push(
            b.get(start..start + len)
                .ok_or_else(|| corrupt("a dictionary string past its segment"))?
                .to_vec(),
        );
    }
    Ok(out)
}

fn fsst(b: &[u8], count: usize, spend: Spend) -> Result<Vec<Vec<u8>>> {
    let header = |i: usize| {
        le_u32(b, 4 * i)
            .map(|v| v as usize)
            .ok_or_else(|| corrupt("an FSST header"))
    };
    let dict_end = header(1)?;
    let width = header(2)?;
    let table_at = header(3)?;
    let lengths = unpack(b, 16, count.div_ceil(32) * 32, width)?;
    let lengths = lengths.get(..count).unwrap_or_default();
    if lengths.iter().all(|&l| l == 0) {
        return Ok(vec![Vec::new(); count]);
    }
    let decoder = Decoder::import(
        b.get(table_at..)
            .ok_or_else(|| corrupt("an FSST table past its segment"))?,
    )?;
    let mut out = Vec::with_capacity(count);
    let mut offset = 0usize;
    for &len in lengths {
        let len = len as usize;
        offset = offset
            .checked_add(len)
            .ok_or_else(|| corrupt("FSST offsets overflow"))?;
        if len == 0 {
            out.push(Vec::new());
            continue;
        }
        let start = dict_end
            .checked_sub(offset)
            .ok_or_else(|| corrupt("an FSST string before its segment"))?;
        let codes = b
            .get(start..start + len)
            .ok_or_else(|| corrupt("an FSST string past its segment"))?;
        let s = decoder.decode(codes, b.len().saturating_mul(8))?;
        spend(s.len())?;
        out.push(s);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpack_reads_values_least_significant_bit_first() {
        // 3-bit values 5, 2, 7, 1: bits 101 010 111 001 → 0b1_111_010_101, 0b001_1 → bytes
        let v: u64 = 5 | (2 << 3) | (7 << 6) | (1 << 9);
        let b = v.to_le_bytes();
        assert_eq!(unpack(&b, 0, 4, 3).unwrap(), vec![5, 2, 7, 1]);
    }

    #[test]
    fn unpack_refuses_values_past_the_segment() {
        assert!(unpack(&[0u8; 3], 0, 32, 3).is_err());
        assert!(unpack(&[0u8; 3], 0, 1, 65).is_err());
    }
}
