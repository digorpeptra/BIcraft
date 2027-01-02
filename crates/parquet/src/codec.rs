//! Page codecs. Snappy follows Google's *format description* (google/snappy,
//! `format_description.txt`, the raw block format Parquet uses), LZ4 the *block format*
//! description (lz4/lz4, `doc/lz4_Block_format.md`) and, for Parquet's deprecated `LZ4` codec, the
//! Hadoop framing (big-endian sizes before each block). GZIP goes through [`crate::inflate`] and ZSTD
//! through [`crate::zstd`], and what they do not read through `flate2` and `ruzstd`; Brotli (RFC 7932) through `brotli-decompressor`. Every decoder writes at most the size the page header announces, which the caller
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
/// not a copy of it. `spare`: a buffer the page may be written in, such as the page before's.
pub fn decompress<'a>(codec: i32, input: &'a [u8], size: usize, spare: Vec<u8>) -> Result<Cow<'a, [u8]>> {
    if codec == UNCOMPRESSED {
        if input.len() != size {
            return Err(bad(
                &name(codec),
                "the decompressed size differs from the page header's",
            ));
        }
        return Ok(Cow::Borrowed(input));
    }
    // a page of blanks may have no byte of values, which is no stream of any codec
    if input.is_empty() && size == 0 {
        return Ok(Cow::Borrowed(input));
    }
    let mut spare = spare;
    let read = match codec {
        GZIP => crate::inflate::gzip(input, size, std::mem::take(&mut spare)),
        ZSTD => crate::zstd::frame(input, size, std::mem::take(&mut spare)),
        _ => None,
    };
    if let Some(out) = read {
        return Ok(Cow::Owned(out));
    }
    let out = match codec {
        SNAPPY => snappy(input, size, spare)?,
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
        BROTLI => {
            let mut out = spare;
            out.clear();
            brotli_decompressor::Decompressor::new(input, 4096)
                .take(size as u64 + 1)
                .read_to_end(&mut out)
                .map_err(|e| bad("Brotli", &e.to_string()))?;
            out
        }
        LZ4_RAW => lz4_block(input, size, spare)?,
        LZ4_HADOOP => match lz4_hadoop(input, size) {
            Ok(out) => out,
            // some writers put a bare LZ4 block under this codec
            Err(_) => lz4_block(input, size, spare)?,
        },
        other => {
            return Err(Error::Unsupported(format!(
                "pages compressed with {} are not read (Snappy, GZIP, Brotli, ZSTD, LZ4 and LZ4_RAW are)",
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

/// A page being decompressed: a buffer of the most bytes it may take, filled from its start.
/// Short copies are made in whole words that may run past their end where there is room: the
/// bytes after it are written later, or the page is refused for its size.
struct Out {
    buf: Vec<u8>,
    at: usize,
    codec: &'static str,
}

impl Out {
    /// `spare`: a buffer whose memory is used again (its bytes do not matter).
    fn new(mut spare: Vec<u8>, max: usize, codec: &'static str) -> Result<Self> {
        let more = max.saturating_sub(spare.len());
        spare
            .try_reserve_exact(more)
            .map_err(|_| Error::Limit(format!("cannot hold a Parquet page of {max} bytes")))?;
        if spare.is_empty() {
            // memory never used is zero already: it is touched once, by what is written there
            drop(spare);
            spare = vec![0; max];
        } else {
            spare.resize(max, 0);
        }
        Ok(Self {
            buf: spare,
            at: 0,
            codec,
        })
    }

    /// Where `len` more bytes end, when they fit.
    #[inline]
    fn end(&self, len: usize) -> Result<usize> {
        match self.at.checked_add(len) {
            Some(end) if end <= self.buf.len() => Ok(end),
            _ => Err(bad(self.codec, "longer than announced")),
        }
    }

    /// Appends the `len` bytes of `input` at `pos`.
    #[inline]
    fn literal(&mut self, input: &[u8], pos: usize, len: usize) -> Result<()> {
        let from = input.get(pos..).filter(|b| b.len() >= len);
        let from = from.ok_or_else(|| bad(self.codec, "truncated literal"))?;
        let end = self.end(len)?;
        let to = self.buf.get_mut(self.at..).unwrap_or_default();
        if len <= 16
            && let (Some(from), Some(to)) = (from.first_chunk::<16>(), to.first_chunk_mut::<16>())
        {
            *to = *from;
        } else if let (Some(from), Some(to)) = (from.get(..len), to.get_mut(..len)) {
            to.copy_from_slice(from);
        }
        self.at = end;
        Ok(())
    }

    /// Appends the `len` bytes that start `offset` back (they may run into the ones appended).
    #[inline]
    fn copy(&mut self, offset: usize, len: usize) -> Result<()> {
        let end = self.end(len)?;
        let from = match self.at.checked_sub(offset) {
            Some(from) if offset > 0 => from,
            _ => return Err(bad(self.codec, "a copy reaches before the start")),
        };
        let at = self.at;
        self.at = end;
        if offset >= 8 && end.saturating_add(8) <= self.buf.len() {
            let mut done = 0;
            while done < len {
                let word = self.buf.get(from + done..).and_then(<[u8]>::first_chunk::<8>);
                let word = *word.ok_or_else(|| bad(self.codec, "bad copy"))?;
                let to = self.buf.get_mut(at + done..);
                if let Some(to) = to.and_then(<[u8]>::first_chunk_mut::<8>) {
                    *to = word;
                }
                done += 8;
            }
            return Ok(());
        }
        // what is copied repeats every `offset` bytes, so what is written can be copied in turn
        let mut done = 0;
        while done < len {
            let n = (offset + done).min(len - done);
            self.buf.copy_within(from..from + n, at + done);
            done += n;
        }
        Ok(())
    }

    fn finish(mut self) -> Vec<u8> {
        self.buf.truncate(self.at);
        self.buf
    }
}

/// A Snappy copy by its tag: its length, then in the next bytes the number of offset bytes after
/// the tag and the part of the offset the tag holds. Zero for a literal and for a copy of four
/// offset bytes.
const SNAPPY_COPIES: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut tag = 0;
    while tag < 256 {
        table[tag] = match tag & 3 {
            1 => (4 + ((tag >> 2) & 7)) | (1 << 8) | ((tag >> 5) << 24),
            2 => ((tag >> 2) + 1) | (2 << 8),
            _ => 0,
        } as u32;
        tag += 1;
    }
    table
};

/// The bytes a short element may read after its tag, and write: the longest copy and the words past it.
const NEAR: usize = 32;
const ROOM: usize = 88;

#[inline(always)]
fn word<const N: usize>(bytes: &[u8], at: usize) -> Option<[u8; N]> {
    bytes.get(at..)?.first_chunk::<N>().copied()
}

#[inline(always)]
fn put<const N: usize>(buf: &mut [u8], at: usize, word: [u8; N]) -> Option<()> {
    *buf.get_mut(at..)?.first_chunk_mut::<N>()? = word;
    Some(())
}

/// Writes at `to` the `len` bytes (at most 64) that start `offset` before it, in whole words that may
/// run past their end; `None` when the offset is not one, or there is no room for them. Most copies are
/// of at most sixteen bytes: these are made without a loop, whose length no processor can predict.
#[inline(always)]
fn near_copy(buf: &mut [u8], to: usize, offset: usize, len: usize) -> Option<()> {
    let from = to.checked_sub(offset)?;
    if offset >= 16 {
        put(buf, to, word::<16>(buf, from)?)?;
        if len > 16 {
            for done in [16, 32, 48] {
                put(buf, to + done, word::<16>(buf, from + done)?)?;
            }
        }
        return Some(());
    }
    if offset >= 8 {
        // (most: what stays of a number after the bytes that changed)
        put(buf, to, word::<8>(buf, from)?)?;
        if len <= 8 {
            return Some(());
        }
        let mut done = 0;
        loop {
            // (the second word may be what the first one wrote)
            put(buf, to + done, word::<8>(buf, from + done)?)?;
            put(buf, to + done + 8, word::<8>(buf, from + done + 8)?)?;
            done += 16;
            if done >= len {
                return Some(());
            }
        }
    }
    // the bytes repeated in a whole word, written every so many whole repeats
    let step = *[0usize, 8, 8, 6, 8, 5, 6, 7]
        .get(offset)
        .filter(|step| **step > 0)?;
    let bits = 8 * offset;
    let mut seen = u64::from_le_bytes(word::<8>(buf, from)?) & ((1 << bits) - 1);
    seen |= seen << bits;
    if offset < 4 {
        seen |= seen << (2 * bits);
    }
    if offset < 2 {
        seen |= seen << 32;
    }
    let mut done = 0;
    while done < len {
        put(buf, to + done, seen.to_le_bytes())?;
        done += step;
    }
    Some(())
}

/// Appends the elements at `pos` that lie well inside both buffers, up to the first one that does
/// not or is of a rarer form (a long literal, a copy of four offset bytes, a damaged one): the caller
/// reads that one with every check. Numbers written in full alternate short literals with copies
/// of one and two offset bytes in no order a processor can predict, so both kinds of copy are read
/// the same way, from a table.
fn snappy_short(input: &[u8], pos: &mut usize, out: &mut Out) {
    let buf = out.buf.as_mut_slice();
    let (mut at, mut to) = (*pos, out.at);
    let (last, end) = (input.len().saturating_sub(NEAR), buf.len().saturating_sub(ROOM));
    let mut tag = input.get(at).copied().unwrap_or(0);
    while at < last && to < end {
        if tag & 3 == 0 {
            let len = usize::from(tag >> 2) + 1;
            let Some(literal) = word::<16>(input, at + 1).filter(|_| len <= 16) else {
                break;
            };
            if put(buf, to, literal).is_none() {
                break;
            }
            at += 1 + len;
            to += len;
            tag = input.get(at).copied().unwrap_or(0);
            continue;
        }
        let Some(element) = word::<4>(input, at) else {
            break;
        };
        let element = u32::from_le_bytes(element);
        // zero for a copy of four offset bytes, whose offset is then zero too: it is none
        let copy = SNAPPY_COPIES.get(usize::from(tag)).copied().unwrap_or(0);
        let len = (copy & 0xff) as usize;
        let low = (element >> 8) & ((1 << (8 * ((copy >> 8) & 3))) - 1);
        let offset = (low | ((copy >> 24) << 8)) as usize;
        if near_copy(buf, to, offset, len).is_none() {
            break;
        }
        // (one offset byte or two, as the tag says: the next element waits for that alone, not for the table)
        let bytes = u32::from(tag & 3);
        tag = (element >> (8 * (1 + bytes))) as u8;
        at += 1 + bytes as usize;
        to += len;
    }
    (*pos, out.at) = (at, to);
}

/// The bytes of a page read, and written, in one go by [`snappy_elements`], and those past them that its words may touch. A copy
/// reaches 64 KB back at most: the longer window of written bytes has as many before the ones to come (few in tests).
const READ: usize = if cfg!(test) { 1 << 5 } else { 1 << 12 };
const READ_ALL: usize = READ + 32;
const LONG: usize = SHORT * 2;
const LONG_ALL: usize = LONG + ROOM + 8;
const SHORT: usize = if cfg!(test) { 1 << 7 } else { 1 << 16 };
const SHORT_ALL: usize = SHORT + ROOM + 8;

/// Appends the elements at `pos` as [`snappy_short`] does, through windows of both buffers whose length the compiler knows: no word read
/// or written there is checked to be inside one by one, which takes a third of the steps. It stops where no window is left before
/// the ends, or at an element of a rarer form.
fn snappy_windows(input: &[u8], pos: &mut usize, out: &mut Out) {
    while let Some(from) = input.get(*pos..).and_then(<[u8]>::first_chunk::<READ_ALL>) {
        let long = out.buf.len().checked_sub(LONG_ALL);
        // (the last window ends where the buffer does)
        let base = long.map_or(0, |last| out.at.saturating_sub(SHORT).min(last));
        let to = out.at.saturating_sub(base);
        let window = out.buf.get_mut(base..).unwrap_or_default();
        let (read, to) = match long {
            Some(_) => match window.first_chunk_mut::<LONG_ALL>() {
                Some(window) => snappy_elements::<LONG, LONG_ALL>(from, window, to),
                None => return,
            },
            None => match window.first_chunk_mut::<SHORT_ALL>() {
                Some(window) => snappy_elements::<SHORT, SHORT_ALL>(from, window, to),
                None => return,
            },
        };
        *pos = pos.saturating_add(read);
        out.at = base.saturating_add(to);
        if read < READ && (read == 0 || long.is_none() || to < LONG) {
            return;
        }
    }
}

/// The `N` bytes at `at`; zeros when they are not all there.
#[inline(always)]
fn load<const N: usize, const A: usize>(bytes: &[u8; A], at: usize) -> [u8; N] {
    let some = bytes.get(at..at.wrapping_add(N));
    some.and_then(<[u8]>::first_chunk::<N>).copied().unwrap_or([0; N])
}

#[inline(always)]
fn store<const N: usize, const A: usize>(bytes: &mut [u8; A], at: usize, some: [u8; N]) {
    let to = bytes.get_mut(at..at.wrapping_add(N));
    if let Some(to) = to.and_then(<[u8]>::first_chunk_mut::<N>) {
        *to = some;
    }
}

/// Writes the elements at the start of `input` from `to` on in `buf`, as long as they start in the first [`READ`] bytes of the one and `W`
/// of the other and are of no rarer form: the bytes read, and where the next one goes.
#[inline(never)]
fn snappy_elements<const W: usize, const A: usize>(
    input: &[u8; READ_ALL],
    buf: &mut [u8; A],
    to: usize,
) -> (usize, usize) {
    let (mut at, mut to) = (0usize, to);
    while at < READ && to < W {
        let [tag] = load::<1, READ_ALL>(input, at);
        if tag & 3 == 0 {
            let len = usize::from(tag >> 2) + 1;
            if len > 16 {
                break;
            }
            store(buf, to, load::<16, READ_ALL>(input, at + 1));
            at += 1 + len;
            to += len;
            continue;
        }
        let element = u32::from_le_bytes(load(input, at));
        // (as in [`snappy_short`])
        let copy = SNAPPY_COPIES.get(usize::from(tag)).copied().unwrap_or(0);
        let len = (copy & 0xff) as usize;
        let low = (element >> 8) & ((1 << (8 * ((copy >> 8) & 3))) - 1);
        let offset = (low | ((copy >> 24) << 8)) as usize;
        let Some(from) = to.checked_sub(offset) else {
            break;
        };
        if offset >= 16 {
            store(buf, to, load::<16, A>(buf, from));
            if len > 16 {
                store(buf, to + 16, load::<16, A>(buf, from + 16));
                store(buf, to + 32, load::<16, A>(buf, from + 32));
                store(buf, to + 48, load::<16, A>(buf, from + 48));
            }
        } else if offset >= 8 && len <= 8 {
            store(buf, to, load::<8, A>(buf, from));
        } else if near_copy(buf, to, offset, len).is_none() {
            break;
        }
        at += 1 + usize::from(tag & 3);
        to += len;
    }
    (at, to)
}

/// A raw Snappy block; `spare`: a buffer to write it in.
pub fn snappy(input: &[u8], max: usize, spare: Vec<u8>) -> Result<Vec<u8>> {
    let mut pos = 0;
    let n = varint32(input, &mut pos).ok_or_else(|| bad("Snappy", "bad length"))?;
    let n = usize::try_from(n).map_err(|_| bad("Snappy", "bad length"))?;
    if n > max {
        return Err(bad("Snappy", "longer than the page header says"));
    }
    let mut out = Out::new(spare, n, "Snappy")?;
    // the little-endian number in the next `len` bytes (at most 4)
    let number = |pos: &mut usize, len: usize| -> Result<usize> {
        let mut v = 0usize;
        for i in 0..len {
            let b = *input.get(*pos).ok_or_else(|| bad("Snappy", "truncated"))?;
            v |= usize::from(b) << (8 * i);
            *pos += 1;
        }
        Ok(v)
    };
    loop {
        snappy_windows(input, &mut pos, &mut out);
        snappy_short(input, &mut pos, &mut out);
        let Some(&tag) = input.get(pos) else { break };
        let tag = usize::from(tag);
        pos += 1;
        match tag & 3 {
            0 => {
                let mut len = tag >> 2;
                if len >= 60 {
                    len = number(&mut pos, len - 59)?;
                }
                let len = len + 1;
                out.literal(input, pos, len)?;
                pos += len;
            }
            1 => {
                let offset = ((tag >> 5) << 8) | number(&mut pos, 1)?;
                out.copy(offset, 4 + ((tag >> 2) & 7))?;
            }
            2 => {
                let offset = number(&mut pos, 2)?;
                out.copy(offset, (tag >> 2) + 1)?;
            }
            _ => {
                let offset = number(&mut pos, 4)?;
                out.copy(offset, (tag >> 2) + 1)?;
            }
        }
    }
    if out.at != n {
        return Err(bad("Snappy", "shorter than announced"));
    }
    Ok(out.finish())
}

/// Appends the sequences of an LZ4 block at `pos` that lie well inside both buffers, up to the first one
/// that does not or has a length of more than its token: the caller reads that one with every check.
fn lz4_short(input: &[u8], pos: &mut usize, out: &mut Out) {
    let buf = out.buf.as_mut_slice();
    let (mut at, mut to) = (*pos, out.at);
    let (last, end) = (input.len().saturating_sub(NEAR), buf.len().saturating_sub(ROOM));
    while at < last && to < end {
        let Some(token) = input.get(at).copied() else {
            break;
        };
        let (run, len) = (usize::from(token >> 4), usize::from(token & 15) + 4);
        if run == 15 || len == 19 {
            break;
        }
        let next = at + 1 + run;
        let (Some(literal), Some(offset)) = (word::<16>(input, at + 1), word::<2>(input, next)) else {
            break;
        };
        // (nothing counts as written until both are)
        if put(buf, to, literal).is_none()
            || near_copy(buf, to + run, usize::from(u16::from_le_bytes(offset)), len).is_none()
        {
            break;
        }
        at = next + 2;
        to += run + len;
    }
    (*pos, out.at) = (at, to);
}

/// One LZ4 block, appended to `out`.
fn lz4_into(input: &[u8], out: &mut Out) -> Result<()> {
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
        lz4_short(input, &mut pos, out);
        let token = byte(&mut pos)?;
        let lit = long(&mut pos, token >> 4)?;
        out.literal(input, pos, lit)?;
        pos += lit;
        if pos == input.len() {
            return Ok(());
        }
        let offset = byte(&mut pos)? | (byte(&mut pos)? << 8);
        let len = long(&mut pos, token & 15)?
            .checked_add(4)
            .ok_or_else(|| bad("LZ4", "bad length"))?;
        out.copy(offset, len)?;
    }
}

/// A bare LZ4 block (`LZ4_RAW`); `spare`: a buffer to write it in.
pub fn lz4_block(input: &[u8], max: usize, spare: Vec<u8>) -> Result<Vec<u8>> {
    let mut out = Out::new(spare, max, "LZ4")?;
    lz4_into(input, &mut out)?;
    Ok(out.finish())
}

fn be32(input: &[u8], pos: usize) -> Option<usize> {
    let b: [u8; 4] = input.get(pos..pos.checked_add(4)?)?.try_into().ok()?;
    usize::try_from(u32::from_be_bytes(b)).ok()
}

/// Hadoop's framing of LZ4: frames of `[decompressed size][compressed size][block]`, sizes
/// big-endian.
pub fn lz4_hadoop(input: &[u8], max: usize) -> Result<Vec<u8>> {
    let mut out = Out::new(Vec::new(), max, "LZ4")?;
    let mut pos = 0;
    while pos < input.len() {
        let (Some(size), Some(clen)) = (be32(input, pos), be32(input, pos + 4)) else {
            return Err(bad("LZ4", "truncated Hadoop frame"));
        };
        pos += 8;
        let end = pos.checked_add(clen).ok_or_else(|| bad("LZ4", "bad frame"))?;
        let block = input.get(pos..end).ok_or_else(|| bad("LZ4", "truncated frame"))?;
        let before = out.at;
        lz4_into(block, &mut out)?;
        if out.at - before != size {
            return Err(bad("LZ4", "a frame's size differs from its header's"));
        }
        pos = end;
    }
    Ok(out.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snappy(input: &[u8], max: usize) -> Result<Vec<u8>> {
        super::snappy(input, max, vec![0xEE; 7])
    }

    fn lz4_block(input: &[u8], max: usize) -> Result<Vec<u8>> {
        super::lz4_block(input, max, vec![0xEE; 7])
    }

    fn decompress(codec: i32, input: &[u8], size: usize) -> Result<Vec<u8>> {
        super::decompress(codec, input, size, Vec::new()).map(Cow::into_owned)
    }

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
        assert_eq!(decompress(LZ4_HADOOP, &framed, 9).unwrap(), b"ababababz");
        assert_eq!(decompress(LZ4_HADOOP, &block, 9).unwrap(), b"ababababz");
        assert!(lz4_block(&block, 4).is_err());
        assert!(lz4_block(&[0x0f, 0xff], 64).is_err());
        assert!(lz4_block(&[0x10, b'a', 5, 0], 64).is_err());
    }

    /// Blocks of random literals and copies (every offset up to 40 and some far ones, every
    /// length), checked against the format's definition read byte by byte: the whole-word copies
    /// write past an element's end, which must never show.
    #[test]
    fn random_copies_match_the_byte_by_byte_definition() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut below = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for _ in 0..400 {
            let (mut want, mut elements): (Vec<u8>, Vec<u8>) = (Vec::new(), Vec::new());
            let (mut lz4, mut literals): (Vec<u8>, Vec<u8>) = (Vec::new(), Vec::new());
            for _ in 0..1 + below(12) {
                let lit: Vec<u8> = (0..1 + below(20)).map(|_| below(256) as u8).collect();
                elements.push(((lit.len() - 1) << 2) as u8);
                elements.extend(&lit);
                want.extend(&lit);
                literals.extend(&lit);
                let far = below(3) == 0;
                let offset = 1 + below(if far { want.len() } else { want.len().min(40) });
                let most = [8, 14, 60][below(3)];
                let len = 4 + below(most);
                if len < 12 && below(2) == 0 {
                    // one offset byte, the high bits in the tag
                    elements.push((offset >> 8 << 5 | (len - 4) << 2 | 1) as u8);
                    elements.push(offset as u8);
                } else if below(8) == 0 {
                    // four offset bytes, which few writers use
                    elements.push((((len - 1) << 2) | 3) as u8);
                    elements.extend((offset as u32).to_le_bytes());
                } else {
                    elements.push((((len - 1) << 2) | 2) as u8);
                    elements.extend((offset as u16).to_le_bytes());
                }
                for _ in 0..len {
                    want.push(want[want.len() - offset]);
                }
                // the same as an LZ4 sequence: lengths of 15 and more go on in the next bytes
                let token = (literals.len().min(15) << 4) | (len - 4).min(15);
                lz4.push(token as u8);
                if literals.len() >= 15 {
                    lz4.push((literals.len() - 15) as u8);
                }
                lz4.append(&mut literals);
                lz4.extend((offset as u16).to_le_bytes());
                if len - 4 >= 15 {
                    lz4.push((len - 4 - 15) as u8);
                }
            }
            let mut block = vec![(want.len() & 0x7f) as u8 | 0x80, (want.len() >> 7) as u8];
            block.extend(elements);
            assert_eq!(snappy(&block, want.len()).unwrap(), want);
            // an LZ4 block ends with literals
            lz4.extend([0x10, b'z']);
            want.push(b'z');
            assert_eq!(lz4_block(&lz4, want.len()).unwrap(), want);
            assert!(lz4_block(&lz4, want.len() - 1).is_err());
        }
    }

    /// The bytes a Snappy block says, one at a time as the format describes them; `None` for a damaged one.
    fn by_definition(block: &[u8]) -> Option<Vec<u8>> {
        let mut at = 0;
        let mut take = |n: usize| {
            let some = block.get(at..at + n)?;
            at += n;
            Some(some)
        };
        let number = |b: &[u8]| b.iter().rev().fold(0usize, |n, b| n << 8 | usize::from(*b));
        let (mut size, mut shift) = (0usize, 0);
        loop {
            let b = take(1)?[0];
            size |= usize::from(b & 127) << shift;
            shift += 7;
            if b < 128 {
                break;
            }
            if shift > 28 {
                return None;
            }
        }
        let mut out: Vec<u8> = Vec::new();
        while let Some(tag) = take(1) {
            let tag = usize::from(tag[0]);
            let (len, offset) = match tag & 3 {
                0 => {
                    let len = match tag >> 2 {
                        short @ 0..60 => short,
                        long => number(take(long - 59)?),
                    };
                    out.extend(take(len + 1)?);
                    continue;
                }
                1 => (4 + (tag >> 2 & 7), tag >> 5 << 8 | number(take(1)?)),
                kind => ((tag >> 2) + 1, number(take(if kind == 2 { 2 } else { 4 })?)),
            };
            if offset == 0 || offset > out.len() || out.len() + len > size {
                return None;
            }
            for _ in 0..len {
                out.push(out[out.len() - offset]);
            }
        }
        (out.len() == size).then_some(out)
    }

    /// Blocks with bytes changed, long enough for the elements read without every check: the bytes the format
    /// says, or an error, never others.
    #[test]
    fn damaged_snappy_blocks_give_an_error_or_what_they_say() {
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut below = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let (mut read, mut refused) = (0, 0);
        for _ in 0..3_000 {
            let mut elements = vec![8 << 2, 1, 2, 3, 4, 5, 6, 7, 8, 9];
            let mut size = 9;
            while elements.len() < 200 {
                let (len, tag) = (1 + below(12), below(40));
                match tag {
                    0 => {
                        elements.push(((len - 1) << 2 | 3) as u8);
                        elements.extend((1 + below(size) as u32).to_le_bytes());
                    }
                    1..20 => {
                        elements.push(((len - 1) << 2 | 2) as u8);
                        elements.extend((1 + below(size) as u16).to_le_bytes());
                    }
                    _ => {
                        elements.push(((len - 1) << 2) as u8);
                        elements.extend((0..len).map(|_| below(256) as u8));
                    }
                }
                size += len;
            }
            let mut block = vec![(size & 0x7f) as u8 | 0x80, (size >> 7) as u8];
            block.append(&mut elements);
            assert_eq!(snappy(&block, size).ok(), by_definition(&block));
            for _ in 0..1 + below(3) {
                let at = 2 + below(block.len() - 2);
                block[at] = below(256) as u8;
            }
            let got = snappy(&block, size).ok();
            assert_eq!(got, by_definition(&block), "{block:?}");
            match got {
                Some(_) => read += 1,
                None => refused += 1,
            }
        }
        assert!(read > 300 && refused > 300, "{read} {refused}");
    }

    #[test]
    fn gzip_and_zstd_pages() {
        use std::io::Write;
        let text = b"parquet page parquet page parquet page".to_vec();
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(&text).unwrap();
        let gz = gz.finish().unwrap();
        assert_eq!(decompress(GZIP, &gz, text.len()).unwrap(), text);
        assert!(decompress(GZIP, &gz, text.len() - 1).is_err());
        // a ZSTD frame holding one raw block: magic, descriptor (single segment, 1-byte size),
        // size, block header (last, raw, size 5)
        let mut z = vec![0x28, 0xb5, 0x2f, 0xfd, 0x20, 5];
        z.extend([(5 << 3) | 1, 0, 0]);
        z.extend(b"hello");
        assert_eq!(decompress(ZSTD, &z, 5).unwrap(), b"hello");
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
