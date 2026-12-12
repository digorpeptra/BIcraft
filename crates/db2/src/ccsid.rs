//! Character data of a Db2 server by its coded character set identifier (CCSID): UTF-8 (1208),
//! UTF-16 big-endian (1200, 13488, 17584) and little-endian (1202), ASCII (367), ISO 8859-1
//! (819), Windows-1252 (1252), and the printable ASCII characters of the EBCDIC code pages 37 and
//! 500, which DDM's own character parameters use until the Unicode manager (`UNICODEMGR` 1208)
//! is agreed (DRDA Volume 3, *DDM*: character parameters default to CCSID 500). Other CCSIDs and
//! other EBCDIC characters are refused with their number, never guessed.
//!
//! Role: convert text

/// UTF-8.
pub const UTF8: u16 = 1208;
/// UTF-16 big-endian (Db2's graphic data).
pub const UTF16: u16 = 1200;

/// The printable ASCII characters of EBCDIC code page 500, by ASCII code (0x20 to 0x7E).
const EBCDIC500: [u8; 95] = [
    0x40, 0x4F, 0x7F, 0x7B, 0x5B, 0x6C, 0x50, 0x7D, 0x4D, 0x5D, 0x5C, 0x4E, 0x6B, 0x60, 0x4B,
    0x61, // ' ' to '/'
    0xF0, 0xF1, 0xF2, 0xF3, 0xF4, 0xF5, 0xF6, 0xF7, 0xF8, 0xF9, // '0' to '9'
    0x7A, 0x5E, 0x4C, 0x7E, 0x6E, 0x6F, 0x7C, // ':' to '@'
    0xC1, 0xC2, 0xC3, 0xC4, 0xC5, 0xC6, 0xC7, 0xC8, 0xC9, 0xD1, 0xD2, 0xD3, 0xD4, 0xD5, 0xD6, 0xD7, 0xD8,
    0xD9, 0xE2, 0xE3, 0xE4, 0xE5, 0xE6, 0xE7, 0xE8, 0xE9, // 'A' to 'Z'
    0x4A, 0xE0, 0x5A, 0x5F, 0x6D, 0x79, // '[' to '`'
    0x81, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x91, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98,
    0x99, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7, 0xA8, 0xA9, // 'a' to 'z'
    0xC0, 0xBB, 0xD0, 0xA1, // '{' to '~'
];

/// The code page 37 bytes that differ from code page 500 among the printable ASCII characters.
const EBCDIC37_DIFF: [(char, u8); 5] = [('!', 0x5A), ('[', 0xBA), (']', 0xBB), ('^', 0xB0), ('|', 0x4F)];

/// The EBCDIC byte of `c` in code page 500 (`cp37`: 37), for printable ASCII characters.
fn to_ebcdic(c: char, cp37: bool) -> Option<u8> {
    if cp37 && let Some((_, b)) = EBCDIC37_DIFF.iter().find(|(x, _)| *x == c) {
        return Some(*b);
    }
    let i = u32::from(c).checked_sub(0x20)?;
    EBCDIC500.get(usize::try_from(i).ok()?).copied()
}

fn from_ebcdic(b: u8, cp37: bool) -> Option<char> {
    if cp37 {
        if let Some((c, _)) = EBCDIC37_DIFF.iter().find(|(_, x)| *x == b) {
            return Some(*c);
        }
        // the code page 500 bytes whose characters code page 37 places elsewhere
        if matches!(b, 0x4A | 0x5A | 0x5F | 0x4F) {
            return None;
        }
    }
    let i = EBCDIC500.iter().position(|x| *x == b)?;
    char::from_u32(u32::try_from(i).ok()? + 0x20)
}

/// `text` in EBCDIC code page 500 (DDM's default for its character parameters): printable ASCII
/// characters only.
pub fn ebcdic(text: &str) -> Result<Vec<u8>, String> {
    text.chars()
        .map(|c| {
            to_ebcdic(c, false).ok_or_else(|| {
                format!(
                    "the character `{}` cannot be sent before the server agrees on Unicode",
                    c.escape_debug()
                )
            })
        })
        .collect()
}

/// The text of DDM character bytes whose encoding is unsure (the server's names before or
/// after the Unicode agreement): ASCII when every byte is below 0x80 (EBCDIC letters and digits
/// are above it), else EBCDIC code page 500, an unknown byte shown as `?`.
pub fn ddm_text(b: &[u8]) -> String {
    if b.iter().all(|x| *x < 0x80) {
        return String::from_utf8_lossy(b).into_owned();
    }
    b.iter().map(|x| from_ebcdic(*x, false).unwrap_or('?')).collect()
}

/// Windows-1252's characters for 0x80 to 0x9F (the bytes it leaves undefined keep their C1
/// control, as Windows maps them).
const CP1252_HIGH: [char; 32] = [
    '\u{20AC}', '\u{81}', '\u{201A}', '\u{192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}', '\u{2C6}',
    '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8D}', '\u{17D}', '\u{8F}', '\u{90}', '\u{2018}',
    '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}', '\u{2DC}', '\u{2122}', '\u{161}',
    '\u{203A}', '\u{153}', '\u{9D}', '\u{17E}', '\u{178}',
];

fn utf16(b: &[u8], big: bool) -> Result<String, String> {
    if !b.len().is_multiple_of(2) {
        return Err("UTF-16 text of an odd number of bytes".into());
    }
    let units = b.as_chunks::<2>().0.iter().map(|pair| {
        if big {
            u16::from_be_bytes(*pair)
        } else {
            u16::from_le_bytes(*pair)
        }
    });
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .map_err(|_| "UTF-16 text with an unpaired surrogate".to_string())
}

/// The text of `b`, encoded in `ccsid`.
pub fn decode(ccsid: u16, b: &[u8]) -> Result<String, String> {
    match ccsid {
        UTF8 | 1209 => std::str::from_utf8(b)
            .map(str::to_string)
            .map_err(|_| "text that is not UTF-8 (CCSID 1208)".to_string()),
        UTF16 | 13488 | 17584 => utf16(b, true),
        1202 => utf16(b, false),
        367 => {
            if b.iter().all(u8::is_ascii) {
                Ok(String::from_utf8_lossy(b).into_owned())
            } else {
                Err("text that is not ASCII (CCSID 367)".into())
            }
        }
        819 => Ok(b.iter().map(|x| char::from(*x)).collect()),
        1252 => Ok(b
            .iter()
            .map(|x| match x {
                0x80..=0x9F => CP1252_HIGH
                    .get(usize::from(x - 0x80))
                    .copied()
                    .unwrap_or('\u{FFFD}'),
                _ => char::from(*x),
            })
            .collect()),
        37 | 500 => b
            .iter()
            .map(|x| {
                from_ebcdic(*x, ccsid == 37).ok_or_else(|| {
                    format!("the EBCDIC byte 0x{x:02X} of CCSID {ccsid}, which bicraft does not map yet")
                })
            })
            .collect(),
        _ => Err(format!("text in CCSID {ccsid}, which bicraft does not read")),
    }
}

/// Whether bicraft reads text of `ccsid`.
pub fn known(ccsid: u16) -> bool {
    matches!(
        ccsid,
        UTF8 | 1209 | UTF16 | 13488 | 17584 | 1202 | 367 | 819 | 1252 | 37 | 500
    )
}

/// `text` encoded in `ccsid` (the server's code pages for the text it reads from bicraft are
/// asked for as UTF-8; the fake server writes its answers with this).
pub fn encode(ccsid: u16, text: &str) -> Result<Vec<u8>, String> {
    match ccsid {
        UTF8 | 1209 => Ok(text.as_bytes().to_vec()),
        UTF16 | 13488 | 17584 => Ok(text.encode_utf16().flat_map(u16::to_be_bytes).collect()),
        1202 => Ok(text.encode_utf16().flat_map(u16::to_le_bytes).collect()),
        367 | 819 | 1252 => text
            .chars()
            .map(|c| u8::try_from(u32::from(c)).map_err(|_| format!("`{c}` is not in CCSID {ccsid}")))
            .collect(),
        37 | 500 => text
            .chars()
            .map(|c| to_ebcdic(c, ccsid == 37).ok_or_else(|| format!("`{c}` is not mapped in CCSID {ccsid}")))
            .collect(),
        _ => Err(format!("CCSID {ccsid} is not written by bicraft")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_pages_round_trip() {
        let ascii: String = (0x20u8..0x7F).map(char::from).collect();
        for cp in [500u16, 37] {
            let e = encode(cp, &ascii).unwrap();
            // a bijection over the printable characters
            let mut sorted = e.clone();
            sorted.sort_unstable();
            sorted.dedup();
            assert_eq!(sorted.len(), 95, "CCSID {cp}");
            assert_eq!(decode(cp, &e).unwrap(), ascii, "CCSID {cp}");
        }
        assert_eq!(
            ebcdic("QDB2/LINUX").unwrap(),
            [0xD8, 0xC4, 0xC2, 0xF2, 0x61, 0xD3, 0xC9, 0xD5, 0xE4, 0xE7]
        );
        assert!(ebcdic("é").is_err());
        assert_eq!(ddm_text(&ebcdic("SQL11055").unwrap()), "SQL11055");
        assert_eq!(ddm_text(b"SQL11055"), "SQL11055");
        assert_eq!(decode(1252, &[0x80, 0x41, 0xE9]).unwrap(), "€Aé");
        assert_eq!(decode(819, &[0xE9]).unwrap(), "é");
        assert_eq!(decode(UTF16, &encode(UTF16, "a€😀").unwrap()).unwrap(), "a€😀");
        assert!(decode(UTF8, &[0xFF]).is_err() && decode(UTF16, &[0, 0x61, 0]).is_err());
        assert!(decode(37, &[0x00]).is_err() && decode(930, b"x").is_err());
    }
}
