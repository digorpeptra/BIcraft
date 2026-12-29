//! The data ids of a few rows of a segment of an `.idf` ([MS-XLDM] §2.3.1), from the words they are in: a list of a
//! hundred rows shows a hundred ids of a column that has ten million.
//! Role: read vertipaq (incremental)
//!
//! Which bytes are needed is asked first ([`wanted`]), for all the segments of a column to be read together; the ids
//! are told from the file then ([`row_ids`]). Nothing is told of a segment whose bytes contradict its description:
//! the whole column is read instead, whose reader says what is wrong with it.

use std::ops::Range;

use crate::compression::{Compression, InnerCompression};
use crate::idf::{IdfRanges, RleEntry, packed_base, rle_entries};
use crate::idfmeta::{SegmentDataObject, SegmentMeta};

/// Bytes of the size before each block.
const SIZE: u64 = 8;

/// The word that field `i` of `width` bits is in, and its place there.
fn field(width: u8, i: u64) -> Option<(u64, u32)> {
    let per = 64u64.checked_div(u64::from(width)).filter(|_| width <= 32)?;
    Some((i / per, u32::try_from(i % per).ok()? * u32::from(width)))
}

fn word_at(block: &Range<u64>, word: u64) -> Option<Range<u64>> {
    let from = block.start.checked_add(word.checked_mul(8)?)?;
    let to = from.checked_add(8).filter(|to| *to <= block.end)?;
    Some(from..to)
}

/// The bytes of the `.idf` that [`row_ids`] reads for the rows `rows` of a segment, about: of one with runs, all its
/// packed ids when it has any. `at`: where the `.idfmeta` says its blocks are.
pub fn wanted(seg: &SegmentMeta, at: &SegmentDataObject, rows: &[u64]) -> Option<Vec<Range<u64>>> {
    let block = |o: &crate::idfmeta::DataObject| {
        let start = o.offset.checked_add(SIZE)?;
        Some(start..start.checked_add(o.words.checked_mul(8)?)?)
    };
    let primary = block(&at.primary)?;
    let size = |b: &Range<u64>| b.start.saturating_sub(SIZE)..b.start;
    let mut out = vec![size(&primary)];
    let mut fields = |width: u8, of: &Range<u64>| -> Option<()> {
        for r in rows {
            out.push(word_at(of, field(width, *r)?.0)?);
        }
        Some(())
    };
    match seg.compression()? {
        Compression::NoSplit(width) => fields(width, &primary)?,
        Compression::Xm123 => {}
        Compression::HybridRle(inner) => {
            let sub = block(at.sub.as_ref()?)?;
            // (as many ids packed as it has rows: none is in a run, each is in its row's place)
            let alone = seg.sub_segment.is_some_and(|s| s.records == seg.records);
            match inner {
                InnerCompression::NoSplit(width) if alone => fields(width, &sub)?,
                InnerCompression::NoSplit(_) => out.push(sub.clone()),
                InnerCompression::Xm123 => {}
            }
            out.extend([size(&sub), primary]);
        }
    }
    Some(out)
}

/// The data ids of the rows `rows` of a segment, ascending, whose blocks are at `at` of the file that `read` reads.
/// `None`: `read` read none, or they are not to be told this way.
pub fn row_ids(
    seg: &SegmentMeta,
    at: &IdfRanges,
    rows: &[u64],
    read: &mut dyn FnMut(Range<u64>) -> Option<Vec<u8>>,
) -> Option<Vec<u32>> {
    if rows.last().is_some_and(|r| *r >= seg.records) || !rows.is_sorted() {
        return None;
    }
    let entries = match seg.compression()? {
        Compression::HybridRle(_) => read(at.0.clone())?,
        _ => Vec::new(),
    };
    // (rows that follow one another are in the same word)
    let mut last: Option<(u64, u64)> = None;
    let mut packed = |of: &Range<u64>, width: u8, base: u32, i: u64| -> Option<u32> {
        let (word, shift) = field(width, i)?;
        let bits = match last {
            Some((at, bits)) if at == word => bits,
            _ => {
                let bytes = read(word_at(of, word)?)?;
                let bits = u64::from_le_bytes(*bytes.first_chunk::<8>()?);
                last = Some((word, bits));
                bits
            }
        };
        let id = (bits >> shift) & ((1u64 << width) - 1);
        u32::try_from(id).ok()?.checked_add(base)
    };
    let follows = |i: u64| seg.stats.min_data_id.checked_add(u32::try_from(i).ok()?);
    let (primary, sub) = at;
    let inner = match seg.compression()? {
        Compression::NoSplit(width) => {
            let base = u32::try_from(seg.base_id).ok()?;
            return rows.iter().map(|r| packed(primary, width, base, *r)).collect();
        }
        Compression::Xm123 => return rows.iter().map(|r| follows(*r)).collect(),
        Compression::HybridRle(inner) => inner,
    };
    let (sub, held) = (sub.as_ref()?, seg.sub_segment.map_or(0, |s| s.records));
    let mut id = |entry: RleEntry, before: u64| -> Option<u32> {
        match entry {
            RleEntry::Run { data_id, .. } => Some(data_id),
            RleEntry::BitPacked { offset, .. } => {
                let i = offset.checked_add(before).filter(|i| *i < held)?;
                match inner {
                    InnerCompression::NoSplit(width) => packed(sub, width, packed_base(seg), i),
                    InnerCompression::Xm123 => follows(i),
                }
            }
        }
    };
    let mut left = rows.iter().copied().peekable();
    let (mut out, mut start) = (Vec::with_capacity(rows.len()), 0u64);
    for entry in rle_entries(&entries) {
        let (RleEntry::Run { count, .. } | RleEntry::BitPacked { count, .. }) = entry;
        let end = start.saturating_add(u64::from(count));
        while let Some(row) = left.next_if(|r| *r < end) {
            out.push(id(entry, row.saturating_sub(start))?);
        }
        if left.peek().is_none() {
            break;
        }
        start = end;
    }
    (out.len() == rows.len()).then_some(out)
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::encode::{encode_column, encode_row_number};
    use crate::idf::{decode_segment, locate_idf, split_idf};
    use crate::{CellValue, EncodeOptions, Limits, LogicalType, parse_idfmeta};

    /// Pseudo-random numbers below `n` (xorshift).
    fn draws(mut seed: u64) -> impl FnMut(u64) -> u64 {
        move |n| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) % n.max(1)
        }
    }

    /// Columns of several segments: ids at random, in long runs, following one another, with blanks and without.
    fn files() -> Vec<(Vec<u8>, Vec<u8>)> {
        let mut below = draws(0x2545_f491_4f6c_dd1d);
        let mut files = Vec::new();
        for round in 0..40 {
            let rows = 1 + below(6_000);
            let most = [2, 40, 5_000, 1 << 20][round % 4];
            let runs = round % 3 > 0;
            let mut values = Vec::new();
            while (values.len() as u64) < rows {
                let value = CellValue::Int(below(most) as i64);
                let n = if runs {
                    [1, 1, 60, 900][below(4) as usize]
                } else {
                    1
                };
                match below(9) {
                    0 if round % 5 > 0 => values.push(CellValue::Null),
                    _ => values.extend(std::iter::repeat_n(value, n)),
                }
            }
            let options = EncodeOptions {
                segment_rows: 1 + below(3_000),
                ..EncodeOptions::default()
            };
            let made = match round % 10 {
                9 => encode_row_number(rows, &options),
                _ => encode_column(&values, LogicalType::Int64, &options),
            };
            let made = made.unwrap();
            files.push((made.idf, made.idfmeta));
        }
        files
    }

    #[test]
    fn a_few_rows_have_the_ids_of_the_whole_column() {
        let mut below = draws(9);
        let (mut told, mut fewer) = (0, 0);
        for (idf, meta) in files() {
            let meta = parse_idfmeta(&meta).unwrap();
            let blocks = split_idf(&idf, &meta).unwrap();
            let word = |at: u64| Some(u64::from_le_bytes(*idf.get(at as usize..)?.first_chunk()?));
            let places = locate_idf(idf.len() as u64, &meta, &mut { word }).unwrap();
            let objects = meta.data_objects.as_ref().unwrap();
            for (i, seg) in meta.segments.iter().enumerate() {
                let mut whole = Vec::new();
                decode_segment(seg, &blocks[i], &Limits::default(), &mut whole).unwrap();
                let mut rows: Vec<u64> = (0..1 + below(9)).map(|_| below(seg.records)).collect();
                rows.sort_unstable();
                let asked = wanted(seg, &objects[i], &rows).unwrap();
                let mut bytes = 0;
                let mut read = |r: Range<u64>| {
                    assert!(
                        asked.iter().any(|a| a.start <= r.start && r.end <= a.end),
                        "{r:?} not asked for"
                    );
                    bytes += r.end - r.start;
                    idf.get(r.start as usize..r.end as usize).map(<[u8]>::to_vec)
                };
                let got = row_ids(seg, &places[i], &rows, &mut read).unwrap();
                let want: Vec<u32> = rows.iter().map(|r| whole[*r as usize]).collect();
                assert_eq!(got, want, "{:?}", seg.compression());
                told += 1;
                let of = |r: &Range<u64>| r.end - r.start;
                let all = of(&places[i].0) + places[i].1.as_ref().map_or(0, of);
                fewer += usize::from(bytes < all / 2);
                assert_eq!(
                    row_ids(seg, &places[i], &[seg.records], &mut |_| Some(vec![0; 8])),
                    None
                );
            }
        }
        assert!(told > 60 && fewer > 5, "{told} {fewer}");
    }
}
