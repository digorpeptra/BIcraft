//! Page codecs. Snappy follows Google's *format description* (google/snappy,
//! `format_description.txt`, the raw block format Parquet uses), LZ4 the *block format*
//! description (lz4/lz4, `doc/lz4_Block_format.md`) and, for Parquet's deprecated `LZ4` codec, the
//! Hadoop framing (big-endian sizes before each block). GZIP goes through `flate2`, ZSTD through
//! `ruzstd`. Every decoder writes at most the size the page header announces, which the caller
//! has already capped.

use std::borrow::Cow;
use std::io::Read;

use crate::{Error, Result};

/// `CompressionCodec` values of `parquet.thrift`.
pub const UNCOMPRESSED: i32 = 0;
pub const SNAPPY: i32 = 1;
pub const GZIP: i32 = 2;
pub const LZO: i32 = 3;
pub const BROTLI: i32 = 4;
pub const LZ4_HADOOP: i32 = 5;
pub const ZSTD: i32 = 6;
pub const LZ4_RAW: i32 = 7;

fn bad(codec: &str, what: &str) -> Error {
    Error::Malformed(format!("{codec} page: {what}"))
}

/// The codec's name in messages.
pub fn name(codec: i32) -> String {
    match codec {
        UNCOMPRESSED => "uncompressed".into(),
        SNAPPY => "Snappy".into(),
        GZIP => "GZIP".into(),
        LZO => "LZO".into(),
        BROTLI => "Brotli".into(),
        LZ4_HADOOP => "LZ4".into(),
        ZSTD => "ZSTD".into(),
        LZ4_RAW => "LZ4_RAW".into(),
        other => format!("codec {other}"),
    }
}

/// Decompresses one page to exactly `size` bytes; an uncompressed page is the input itself,
/// not a copy of it.
pub fn decompress<'a>(codec: i32, input: &'a [u8], size: usize) -> Result<Cow<'a, [u8]>> {
    if codec == UNCOMPRESSED {
        if input.len() != size {
            return Err(bad(
                &name(codec),
                "the decompressed size differs from the page header's",
            ));
        }
        return Ok(Cow::Borrowed(input));
    }
    let out = match codec {
        SNAPPY => snappy(input, size)?,
        GZIP => {
            let mut out = Vec::new();
            flate2::read::MultiGzDecoder::new(input)
                .take(size as u64 + 1)
                .read_to_end(&mut out)
                .map_err(|e| bad("GZIP", &e.to_string()))?;
            out
        }
        ZSTD => {
            let mut out = Vec::with_capacity(size);
            ruzstd::decoding::FrameDecoder::new()
                .decode_all_to_vec(input, &mut out)
                .map_err(|e| bad("ZSTD", &e.to_string()))?;
            out
        }
        LZ4_RAW => lz4_block(input, size)?,
        LZ4_HADOOP => match lz4_hadoop(input, size) {
            Ok(out) => out,
            // some writers put a bare LZ4 block under this codec
            Err(_) => lz4_block(input, size)?,
        },
        other => {
            return Err(Error::Unsupported(format!(
                "pages compressed with {} are not read (Snappy, GZIP, ZSTD, LZ4 and LZ4_RAW are)",
                name(other)
            )));
        }
    };
    if out.len() != size {
        return Err(bad(
            &name(codec),
            "the decompressed size differs from the page header's",
        ));
    }
    Ok(Cow::Owned(out))
}

fn varint32(input: &[u8], pos: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for i in 0..5 {
        let b = *input.get(*pos)?;
        *pos += 1;
        v |= u64::from(b & 0x7f) << (7 * i);
        if b & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// Copies `len` bytes from `offset` back in `out` (the ranges may overlap).
fn back_copy(out: &mut Vec<u8>, offset: usize, len: usize, max: usize, codec: &str) -> Result<()> {
    if offset == 0 || offset > out.len() {
        return Err(bad(codec, "a copy reaches before the start"));
    }
    if out.len().saturating_add(len) > max {
        return Err(bad(codec, "longer than announced"));
    }
    let start = out.len() - offset;
    for i in 0..len {
        let b = *out.get(start + i).ok_or_else(|| bad(codec, "bad copy"))?;
        out.push(b);
    }
    Ok(())
}

/// A raw Snappy block.
pub fn snappy(input: &[u8], max: usize) -> Result<Vec<u8>> {
    let mut pos = 0;
    let n = varint32(input, &mut pos).ok_or_else(|| bad("Snappy", "bad length"))?;
    let n = usize::try_from(n).map_err(|_| bad("Snappy", "bad length"))?;
    if n > max {
        return Err(bad("Snappy", "longer than the page header says"));
    }
    let mut out = Vec::with_capacity(n);
    let byte = |pos: &mut usize| -> Result<usize> {
        let b = *input.get(*pos).ok_or_else(|| bad("Snappy", "truncated"))?;
        *pos += 1;
        Ok(usize::from(b))
    };
    while pos < input.len() {
        let tag = byte(&mut pos)?;
        match tag & 3 {
            0 => {
                let mut len = tag >> 2;
                if len >= 60 {
                    let extra = len - 59;
                    len = 0;
                    for i in 0..extra {
                        len |= byte(&mut pos)? << (8 * i);
                    }
                }
                let len = len + 1;
                let end = pos.checked_add(len).ok_or_else(|| bad("Snappy", "bad literal"))?;
                let lit = input
                    .get(pos..end)
                    .ok_or_else(|| bad("Snappy", "truncated literal"))?;
                if out.len() + len > n {
                    return Err(bad("Snappy", "longer than announced"));
                }
                out.extend_from_slice(lit);
                pos = end;
            }
            1 => {
                let len = 4 + ((tag >> 2) & 7);
                let offset = ((tag >> 5) << 8) | byte(&mut pos)?;
                back_copy(&mut out, offset, len, n, "Snappy")?;
            }
            2 => {
                let len = (tag >> 2) + 1;
                let offset = byte(&mut pos)? | (byte(&mut pos)? << 8);
                back_copy(&mut out, offset, len, n, "Snappy")?;
            }
            _ => {
                let len = (tag >> 2) + 1;
                let mut offset = 0usize;
                for i in 0..4 {
                    offset |= byte(&mut pos)? << (8 * i);
                }
                back_copy(&mut out, offset, len, n, "Snappy")?;
            }
        }
    }
    if out.len() != n {
        return Err(bad("Snappy", "shorter than announced"));
    }
    Ok(out)
}

/// One LZ4 block, appended to `out` (at most `max` bytes in all).
fn lz4_into(input: &[u8], out: &mut Vec<u8>, max: usize) -> Result<()> {
    let mut pos = 0;
    let byte = |pos: &mut usize| -> Result<usize> {
        let b = *input.get(*pos).ok_or_else(|| bad("LZ4", "truncated"))?;
        *pos += 1;
        Ok(usize::from(b))
    };
    let long = |pos: &mut usize, mut len: usize| -> Result<usize> {
        if len == 15 {
            loop {
                let b = byte(pos)?;
                len = len.checked_add(b).ok_or_else(|| bad("LZ4", "bad length"))?;
                if b != 255 {
                    break;
                }
            }
        }
        Ok(len)
    };
    loop {
        let token = byte(&mut pos)?;
        let lit = long(&mut pos, token >> 4)?;
        let end = pos.checked_add(lit).ok_or_else(|| bad("LZ4", "bad literal"))?;
        let bytes = input
            .get(pos..end)
            .ok_or_else(|| bad("LZ4", "truncated literal"))?;
        if out.len().saturating_add(lit) > max {
            return Err(bad("LZ4", "longer than the page header says"));
        }
        out.extend_from_slice(bytes);
        pos = end;
        if pos == input.len() {
            return Ok(());
        }
        let offset = byte(&mut pos)? | (byte(&mut pos)? << 8);
        let len = long(&mut pos, token & 15)?
            .checked_add(4)
            .ok_or_else(|| bad("LZ4", "bad length"))?;
        back_copy(out, offset, len, max, "LZ4")?;
    }
}

/// A bare LZ4 block (`LZ4_RAW`).
pub fn lz4_block(input: &[u8], max: usize) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(max);
    lz4_into(input, &mut out, max)?;
    Ok(out)
}

fn be32(input: &[u8], pos: usize) -> Option<usize> {
    let b: [u8; 4] = input.get(pos..pos.checked_add(4)?)?.try_into().ok()?;
    usize::try_from(u32::from_be_bytes(b)).ok()
}

/// Hadoop's framing of LZ4: frames of `[decompressed size][compressed size][block]`, sizes
/// big-endian.
pub fn lz4_hadoop(input: &[u8], max: usize) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(max);
    let mut pos = 0;
    while pos < input.len() {
        let (Some(size), Some(clen)) = (be32(input, pos), be32(input, pos + 4)) else {
            return Err(bad("LZ4", "truncated Hadoop frame"));
        };
        pos += 8;
        let end = pos.checked_add(clen).ok_or_else(|| bad("LZ4", "bad frame"))?;
        let block = input.get(pos..end).ok_or_else(|| bad("LZ4", "truncated frame"))?;
        let before = out.len();
        lz4_into(block, &mut out, max)?;
        if out.len() - before != size {
            return Err(bad("LZ4", "a frame's size differs from its header's"));
        }
        pos = end;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snappy_literals_and_the_three_copy_forms() {
        // "abcd" literal, copy-1 (len 4, off 4), copy-2 (len 3, off 2), copy-4 (len 2, off 1)
        let data = [
            13, 0x0c, b'a', b'b', b'c', b'd', 0x01, 4, 0x0a, 2, 0, 0x07, 1, 0, 0, 0,
        ];
        assert_eq!(snappy(&data, 100).unwrap(), b"abcdabcdcdccc");
        // an extended literal length (61 bytes, length-1 in one extra byte)
        let mut lit = vec![61, 60 << 2, 60];
        lit.extend(std::iter::repeat_n(b'x', 61));
        assert_eq!(snappy(&lit, 100).unwrap().len(), 61);
        // offset before the start, wrong length, over the cap
        assert!(snappy(&[4, 0x01, 9], 100).is_err());
        assert!(snappy(&[5, 0x00, b'a'], 100).is_err());
        assert!(snappy(&data, 5).is_err());
    }

    #[test]
    fn lz4_block_with_overlapping_match_and_hadoop_frames() {
        // literals "ab", match offset 2 length 6 (overlapping), then the last literals "z"
        let block = [0x22, b'a', b'b', 2, 0, 0x10, b'z'];
        assert_eq!(lz4_block(&block, 64).unwrap(), b"ababababz");
        let mut framed = 9u32.to_be_bytes().to_vec();
        framed.extend((block.len() as u32).to_be_bytes());
        framed.extend(block);
        assert_eq!(decompress(LZ4_HADOOP, &framed, 9).unwrap().as_ref(), b"ababababz");
        assert_eq!(decompress(LZ4_HADOOP, &block, 9).unwrap().as_ref(), b"ababababz");
        assert!(lz4_block(&block, 4).is_err());
        assert!(lz4_block(&[0x0f, 0xff], 64).is_err());
        assert!(lz4_block(&[0x10, b'a', 5, 0], 64).is_err());
    }

    #[test]
    fn gzip_and_zstd_pages() {
        use std::io::Write;
        let text = b"parquet page parquet page parquet page".to_vec();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(&text).unwrap();
        let gz = gz.finish().unwrap();
        assert_eq!(decompress(GZIP, &gz, text.len()).unwrap().as_ref(), text);
        assert!(decompress(GZIP, &gz, text.len() - 1).is_err());
        // a ZSTD frame holding one raw block: magic, descriptor (single segment, 1-byte size),
        // size, block header (last, raw, size 5)
        let mut z = vec![0x28, 0xb5, 0x2f, 0xfd, 0x20, 5];
        z.extend([(5 << 3) | 1, 0, 0]);
        z.extend(b"hello");
        assert_eq!(decompress(ZSTD, &z, 5).unwrap().as_ref(), b"hello");
        assert!(decompress(ZSTD, &z, 4).is_err());
        assert!(decompress(ZSTD, &z[..8], 5).is_err());
    }

    #[test]
    fn unsupported_codecs_are_named() {
        for c in [LZO, BROTLI, 42] {
            let e = decompress(c, b"x", 1).unwrap_err().to_string();
            assert!(e.contains(&name(c)), "{e}");
        }
    }
}
