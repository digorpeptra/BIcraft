//! The predefined CMaps of Chinese, Japanese and Korean (ISO 32000-1 §9.7.5.2, table 118), by what their names
//! say: the character set their codes are of, which `codepage` and UTF-16 read, and the character numbers
//! (CIDs) of their one-byte codes, for the widths. No table of Adobe's is in here: the number of a two-byte
//! code stays unknown, so it takes the font's own width of a full character.
//!
//! Role: parse font

use crate::codepage;

/// How a code is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Set {
    /// UTF-16, big end first.
    Utf16,
    /// A code page of several bytes.
    Page(i64),
    /// The same, of the rows its national standard fills: the makers of computers put other characters in
    /// the rest.
    Rows(i64),
    /// A row and a cell of JIS X 0208: EUC-JP without its high bits.
    Jis,
}

/// A predefined CMap.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Predefined {
    set: Set,
    spaces: &'static [(&'static [u8], &'static [u8])],
    /// The CID of the first code of each run of one-character codes.
    runs: &'static [(u32, u32, u32)],
    pub(crate) vertical: bool,
}

type Spaces = &'static [(&'static [u8], &'static [u8])];
type Runs = &'static [(u32, u32, u32)];

const UCS2: Spaces = &[(&[0, 0], &[0xff, 0xff])];
const UTF16: Spaces = &[
    (&[0, 0], &[0xd7, 0xff]),
    (&[0xd8, 0, 0xdc, 0], &[0xdb, 0xff, 0xdf, 0xff]),
    (&[0xe0, 0], &[0xff, 0xff]),
];
const SJIS: Spaces = &[
    (&[0], &[0x80]),
    (&[0x81, 0x40], &[0x9f, 0xfc]),
    (&[0xa0], &[0xdf]),
    (&[0xe0, 0x40], &[0xfc, 0xfc]),
    (&[0xfd], &[0xff]),
];
const EUC_JP: Spaces = &[
    (&[0], &[0x80]),
    (&[0x8e, 0xa0], &[0x8e, 0xdf]),
    (&[0xa1, 0xa1], &[0xfe, 0xfe]),
];
const EUC: Spaces = &[(&[0], &[0x80]), (&[0xa1, 0xa1], &[0xfe, 0xfe])];
const WIDE: Spaces = &[(&[0], &[0x80]), (&[0x81, 0x40], &[0xfe, 0xfe])];
const GB18030: Spaces = &[
    (&[0], &[0x80]),
    (&[0x81, 0x30, 0x81, 0x30], &[0xfe, 0x39, 0xfe, 0x39]),
    (&[0x81, 0x40], &[0xfe, 0xfe]),
];

// Where Adobe's open CMap resources (BSD-3-Clause) put the one-byte codes of each CMap.
const PROPORTIONAL: Runs = &[(0x20, 0x7e, 1)];
const SJIS_HALF: Runs = &[(0x20, 0x7d, 231), (0x7e, 0x7e, 631), (0xa0, 0xdf, 326)];
const SJIS_PROPORTIONAL: Runs = &[(0x20, 0x7e, 1), (0xa0, 0xdf, 326)];
const EUC_JP_HALF: Runs = &[(0x20, 0x7e, 231), (0x8ea0, 0x8edf, 326)];
const UNI_JAPAN: Runs = &[(0x20, 0x5b, 1), (0x5c, 0x5c, 97), (0x5d, 0x7e, 62)];
const UNI_JAPAN_16: Runs = &[
    (0x20, 0x5b, 1),
    (0x5c, 0x5c, 97),
    (0x5d, 0x7b, 62),
    (0x7c, 0x7c, 99),
    (0x7d, 0x7d, 94),
    (0x7e, 0x7e, 100),
];
const UNI_JAPAN_HALF: Runs = &[(0x20, 0x5b, 231), (0x5c, 0x5c, 8719), (0x5d, 0x7e, 292)];
const CHINA_HALF: Runs = &[(0x20, 0x20, 7716), (0x21, 0x7e, 814)];
const TAIWAN_HALF: Runs = &[(0x20, 0x7e, 13648)];
const KOREA_HALF: Runs = &[(0x20, 0x7e, 8094)];

/// The CMap named `name`, `None` for a name BIcraft reads no character set of (`CNS-EUC-H`, `KSC-Johab-H`).
pub(crate) fn predefined(name: &[u8]) -> Option<Predefined> {
    let name = std::str::from_utf8(name).ok()?;
    let (stem, vertical) = match name {
        "H" | "V" => ("", name == "V"),
        _ => match name.strip_suffix("-V") {
            Some(stem) => (stem, true),
            None => (name.strip_suffix("-H")?, false),
        },
    };
    let (set, spaces, runs): (Set, Spaces, Runs) = match stem {
        "" => (Set::Jis, &[(&[0x21, 0x21], &[0x7e, 0x7e])], &[]),
        "EUC" => (Set::Page(51932), EUC_JP, EUC_JP_HALF),
        "90ms-RKSJ" => (Set::Page(932), SJIS, SJIS_HALF),
        "RKSJ" | "Add-RKSJ" | "Ext-RKSJ" => (Set::Rows(932), SJIS, &[(0x20, 0x7e, 231), (0xa0, 0xdf, 326)]),
        "90msp-RKSJ" => (Set::Page(932), SJIS, SJIS_PROPORTIONAL),
        "90pv-RKSJ" | "83pv-RKSJ" => (Set::Rows(932), SJIS, SJIS_PROPORTIONAL),
        "GB-EUC" => (Set::Page(936), EUC, CHINA_HALF),
        "GBpc-EUC" => (Set::Page(936), EUC, PROPORTIONAL),
        "GBK-EUC" => (Set::Page(936), WIDE, CHINA_HALF),
        "GBKp-EUC" => (Set::Page(936), WIDE, PROPORTIONAL),
        "GBK2K" => (Set::Page(54936), GB18030, PROPORTIONAL),
        "ETen-B5" => (Set::Page(950), WIDE, TAIWAN_HALF),
        "B5pc" | "ETenms-B5" | "HKscs-B5" => (Set::Page(950), WIDE, PROPORTIONAL),
        "KSC-EUC" => (Set::Page(949), EUC, KOREA_HALF),
        "KSCms-UHC-HW" => (Set::Page(949), WIDE, KOREA_HALF),
        "KSCms-UHC" => (Set::Page(949), WIDE, PROPORTIONAL),
        "KSCpc-EUC" => (Set::Rows(949), WIDE, PROPORTIONAL),
        "UniJIS-UCS2" => (Set::Utf16, UCS2, UNI_JAPAN),
        "UniJIS-UCS2-HW" => (Set::Utf16, UCS2, UNI_JAPAN_HALF),
        "UniJIS-UTF16" | "UniJIS2004-UTF16" => (Set::Utf16, UTF16, UNI_JAPAN_16),
        "UniGB-UCS2" | "UniCNS-UCS2" | "UniKS-UCS2" => (Set::Utf16, UCS2, PROPORTIONAL),
        "UniGB-UTF16" | "UniCNS-UTF16" | "UniKS-UTF16" => (Set::Utf16, UTF16, PROPORTIONAL),
        _ => return None,
    };
    Some(Predefined {
        set,
        spaces,
        runs,
        vertical,
    })
}

impl Predefined {
    pub(crate) fn codespace(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        self.spaces
            .iter()
            .map(|(lo, hi)| (lo.to_vec(), hi.to_vec()))
            .collect()
    }

    /// The CID of a code, where it is known.
    pub(crate) fn cid(&self, code: u32) -> Option<u32> {
        let (from, _, cid) = self
            .runs
            .iter()
            .find(|(from, to, _)| (*from..=*to).contains(&code))?;
        cid.checked_add(code.checked_sub(*from)?)
    }

    /// The character of a code.
    pub(crate) fn text(&self, code: u32) -> Option<String> {
        let bytes = code.to_be_bytes();
        let used = match (self.set, code) {
            (Set::Utf16, 0..=0xffff) => 2,
            (_, 0..=0xff) => 1,
            (_, 0..=0xffff) => 2,
            _ => 4,
        };
        let bytes = bytes.get(4 - used..)?;
        let text = match self.set {
            Set::Utf16 => {
                let units = bytes.as_chunks::<2>().0.iter().map(|c| u16::from_be_bytes(*c));
                char::decode_utf16(units).collect::<Result<String, _>>().ok()?
            }
            Set::Rows(932) if matches!(code, 0x8540..=0x889e | 0xeb40..) => return None,
            Set::Rows(949) if code > 0xff && code & 0xff < 0xa1 => return None,
            Set::Page(page) | Set::Rows(page) => codepage::decode(bytes, page)?,
            Set::Jis => {
                let high: Vec<u8> = bytes.iter().map(|b| b | 0x80).collect();
                codepage::decode(&high, 51932)?
            }
        };
        let drawn = |c: char| {
            c != char::REPLACEMENT_CHARACTER && !c.is_control() && !matches!(c, '\u{e000}'..='\u{f8ff}')
        };
        (!text.is_empty() && text.chars().all(drawn)).then_some(text)
    }
}
