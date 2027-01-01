//! What the bytes of texts say of them, and buffers of texts known to be UTF-8. The standard library's check goes back to a
//! byte at a time at each character beyond ASCII; this one looks at blocks of bytes with the same few steps whatever they
//! hold, which the compiler turns into vectors, while the page they came in is near the processor. A `String` cannot be made
//! from its answer without `unsafe`, so the bytes stay bytes until somebody reads the column.
//!
//! The rules are those of the Unicode Standard, chapter 3, table 3-7 (*Well-Formed UTF-8 Byte Sequences*).
//!
//! Role: check text

use crate::coded::{BEYOND_ASCII, MAY_LOSE, NOT_UTF8};

/// Bytes looked at together, each with the three before it.
const BLOCK: usize = 64;
const SEEN: usize = BLOCK + 3;

/// Whether the last [`BLOCK`] bytes of `seen` break a rule of UTF-8, those before them being known.
#[inline(always)]
fn is_broken(seen: &[u8; SEEN]) -> bool {
    let block = |from: usize| seen.get(from..).and_then(<[u8]>::first_chunk::<BLOCK>);
    let (Some(third), Some(second), Some(first), Some(own)) = (block(0), block(1), block(2), block(3)) else {
        return true;
    };
    // (arrays of a block read at one place each: what the compiler makes vectors of)
    let at = |i: usize| {
        (
            third[i % BLOCK],
            second[i % BLOCK],
            first[i % BLOCK],
            own[i % BLOCK],
        )
    };
    // a byte that follows another (0x80 to 0xbf) is where the first byte of a character asks for one, and
    // nowhere else
    let (mut wrong, mut rare) = (0u8, 0u8);
    for i in 0..BLOCK {
        let (b3, b2, b1, c) = at(i);
        let asked = b1.saturating_sub(0xbf) | b2.saturating_sub(0xdf) | b3.saturating_sub(0xef);
        wrong |= u8::from((c.cast_signed() < -64) != (asked != 0));
        rare |= u8::from(b1 == 0xe0) | u8::from(b1 == 0xed) | u8::from(c & 0xfe == 0xc0);
        rare |= b1.saturating_sub(0xef) | c.saturating_sub(0xf4);
    }
    if rare == 0 || wrong != 0 {
        return wrong != 0;
    }
    // the first bytes after which some second ones are refused: what a shorter form writes, the surrogates,
    // what is past the last character
    for i in 0..BLOCK {
        let (_, _, b1, c) = at(i);
        wrong |= u8::from(b1 == 0xe0) & u8::from(c < 0xa0);
        wrong |= u8::from(b1 == 0xed) & u8::from(c >= 0xa0);
        wrong |= u8::from(b1 == 0xf0) & u8::from(c < 0x90);
        wrong |= u8::from(b1 == 0xf4) & u8::from(c >= 0x90);
        wrong |= u8::from(c & 0xfe == 0xc0) | u8::from(c >= 0xf5);
    }
    wrong != 0
}

/// What the bytes of `texts` say of them: that some character is no ASCII one, that one may be lost when it is stored, that
/// they are not UTF-8. `spaces`: some text among them ends with a space.
pub fn page_marks(texts: &[u8], spaces: bool) -> u8 {
    let (blocks, rest) = texts.as_chunks::<BLOCK>();
    let low_of = |b: u8| u8::from(b < b' ') | u8::from(b == 0xef) << 1;
    let (mut beyond, mut low, mut broken) = (0u8, 0u8, false);
    // (what the block before has)
    let mut before = 0u8;
    for (k, block) in blocks.iter().enumerate() {
        let any = block.iter().fold(0, |all, b| all | b);
        low |= block.iter().fold(0, |all, b| all | low_of(*b));
        if (any | before) >= 0x80 {
            let from = k.saturating_mul(BLOCK).checked_sub(3);
            let seen = from.and_then(|from| texts.get(from..)?.first_chunk::<SEEN>());
            broken |= match seen {
                Some(seen) => is_broken(seen),
                None => is_broken(&padded(&[], block)),
            };
        }
        beyond |= any;
        before = any;
    }
    // (zeros after the last ones, one at least: a character cut short has none of the bytes it asks for)
    let last = blocks.last().and_then(|block| block.last_chunk::<3>());
    broken |= is_broken(&padded(last.map_or(&[], |last| last), rest));
    beyond |= rest.iter().fold(0, |all, b| all | b);
    low |= rest.iter().fold(0, |all, b| all | low_of(*b));
    let marks = [
        (beyond >= 0x80, BEYOND_ASCII),
        (low & 1 != 0 || low != 0 && has_lost(texts) || spaces, MAY_LOSE),
        (broken, NOT_UTF8),
    ];
    marks.iter().map(|(is, mark)| u8::from(*is) * mark).sum()
}

/// Whether U+FFFE or U+FFFF, which are lost when a text is stored, is among `texts`: full-width and half-width characters start as they do.
pub(crate) fn has_lost(texts: &[u8]) -> bool {
    texts
        .array_windows()
        .any(|c: &[u8; 3]| matches!(c, [0xef, 0xbf, 0xbe | 0xbf]))
}

/// `bytes`, fewer than a block or one, after the three of `last`, zeros where there is none.
fn padded(last: &[u8], bytes: &[u8]) -> [u8; SEEN] {
    let mut seen = [0u8; SEEN];
    seen.iter_mut().zip(last).for_each(|(to, from)| *to = *from);
    seen.iter_mut()
        .skip(3)
        .zip(bytes)
        .for_each(|(to, from)| *to = *from);
    seen
}

/// Bytes that are UTF-8.
#[derive(Debug, Clone)]
pub struct Utf8 {
    held: Held,
}

#[derive(Debug, Clone)]
enum Held {
    Text(String),
    /// Seen to be UTF-8 by [`page_marks`].
    Bytes(Vec<u8>),
}

impl Default for Utf8 {
    fn default() -> Self {
        String::new().into()
    }
}

/// The same bytes, however they are held.
impl PartialEq for Utf8 {
    fn eq(&self, other: &Self) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

impl From<String> for Utf8 {
    fn from(text: String) -> Self {
        Self {
            held: Held::Text(text),
        }
    }
}

impl Utf8 {
    /// `bytes`, of which `marks` is what [`page_marks`] says; the same back when that is that they are not UTF-8.
    /// (Were it wrong, a text that is not one would be read as none.)
    pub fn marked(bytes: Vec<u8>, marks: u8) -> Result<Self, Vec<u8>> {
        match marks & NOT_UTF8 {
            0 => Ok(Self {
                held: Held::Bytes(bytes),
            }),
            _ => Err(bytes),
        }
    }

    /// None yet, with room for `bytes`, of texts whose marks are known ([`Utf8::push_marked`]).
    pub(crate) fn with_capacity(bytes: usize) -> Self {
        Self {
            held: Held::Bytes(Vec::with_capacity(bytes)),
        }
    }

    /// Adds a text of a page of which [`page_marks`] says `marks`; one that is not UTF-8 is looked at, what is not in it replaced.
    #[inline]
    pub(crate) fn push_marked(&mut self, text: &[u8], marks: u8) {
        match &mut self.held {
            Held::Bytes(bytes) if marks & NOT_UTF8 == 0 => bytes.extend_from_slice(text),
            _ => self.push_str(&String::from_utf8_lossy(text)),
        }
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        match &self.held {
            Held::Text(text) => text.as_bytes(),
            Held::Bytes(bytes) => bytes,
        }
    }

    pub fn into_bytes(self) -> Vec<u8> {
        match self.held {
            Held::Text(text) => text.into_bytes(),
            Held::Bytes(bytes) => bytes,
        }
    }

    /// The text itself, for a column that is read.
    pub(crate) fn into_string(self) -> String {
        match self.held {
            Held::Text(text) => text,
            // (they are UTF-8: nothing is replaced)
            Held::Bytes(bytes) => String::from_utf8(bytes)
                .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
        }
    }

    /// The text at `range`; `None` when it is out of the buffer or cuts a character.
    #[inline]
    pub(crate) fn get(&self, range: std::ops::Range<usize>) -> Option<&str> {
        match &self.held {
            Held::Text(text) => text.get(range),
            // (no byte at all may be in the middle of a character)
            Held::Bytes(bytes) if !range.is_empty() || self.is_char_boundary(range.start) => {
                std::str::from_utf8(bytes.get(range)?).ok()
            }
            Held::Bytes(_) => None,
        }
    }

    /// Whether a character starts at `at`, or the buffer ends there.
    #[inline]
    pub(crate) fn is_char_boundary(&self, at: usize) -> bool {
        match &self.held {
            Held::Text(text) => text.is_char_boundary(at),
            Held::Bytes(bytes) => match bytes.get(at) {
                Some(b) => b & 0xc0 != 0x80,
                None => at == bytes.len(),
            },
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.as_bytes().len()
    }

    pub(crate) fn capacity(&self) -> usize {
        match &self.held {
            Held::Text(text) => text.capacity(),
            Held::Bytes(bytes) => bytes.capacity(),
        }
    }

    pub(crate) fn reserve(&mut self, more: usize) {
        match &mut self.held {
            Held::Text(text) => text.reserve(more),
            Held::Bytes(bytes) => bytes.reserve(more),
        }
    }

    pub(crate) fn shrink_to_fit(&mut self) {
        match &mut self.held {
            Held::Text(text) => text.shrink_to_fit(),
            Held::Bytes(bytes) => bytes.shrink_to_fit(),
        }
    }

    #[inline]
    pub(crate) fn push_str(&mut self, t: &str) {
        match &mut self.held {
            Held::Text(text) => text.push_str(t),
            Held::Bytes(bytes) => bytes.extend_from_slice(t.as_bytes()),
        }
    }

    /// Keeps the first `len` bytes; nothing is done where that would cut a character.
    pub(crate) fn truncate(&mut self, len: usize) {
        if !self.is_char_boundary(len) {
            return;
        }
        match &mut self.held {
            Held::Text(text) => text.truncate(len),
            Held::Bytes(bytes) => bytes.truncate(len),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_utf8(bytes: &[u8]) -> bool {
        page_marks(bytes, false) & NOT_UTF8 == 0
    }

    fn same(bytes: &[u8]) {
        let want = std::str::from_utf8(bytes).is_ok();
        assert_eq!(is_utf8(bytes), want, "{bytes:x?}");
    }

    /// Every first byte with second, third and fourth ones on both sides of each limit of the format, at the
    /// start of the bytes, over the edge of a block and cut short at the end.
    #[test]
    fn each_limit_of_utf8_is_the_standard_librarys() {
        let edges = [0x00, 0x7f, 0x80, 0x8f, 0x90, 0x9f, 0xa0, 0xbf, 0xc0];
        for first in 0..=255u8 {
            for second in edges {
                for third in [0x00, 0x7f, 0x80, 0xbf, 0xc0] {
                    for fourth in [0x7f, 0x80, 0xbf, 0xc3] {
                        let some = [first, second, third, fourth];
                        for before in [0, BLOCK - 2, 2 * BLOCK - 1] {
                            let mut bytes = vec![b'a'; before];
                            bytes.extend(some);
                            same(&bytes);
                            bytes.extend([b'a'; 3]);
                            same(&bytes);
                        }
                    }
                }
            }
            for before in 0..3 * BLOCK {
                let mut bytes = "é".repeat(before / 2).into_bytes();
                bytes.push(first);
                same(&bytes);
            }
        }
    }

    /// Texts of every length and kind of character, whole, cut anywhere, and with a byte changed.
    #[test]
    fn random_bytes_are_utf8_as_the_standard_library_says() {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut below = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            ((seed >> 20) % n as u64) as usize
        };
        let kinds = [
            "a",
            "é",
            "–",
            "語",
            "\u{d7ff}",
            "\u{e000}",
            "\u{10ffff}",
            "😀",
            "\u{800}",
            "\u{10000}",
        ];
        let (mut whole, mut broken) = (0, 0);
        for _ in 0..20_000 {
            let few = 1 + below(kinds.len());
            let text: String = (0..below(150)).map(|_| kinds[below(few)]).collect();
            assert!(is_utf8(text.as_bytes()));
            let mut bytes = text.into_bytes();
            if bytes.is_empty() {
                continue;
            }
            let cut = below(bytes.len());
            same(&bytes[cut..]);
            same(&bytes[..cut]);
            let at = below(bytes.len());
            bytes[at] = below(256) as u8;
            same(&bytes);
            match is_utf8(&bytes) {
                true => whole += 1,
                false => broken += 1,
            }
            let noise: Vec<u8> = (0..below(6)).map(|_| below(256) as u8).collect();
            same(&noise);
        }
        assert!(whole > 1_000 && broken > 1_000, "{whole} {broken}");
    }

    /// Bytes kept as they are give the texts that a `String` gives, and take others after them.
    #[test]
    fn bytes_kept_are_read_as_a_string_is() {
        let text = "é – 語 a😀".to_string();
        let mut kept = Utf8::marked(text.clone().into_bytes(), 0).unwrap();
        for from in 0..=text.len() + 1 {
            assert_eq!(kept.is_char_boundary(from), text.is_char_boundary(from));
            for to in from..=text.len() + 1 {
                assert_eq!(kept.get(from..to), text.get(from..to));
            }
        }
        kept.push_str("è");
        assert_eq!(kept.clone().into_string(), format!("{text}è"));
        kept.truncate(1);
        assert_eq!(kept.len(), text.len() + 2, "a character is not cut");
        kept.truncate(2);
        assert_eq!(kept.into_string(), "é");
        let broken = vec![b'a', 0xff];
        let marks = page_marks(&broken, false);
        assert_eq!(Utf8::marked(broken.clone(), marks).unwrap_err(), broken);
    }
}
