//! Zstandard (RFC 8878) frames whose size is known, written straight into a page's buffer.
//!
//! Role: decompress page (fast-path)
//!
//! The literals of a block are decoded four streams at a time, then its sequences copy them and earlier
//! bytes of the page in whole words ([`crate::wild`]). What is not one sound frame of the announced size
//! without a dictionary is `None`: `ruzstd` has the last word on it ([`crate::codec`]).

use crate::wild;

/// The largest block once decompressed.
const BLOCK: usize = 128 << 10;
/// The longest code of a literal.
const LONGEST: u32 = 11;

/// The bits of a stream read from its end, the highest of each byte first.
#[derive(Clone, Copy)]
struct Back<'a> {
    bytes: &'a [u8],
    /// The bytes before this one are still to come.
    at: usize,
    /// The next bits, the first of them highest.
    bits: u64,
    /// How many are in `bits`; below zero once more were taken than there are.
    have: i32,
}

impl<'a> Back<'a> {
    /// The stream of `bytes`, which ends with a bit set after its last.
    fn new(bytes: &'a [u8]) -> Option<Self> {
        let last = *bytes.last().filter(|b| **b != 0)?;
        let mut stream = Self {
            bytes,
            at: bytes.len(),
            bits: 0,
            have: 0,
        };
        stream.fill();
        stream.skip(last.leading_zeros() + 1);
        Some(stream)
    }

    /// Brings at least 56 bits when there are as many; zeros follow the last.
    #[inline(always)]
    fn fill(&mut self) {
        if let Some(word) = self.at.checked_sub(8).and_then(|from| self.bytes.get(from..))
            && let Some(word) = word.first_chunk::<8>()
            && self.have >= 0
        {
            self.bits |= u64::from_le_bytes(*word) >> self.have;
            let bytes = (63 - self.have) >> 3;
            self.at -= bytes as usize;
            self.have += bytes * 8;
            return;
        }
        self.fill_last();
    }

    #[inline(never)]
    fn fill_last(&mut self) {
        while (0..56).contains(&self.have)
            && let Some(at) = self.at.checked_sub(1)
        {
            let b = self.bytes.get(at).copied().unwrap_or(0);
            self.bits |= u64::from(b) << (56 - self.have);
            self.at = at;
            self.have += 8;
        }
    }

    #[inline(always)]
    fn skip(&mut self, n: u32) {
        self.bits <<= n;
        self.have -= n as i32;
    }

    /// The next `n` bits (at most 32), without taking them; `n` may be 0.
    #[inline(always)]
    fn peek(&self, n: u32) -> usize {
        (self.bits >> 1 >> (63 - n)) as usize
    }

    #[inline(always)]
    fn take(&mut self, n: u32) -> usize {
        let v = self.peek(n);
        self.skip(n);
        v
    }

    fn is_over(&self) -> bool {
        self.have < 0
    }

    /// Whether every bit was taken, and none more.
    fn is_done(&self) -> bool {
        self.have == 0 && self.at == 0
    }
}

/// A state of a decoder of [`Fse`]: what it stands for, and how the next one is found.
#[derive(Debug, Clone, Copy, Default)]
struct State {
    symbol: u8,
    /// The bits the next state takes, and what they are added to.
    bits: u8,
    next: u16,
    /// For a length or an offset: the bits that follow, and what they are added to.
    extra: u8,
    base: u32,
}

/// A table of finite state entropy codes (RFC 8878, 4.1).
#[derive(Debug, Clone, Default)]
struct Fse {
    log: u32,
    states: Vec<State>,
}

impl Fse {
    /// The table of the counts `norm` of `1 << log` states, a count of −1 being a symbol less likely than
    /// one; `value` gives the extra bits of a symbol and their base.
    fn build(&mut self, norm: &[i16], log: u32, value: impl Fn(usize) -> Option<(u8, u32)>) -> Option<()> {
        let size = 1usize << log;
        self.log = log;
        self.states.clear();
        self.states.resize(size, State::default());
        let mut next = [0u16; 256];
        let mut high = size;
        for (symbol, _) in norm.iter().enumerate().filter(|(_, n)| **n == -1) {
            high = high.checked_sub(1)?;
            self.states.get_mut(high)?.symbol = symbol as u8;
            *next.get_mut(symbol)? = 1;
        }
        let step = (size >> 1) + (size >> 3) + 3;
        let mut at = 0;
        for (symbol, n) in norm.iter().enumerate().filter(|(_, n)| **n > 0) {
            *next.get_mut(symbol)? = n.unsigned_abs();
            for _ in 0..*n {
                self.states.get_mut(at)?.symbol = symbol as u8;
                at = (at + step) & (size - 1);
                while at >= high {
                    at = (at + step) & (size - 1);
                }
            }
        }
        if at != 0 {
            return None;
        }
        for state in &mut self.states {
            let symbol = usize::from(state.symbol);
            let n = next.get_mut(symbol)?;
            let bits = log.checked_sub(n.checked_ilog2()?)?;
            state.bits = bits as u8;
            state.next = ((u32::from(*n) << bits) - size as u32) as u16;
            *n += 1;
            (state.extra, state.base) = value(symbol)?;
        }
        Some(())
    }

    /// The table of one symbol, which takes no bit.
    fn one(&mut self, (extra, base): (u8, u32)) {
        self.log = 0;
        self.states.clear();
        self.states.push(State {
            extra,
            base,
            ..State::default()
        });
    }

    #[inline(always)]
    fn state(&self, at: usize) -> State {
        self.states.get(at).copied().unwrap_or_default()
    }
}

/// The counts of a table's symbols, of which there are at most `most`, and the bits of its states, at
/// most `longest`; how many bytes say so.
fn counts(input: &[u8], most: usize, longest: u32, norm: &mut [i16; 256]) -> Option<(usize, u32, usize)> {
    // the bits of the first bytes, the lowest first
    let peek = |at: usize, n: u32| -> u32 {
        let mut word = [0u8; 4];
        for (to, from) in word.iter_mut().zip(input.get(at / 8..).unwrap_or_default()) {
            *to = *from;
        }
        u32::from_le_bytes(word) >> (at % 8) & ((1 << n) - 1)
    };
    let log = peek(0, 4) + 5;
    if log > longest {
        return None;
    }
    let mut at = 4usize;
    let mut left = 1i32 << log;
    let mut symbol = 0usize;
    while left > 0 {
        if symbol >= most {
            return None;
        }
        // a value of 0 to `left` + 1 takes one bit less when it is one of the smallest
        let bits = (left as u32 + 1).ilog2() + 1;
        let small = (1u32 << bits) - 1 - (left as u32 + 1);
        let value = peek(at, bits);
        let low = value & ((1 << (bits - 1)) - 1);
        let value = if low < small {
            at += bits as usize - 1;
            low
        } else {
            at += bits as usize;
            if value >= 1 << (bits - 1) {
                value - small
            } else {
                value
            }
        };
        let n = value as i32 - 1;
        left -= n.abs();
        *norm.get_mut(symbol)? = n as i16;
        symbol += 1;
        if n == 0 {
            // symbols without a state follow, counted three at a time
            loop {
                let more = peek(at, 2) as usize;
                at += 2;
                norm.get_mut(symbol..symbol + more)?.fill(0);
                symbol += more;
                if more < 3 {
                    break;
                }
            }
        }
    }
    let bytes = at.div_ceil(8);
    (left == 0 && symbol <= most && bytes <= input.len()).then_some((symbol, log, bytes))
}

/// The table of the literals' codes: for the next bits, a literal and the bits of its code.
#[derive(Debug, Clone, Default)]
struct Huffman {
    log: u32,
    codes: Vec<[u8; 2]>,
}

impl Huffman {
    /// The table at the start of `input`; how many bytes it takes.
    fn read(&mut self, input: &[u8]) -> Option<usize> {
        let (first, rest) = input.split_first()?;
        let mut weights = [0u8; 256];
        let (mut n, bytes) = if *first >= 128 {
            let n = usize::from(*first) - 127;
            let bytes = n.div_ceil(2);
            let packed = rest.get(..bytes)?;
            for (pair, b) in weights.chunks_mut(2).zip(packed) {
                for (to, w) in pair.iter_mut().zip([b >> 4, b & 15]) {
                    *to = w;
                }
            }
            (n, bytes)
        } else {
            let bytes = usize::from(*first);
            (packed_weights(rest.get(..bytes)?, &mut weights)?, bytes)
        };
        // the last weight is the one that completes the codes
        let mut sum = 0u32;
        for w in weights.get(..n)?.iter().filter(|w| **w > 0) {
            if u32::from(*w) > LONGEST {
                return None;
            }
            sum += 1 << (w - 1);
        }
        let log = sum.checked_ilog2()? + 1;
        let left = (1u32 << log) - sum;
        if log > LONGEST || !left.is_power_of_two() {
            return None;
        }
        *weights.get_mut(n)? = left.ilog2() as u8 + 1;
        n += 1;
        // the codes of the lowest weights, the longest, come first
        self.log = log;
        self.codes.clear();
        for weight in 1..=log as u8 {
            for (symbol, _) in weights
                .get(..n)?
                .iter()
                .enumerate()
                .filter(|(_, w)| **w == weight)
            {
                let entry = [symbol as u8, (log + 1) as u8 - weight];
                self.codes.resize(self.codes.len() + (1 << (weight - 1)), entry);
            }
        }
        // (the table is looked up with the longest code's bits)
        (self.codes.len() == 1 << log).then_some(bytes + 1)
    }

    /// The literals of the four streams `input`, or of one, written in `out`.
    fn decode(&self, input: &[u8], four: bool, out: &mut [u8]) -> Option<()> {
        // the table as one of the longest codes, whose places need no check
        let mut table = [[0u8; 2]; 1 << LONGEST];
        let wide = 1usize << (LONGEST - self.log);
        for (to, code) in table.chunks_exact_mut(wide).zip(&self.codes) {
            to.fill(*code);
        }
        let table = &table;
        if !four {
            return finish(Back::new(input)?, table, out);
        }
        let [a, b, c, d, e, f, rest @ ..] = input else {
            return None;
        };
        let len = |low: &u8, high: &u8| usize::from(u16::from_le_bytes([*low, *high]));
        let (one, rest) = rest.split_at_checked(len(a, b))?;
        let (two, rest) = rest.split_at_checked(len(c, d))?;
        let (three, last) = rest.split_at_checked(len(e, f))?;
        let each = out.len().div_ceil(4);
        let (out0, out) = out.split_at_mut_checked(each)?;
        let (out1, out) = out.split_at_mut_checked(each)?;
        let (out2, out3) = out.split_at_mut_checked(each)?;
        let mut streams = [
            Back::new(one)?,
            Back::new(two)?,
            Back::new(three)?,
            Back::new(last)?,
        ];
        // five literals take at most 55 bits
        let steps = out3.len() / 5;
        let mut done = 0;
        {
            let [s0, s1, s2, s3] = &mut streams;
            let (o0, o1) = (out0.as_chunks_mut::<5>().0, out1.as_chunks_mut::<5>().0);
            let (o2, o3) = (out2.as_chunks_mut::<5>().0, out3.as_chunks_mut::<5>().0);
            for (((o0, o1), o2), o3) in o0.iter_mut().zip(o1).zip(o2).zip(o3).take(steps) {
                if s0.at < 8 || s1.at < 8 || s2.at < 8 || s3.at < 8 {
                    break;
                }
                s0.fill();
                s1.fill();
                s2.fill();
                s3.fill();
                for i in 0..5 {
                    literal(s0, table, o0, i);
                    literal(s1, table, o1, i);
                    literal(s2, table, o2, i);
                    literal(s3, table, o3, i);
                }
                done += 5;
            }
        }
        for (stream, out) in streams.into_iter().zip([out0, out1, out2, out3]) {
            finish(stream, table, out.get_mut(done..)?)?;
        }
        Some(())
    }
}

/// The table of [`Huffman::decode`].
type Codes = [[u8; 2]; 1 << LONGEST];

/// Writes the next literal of a stream at place `i` of `out`.
#[inline(always)]
fn literal(stream: &mut Back<'_>, table: &Codes, out: &mut [u8; 5], i: usize) {
    let [symbol, bits] = table[(stream.bits >> (64 - LONGEST)) as usize & ((1 << LONGEST) - 1)];
    if let Some(to) = out.get_mut(i) {
        *to = symbol;
    }
    stream.skip(u32::from(bits));
}

/// The literals left of a stream, which ends with them.
fn finish(mut stream: Back<'_>, table: &Codes, out: &mut [u8]) -> Option<()> {
    for five in out.chunks_mut(5) {
        stream.fill();
        for to in five {
            let [symbol, bits] = table[(stream.bits >> (64 - LONGEST)) as usize & ((1 << LONGEST) - 1)];
            *to = symbol;
            stream.skip(u32::from(bits));
        }
    }
    stream.is_done().then_some(())
}

/// The weights given by finite state entropy codes, read by two states in turn; how many.
fn packed_weights(input: &[u8], weights: &mut [u8; 256]) -> Option<usize> {
    let mut norm = [0i16; 256];
    // (a weight is at most 12)
    let (symbols, log, bytes) = counts(input, 13, 6, &mut norm)?;
    let mut table = Fse::default();
    table.build(norm.get(..symbols)?, log, |_| Some((0, 0)))?;
    let mut stream = Back::new(input.get(bytes..)?)?;
    let mut states = [stream.take(log), stream.take(log)];
    if stream.is_over() {
        return None;
    }
    let mut n = 0;
    loop {
        for turn in 0..2 {
            let state = table.state(*states.get(turn)?);
            // (one place is kept for the weight that is not written)
            *weights.get_mut(n).filter(|_| n < 254)? = state.symbol;
            n += 1;
            stream.fill();
            *states.get_mut(turn)? = usize::from(state.next) + stream.take(u32::from(state.bits));
            if stream.is_over() {
                let other = table.state(*states.get(1 - turn)?);
                *weights.get_mut(n)? = other.symbol;
                return Some(n + 1);
            }
        }
    }
}

/// The extra bits of a length of literals by its code, and what they are added to.
fn literals_of(code: usize) -> Option<(u8, u32)> {
    const LONG: [(u8, u32); 20] = [
        (1, 16),
        (1, 18),
        (1, 20),
        (1, 22),
        (2, 24),
        (2, 28),
        (3, 32),
        (3, 40),
        (4, 48),
        (6, 64),
        (7, 128),
        (8, 256),
        (9, 512),
        (10, 1024),
        (11, 2048),
        (12, 4096),
        (13, 8192),
        (14, 16384),
        (15, 32768),
        (16, 65536),
    ];
    match code.checked_sub(16) {
        None => Some((0, code as u32)),
        Some(at) => LONG.get(at).copied(),
    }
}

/// The extra bits of a length of match by its code, and what they are added to.
fn matches_of(code: usize) -> Option<(u8, u32)> {
    const LONG: [(u8, u32); 21] = [
        (1, 35),
        (1, 37),
        (1, 39),
        (1, 41),
        (2, 43),
        (2, 47),
        (3, 51),
        (3, 59),
        (4, 67),
        (4, 83),
        (5, 99),
        (7, 131),
        (8, 259),
        (9, 515),
        (10, 1027),
        (11, 2051),
        (12, 4099),
        (13, 8195),
        (14, 16387),
        (15, 32771),
        (16, 65539),
    ];
    match code.checked_sub(32) {
        None => Some((0, code as u32 + 3)),
        Some(at) => LONG.get(at).copied(),
    }
}

/// The extra bits of an offset by its code, and what they are added to.
fn offset_of(code: usize) -> Option<(u8, u32)> {
    (code <= 31).then(|| (code as u8, 1u32 << code))
}

/// What a table of the sequences gives.
type Value = fn(usize) -> Option<(u8, u32)>;

/// The tables of the sequences' lengths of literals, offsets and lengths of matches: the most symbols,
/// the longest states, what the codes stand for, and the counts when a block gives none.
const KINDS: [(usize, u32, Value, u32, &[i16]); 3] = [
    (
        36,
        9,
        literals_of,
        6,
        &[
            4, 3, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 2, 1, 1, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2, 3, 2, 1, 1, 1, 1, 1,
            -1, -1, -1, -1,
        ],
    ),
    (
        32,
        8,
        offset_of,
        5,
        &[
            1, 1, 1, 1, 1, 1, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1,
        ],
    ),
    (
        53,
        9,
        matches_of,
        6,
        &[
            1, 4, 3, 2, 2, 2, 2, 2, 2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
            1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, -1, -1, -1, -1, -1, -1, -1,
        ],
    ),
];

/// What a block leaves to the next ones of its frame.
struct Frame {
    huffman: Huffman,
    tables: [Fse; 3],
    /// The last offsets.
    offsets: [usize; 3],
    literals: Vec<u8>,
}

/// The little-endian number of the first `n` bytes.
fn number(input: &[u8], n: usize) -> Option<u64> {
    let bytes = input.get(..n)?;
    Some(bytes.iter().rev().fold(0, |v, b| v << 8 | u64::from(*b)))
}

impl Frame {
    /// The literals of a block, in `self.literals` with room after them: how many, and how many bytes they
    /// take.
    fn read_literals(&mut self, input: &[u8]) -> Option<(usize, usize)> {
        let first = usize::from(*input.first()?);
        let (kind, format) = (first & 3, first >> 2 & 3);
        if kind < 2 {
            let (header, size) = match format {
                0 | 2 => (1, first >> 3),
                1 => (2, number(input, 2)? as usize >> 4),
                _ => (3, number(input, 3)? as usize >> 4),
            };
            if size > BLOCK {
                return None;
            }
            self.literals.clear();
            let taken = if kind == 0 {
                self.literals.extend_from_slice(input.get(header..header + size)?);
                header + size
            } else {
                self.literals.resize(size, *input.get(header)?);
                header + 1
            };
            self.literals.resize(size + wild::SPARE, 0);
            return Some((size, taken));
        }
        let (header, bits) = match format {
            0 | 1 => (3, 10),
            2 => (4, 14),
            _ => (5, 18),
        };
        let sizes = number(input, header)? as usize >> 4;
        let size = sizes & ((1 << bits) - 1);
        let packed = sizes >> bits & ((1 << bits) - 1);
        let end = header + packed;
        let mut streams = input.get(header..end).filter(|_| size <= BLOCK)?;
        if kind == 2 {
            let table = self.huffman.read(streams)?;
            streams = streams.get(table..)?;
        } else if self.huffman.codes.is_empty() {
            return None;
        }
        self.literals.resize(size + wild::SPARE, 0);
        self.huffman
            .decode(streams, format != 0, self.literals.get_mut(..size)?)?;
        Some((size, end))
    }

    /// Writes a compressed block at `to` of `out`: where it ends.
    fn block(&mut self, input: &[u8], out: &mut [u8], to: usize) -> Option<usize> {
        let (literals, taken) = self.read_literals(input)?;
        let input = input.get(taken..)?;
        let first = usize::from(*input.first()?);
        let (sequences, mut at) = match first {
            0..=127 => (first, 1),
            128..=254 => ((first - 128) << 8 | usize::from(*input.get(1)?), 2),
            _ => (number(input.get(1..)?, 2)? as usize + 0x7f00, 3),
        };
        if sequences == 0 {
            return (input.len() == 1).then(|| wild::append(out, to, &self.literals, 0, literals))?;
        }
        let modes = *input.get(at)?;
        at += 1;
        if modes & 3 != 0 {
            return None;
        }
        for (k, (table, (most, longest, value, log, usual))) in self.tables.iter_mut().zip(KINDS).enumerate()
        {
            match modes >> (6 - 2 * k) & 3 {
                0 => table.build(usual, log, value)?,
                1 => {
                    table.one(value(usize::from(*input.get(at)?))?);
                    at += 1;
                }
                2 => {
                    let mut norm = [0i16; 256];
                    let (symbols, log, bytes) = counts(input.get(at..)?, most, longest, &mut norm)?;
                    table.build(norm.get(..symbols)?, log, value)?;
                    at += bytes;
                }
                _ if table.states.is_empty() => return None,
                _ => {}
            }
        }
        self.sequences(input.get(at..)?, sequences, literals, out, to)
    }

    fn sequences(
        &mut self,
        stream: &[u8],
        sequences: usize,
        literals: usize,
        out: &mut [u8],
        mut to: usize,
    ) -> Option<usize> {
        let mut stream = Back::new(stream)?;
        let [ll, of, ml] = &self.tables;
        let [mut one, mut two, mut three] = self.offsets;
        let mut own = ll.state(stream.take(ll.log));
        let mut far = of.state(stream.take(of.log));
        let mut long = ml.state(stream.take(ml.log));
        let mut read = 0usize;
        for left in (0..sequences).rev() {
            stream.fill();
            let offset = far.base as usize + stream.take(u32::from(far.extra));
            if far.extra > 16 {
                stream.fill();
            }
            let len = long.base as usize + stream.take(u32::from(long.extra));
            let run = own.base as usize + stream.take(u32::from(own.extra));
            if left > 0 {
                stream.fill();
                own = ll.state(usize::from(own.next) + stream.take(u32::from(own.bits)));
                long = ml.state(usize::from(long.next) + stream.take(u32::from(long.bits)));
                far = of.state(usize::from(far.next) + stream.take(u32::from(far.bits)));
            }
            let back = if offset > 3 {
                (three, two, one) = (two, one, offset - 3);
                one
            } else {
                // one of the last offsets, the one after it when there is no literal
                match offset + usize::from(run == 0) {
                    1 => {}
                    2 => (one, two) = (two, one),
                    3 => (one, two, three) = (three, one, two),
                    _ => (one, two, three) = (one.checked_sub(1)?, one, two),
                }
                one
            };
            if read + run > literals {
                return None;
            }
            to = wild::append(out, to, &self.literals, read, run)?;
            read += run;
            to = wild::repeat(out, to, back, len)?;
        }
        if !stream.is_done() {
            return None;
        }
        self.offsets = [one, two, three];
        wild::append(out, to, &self.literals, read, literals - read)
    }
}

/// The bytes of the only frame of `input`, `size` of them, written in `spare`; `None` when it is not one
/// such frame, or a damaged one.
pub(crate) fn frame(input: &[u8], size: usize, spare: Vec<u8>) -> Option<Vec<u8>> {
    if number(input, 4)? != 0xFD2F_B528 {
        return None;
    }
    let says = *input.get(4)?;
    // a dictionary, or a bit not defined yet
    if says & 0b0000_1011 != 0 {
        return None;
    }
    let single = says & 0b0010_0000 != 0;
    let sized = match says >> 6 {
        0 => usize::from(single),
        n => 1 << n,
    };
    let mut at = 5;
    // the most a block may hold
    let mut largest = size.min(BLOCK);
    if !single {
        // how far back a match may go; a page held whole needs no more memory for it, but `ruzstd` caps it
        let window = u32::from(*input.get(at)?);
        if window > 16 << 3 {
            return None;
        }
        let base = 1usize << (10 + (window >> 3));
        largest = (base + base / 8 * (window & 7) as usize).min(BLOCK);
        at += 1;
    }
    if sized > 0 {
        let said = number(input.get(at..)?, sized)? + if sized == 2 { 256 } else { 0 };
        if said != size as u64 {
            return None;
        }
        at += sized;
    }
    let mut out = wild::buffer(spare, size, wild::SPARE)?;
    let mut frame = Frame {
        huffman: Huffman::default(),
        tables: Default::default(),
        offsets: [1, 4, 8],
        literals: Vec::new(),
    };
    let mut to = 0usize;
    loop {
        let header = number(input.get(at..)?, 3)? as usize;
        at += 3;
        let len = header >> 3;
        let most = size - to;
        let from = to;
        match header >> 1 & 3 {
            0 => {
                let raw = input.get(at..at + len).filter(|_| len <= most)?;
                out.get_mut(to..to + len)?.copy_from_slice(raw);
                to += len;
                at += len;
            }
            1 => {
                let b = *input.get(at).filter(|_| len <= most)?;
                out.get_mut(to..to + len)?.fill(b);
                to += len;
                at += 1;
            }
            2 => {
                to = frame.block(input.get(at..at + len)?, &mut out, to)?;
                at += len;
            }
            _ => return None,
        }
        if to > size || to - from > largest {
            return None;
        }
        if header & 1 == 1 {
            break;
        }
    }
    // the checksum is not checked, as `ruzstd` does not
    if says & 4 != 0 {
        at += 4;
    }
    if to != size || at != input.len() {
        return None;
    }
    out.truncate(size);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `ruzstd` makes of a page, `None` when it is refused.
    fn reference(input: &[u8], size: usize) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(size);
        let mut decoder = ruzstd::decoding::FrameDecoder::new();
        if let Err(e) = decoder.decode_all_to_vec(input, &mut out) {
            eprintln!("{e:?}");
            return None;
        }
        (out.len() == size).then_some(out)
    }

    /// Frames the reference encoder wrote (`tests/zstd/SOURCE.txt`) and `ruzstd`'s own are read as `ruzstd`
    /// reads them, whatever the buffer held; changed or cut, they are refused, or what `ruzstd` reads.
    #[test]
    fn frames_are_read_as_another_decoder_reads_them() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut below = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            ((seed >> 20) % n.max(1) as u64) as usize
        };
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/zstd");
        let mut frames: Vec<Vec<u8>> = std::fs::read_dir(dir)
            .unwrap()
            .map(|f| f.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "zst"))
            .map(|p| std::fs::read(p).unwrap())
            .collect();
        assert!(frames.len() >= 8, "{} frames", frames.len());
        for size in [0, 1, 30, 700, 9000] {
            let page: Vec<u8> = (0..size).map(|_| b"parquet"[below(7)]).collect();
            let level = ruzstd::encoding::CompressionLevel::Fastest;
            frames.push(ruzstd::encoding::compress_to_vec(&page[..], level));
        }
        let mut read = 0;
        for sound in &frames {
            let mut out = Vec::new();
            let mut decoder = ruzstd::decoding::StreamingDecoder::new(&sound[..]).unwrap();
            std::io::Read::read_to_end(&mut decoder, &mut out).unwrap();
            assert_eq!(
                frame(sound, out.len(), vec![0xAA; below(100)]).as_ref(),
                Some(&out)
            );
            assert_eq!(frame(sound, out.len() + 1, Vec::new()), None);
            assert!(out.is_empty() || frame(sound, out.len() - 1, Vec::new()).is_none());
            for _ in 0..60 {
                let mut bytes = sound.clone();
                for _ in 0..1 + below(3) {
                    let at = below(bytes.len());
                    bytes[at] = below(256) as u8;
                }
                bytes.truncate(if below(4) == 0 {
                    below(bytes.len())
                } else {
                    bytes.len()
                });
                if let Some(got) = frame(&bytes, out.len(), Vec::new()) {
                    let want = reference(&bytes, out.len());
                    assert!(
                        want.as_ref() == Some(&got),
                        "{:x?} of {} bytes",
                        &bytes[..bytes.len().min(40)],
                        out.len()
                    );
                    read += 1;
                }
            }
        }
        assert!(read > 50, "{read}");
    }
}
