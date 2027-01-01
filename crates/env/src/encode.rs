//! Bytes written as text and read back: percent-encoding, hexadecimal and base64, once for every
//! crate. What a format adds of its own (another alphabet, a strict padding for a signature) stays
//! with that format.
//!
//! Role: encode text

/// Whether a URL keeps `b` as it is anywhere (RFC 3986 §2.3, *unreserved*).
pub fn unreserved(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~')
}

/// `text` with every byte that `kept` refuses as `%XX`. `kept` says yes to ASCII alone, or a
/// letter outside it would be cut.
pub fn percent(text: &str, kept: impl Fn(u8) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii() && kept(b) {
            out.push(char::from(b));
        } else {
            out.push('%');
            push_hex(&mut out, b, UPPER);
        }
    }
    out
}

/// `text` as one part of a URL: a path's segment, a query's name or value, a form's value.
pub fn url_part(text: &str) -> String {
    percent(text, unreserved)
}

/// The bytes of a percent-encoded text. What is no escape of two digits stays as written.
pub fn unpercent(text: &str) -> Vec<u8> {
    unescaped(text, |out| {
        out.push(b'%');
        Some(())
    })
    .unwrap_or_default()
}

/// The same, where a `%` that starts no escape is refused (`None`), as is what is not UTF-8.
pub fn unpercent_strict(text: &str) -> Option<String> {
    String::from_utf8(unescaped(text, |_| None)?).ok()
}

fn unescaped(text: &str, broken: impl Fn(&mut Vec<u8>) -> Option<()>) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&b, after)) = rest.split_first() {
        rest = after;
        if b != b'%' {
            out.push(b);
        } else if let Some((&[high, low], after)) = rest.split_first_chunk::<2>()
            && let Some(byte) = of_digits(high, low)
        {
            out.push(byte);
            rest = after;
        } else {
            broken(&mut out)?;
        }
    }
    Some(out)
}

const LOWER: &[u8; 16] = b"0123456789abcdef";
const UPPER: &[u8; 16] = b"0123456789ABCDEF";

fn push_hex(out: &mut String, b: u8, digits: &[u8; 16]) {
    for half in [b >> 4, b & 15] {
        out.push(char::from(digits.get(usize::from(half)).copied().unwrap_or(b'0')));
    }
}

fn of_digits(high: u8, low: u8) -> Option<u8> {
    let digit = |b: u8| u8::try_from(char::from(b).to_digit(16)?).ok();
    Some((digit(high)? << 4) | digit(low)?)
}

/// `bytes` in hexadecimal, in lower case.
pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for b in bytes {
        push_hex(&mut out, *b, LOWER);
    }
    out
}

/// The bytes of a hexadecimal text, in either case; `None` for any other text.
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    pairs.iter().map(|[high, low]| of_digits(*high, *low)).collect()
}

/// Whether `text` is `digits` hexadecimal digits in lower case, as [`hex`] writes them: a name or a
/// token this program drew.
pub fn is_hex(text: &str, digits: usize) -> bool {
    text.len() == digits && text.bytes().all(|b| LOWER.contains(&b))
}

/// `bytes` in base64, padded (RFC 4648 §4).
pub fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3).saturating_mul(4));
    for three in bytes.chunks(3) {
        let at = |i: usize| u32::from(three.get(i).copied().unwrap_or(0));
        let n = (at(0) << 16) | (at(1) << 8) | at(2);
        for (i, shift) in [18u32, 12, 6, 0].into_iter().enumerate() {
            out.push(if i <= three.len() {
                char::from(LETTERS.get((n >> shift & 63) as usize).copied().unwrap_or(b'A'))
            } else {
                '='
            });
        }
    }
    out
}

/// The bytes of a base64 text, of either alphabet (RFC 4648 §4 and §5), padded or not, blanks
/// left out; `None` for any other character, or for anything after the padding.
pub fn unbase64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3 + 3);
    let (mut held, mut bits, mut padded) = (0u32, 0u32, false);
    for c in text.bytes() {
        let v = match c {
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            b'=' => {
                padded = true;
                continue;
            }
            _ if padded => return None,
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        held = (held << 6 | u32::from(v)) & 0xFF_FFFF;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits & 0xFF) as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_percent_sign_is_an_escape_before_two_digits_alone() {
        assert_eq!(url_part("a b/é~"), "a%20b%2F%C3%A9~");
        assert_eq!(unpercent(&url_part("50 % d'été")), "50 % d'été".as_bytes());
        // `+5` is a number for the standard library, and no escape
        for broken in ["%", "%4", "%+5", "%é", "%zz"] {
            assert_eq!(unpercent(broken), broken.as_bytes(), "{broken}");
            assert_eq!(unpercent_strict(broken), None, "{broken}");
        }
        assert_eq!(unpercent_strict("%C3%A9%2f").as_deref(), Some("é/"));
        // half a letter
        assert_eq!(unpercent_strict("%C3"), None);
        // a letter outside ASCII is encoded whatever is kept
        assert_eq!(percent("é", |_| true), "%C3%A9");
    }

    #[test]
    fn bytes_come_back_from_hexadecimal_and_base64() {
        let all: Vec<u8> = (0..=255).collect();
        for n in [0, 1, 2, 3, 4, 255, 256] {
            let b = all.get(..n).unwrap();
            assert_eq!(unhex(&hex(b)).as_deref(), Some(b));
            assert_eq!(unhex(&hex(b).to_uppercase()).as_deref(), Some(b));
            let text = base64(b);
            assert_eq!(unbase64(&text).as_deref(), Some(b));
            let url = text.replace('+', "-").replace('/', "_");
            assert_eq!(unbase64(url.trim_end_matches('=')).as_deref(), Some(b));
        }
        assert!(unhex("abc").is_none() && unhex("+5").is_none());
        // RFC 4648 §10
        for (bytes, text) in [
            (&b""[..], ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"fooba", "Zm9vYmE="),
            (b"foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(bytes), text);
        }
        assert_eq!(unbase64("Zm9v\r\n YmE=\n").as_deref(), Some(&b"fooba"[..]));
        assert!(unbase64("Zg==Zg==").is_none() && unbase64("Zm9!").is_none() && unbase64("é").is_none());
    }
}
