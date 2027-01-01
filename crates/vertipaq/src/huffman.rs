//! Canonical Huffman code of compressed string-dictionary pages ([MS-XLDM] §2.7.4).
//!
//! * The alphabet is the 256 byte values. A page stores each symbol's codeword length in a
//!   128-byte array, two 4-bit lengths per byte: the low nibble is symbol `2i`, the high
//!   nibble symbol `2i + 1`. Length 0 means unused; used lengths are 1..=15 (the engine writes
//!   1-bit codes for a dominant symbol, e.g. `0` in `x00000`…`x01169`).
//! * Codes are canonical: symbols sorted by (length, symbol value) get consecutive codes,
//!   shifted left when the length grows (this reproduces the worked example of §2.7.4.2).
//! * The bit stream is read most-significant bit first within little-endian 16-bit words,
//!   i.e. bit `p` is bit `15 - p % 16` of word `p / 16`. Strings follow each other without
//!   padding; record handles give each string's starting bit.

/// Longest allowed codeword.
pub const MAX_CODE_LEN: u8 = 15;
/// Shortest allowed codeword.
pub const MIN_CODE_LEN: u8 = 1;

/// A canonical Huffman code over bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HuffmanCode {
    lengths: [u8; 256],
    /// Number of codes of each length (index = length).
    counts: [u16; 16],
    /// Symbols sorted by (length, value).
    symbols: Vec<u8>,
    /// For the next [`PEEK`] bits of a stream: the symbol they start with and its codeword's length,
    /// 0 when it is longer (or no codeword starts so).
    peek: Vec<(u8, u8)>,
    /// The same for two symbols when both codewords are within these bits: the symbols, the length of the
    /// first codeword and that of both (0: only one is).
    pairs: Vec<[u8; 4]>,
}

/// Bits looked up at once by [`HuffmanCode::decode`].
const PEEK: u8 = 11;

/// Most symbols of [`HuffmanCode::decode_few`].
pub const FEW: usize = 16;

impl HuffmanCode {
    /// Builds the code from the 128-byte nibble-packed length array of a page.
    pub fn from_encode_array(encode_array: &[u8]) -> Result<HuffmanCode, &'static str> {
        if encode_array.len() != 128 {
            return Err("encode array must be 128 bytes");
        }
        let mut lengths = [0u8; 256];
        for (i, &b) in encode_array.iter().enumerate() {
            lengths[2 * i] = b & 0x0F;
            lengths[2 * i + 1] = b >> 4;
        }
        HuffmanCode::from_lengths(&lengths)
    }

    /// Builds the code from one codeword length per byte value (0 = unused).
    pub fn from_lengths(lengths: &[u8; 256]) -> Result<HuffmanCode, &'static str> {
        let mut counts = [0u16; 16];
        let mut kraft: u32 = 0;
        for &len in lengths {
            if len == 0 {
                continue;
            }
            if !(MIN_CODE_LEN..=MAX_CODE_LEN).contains(&len) {
                return Err("codeword length outside 1..=15");
            }
            counts[usize::from(len)] += 1;
            kraft += 1 << (MAX_CODE_LEN - len);
        }
        if kraft > 1 << MAX_CODE_LEN {
            return Err("codeword lengths are over-subscribed");
        }
        let mut symbols: Vec<u8> = (0..=255u8).filter(|&s| lengths[usize::from(s)] != 0).collect();
        symbols.sort_by_key(|&s| (lengths[usize::from(s)], s));
        // canonical codes in order fill the table from its start
        let mut peek = vec![(0u8, 0u8); 1 << PEEK];
        let mut at = 0usize;
        for &s in &symbols {
            let len = lengths[usize::from(s)];
            if len > PEEK {
                break;
            }
            let more = 1usize << (PEEK - len);
            if let Some(slots) = peek.get_mut(at..at + more) {
                slots.fill((s, len));
            }
            at += more;
        }
        // (the bits after the first codeword, zeros after them, start with the second one)
        let pair = |(at, &(first, len)): (usize, &(u8, u8))| {
            let rest = (at << len) & ((1 << PEEK) - 1);
            let (second, more) = peek.get(rest).copied().unwrap_or_default();
            let both = len + more;
            let two = len > 0 && more > 0 && both <= PEEK;
            [first, second, len, if two { both } else { 0 }]
        };
        let pairs = peek.iter().enumerate().map(pair).collect();
        Ok(HuffmanCode {
            lengths: *lengths,
            counts,
            symbols,
            peek,
            pairs,
        })
    }

    /// Codeword length of each byte value.
    pub fn lengths(&self) -> &[u8; 256] {
        &self.lengths
    }

    /// The nibble-packed 128-byte form of the lengths (inverse of `from_encode_array`).
    pub fn encode_array(&self) -> [u8; 128] {
        let mut out = [0u8; 128];
        for (i, b) in out.iter_mut().enumerate() {
            *b = (self.lengths[2 * i] & 0x0F) | (self.lengths[2 * i + 1] << 4);
        }
        out
    }

    /// The canonical codeword of `symbol` as `(code, length)`, if the symbol is used.
    pub fn codeword(&self, symbol: u8) -> Option<(u32, u8)> {
        let len = self.lengths[usize::from(symbol)];
        if len == 0 {
            return None;
        }
        let mut code: u32 = 0;
        let mut prev_len = 0u8;
        for &s in &self.symbols {
            let l = self.lengths[usize::from(s)];
            if prev_len != 0 {
                code = (code + 1) << (l - prev_len);
            }
            prev_len = l;
            if s == symbol {
                return Some((code, l));
            }
        }
        None
    }

    /// Decodes the symbols between bit `start` (inclusive) and bit `end` (exclusive).
    pub fn decode(&self, stream: &[u8], start: u64, end: u64) -> Result<Vec<u8>, &'static str> {
        let mut out = Vec::new();
        self.decode_into(stream, start, end, &mut out)?;
        Ok(out)
    }

    /// [`HuffmanCode::decode`] in place of what `out` holds.
    pub(crate) fn decode_into(
        &self,
        stream: &[u8],
        start: u64,
        end: u64,
        out: &mut Vec<u8>,
    ) -> Result<(), &'static str> {
        out.clear();
        self.decode_onto(stream, (start, end), usize::MAX, out)
    }

    /// The first `most` symbols of [`HuffmanCode::decode`], after what `out` holds.
    pub(crate) fn decode_onto(
        &self,
        stream: &[u8],
        (start, end): (u64, u64),
        most: usize,
        out: &mut Vec<u8>,
    ) -> Result<(), &'static str> {
        if end < start {
            return Err("string ends before it starts");
        }
        let full = out.len().saturating_add(most);
        out.reserve(
            usize::try_from((end - start) / 2)
                .unwrap_or(0)
                .min(most)
                .min(1 << 20),
        );
        let mut pos = start;
        // several symbols of each eight bytes, two at a time where they are short
        while pos < end
            && out.len() < full
            && let Some(mut bits) = bits_at(stream, pos)
        {
            // 49 bits or more are there, some of them after the end
            let left = u8::try_from(end - pos).unwrap_or(u8::MAX);
            let mut read = 0u8;
            let mut long = false;
            while read <= 48 - PEEK && read < left {
                let at = (bits >> (64 - PEEK)) as usize;
                let [first, second, one, both] = self.pairs.get(at).copied().unwrap_or_default();
                let len = if both > 0 && read + both <= left {
                    out.extend_from_slice(&[first, second]);
                    both
                } else if one > 0 && read + one <= left {
                    out.push(first);
                    one
                } else {
                    long = true;
                    break;
                };
                bits <<= len;
                read += len;
            }
            pos += u64::from(read);
            if long {
                out.push(self.symbol(stream, &mut pos, end)?);
            }
        }
        while pos < end && out.len() < full {
            let (symbol, len) = self.peeked(stream, pos).unwrap_or_default();
            if len > 0 && u64::from(len) <= end - pos {
                out.push(symbol);
                pos += u64::from(len);
            } else {
                out.push(self.symbol(stream, &mut pos, end)?);
            }
        }
        out.truncate(full);
        Ok(())
    }

    /// The first `most` symbols of [`HuffmanCode::decode_onto`] into `out`, how many there are, and the bits they
    /// take; `None`: one is not told by the bits looked at once, and they are to be decoded that way.
    #[inline]
    pub(crate) fn decode_few(
        &self,
        stream: &[u8],
        (start, end): (u64, u64),
        most: usize,
        out: &mut [u8; FEW + 1],
    ) -> Option<(usize, u64)> {
        if end < start {
            return None;
        }
        let pairs = self.pairs.first_chunk::<{ 1 << PEEK }>()?;
        let (mut pos, mut n) = (start, 0usize);
        while n < most && pos < end {
            let mut bits = bits_at(stream, pos)?;
            // (49 bits are there)
            let left = u8::try_from(end - pos).unwrap_or(u8::MAX);
            let mut read = 0u8;
            while read <= 49 - PEEK && n < most && read < left {
                let at = (bits >> (64 - PEEK)) as usize;
                let [first, second, one, both] = pairs.get(at).copied().unwrap_or_default();
                *out.get_mut(n..)?.first_chunk_mut::<2>()? = [first, second];
                let len = if both > 0 && read + both <= left {
                    n += 2;
                    both
                } else if one > 0 && read + one <= left {
                    n += 1;
                    one
                } else {
                    return None;
                };
                bits <<= len;
                read += len;
            }
            pos += u64::from(read);
        }
        Some((n.min(most), pos - start))
    }

    /// The symbol whose codeword the bits from `pos` start with, and its length (0: a longer one);
    /// `None` within the last 32 bits of the stream.
    #[inline]
    fn peeked(&self, stream: &[u8], pos: u64) -> Option<(u8, u8)> {
        let at = usize::try_from(pos / 16).ok()?.checked_mul(2)?;
        let &[b0, b1, b2, b3] = stream.get(at..)?.first_chunk::<4>()?;
        let bits = u32::from_be_bytes([b1, b0, b3, b2]) << (pos % 16);
        self.peek.get((bits >> (32 - PEEK)) as usize).copied()
    }

    /// The symbol at bit `pos`, read bit by bit; `pos` is moved past it.
    fn symbol(&self, stream: &[u8], pos: &mut u64, end: u64) -> Result<u8, &'static str> {
        let mut code: u32 = 0;
        let mut first: u32 = 0;
        let mut index: u32 = 0;
        for len in 1..=usize::from(MAX_CODE_LEN) {
            if *pos >= end {
                return Err("codeword runs past the end of the string");
            }
            code |= u32::from(read_bit(stream, *pos).ok_or("bit offset past the buffer")?);
            *pos += 1;
            let count = u32::from(self.counts[len]);
            if code < first + count {
                return self
                    .symbols
                    .get((index + code - first) as usize)
                    .copied()
                    .ok_or("invalid codeword");
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err("invalid codeword")
    }
}

/// Beginnings a [`Starts`] finds by their bits.
const MET: usize = 1 << 12;

/// The beginnings of the texts of a page met so far, by the bits they are written with: texts that begin alike, as codes
/// and names do, are decoded once.
pub(crate) struct Starts {
    /// The bits a beginning is looked for by: no fewer than those of any that is held.
    bits: u32,
    /// These bits, how many characters they are, and the number of the beginning.
    met: Vec<(u64, u32, u16)>,
}

impl Starts {
    pub(crate) fn new() -> Starts {
        Starts {
            bits: 1,
            met: vec![(0, 0, 0); MET],
        }
    }

    /// Forgets the beginnings, which another page writes with other bits.
    pub(crate) fn clear(&mut self) {
        self.met.fill((0, 0, 0));
        self.bits = 1;
    }

    fn slot(own: u64) -> usize {
        (own.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 52) as usize
    }

    /// The number of the beginning of `most` symbols that `stream` has between two bits, if it was met.
    #[inline]
    pub(crate) fn met(&self, stream: &[u8], (start, end): (u64, u64)) -> Option<u16> {
        let own = bits_at(stream, start)? >> (64 - self.bits);
        let (key, bits, number) = *self.met.get(Self::slot(own))?;
        ((key, bits) == (own, self.bits) && end.checked_sub(start)? >= u64::from(self.bits)).then_some(number)
    }

    /// Notes that what `stream` has between two bits begins as the beginning `number`, all of whose symbols, as many as
    /// are looked for, take `took` bits.
    pub(crate) fn note(&mut self, stream: &[u8], (start, end): (u64, u64), took: u64, number: u16) {
        // (a beginning of more bits than are looked at once is not told by them)
        if !(1..=49).contains(&took) {
            return;
        }
        self.bits = self.bits.max(took as u32);
        let Some(own) = bits_at(stream, start).map(|b| b >> (64 - self.bits)) else {
            return;
        };
        if let Some(held) = self.met.get_mut(Self::slot(own))
            && end.saturating_sub(start) >= u64::from(self.bits)
        {
            *held = (own, self.bits, number);
        }
    }
}

/// The bits from `pos` on, 49 or more, the first in the highest; `None` within the last ones.
#[inline]
fn bits_at(stream: &[u8], pos: u64) -> Option<u64> {
    let at = usize::try_from(pos / 16).ok()?.checked_mul(2)?;
    let &[b0, b1, b2, b3, b4, b5, b6, b7] = stream.get(at..)?.first_chunk::<8>()?;
    Some(u64::from_be_bytes([b1, b0, b3, b2, b5, b4, b7, b6]) << (pos % 16))
}

/// Bit `pos` of a page bit stream (MSB first within little-endian 16-bit words).
pub fn read_bit(stream: &[u8], pos: u64) -> Option<bool> {
    let word = usize::try_from(pos / 16).ok()?;
    let in_word = (pos % 16) as u32;
    let byte_index = word
        .checked_mul(2)?
        .checked_add(if in_word < 8 { 1 } else { 0 })?;
    let byte = *stream.get(byte_index)?;
    Some((byte >> (7 - in_word % 8)) & 1 == 1)
}

/// Writes codewords in the page bit-stream layout.
#[derive(Debug, Default, Clone)]
pub struct BitWriter {
    bytes: Vec<u8>,
    /// The last bits written, fewer than 32, not among the bytes yet.
    word: u64,
    pending: u32,
}

impl BitWriter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Current length in bits (the next string's bit offset).
    pub fn bit_len(&self) -> u64 {
        self.bytes.len() as u64 * 8 + u64::from(self.pending)
    }

    /// Appends the low `len` bits (at most 32) of `code`, most significant first.
    #[inline]
    pub fn push(&mut self, code: u32, len: u8) {
        let len = u32::from(len.min(32));
        self.word = (self.word << len) | (u64::from(code) & ((1 << len) - 1));
        self.pending += len;
        // two words of 16 bits at once, the first bits in the first
        if self.pending >= 32 {
            self.pending -= 32;
            let words = (self.word >> self.pending) as u32;
            self.bytes.extend_from_slice(&words.rotate_left(16).to_le_bytes());
            self.word &= (1 << self.pending) - 1;
        }
    }

    /// The written bytes, padded to whole 16-bit words.
    pub fn into_bytes(mut self) -> Vec<u8> {
        let words = self.pending.div_ceil(16);
        let left = (self.word << (32 - self.pending)) as u32;
        let left = left.rotate_left(16).to_le_bytes();
        self.bytes.extend(left.iter().take(2 * words as usize));
        self.bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The [MS-XLDM] §2.7.4.2 example: "Female" and "Male" with lengths
    /// e=2, l=2, F=3, M=3, a=3, m=3 encode to the 25 bits below.
    fn example_code() -> HuffmanCode {
        let mut lengths = [0u8; 256];
        for (sym, len) in [(b'F', 3), (b'M', 3), (b'a', 3), (b'e', 2), (b'l', 2), (b'm', 3)] {
            lengths[usize::from(sym)] = len;
        }
        HuffmanCode::from_lengths(&lengths).unwrap()
    }

    const EXAMPLE_BITS: &str = "1000011111001001011100100";

    fn bits_to_stream(bits: &str) -> Vec<u8> {
        let mut w = BitWriter::new();
        for c in bits.chars() {
            w.push(u32::from(c == '1'), 1);
        }
        w.into_bytes()
    }

    #[test]
    fn spec_example_codewords() {
        let code = example_code();
        assert_eq!(code.codeword(b'e'), Some((0b00, 2)));
        assert_eq!(code.codeword(b'l'), Some((0b01, 2)));
        assert_eq!(code.codeword(b'F'), Some((0b100, 3)));
        assert_eq!(code.codeword(b'M'), Some((0b101, 3)));
        assert_eq!(code.codeword(b'a'), Some((0b110, 3)));
        assert_eq!(code.codeword(b'm'), Some((0b111, 3)));
        assert_eq!(code.codeword(b'z'), None);
    }

    #[test]
    fn spec_example_decodes() {
        let code = example_code();
        let stream = bits_to_stream(EXAMPLE_BITS);
        assert_eq!(code.decode(&stream, 0, 25).unwrap(), b"FemaleMale");
        // "Female" is 15 bits, "Male" the next 10.
        assert_eq!(code.decode(&stream, 0, 15).unwrap(), b"Female");
        assert_eq!(code.decode(&stream, 15, 25).unwrap(), b"Male");
    }

    #[test]
    fn stream_layout_is_msb_first_in_le_words() {
        // The first 16 bits "1000011111001001" form the word 0x87C9, stored little-endian.
        let stream = bits_to_stream(EXAMPLE_BITS);
        assert_eq!(&stream[..2], &[0xC9, 0x87]);
        assert_eq!(stream.len(), 4);
        // Bits 16..25 are "011100100" → word 0x7200.
        assert_eq!(&stream[2..4], &[0x00, 0x72]);
    }

    #[test]
    fn encode_array_round_trip() {
        let code = example_code();
        let arr = code.encode_array();
        // 'a' = 97 is odd → high nibble of byte 48; 'e' = 101 → high nibble of byte 50.
        assert_eq!(arr[48] >> 4, 3);
        assert_eq!(arr[50] >> 4, 2);
        // 'l' = 108 is even → low nibble of byte 54.
        assert_eq!(arr[54] & 0x0F, 2);
        assert_eq!(HuffmanCode::from_encode_array(&arr).unwrap(), code);
    }

    #[test]
    fn rejects_invalid_codes() {
        let mut lengths = [0u8; 256];
        lengths[0] = 16;
        assert!(
            HuffmanCode::from_lengths(&lengths).is_err(),
            "longer than 15 bits"
        );
        lengths[0] = 1;
        lengths[1] = 1;
        lengths[2] = 1;
        assert!(HuffmanCode::from_lengths(&lengths).is_err(), "3 codes of 1 bit");
        let mut lengths = [0u8; 256];
        for l in lengths.iter_mut().take(5) {
            *l = 2;
        }
        assert!(HuffmanCode::from_lengths(&lengths).is_err(), "5 codes of 2 bits");
        assert!(HuffmanCode::from_encode_array(&[0u8; 127]).is_err());
    }

    /// A dominant symbol gets a 1-bit code, as in engine-written pages.
    /// G838: symbols read two at a time are those read bit by bit, from any codeword to any other, and
    /// where the stream is cut inside one too.
    #[test]
    fn symbols_by_twos_are_those_read_one_by_one() {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let mut refused = 0;
        for round in 0..400 {
            let mut freqs = [0u64; 256];
            for _ in 0..2 + next(60) {
                freqs[next(256)] = 1 << next(1 + round % 30);
            }
            let code = HuffmanCode::from_lengths(&crate::encode::limited_code_lengths(&freqs)).unwrap();
            let used: Vec<u8> = (0..=255u8).filter(|s| freqs[usize::from(*s)] > 0).collect();
            let mut w = BitWriter::new();
            let mut starts = vec![0];
            for _ in 0..next(80) {
                let (c, l) = code.codeword(used[next(used.len())]).unwrap();
                w.push(c, l);
                starts.push(w.bit_len());
            }
            let stream = w.into_bytes();
            for _ in 0..10 {
                let (a, b) = (starts[next(starts.len())], starts[next(starts.len())]);
                let (start, end) = (a.min(b), a.max(b) + next(3) as u64);
                let one_by_one = || {
                    let (mut pos, mut out) = (start, Vec::new());
                    while pos < end {
                        out.push(code.symbol(&stream, &mut pos, end)?);
                    }
                    Ok::<_, &'static str>(out)
                };
                let want = one_by_one();
                refused += usize::from(want.is_err());
                assert_eq!(
                    code.decode(&stream, start, end),
                    want,
                    "round {round}, {start}..{end}"
                );
            }
        }
        assert!(refused > 50, "{refused}");
    }

    #[test]
    fn one_bit_codes_decode() {
        let mut lengths = [0u8; 256];
        lengths[usize::from(b'0')] = 1;
        lengths[usize::from(b'x')] = 2;
        lengths[usize::from(b'1')] = 2;
        let code = HuffmanCode::from_lengths(&lengths).unwrap();
        let mut w = BitWriter::new();
        for b in *b"x0010" {
            let (c, l) = code.codeword(b).unwrap();
            w.push(c, l);
        }
        let bits = w.bit_len();
        assert_eq!(bits, 2 + 1 + 1 + 2 + 1);
        assert_eq!(code.decode(&w.into_bytes(), 0, bits).unwrap(), b"x0010");
    }

    #[test]
    fn hostile_streams_error() {
        let code = example_code();
        let stream = bits_to_stream(EXAMPLE_BITS);
        assert!(code.decode(&stream, 0, 1000).is_err(), "past the buffer");
        assert!(code.decode(&stream, 0, 14).is_err(), "truncated codeword");
        assert!(code.decode(&stream, 5, 4).is_err());
        // An incomplete code: bits "11..." never match when only 2-bit codes 00 and 01 exist.
        let mut lengths = [0u8; 256];
        lengths[usize::from(b'x')] = 2;
        lengths[usize::from(b'y')] = 2;
        let small = HuffmanCode::from_lengths(&lengths).unwrap();
        assert!(small.decode(&[0xFF, 0xFF], 0, 16).is_err());
        let empty = HuffmanCode::from_lengths(&[0u8; 256]).unwrap();
        assert_eq!(empty.decode(&[], 0, 0).unwrap(), b"");
        assert!(empty.decode(&[0, 0], 0, 2).is_err());
    }

    #[test]
    fn full_alphabet_round_trip() {
        // A complete code over all 256 symbols: every codeword 8 bits long.
        let lengths = [8u8; 256];
        let code = HuffmanCode::from_lengths(&lengths).unwrap();
        let text: Vec<u8> = (0..=255u8).rev().collect();
        let mut w = BitWriter::new();
        for &b in &text {
            let (c, l) = code.codeword(b).unwrap();
            w.push(c, l);
        }
        let bits = w.bit_len();
        assert_eq!(code.decode(&w.into_bytes(), 0, bits).unwrap(), text);
    }

    /// The words written are those of a stream written bit by bit.
    #[test]
    fn codewords_written_at_once_are_those_written_bit_by_bit() {
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for _ in 0..300 {
            let mut w = BitWriter::new();
            let mut bits: Vec<bool> = Vec::new();
            for _ in 0..seed % 90 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                // bits over the length are not the codeword's
                let (code, len) = ((seed >> 20) as u32, (seed % 33) as u8);
                w.push(code, len);
                bits.extend((0..len).rev().map(|i| (code >> i) & 1 == 1));
                assert_eq!(w.bit_len(), bits.len() as u64);
            }
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let stream = w.into_bytes();
            assert_eq!(stream.len(), bits.len().div_ceil(16) * 2);
            for pos in 0..stream.len() as u64 * 8 {
                let bit = bits.get(pos as usize).copied().unwrap_or(false);
                assert_eq!(read_bit(&stream, pos), Some(bit), "bit {pos}");
            }
        }
    }

    /// Reading several bits at once gives the symbols and the errors of reading bit by bit: codes
    /// of every length, streams cut anywhere, ends inside a codeword, bits that start no codeword.
    #[test]
    fn codewords_read_at_once_are_those_read_bit_by_bit() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut below = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) % n
        };
        let (mut read, mut failed) = (0, 0);
        for _ in 0..3_000 {
            // lengths that leave codewords unused, or not
            let mut lengths = [0u8; 256];
            let mut room = 1u32 << MAX_CODE_LEN;
            for _ in 0..1 + below(60) {
                let len = 1 + below(15) as u8;
                let symbol = below(256) as usize;
                if room >= 1 << (MAX_CODE_LEN - len) && lengths[symbol] == 0 {
                    lengths[symbol] = len;
                    room -= 1 << (MAX_CODE_LEN - len);
                }
            }
            let code = HuffmanCode::from_lengths(&lengths).unwrap();
            let mut stream: Vec<u8> = (0..below(24)).map(|_| below(256) as u8).collect();
            if below(2) == 0 && !code.symbols.is_empty() {
                // a stream of codewords
                let mut w = BitWriter::new();
                for _ in 0..below(40) {
                    let s = code.symbols[below(code.symbols.len() as u64) as usize];
                    let (c, l) = code.codeword(s).unwrap();
                    w.push(c, l);
                }
                stream = w.into_bytes();
            }
            let bits = stream.len() as u64 * 8;
            let start = below(bits / 2 + 1);
            let end = start + below(bits + 20 - start);
            let mut by_bit = Ok(Vec::new());
            let mut pos = start;
            while let Ok(out) = &mut by_bit
                && pos < end
            {
                match code.symbol(&stream, &mut pos, end) {
                    Ok(s) => out.push(s),
                    Err(e) => by_bit = Err(e),
                }
            }
            read += usize::from(by_bit.as_ref().is_ok_and(|s| s.len() > 3));
            failed += usize::from(by_bit.is_err());
            assert_eq!(code.decode(&stream, start, end), by_bit);
        }
        assert!(read > 150 && failed > 150, "{read} read, {failed} failed");
    }
}
