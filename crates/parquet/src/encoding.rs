//! Value and level encodings of the Parquet *Encodings* page (parquet.apache.org): `PLAIN`, the
//! RLE / bit-packing hybrid (levels, booleans, dictionary indices), `DELTA_BINARY_PACKED`,
//! `DELTA_LENGTH_BYTE_ARRAY`, `DELTA_BYTE_ARRAY` and `BYTE_STREAM_SPLIT`.
//!
//! Each decoder is told how many values to produce (a count the caller has checked against the
//! row counts) and fails rather than read past its buffer.

use crate::{Budget, Error, Result};

/// `Encoding` values of `parquet.thrift`.
pub const PLAIN: i32 = 0;
pub const PLAIN_DICTIONARY: i32 = 2;
pub const RLE: i32 = 3;
pub const BIT_PACKED: i32 = 4;
pub const DELTA_BINARY_PACKED: i32 = 5;
pub const DELTA_LENGTH_BYTE_ARRAY: i32 = 6;
pub const DELTA_BYTE_ARRAY: i32 = 7;
pub const RLE_DICTIONARY: i32 = 8;
pub const BYTE_STREAM_SPLIT: i32 = 9;

/// The encoding's name in messages.
pub fn name(e: i32) -> String {
    match e {
        PLAIN => "PLAIN".into(),
        PLAIN_DICTIONARY => "PLAIN_DICTIONARY".into(),
        RLE => "RLE".into(),
        BIT_PACKED => "BIT_PACKED".into(),
        DELTA_BINARY_PACKED => "DELTA_BINARY_PACKED".into(),
        DELTA_LENGTH_BYTE_ARRAY => "DELTA_LENGTH_BYTE_ARRAY".into(),
        DELTA_BYTE_ARRAY => "DELTA_BYTE_ARRAY".into(),
        RLE_DICTIONARY => "RLE_DICTIONARY".into(),
        BYTE_STREAM_SPLIT => "BYTE_STREAM_SPLIT".into(),
        other => format!("encoding {other}"),
    }
}

fn bad(what: &str) -> Error {
    Error::Malformed(what.to_string())
}

/// Physical types (`Type` of `parquet.thrift`); `Fixed` carries its length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhysType {
    Boolean,
    Int32,
    Int64,
    Int96,
    Float,
    Double,
    ByteArray,
    Fixed(usize),
}

/// Decoded physical values of one page (or a dictionary).
#[derive(Debug, Clone, PartialEq)]
pub enum Phys {
    Bool(Vec<bool>),
    I32(Vec<i32>),
    I64(Vec<i64>),
    I96(Vec<[u8; 12]>),
    F32(Vec<f32>),
    F64(Vec<f64>),
    Bytes(Vec<Vec<u8>>),
}

impl Phys {
    pub fn len(&self) -> usize {
        match self {
            Phys::Bool(v) => v.len(),
            Phys::I32(v) => v.len(),
            Phys::I64(v) => v.len(),
            Phys::I96(v) => v.len(),
            Phys::F32(v) => v.len(),
            Phys::F64(v) => v.len(),
            Phys::Bytes(v) => v.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A cursor over a buffer.
pub struct Cur<'a> {
    pub buf: &'a [u8],
    pub pos: usize,
}

impl<'a> Cur<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    pub fn left(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.pos.checked_add(n).ok_or_else(|| bad("length overflow"))?;
        let s = self
            .buf
            .get(self.pos..end)
            .ok_or_else(|| bad("a page's values are truncated"))?;
        self.pos = end;
        Ok(s)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let s = self.take(N)?;
        s.try_into().map_err(|_| bad("a page's values are truncated"))
    }

    pub fn u32_le(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    pub fn uleb(&mut self) -> Result<u64> {
        let mut out = 0u64;
        for i in 0..10 {
            let b = *self.take(1)?.first().ok_or_else(|| bad("truncated"))?;
            out |= u64::from(b & 0x7f) << (7 * i);
            if b & 0x80 == 0 {
                return Ok(out);
            }
        }
        Err(bad("a varint is longer than 10 bytes"))
    }

    pub fn zigzag(&mut self) -> Result<i64> {
        let v = self.uleb()?;
        Ok(((v >> 1) as i64) ^ -((v & 1) as i64))
    }
}

/// The eight `w`-bit values (w ≤ 32) at the start of `group`, the least significant bit first. Up
/// to eight bits all of them are in one word, up to sixteen each half is in one.
#[inline(always)]
fn unpack8(group: &[u8; 40], w: usize) -> [u32; 8] {
    let word = |at: usize| {
        let word = group.get(at..).and_then(<[u8]>::first_chunk::<8>);
        word.map_or(0, |b| u64::from_le_bytes(*b))
    };
    let mask = (1u64 << w) - 1;
    if w <= 8 {
        let all = word(0);
        std::array::from_fn(|k| ((all >> (k * w)) & mask) as u32)
    } else if w <= 16 {
        // the second half starts in the middle of a byte when `w` is odd
        let halves = [word(0), word(w / 2) >> (4 * (w % 2))];
        std::array::from_fn(|k| ((halves[k / 4] >> (k % 4 * w)) & mask) as u32)
    } else {
        std::array::from_fn(|k| ((word(k * w / 8) >> (k * w % 8)) & mask) as u32)
    }
}

/// The bytes of `data` from `at`, those past its end zero.
#[inline(always)]
fn group_at<const N: usize>(data: &[u8], at: usize) -> [u8; N] {
    let left = data.get(at..).unwrap_or_default();
    if let Some(group) = left.first_chunk::<N>() {
        return *group;
    }
    let mut group = [0u8; N];
    for (to, from) in group.iter_mut().zip(left) {
        *to = *from;
    }
    group
}

/// The values unpacked together.
const RUN: usize = 256;

/// The first [`RUN`] values of `W` bits of `data`: a width the compiler knows takes no shift worked out
/// for each value.
fn unpack_run<const W: usize>(data: &[u8], out: &mut [u32; RUN]) {
    for (group, to) in out.as_chunks_mut::<8>().0.iter_mut().enumerate() {
        *to = unpack8(&group_at(data, group * W), W);
    }
}

/// [`unpack_run`] of `w` bits, 1 to 32.
fn unpack(data: &[u8], w: usize, out: &mut [u32; RUN]) {
    macro_rules! of_width {
        ($($known:literal)*) => {
            match w {
                $($known => unpack_run::<$known>(data, out),)*
                _ => out.fill(0),
            }
        };
    }
    of_width!(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32);
}

/// The RLE / bit-packing hybrid: `n` values of `w` bits (w ≤ 32).
pub fn hybrid(cur: &mut Cur, w: u32, n: usize) -> Result<Vec<u32>> {
    hybrid_past(cur, w, (0, n))
}

/// [`hybrid`] of the `n` values after the first `past`.
pub fn hybrid_past(cur: &mut Cur, w: u32, (past, n): (usize, usize)) -> Result<Vec<u32>> {
    let mut out = Vec::with_capacity(n.min(cur.left().saturating_mul(8).saturating_add(64)));
    hybrid_into(cur, w, (past, n), &mut out, Some)?;
    Ok(out)
}

/// [`hybrid_past`]'s values, each appended to `out` as what `value` makes of it: a dictionary's entry,
/// `None` for an index the dictionary does not have (what is in `out` is then of no use).
pub fn hybrid_into<T: Copy + Default>(
    cur: &mut Cur,
    w: u32,
    (past, n): (usize, usize),
    out: &mut Vec<T>,
    mut value: impl FnMut(u32) -> Option<T>,
) -> Result<()> {
    let outside = || bad("a dictionary index out of range");
    hybrid_each_past(cur, w, (past, n), |some| {
        match some {
            Codes::Same(code, rows) => {
                out.extend(std::iter::repeat_n(value(code).ok_or_else(outside)?, rows))
            }
            Codes::Each(codes) => {
                // (no way out for each value: one look at the end)
                let mut all = true;
                out.extend(codes.iter().map(|code| {
                    let value = value(*code);
                    all &= value.is_some();
                    value.unwrap_or_default()
                }));
                if !all {
                    return Err(outside());
                }
            }
        }
        Ok(())
    })
}

/// Consecutive values of [`hybrid_each`].
pub enum Codes<'a> {
    /// One, as many times.
    Same(u32, usize),
    Each(&'a [u32]),
}

/// [`hybrid_each`] of the `n` values after the first `past`.
pub fn hybrid_each_past(
    cur: &mut Cur,
    w: u32,
    (past, n): (usize, usize),
    mut take: impl FnMut(Codes<'_>) -> Result<()>,
) -> Result<()> {
    let mut past = past;
    hybrid_each(cur, w, past.saturating_add(n), |some| {
        if past == 0 {
            return take(some);
        }
        let left = match some {
            Codes::Same(code, n) => {
                let out = past.min(n);
                past -= out;
                Codes::Same(code, n - out)
            }
            Codes::Each(some) => {
                let out = past.min(some.len());
                past -= out;
                Codes::Each(some.get(out..).unwrap_or_default())
            }
        };
        match left {
            Codes::Same(_, 0) | Codes::Each([]) => Ok(()),
            left => take(left),
        }
    })
}

/// The values of [`hybrid`], some at a time, in their order.
pub fn hybrid_each(
    cur: &mut Cur,
    w: u32,
    n: usize,
    mut take: impl FnMut(Codes<'_>) -> Result<()>,
) -> Result<()> {
    if w > 32 {
        return Err(bad("an RLE bit width is over 32"));
    }
    let mut want = n;
    while want > 0 {
        if cur.left() == 0 {
            return Err(bad("an RLE run is truncated"));
        }
        let header = cur.uleb()?;
        if header & 1 == 0 {
            let count = usize::try_from(header >> 1).unwrap_or(usize::MAX);
            let bytes = cur.take((w as usize).div_ceil(8))?;
            let mut v = 0u32;
            for (i, b) in bytes.iter().enumerate() {
                v |= u32::from(*b) << (8 * i);
            }
            if w < 32 && v >> w != 0 {
                return Err(bad("an RLE value is wider than its bit width"));
            }
            let run = count.min(want);
            if run > 0 {
                take(Codes::Same(v, run))?;
                want -= run;
            }
            continue;
        }
        let groups = usize::try_from(header >> 1).unwrap_or(usize::MAX);
        let count = groups.saturating_mul(8);
        let need = groups.saturating_mul(w as usize);
        // a last bit-packed run may stop short of its padding
        let avail = need.min(cur.left());
        let data = cur.take(avail)?;
        let have = if w == 0 {
            count
        } else {
            (avail * 8 / w as usize).min(count)
        };
        let some = have.min(want);
        if some == 0 {
            return Err(bad("an RLE run is truncated"));
        }
        want -= some;
        if w == 0 {
            take(Codes::Same(0, some))?;
            continue;
        }
        // a bit-packed group holds 8 values in its `w` bytes
        let w = w as usize;
        let runs = some / RUN;
        let mut codes = [0u32; RUN];
        for run in 0..runs {
            unpack(data.get(run * (RUN / 8 * w)..).unwrap_or_default(), w, &mut codes);
            take(Codes::Each(&codes))?;
        }
        let left = some % RUN;
        let groups = runs * (RUN / 8)..some.div_ceil(8);
        for (group, to) in groups.zip(codes.as_chunks_mut::<8>().0) {
            *to = unpack8(&group_at(data, group * w), w);
        }
        if let Some(codes) = codes.get(..left).filter(|codes| !codes.is_empty()) {
            take(Codes::Each(codes))?;
        }
    }
    Ok(())
}

/// `n` little-endian values of `N` bytes each (`PLAIN`), each appended to `out` as what `value`
/// makes of it.
pub fn fixed_into<const N: usize, T>(
    cur: &mut Cur,
    n: usize,
    out: &mut Vec<T>,
    value: impl Fn([u8; N]) -> T,
) -> Result<()> {
    let size = n.checked_mul(N).filter(|size| *size <= cur.left());
    let size = size.ok_or_else(|| bad("a page holds fewer values than it says"))?;
    out.extend(cur.take(size)?.as_chunks::<N>().0.iter().map(|b| value(*b)));
    Ok(())
}

/// `n` `PLAIN` fixed-length values of `len` bytes (at most 16), each a big-endian two's complement
/// whole number, appended to `out`.
pub fn big_endian_into(cur: &mut Cur, len: usize, n: usize, out: &mut Vec<i128>) -> Result<()> {
    let bytes = cur.take(n.checked_mul(len).ok_or_else(|| bad("length overflow"))?)?;
    if len == 0 {
        out.resize(out.len().saturating_add(n), 0);
        return Ok(());
    }
    // a value is the end of the sixteen bytes up to its last, but for the first ones
    let shift = 128 - 8 * len.min(16) as u32;
    out.extend(bytes.chunks_exact(len).enumerate().map(|(i, b)| {
        let end = (i + 1) * len;
        // (the usual ones are in one word)
        if len <= 8
            && let Some(word) = end.checked_sub(8).and_then(|from| bytes.get(from..end))
            && let Some(word) = word.first_chunk::<8>()
        {
            let shift = 64 - 8 * len as u32;
            return i128::from(i64::from_be_bytes(*word) << shift >> shift);
        }
        let word = end.checked_sub(16).and_then(|from| bytes.get(from..end));
        if let Some(word) = word.and_then(<[u8]>::first_chunk::<16>) {
            return i128::from_be_bytes(*word) << shift >> shift;
        }
        let sign = b.first().map_or(0, |x| i128::from(x.cast_signed()) >> 7);
        b.iter().fold(sign, |v, x| (v << 8) | i128::from(*x))
    }));
    Ok(())
}

/// `n` values of `PLAIN` byte arrays or fixed-length byte arrays appended to `bytes`, the end
/// of each to `offsets` (which starts with the current end), without a buffer per value; each
/// value is checked against the budget's length and they are charged together.
pub fn plain_flat(
    t: PhysType,
    cur: &mut Cur,
    n: usize,
    offsets: &mut Vec<u32>,
    bytes: &mut Vec<u8>,
    budget: &mut Budget,
) -> Result<()> {
    let mut total = 0usize;
    // (a page that ends too soon is damaged, whatever the lengths it says before)
    let mut over = Ok(());
    for i in 0..n {
        let len = match t {
            PhysType::ByteArray => cur.u32_le()? as usize,
            PhysType::Fixed(len) => len,
            _ => return Err(bad("values of another physical type")),
        };
        let value = cur.take(len)?;
        over = over.and_then(|()| budget.check_value(len));
        if over.is_err() {
            continue;
        }
        // `offsets` ends with the end of the previous value (0 at first)
        if i > 0 {
            offsets.push(u32::try_from(bytes.len()).map_err(|_| bad("a column's text is over 4 GiB"))?);
        }
        total = total.saturating_add(len);
        bytes.extend_from_slice(value);
    }
    over?;
    if n > 0 {
        offsets.push(u32::try_from(bytes.len()).map_err(|_| bad("a column's text is over 4 GiB"))?);
    }
    budget.charge(total)
}

/// `n` values of `PLAIN` data.
pub fn plain(t: PhysType, cur: &mut Cur, n: usize) -> Result<Phys> {
    let need = |size: usize| -> Result<()> {
        if n.checked_mul(size).is_none_or(|b| b > cur.left()) {
            return Err(bad("a page holds fewer values than it says"));
        }
        Ok(())
    };
    Ok(match t {
        PhysType::Boolean => {
            let data = cur.take(n.div_ceil(8))?;
            let mut out = Vec::with_capacity(data.len() * 8);
            for b in data {
                out.extend_from_slice(&std::array::from_fn::<_, 8, _>(|k| b >> k & 1 == 1));
            }
            out.truncate(n);
            Phys::Bool(out)
        }
        PhysType::Int32 => {
            need(4)?;
            Phys::I32(
                cur.take(n * 4)?
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| i32::from_le_bytes(*b))
                    .collect(),
            )
        }
        PhysType::Int64 => {
            need(8)?;
            Phys::I64(
                cur.take(n * 8)?
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|b| i64::from_le_bytes(*b))
                    .collect(),
            )
        }
        PhysType::Int96 => {
            need(12)?;
            Phys::I96(cur.take(n * 12)?.as_chunks::<12>().0.to_vec())
        }
        PhysType::Float => {
            need(4)?;
            Phys::F32(
                cur.take(n * 4)?
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_le_bytes(*b))
                    .collect(),
            )
        }
        PhysType::Double => {
            need(8)?;
            Phys::F64(
                cur.take(n * 8)?
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|b| f64::from_le_bytes(*b))
                    .collect(),
            )
        }
        PhysType::ByteArray => {
            need(4)?;
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                let len = cur.u32_le()? as usize;
                v.push(cur.take(len)?.to_vec());
            }
            Phys::Bytes(v)
        }
        PhysType::Fixed(len) => {
            need(len)?;
            let mut v = Vec::with_capacity(n);
            for _ in 0..n {
                v.push(cur.take(len)?.to_vec());
            }
            Phys::Bytes(v)
        }
    })
}

/// `DELTA_BINARY_PACKED`: the integers of one stream (at most `max` of them); the cursor ends
/// after the stream's last miniblock.
pub fn delta_binary_packed(cur: &mut Cur, max: usize) -> Result<Vec<i64>> {
    let mut out = Vec::new();
    delta_into(cur, max, &mut out, |v| v)?;
    Ok(out)
}

/// The eight `w`-bit values (w ≤ 64) at the start of `group`, the least significant bit first.
#[inline(always)]
fn unpack8_wide(group: &[u8; 72], w: usize) -> [u64; 8] {
    let mask = if w >= 64 { u64::MAX } else { (1u64 << w) - 1 };
    std::array::from_fn(|k| {
        let (at, shift) = (k * w / 8, k * w % 8);
        let word = group.get(at..).and_then(<[u8]>::first_chunk::<8>);
        let low = word.map_or(0, |b| u64::from_le_bytes(*b)) >> shift;
        // a value of more than 57 bits may go on in the ninth byte
        let high = group.get(at + 8).map_or(0, |b| u64::from(*b));
        let high = if shift == 0 { 0 } else { high << (64 - shift) };
        (low | high) & mask
    })
}

/// [`delta_binary_packed`]'s integers, each appended to `out` as what `value` makes of it; how many
/// there are.
pub fn delta_into<T: Copy>(
    cur: &mut Cur,
    max: usize,
    out: &mut Vec<T>,
    value: impl Fn(i64) -> T,
) -> Result<usize> {
    let block = usize::try_from(cur.uleb()?).map_err(|_| bad("bad delta block size"))?;
    let minis = usize::try_from(cur.uleb()?).map_err(|_| bad("bad delta miniblock count"))?;
    let total = usize::try_from(cur.uleb()?).map_err(|_| bad("bad delta value count"))?;
    let first = cur.zigzag()?;
    if block == 0 || !block.is_multiple_of(128) || minis == 0 || !block.is_multiple_of(minis) {
        return Err(bad("bad DELTA_BINARY_PACKED block layout"));
    }
    let per_mini = block / minis;
    if !per_mini.is_multiple_of(32) {
        return Err(bad("bad DELTA_BINARY_PACKED miniblock size"));
    }
    if total > max {
        return Err(bad(
            "a DELTA_BINARY_PACKED stream holds more values than its page",
        ));
    }
    if total == 0 {
        return Ok(0);
    }
    out.reserve(total);
    out.push(value(first));
    let mut prev = first;
    let mut want = total - 1;
    while want > 0 {
        let min_delta = cur.zigzag()?;
        let widths = cur.take(minis)?;
        for &w in widths {
            if want == 0 {
                break;
            }
            if w > 64 {
                return Err(bad("a DELTA_BINARY_PACKED bit width is over 64"));
            }
            let w = usize::from(w);
            let size = per_mini.checked_mul(w).ok_or_else(|| bad("length overflow"))? / 8;
            let data = cur.take(size)?;
            let take = per_mini.min(want);
            want -= take;
            let mut next = |delta: u64| {
                prev = prev.wrapping_add(min_delta).wrapping_add(delta.cast_signed());
                value(prev)
            };
            if w == 0 {
                out.extend((0..take).map(|_| next(0)));
                continue;
            }
            // eight values take `w` bytes
            for group in 0..take / 8 {
                let deltas = if w <= 32 {
                    unpack8(&group_at(data, group * w), w).map(u64::from)
                } else {
                    unpack8_wide(&group_at(data, group * w), w)
                };
                out.extend_from_slice(&deltas.map(&mut next));
            }
            let deltas = unpack8_wide(&group_at(data, take / 8 * w), w);
            out.extend(deltas.into_iter().take(take % 8).map(next));
        }
    }
    Ok(total)
}

fn lengths(v: Vec<i64>) -> Result<Vec<usize>> {
    v.into_iter()
        .map(|l| usize::try_from(l).map_err(|_| bad("a negative length")))
        .collect()
}

/// `DELTA_LENGTH_BYTE_ARRAY`: `n` byte arrays.
pub fn delta_length(cur: &mut Cur, n: usize) -> Result<Vec<Vec<u8>>> {
    let lens = lengths(delta_binary_packed(cur, n)?)?;
    if lens.len() != n {
        return Err(bad(
            "a DELTA_LENGTH_BYTE_ARRAY page holds another number of values",
        ));
    }
    let mut out = Vec::with_capacity(n);
    for l in lens {
        out.push(cur.take(l)?.to_vec());
    }
    Ok(out)
}

/// `DELTA_BYTE_ARRAY`: `n` byte arrays (each the previous one's prefix and a suffix), charged
/// to `budget` as they are built.
pub fn delta_byte_array(cur: &mut Cur, n: usize, budget: &mut Budget) -> Result<Vec<Vec<u8>>> {
    let prefixes = lengths(delta_binary_packed(cur, n)?)?;
    let suffixes = delta_length(cur, n)?;
    if prefixes.len() != n {
        return Err(bad("a DELTA_BYTE_ARRAY page holds another number of values"));
    }
    let mut out: Vec<Vec<u8>> = Vec::with_capacity(n);
    for (p, s) in prefixes.into_iter().zip(suffixes) {
        let prev = out.last().map_or(&[][..], Vec::as_slice);
        let head = prev
            .get(..p)
            .ok_or_else(|| bad("a DELTA_BYTE_ARRAY prefix is longer than the previous value"))?;
        budget.value(head.len().saturating_add(s.len()))?;
        let mut v = Vec::with_capacity(head.len() + s.len());
        v.extend_from_slice(head);
        v.extend_from_slice(&s);
        out.push(v);
    }
    Ok(out)
}

/// [`delta_length`]'s values appended to `bytes`, the end of each to `ends`, without a buffer per
/// value; each is checked against the budget's length and they are charged together.
pub fn delta_length_flat(
    cur: &mut Cur,
    n: usize,
    ends: &mut Vec<u32>,
    bytes: &mut Vec<u8>,
    budget: &mut Budget,
) -> Result<()> {
    let lens = lengths(delta_binary_packed(cur, n)?)?;
    if lens.len() != n {
        return Err(bad(
            "a DELTA_LENGTH_BYTE_ARRAY page holds another number of values",
        ));
    }
    // the values follow one another
    let total = lens.iter().try_fold(0usize, |sum, len| sum.checked_add(*len));
    let values = cur.take(total.ok_or_else(|| bad("length overflow"))?)?;
    let mut end = bytes.len();
    for len in lens {
        budget.check_value(len)?;
        end = end.saturating_add(len);
        ends.push(text_end(end)?);
    }
    budget.charge(values.len())?;
    bytes.extend_from_slice(values);
    Ok(())
}

/// Where a value ends in a column's buffer of texts.
fn text_end(end: usize) -> Result<u32> {
    u32::try_from(end).map_err(|_| bad("a column's text is over 4 GiB"))
}

/// [`delta_byte_array`]'s values appended to `bytes`, the end of each to `ends`, without a buffer per
/// value; charged to `budget` before they are built.
pub fn delta_byte_array_flat(
    cur: &mut Cur,
    n: usize,
    ends: &mut Vec<u32>,
    bytes: &mut Vec<u8>,
    budget: &mut Budget,
) -> Result<()> {
    let prefixes = lengths(delta_binary_packed(cur, n)?)?;
    let suffixes = lengths(delta_binary_packed(cur, n)?)?;
    if suffixes.len() != n {
        return Err(bad(
            "a DELTA_LENGTH_BYTE_ARRAY page holds another number of values",
        ));
    }
    let total = suffixes.iter().try_fold(0usize, |sum, len| sum.checked_add(*len));
    let mut rest = Cur::new(cur.take(total.ok_or_else(|| bad("length overflow"))?)?);
    if prefixes.len() != n {
        return Err(bad("a DELTA_BYTE_ARRAY page holds another number of values"));
    }
    let mut all = 0usize;
    for (prefix, suffix) in prefixes.iter().zip(&suffixes) {
        let len = prefix.saturating_add(*suffix);
        budget.check_value(len)?;
        all = all.saturating_add(len);
    }
    budget.charge(all)?;
    // the previous value is `bytes[start..]`
    let mut start = bytes.len();
    for (prefix, suffix) in prefixes.into_iter().zip(suffixes) {
        if prefix > bytes.len().saturating_sub(start) {
            return Err(bad("a DELTA_BYTE_ARRAY prefix is longer than the previous value"));
        }
        let next = bytes.len();
        bytes.extend_from_within(start..start + prefix);
        bytes.extend_from_slice(rest.take(suffix)?);
        start = next;
        ends.push(text_end(bytes.len())?);
    }
    Ok(())
}

/// `BYTE_STREAM_SPLIT` values of `N` bytes, each appended to `out` as what `value` makes of it.
pub fn split_into<const N: usize, T>(
    cur: &mut Cur,
    n: usize,
    out: &mut Vec<T>,
    value: impl Fn([u8; N]) -> T,
) -> Result<()> {
    const ROWS: usize = 16;
    let data = cur.take(n.checked_mul(N).ok_or_else(|| bad("length overflow"))?)?;
    out.reserve(n);
    // `N` streams of `n` bytes, taken sixteen values at a time
    for first in (0..n).step_by(ROWS) {
        let streams: [[u8; ROWS]; N] = std::array::from_fn(|j| {
            let stream = data.get(j * n + first..).unwrap_or_default();
            stream
                .first_chunk()
                .copied()
                .unwrap_or_else(|| group_at(stream, 0))
        });
        let mut joined = [[0u8; N]; ROWS];
        for (j, stream) in streams.iter().enumerate() {
            for (to, from) in joined.iter_mut().zip(stream) {
                if let Some(to) = to.get_mut(j) {
                    *to = *from;
                }
            }
        }
        out.extend(joined.into_iter().take(n - first).map(&value));
    }
    Ok(())
}

/// `BYTE_STREAM_SPLIT`: `n` values whose bytes are stored as one stream per byte position.
pub fn byte_stream_split(t: PhysType, cur: &mut Cur, n: usize) -> Result<Phys> {
    let k = match t {
        PhysType::Float | PhysType::Int32 => 4,
        PhysType::Double | PhysType::Int64 => 8,
        PhysType::Fixed(l) if l > 0 => l,
        _ => {
            return Err(Error::Unsupported(
                "BYTE_STREAM_SPLIT on this physical type".into(),
            ));
        }
    };
    let size = n.checked_mul(k).ok_or_else(|| bad("length overflow"))?;
    let data = cur.take(size)?;
    let mut joined = vec![0u8; size];
    for (j, stream) in data.chunks(n.max(1)).enumerate() {
        for (i, b) in stream.iter().enumerate() {
            if let Some(slot) = joined.get_mut(i * k + j) {
                *slot = *b;
            }
        }
    }
    plain(t, &mut Cur::new(&joined), n)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::write::{delta_binary_packed as dbp, pack};

    fn uleb(out: &mut Vec<u8>, mut v: u64) {
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                return;
            }
            out.push(b | 0x80);
        }
    }

    #[test]
    fn hybrid_rle_and_bit_packed_runs() {
        // RLE run of 5 × 3 at width 3, then one bit-packed group of 8 values
        let mut buf = vec![5 << 1, 3];
        buf.push(1 << 1 | 1);
        buf.extend(pack(&[0, 1, 2, 3, 4, 5, 6, 7], 3));
        let got = hybrid(&mut Cur::new(&buf), 3, 11).unwrap();
        assert_eq!(got, [3, 3, 3, 3, 3, 0, 1, 2, 3, 4, 5]);
        // a run wanting more values than the buffer holds
        assert!(hybrid(&mut Cur::new(&buf), 3, 20).is_err());
        assert!(hybrid(&mut Cur::new(&[2, 9]), 3, 1).is_err());
        // a huge RLE count is clipped to what is asked
        let mut huge = Vec::new();
        uleb(&mut huge, u64::MAX >> 1 << 1);
        huge.push(1);
        assert_eq!(hybrid(&mut Cur::new(&huge), 1, 4).unwrap(), [1, 1, 1, 1]);
    }

    /// Every bit width and lengths around whole groups, against the writer's packing; an index the
    /// dictionary does not have is refused wherever it is, not read as another entry.
    #[test]
    fn packed_values_of_every_width() {
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = |w: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 32) as u32 >> (32 - w)
        };
        for w in 1..=32 {
            for n in [1, 7, 8, 9, 15, 64, 201, 256, 779] {
                let values: Vec<u32> = (0..n).map(|_| next(w)).collect();
                let packed = crate::write::hybrid_packed(&values, w);
                assert_eq!(hybrid(&mut Cur::new(&packed), w, n).unwrap(), values, "{w} bits");
                let most = values.iter().copied().max().unwrap_or(0);
                let below = |most: u32| {
                    let entry = |code: u32| (code < most).then_some(code);
                    hybrid_into(&mut Cur::new(&packed), w, (0, n), &mut Vec::new(), entry)
                };
                assert!(below(most).is_err(), "{w} bits, {n} values");
                assert!(
                    most == u32::MAX || below(most + 1).is_ok(),
                    "{w} bits, {n} values"
                );
            }
        }
    }

    #[test]
    fn plain_values_of_every_physical_type() {
        let p = |t, b: &[u8], n| plain(t, &mut Cur::new(b), n).unwrap();
        assert_eq!(
            p(PhysType::Boolean, &[0b101], 3),
            Phys::Bool(vec![true, false, true])
        );
        assert_eq!(p(PhysType::Int32, &(-2i32).to_le_bytes(), 1), Phys::I32(vec![-2]));
        assert_eq!(
            p(PhysType::Double, &1.5f64.to_le_bytes(), 1),
            Phys::F64(vec![1.5])
        );
        assert_eq!(
            p(PhysType::ByteArray, &[2, 0, 0, 0, b'h', b'i', 0, 0, 0, 0], 2),
            Phys::Bytes(vec![b"hi".to_vec(), vec![]])
        );
        assert_eq!(
            p(PhysType::Fixed(2), b"abcd", 2),
            Phys::Bytes(vec![b"ab".to_vec(), b"cd".to_vec()])
        );
        assert!(plain(PhysType::Int64, &mut Cur::new(&[0; 15]), 2).is_err());
        assert!(plain(PhysType::ByteArray, &mut Cur::new(&[9, 0, 0, 0, 1]), 1).is_err());
        assert!(plain(PhysType::Int32, &mut Cur::new(&[0; 4]), usize::MAX).is_err());
    }

    #[test]
    fn delta_binary_packed_round_trips() {
        let values: Vec<i64> = (0..300)
            .map(|i| i * i - 7 * i + if i % 5 == 0 { 1000 } else { 0 })
            .collect();
        let mut buf = dbp(&values);
        buf.extend(b"tail");
        let mut cur = Cur::new(&buf);
        assert_eq!(delta_binary_packed(&mut cur, 300).unwrap(), values);
        assert_eq!(&buf[cur.pos..], b"tail");
        // wrapping deltas (i64::MIN after i64::MAX) and a single value
        let wrap = [i64::MAX, i64::MIN, 0];
        assert_eq!(delta_binary_packed(&mut Cur::new(&dbp(&wrap)), 3).unwrap(), wrap);
        assert_eq!(delta_binary_packed(&mut Cur::new(&dbp(&[42])), 1).unwrap(), [42]);
        // more values than the page allows, a bad block size
        assert!(delta_binary_packed(&mut Cur::new(&dbp(&values)), 10).is_err());
        assert!(delta_binary_packed(&mut Cur::new(&[100, 4, 1, 0]), 10).is_err());
    }

    #[test]
    fn delta_byte_arrays() {
        let words: [&[u8]; 4] = [b"apple", b"applet", b"apply", b"b"];
        let mut dl = dbp(&words.iter().map(|w| w.len() as i64).collect::<Vec<_>>());
        for w in words {
            dl.extend_from_slice(w);
        }
        assert_eq!(
            delta_length(&mut Cur::new(&dl), 4).unwrap(),
            words.map(<[u8]>::to_vec)
        );
        // prefixes 0, 5, 4, 0 and suffixes "apple", "t", "y", "b"
        let mut da = dbp(&[0, 5, 4, 0]);
        da.extend(dbp(&[5, 1, 1, 1]));
        da.extend(b"appletyb");
        let mut budget = Budget::new(1 << 20, 1 << 20);
        assert_eq!(
            delta_byte_array(&mut Cur::new(&da), 4, &mut budget).unwrap(),
            words.map(<[u8]>::to_vec)
        );
        // a prefix longer than the previous value
        let mut bad = dbp(&[3]);
        bad.extend(dbp(&[1]));
        bad.extend(b"x");
        assert!(delta_byte_array(&mut Cur::new(&bad), 1, &mut budget).is_err());
        // the budget stops a long prefix repeated many times
        let n = 200;
        let mut amp = dbp(&std::iter::once(0)
            .chain(std::iter::repeat_n(1000, n - 1))
            .collect::<Vec<_>>());
        amp.extend(dbp(&std::iter::once(1000)
            .chain(std::iter::repeat_n(0, n - 1))
            .collect::<Vec<_>>()));
        amp.extend(vec![b'z'; 1000]);
        assert!(delta_byte_array(&mut Cur::new(&amp), n, &mut Budget::new(1 << 20, 50_000)).is_err());
    }

    /// Every way to read whole numbers given by their differences, texts and numbers whose bytes are
    /// apart gives the same values: differences of every width, counts around those of a group of eight
    /// and a block, lengths from none on.
    #[test]
    fn values_read_straight_into_a_column_are_the_same() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for width in 0..=64u32 {
            for n in [1usize, 2, 8, 9, 33, 128, 129, 400] {
                let mask = if width == 0 { 0 } else { u64::MAX >> (64 - width) };
                let mut v = 0i64;
                let values: Vec<i64> = (0..n)
                    .map(|_| {
                        v = v.wrapping_add((next() & mask).cast_signed());
                        v
                    })
                    .collect();
                let bytes = dbp(&values);
                let mut cur = Cur::new(&bytes);
                let mut out = vec![-7];
                assert_eq!(delta_into(&mut cur, n, &mut out, |v| v).unwrap(), n);
                assert_eq!(out[1..], values, "{n} values, {width} bits");
                assert_eq!(cur.left(), 0);
            }
        }
        for n in [0usize, 1, 15, 16, 17, 100] {
            let values: Vec<i64> = (0..n).map(|_| next().cast_signed()).collect();
            let split: Vec<u8> = (0..8)
                .flat_map(|j| values.iter().map(move |v| v.to_le_bytes()[j]))
                .collect();
            let mut out = Vec::new();
            split_into(&mut Cur::new(&split), n, &mut out, i64::from_le_bytes).unwrap();
            assert_eq!(out, values);
            assert!(
                n == 0 || split_into(&mut Cur::new(&split[1..]), n, &mut out, i64::from_le_bytes).is_err()
            );

            let texts: Vec<Vec<u8>> = values
                .iter()
                .map(|v| format!("{:x}", v.unsigned_abs() >> (v & 63)).into_bytes())
                .collect();
            let shared = |a: &[u8], b: &[u8]| a.iter().zip(b).take_while(|(a, b)| a == b).count();
            let prefixes: Vec<usize> = (0..n)
                .map(|i| {
                    if i == 0 {
                        0
                    } else {
                        shared(&texts[i - 1], &texts[i])
                    }
                })
                .collect();
            let lens = |v: &[usize]| dbp(&v.iter().map(|l| *l as i64).collect::<Vec<_>>());
            let mut whole = lens(&texts.iter().map(Vec::len).collect::<Vec<_>>());
            whole.extend(texts.concat());
            let mut parts = lens(&prefixes);
            parts.extend(lens(
                &texts
                    .iter()
                    .zip(&prefixes)
                    .map(|(t, p)| t.len() - p)
                    .collect::<Vec<_>>(),
            ));
            parts.extend(texts.iter().zip(&prefixes).flat_map(|(t, p)| t[*p..].to_vec()));
            type Read = fn(&mut Cur, usize, &mut Vec<u32>, &mut Vec<u8>, &mut Budget) -> Result<()>;
            for (page, read) in [
                (&whole, delta_length_flat as Read),
                (&parts, delta_byte_array_flat as Read),
            ] {
                let mut budget = Budget::new(1 << 10, 1 << 20);
                // after the texts of a page before
                let (mut ends, mut bytes) = (vec![0, 3], b"abc".to_vec());
                read(&mut Cur::new(page), n, &mut ends, &mut bytes, &mut budget).unwrap();
                let got: Vec<&[u8]> = ends[1..]
                    .windows(2)
                    .map(|w| &bytes[w[0] as usize..w[1] as usize])
                    .collect();
                assert_eq!(got, texts);
                let mut small = Budget::new(1 << 10, texts.concat().len().saturating_sub(1));
                assert!(n < 2 || read(&mut Cur::new(page), n, &mut ends, &mut bytes, &mut small).is_err());
                assert!(
                    n == 0
                        || read(
                            &mut Cur::new(&page[..page.len() - 1]),
                            n,
                            &mut ends,
                            &mut bytes,
                            &mut budget
                        )
                        .is_err()
                );
            }
        }
        // the first text has no text before it to begin like, whatever the pages before hold
        let mut bad = dbp(&[2]);
        bad.extend(dbp(&[0]));
        let mut budget = Budget::new(1 << 10, 1 << 20);
        assert!(
            delta_byte_array_flat(
                &mut Cur::new(&bad),
                1,
                &mut vec![0, 3],
                &mut b"abc".to_vec(),
                &mut budget
            )
            .is_err()
        );
    }

    #[test]
    fn byte_stream_split_floats() {
        let vals = [1.5f32, -2.25, 3.0];
        let bytes: Vec<[u8; 4]> = vals.iter().map(|v| v.to_le_bytes()).collect();
        let mut split = Vec::new();
        for j in 0..4 {
            for b in &bytes {
                split.push(b[j]);
            }
        }
        assert_eq!(
            byte_stream_split(PhysType::Float, &mut Cur::new(&split), 3).unwrap(),
            Phys::F32(vals.to_vec())
        );
        assert!(byte_stream_split(PhysType::Double, &mut Cur::new(&split), 3).is_err());
    }
}
