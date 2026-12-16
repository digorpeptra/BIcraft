//! The subset of ASN.1 BER that LDAP v3 uses (RFC 4511 section 5.1): definite lengths only,
//! single-byte tags (low tag numbers), primitive `OCTET STRING`s, `INTEGER`s and `ENUMERATED`s of
//! at most eight bytes, `BOOLEAN`s, and constructed `SEQUENCE`/`SET` values. Reading never
//! allocates: a [`Reader`] hands out slices of the input, and every length is checked against
//! the bytes that are there.
//!
//! Role: parse connector

/// Universal tags.
pub const BOOLEAN: u8 = 0x01;
pub const INTEGER: u8 = 0x02;
pub const OCTET_STRING: u8 = 0x04;
pub const NULL: u8 = 0x05;
pub const ENUMERATED: u8 = 0x0A;
pub const SEQUENCE: u8 = 0x30;
pub const SET: u8 = 0x31;

/// A malformed encoding, with what was wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Malformed(pub String);

impl std::fmt::Display for Malformed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

pub type Res<T> = Result<T, Malformed>;

fn bad<T>(what: impl Into<String>) -> Res<T> {
    Err(Malformed(what.into()))
}

/// The length of the element that starts `data`, header included, when its header is complete:
/// `Ok(None)` while more bytes are needed to tell. An element longer than `max` bytes is an
/// error, so a reader can refuse it before reading its body.
pub fn element_len(data: &[u8], max: usize) -> Res<Option<usize>> {
    let Some(&tag) = data.first() else {
        return Ok(None);
    };
    if tag & 0x1F == 0x1F {
        return bad("a BER tag of more than one byte");
    }
    let Some(&first) = data.get(1) else {
        return Ok(None);
    };
    let (header, body) = match first {
        0..=0x7F => (2, usize::from(first)),
        0x80 => return bad("a BER indefinite length (LDAP allows definite lengths only)"),
        0x81..=0x84 => {
            let n = usize::from(first & 0x7F);
            let Some(bytes) = data.get(2..2 + n) else {
                return Ok(None);
            };
            let mut len = 0usize;
            for b in bytes {
                len = len
                    .checked_mul(256)
                    .and_then(|l| l.checked_add(usize::from(*b)))
                    .ok_or_else(|| Malformed("a BER length too large".into()))?;
            }
            (2 + n, len)
        }
        _ => return bad("a BER length of more than four bytes"),
    };
    let total = header
        .checked_add(body)
        .ok_or_else(|| Malformed("a BER length too large".into()))?;
    if total > max {
        return bad(format!("a message of {total} bytes, more than the {max} allowed"));
    }
    Ok(Some(total))
}

/// One element: its tag and its contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tlv<'a> {
    pub tag: u8,
    pub body: &'a [u8],
}

impl<'a> Tlv<'a> {
    /// A reader over the contents of a constructed element.
    pub fn reader(&self) -> Reader<'a> {
        Reader::new(self.body)
    }
}

/// Reads consecutive elements of a buffer.
#[derive(Debug, Clone)]
pub struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn is_empty(&self) -> bool {
        self.pos >= self.data.len()
    }

    /// The tag of the next element, if any.
    pub fn peek_tag(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    /// The next element.
    pub fn read(&mut self) -> Res<Tlv<'a>> {
        let rest = self.data.get(self.pos..).unwrap_or(&[]);
        let total = match element_len(rest, rest.len())? {
            Some(t) => t,
            None => return bad("a BER element cut short"),
        };
        let tag = rest.first().copied().unwrap_or(0);
        let header = match rest.get(1) {
            Some(&b) if b < 0x80 => 2,
            Some(&b) => 2 + usize::from(b & 0x7F),
            None => return bad("a BER element cut short"),
        };
        let body = rest
            .get(header..total)
            .ok_or_else(|| Malformed("a BER element cut short".into()))?;
        self.pos = self.pos.saturating_add(total);
        Ok(Tlv { tag, body })
    }

    /// The next element, which must have tag `tag`; `what` names it in the error.
    pub fn expect(&mut self, tag: u8, what: &str) -> Res<&'a [u8]> {
        let t = self.read()?;
        if t.tag != tag {
            return bad(format!("{what}: tag 0x{:02X}, expected 0x{tag:02X}", t.tag));
        }
        Ok(t.body)
    }

    /// The next element if it has tag `tag`.
    pub fn optional(&mut self, tag: u8) -> Res<Option<&'a [u8]>> {
        if self.peek_tag() == Some(tag) {
            return self.read().map(|t| Some(t.body));
        }
        Ok(None)
    }

    /// An integer (or enumerated value) of tag `tag`.
    pub fn integer(&mut self, tag: u8, what: &str) -> Res<i64> {
        decode_integer(self.expect(tag, what)?, what)
    }

    /// A UTF-8 text of tag `tag` (an `LDAPString` or `LDAPDN`).
    pub fn text(&mut self, tag: u8, what: &str) -> Res<String> {
        let b = self.expect(tag, what)?;
        String::from_utf8(b.to_vec()).or_else(|_| bad(format!("{what} is not UTF-8")))
    }

    /// A boolean of tag `tag`.
    pub fn boolean(&mut self, tag: u8, what: &str) -> Res<bool> {
        match self.expect(tag, what)? {
            [b] => Ok(*b != 0),
            _ => bad(format!("{what}: a boolean of other than one byte")),
        }
    }
}

/// The value of an integer's contents: one to eight bytes, two's complement.
pub fn decode_integer(b: &[u8], what: &str) -> Res<i64> {
    if b.is_empty() || b.len() > 8 {
        return bad(format!("{what}: an integer of {} bytes", b.len()));
    }
    let mut v: i64 = if b.first().is_some_and(|x| x & 0x80 != 0) {
        -1
    } else {
        0
    };
    for x in b {
        v = (v << 8) | i64::from(*x);
    }
    Ok(v)
}

/// The header of an element of tag `tag` and `len` content bytes.
fn header(tag: u8, len: usize, out: &mut Vec<u8>) {
    out.push(tag);
    if len < 0x80 {
        out.push(len as u8);
        return;
    }
    let bytes = (len as u64).to_be_bytes();
    let skip = bytes.iter().take_while(|b| **b == 0).count();
    let used = bytes.get(skip..).unwrap_or(&[]);
    out.push(0x80 | used.len() as u8);
    out.extend_from_slice(used);
}

/// An element of tag `tag` with contents `body`.
pub fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 6);
    header(tag, body.len(), &mut out);
    out.extend_from_slice(body);
    out
}

/// A constructed element of tag `tag` holding `parts`, in order.
pub fn constructed(tag: u8, parts: &[Vec<u8>]) -> Vec<u8> {
    let len = parts.iter().map(Vec::len).sum();
    let mut out = Vec::with_capacity(len + 6);
    header(tag, len, &mut out);
    for p in parts {
        out.extend_from_slice(p);
    }
    out
}

/// An integer (or enumerated value) of tag `tag`, in the fewest bytes.
pub fn integer(tag: u8, v: i64) -> Vec<u8> {
    let bytes = v.to_be_bytes();
    let mut start = 0;
    while start < 7 {
        let (Some(a), Some(b)) = (bytes.get(start), bytes.get(start + 1)) else {
            break;
        };
        let redundant = (*a == 0 && b & 0x80 == 0) || (*a == 0xFF && b & 0x80 != 0);
        if !redundant {
            break;
        }
        start += 1;
    }
    tlv(tag, bytes.get(start..).unwrap_or(&bytes))
}

/// A boolean of tag `tag` (`0xFF` for true, as DER writes it).
pub fn boolean(tag: u8, v: bool) -> Vec<u8> {
    tlv(tag, &[if v { 0xFF } else { 0 }])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integers_round_trip_in_the_fewest_bytes() {
        for v in [
            0,
            1,
            127,
            128,
            255,
            256,
            -1,
            -128,
            -129,
            i64::from(i32::MAX),
            i64::MIN,
            i64::MAX,
        ] {
            let e = integer(INTEGER, v);
            let mut r = Reader::new(&e);
            assert_eq!(r.integer(INTEGER, "n").unwrap(), v, "{v}");
            assert!(r.is_empty());
        }
        assert_eq!(integer(INTEGER, 127), [2, 1, 0x7F]);
        assert_eq!(integer(INTEGER, 128), [2, 2, 0, 0x80]);
        assert_eq!(integer(INTEGER, -128), [2, 1, 0x80]);
    }

    #[test]
    fn long_lengths_round_trip() {
        for n in [0usize, 127, 128, 255, 256, 70_000] {
            let body = vec![7u8; n];
            let e = tlv(OCTET_STRING, &body);
            assert_eq!(element_len(&e, usize::MAX).unwrap(), Some(e.len()));
            let mut r = Reader::new(&e);
            assert_eq!(r.expect(OCTET_STRING, "s").unwrap(), body.as_slice());
        }
    }

    #[test]
    fn hostile_headers_are_errors() {
        // indefinite length, five-byte length, multi-byte tag
        assert!(element_len(&[0x30, 0x80], 100).is_err());
        assert!(element_len(&[0x30, 0x85, 1, 1, 1, 1, 1], 100).is_err());
        assert!(element_len(&[0x1F, 0x01], 100).is_err());
        // larger than allowed, before the body arrives
        assert!(element_len(&[0x30, 0x84, 0x7F, 0xFF, 0xFF, 0xFF], 1 << 20).is_err());
        // incomplete headers ask for more
        assert_eq!(element_len(&[0x30], 100).unwrap(), None);
        assert_eq!(element_len(&[0x30, 0x82, 0x01], 100).unwrap(), None);
        // a body shorter than its length
        assert!(Reader::new(&[0x04, 0x05, 1, 2]).read().is_err());
        // integers of zero or nine bytes
        assert!(Reader::new(&[0x02, 0x00]).integer(INTEGER, "n").is_err());
        assert!(
            Reader::new(&[0x02, 0x09, 1, 2, 3, 4, 5, 6, 7, 8, 9])
                .integer(INTEGER, "n")
                .is_err()
        );
        // a wrong tag
        assert!(Reader::new(&[0x04, 0x00]).expect(SEQUENCE, "s").is_err());
    }
}
