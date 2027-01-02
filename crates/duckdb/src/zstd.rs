//! DuckDB's ZSTD compression of VARCHAR segments, written from storage version 65 on: per
//! vector of 2048 strings, their lengths then one zstd frame (decoded by `ruzstd`), which may
//! run on over further blocks, each part ending with the next block's id
//!
//! Role: decompress duckdb column

use std::io::Read;

use crate::block::{le_u32, le_u64};
use crate::compress::{Segment, Spend};
use crate::{Result, corrupt};

/// Strings per vector, each with its own zstd frame.
const VECTOR: usize = 2048;
/// The block id that ends a block's part of a frame that runs on.
const NEXT: usize = 8;
/// The page id of a vector that starts in the segment's own block.
const HOME: i64 = -1;

/// The strings of a ZSTD segment (a NULL row holds an empty string; the validity mask says
/// which).
pub(crate) fn zstd(seg: &Segment, spend: Spend) -> Result<Vec<Vec<u8>>> {
    let img = seg.img;
    let block_size = img.block_size();
    let page_size = block_size
        .checked_sub(NEXT)
        .ok_or_else(|| corrupt("a block too small for ZSTD"))?;
    let home = img.block(seg.block)?;
    let base = usize::try_from(seg.offset).map_err(|_| corrupt("a segment offset"))?;
    let meta = home
        .get(base..)
        .ok_or_else(|| corrupt(format!("a segment offset {base} past its block")))?;
    let vectors = seg.count.div_ceil(VECTOR);
    // 28 bytes of metadata per vector, which bounds the arithmetic below
    if vectors.saturating_mul(28) > meta.len() {
        return Err(corrupt(format!(
            "ZSTD metadata for {vectors} vectors, past its block"
        )));
    }
    // page ids (i64), page offsets (u32), uncompressed sizes (u64), compressed sizes (u64),
    // each array aligned to its type's size
    let offsets_at = 8 * vectors;
    let sizes_at = (offsets_at + 4 * vectors).next_multiple_of(8);
    let compressed_at = sizes_at + 8 * vectors;
    let field =
        |at: usize, what: &str| le_u64(meta, at).ok_or_else(|| corrupt(format!("a ZSTD vector's {what}")));
    let mut out = Vec::with_capacity(seg.count.min(1 << 20));
    for v in 0..vectors {
        let rows = (seg.count - v * VECTOR).min(VECTOR);
        let page = field(8 * v, "page")? as i64;
        let page_offset =
            le_u32(meta, offsets_at + 4 * v).ok_or_else(|| corrupt("a ZSTD vector's page offset"))? as usize;
        let compressed = usize::try_from(field(compressed_at + 8 * v, "compressed size")?)
            .ok()
            .filter(|&n| n <= img.len())
            .ok_or_else(|| corrupt("a ZSTD vector larger than its file"))?;
        let (mut data, start) = if page == HOME {
            (home.clone(), base.checked_add(page_offset))
        } else {
            (img.block(page)?, Some(page_offset))
        };
        let start = start
            .and_then(|s| s.checked_next_multiple_of(4))
            .ok_or_else(|| corrupt("a ZSTD vector's page offset"))?;
        let mut lengths = Vec::with_capacity(rows);
        let mut total = 0usize;
        for i in 0..rows {
            let len = le_u32(&data, start.saturating_add(4 * i))
                .ok_or_else(|| corrupt("ZSTD string lengths past their block"))?
                as usize;
            total = total
                .checked_add(len)
                .ok_or_else(|| corrupt("ZSTD string lengths"))?;
            lengths.push(len);
        }
        spend(total)?;
        // the frame starts after the lengths; a frame too long for this block fills it up to the
        // next block's id (DuckDB's test, which counts from the vector's unaligned offset)
        let mut at = start.saturating_add(4 * rows);
        let runs_on = page_offset.saturating_add(4 * rows).saturating_add(compressed) > page_size;
        let room = if runs_on { page_size } else { block_size };
        let first = room
            .checked_sub(at)
            .ok_or_else(|| corrupt("a ZSTD frame past its block"))?
            .min(compressed);
        let mut frame = Vec::with_capacity(compressed.min(1 << 20));
        frame.extend_from_slice(
            data.get(at..at + first)
                .ok_or_else(|| corrupt("a ZSTD frame past its block"))?,
        );
        at += first;
        while frame.len() < compressed {
            let next = le_u64(&data, at).ok_or_else(|| corrupt("a ZSTD frame's next block"))? as i64;
            data = img.block(next)?;
            let take = page_size.min(compressed - frame.len());
            frame.extend_from_slice(
                data.get(..take)
                    .ok_or_else(|| corrupt("a ZSTD frame past its block"))?,
            );
            at = take;
        }
        let mut text = Vec::with_capacity(total.min(1 << 20));
        ruzstd::decoding::StreamingDecoder::new(frame.as_slice())
            .map_err(|e| corrupt(format!("a ZSTD frame: {e}")))?
            .take(total as u64)
            .read_to_end(&mut text)
            .map_err(|e| corrupt(format!("a ZSTD frame: {e}")))?;
        if text.len() != total {
            return Err(corrupt(format!(
                "a ZSTD frame of {} bytes where its strings hold {total}",
                text.len()
            )));
        }
        let mut from = 0;
        for len in lengths {
            out.push(text.get(from..from + len).unwrap_or_default().to_vec());
            from += len;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use crate::block::Image;
    use crate::block::tests::image_with_meta;

    /// A zstd frame holding `data` in one raw block, its size in a one-byte header field.
    fn raw_frame(data: &[u8]) -> Vec<u8> {
        let mut f = vec![0x28, 0xb5, 0x2f, 0xfd, 0x20, data.len() as u8];
        let header = 1 | (data.len() as u32) << 3;
        f.extend_from_slice(&header.to_le_bytes()[..3]);
        f.extend_from_slice(data);
        f
    }

    /// One vector's metadata (in its segment's block), then its lengths and frame.
    fn segment(lengths: &[u32], compressed: u64, frame: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&(-1i64).to_le_bytes());
        b.extend_from_slice(&32u32.to_le_bytes());
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(&0u64.to_le_bytes());
        b.extend_from_slice(&compressed.to_le_bytes());
        for l in lengths {
            b.extend_from_slice(&l.to_le_bytes());
        }
        b.extend_from_slice(frame);
        b
    }

    fn read(stream: &[u8], count: usize) -> Result<Vec<Vec<u8>>> {
        let (img, _) = Image::open(image_with_meta(stream).into())?;
        // the stream starts after the sub-block's 8-byte chain pointer
        let seg = Segment {
            img: &img,
            block: 0,
            offset: 8,
            count,
            compression: 12,
        };
        zstd(&seg, &mut |_| Ok(()))
    }

    #[test]
    fn a_vector_splits_its_frame_by_its_lengths() {
        let frame = raw_frame(b"abcde");
        let seg = segment(&[2, 0, 3], frame.len() as u64, &frame);
        let got = read(&seg, 3).unwrap();
        assert_eq!(got, [b"ab".to_vec(), Vec::new(), b"cde".to_vec()]);
    }

    #[test]
    fn hostile_zstd_segments_are_errors() {
        let frame = raw_frame(b"abcde");
        let good = segment(&[2, 3], frame.len() as u64, &frame);
        let corrupt = |seg: &[u8], count: usize| matches!(read(seg, count), Err(Error::Corrupt(_)));
        // more vectors than the block holds metadata for
        assert!(corrupt(&good, 1 << 40));
        // a compressed size larger than the file
        assert!(corrupt(&segment(&[2, 3], 1 << 40, &frame), 2));
        // a page past the end of the file
        let mut far = good.clone();
        far[..8].copy_from_slice(&1000i64.to_le_bytes());
        assert!(corrupt(&far, 2));
        // lengths longer than the frame decodes to
        assert!(corrupt(&segment(&[2, 30], frame.len() as u64, &frame), 2));
        // a frame that is not zstd
        let mut bad = good.clone();
        bad[40] ^= 0xff;
        assert!(corrupt(&bad, 2));
        // a frame running on past its block, whose block names a next block past the file
        let mut long = segment(&[2, 3], 20_000, &frame);
        long.resize(16_368, 0);
        long[16_360..].copy_from_slice(&1000i64.to_le_bytes());
        assert!(corrupt(&long, 2));
        long[16_360..].copy_from_slice(&0i64.to_le_bytes());
        assert!(read(&long, 2).is_ok(), "the same block again is read on");
    }
}
