//! The simple fonts' standard encodings (`StandardEncoding`, `WinAnsiEncoding`,
//! `MacRomanEncoding`) and the Unicode values of the Latin glyph names, as ISO 32000-1 Annex D
//! lists the Latin character set; other glyph names read by the `Symbol` font's names, the
//! `uniXXXX`/`uXXXX` forms and the suffix and ligature rules of Adobe's public glyph naming
//! conventions.
//!
//! Role: parse font

use super::symbol;

/// A standard encoding: one a font can name, or the own encoding of a standard symbol font.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Base {
    Standard,
    WinAnsi,
    MacRoman,
    Symbol,
    ZapfDingbats,
}

impl Base {
    pub(crate) fn from_name(n: &[u8]) -> Option<Base> {
        match n {
            b"StandardEncoding" => Some(Base::Standard),
            b"WinAnsiEncoding" => Some(Base::WinAnsi),
            b"MacRomanEncoding" => Some(Base::MacRoman),
            _ => None,
        }
    }

    /// The character of `code` in this encoding.
    pub(crate) fn char(self, code: u8) -> Option<char> {
        match (self, code) {
            (Base::Symbol, _) => symbol::symbol(code),
            (Base::ZapfDingbats, _) => symbol::dingbat(code),
            (Base::Standard, 0x27) => Some('\u{2019}'),
            (Base::Standard, 0x60) => Some('\u{2018}'),
            (_, 0x20..=0x7e) => Some(char::from(code)),
            (Base::Standard, _) => STANDARD_HIGH.iter().find(|(c, _)| *c == code).map(|(_, ch)| *ch),
            (Base::WinAnsi, 0x80..=0x9f) => {
                let ch = WIN_SPECIALS
                    .chars()
                    .nth(usize::from(code - 0x80))
                    .filter(|c| *c != '\0');
                // codes Windows leaves unused map to the bullet (Annex D, note 5)
                Some(ch.unwrap_or('\u{2022}'))
            }
            (Base::WinAnsi, 0x7f) => Some('\u{2022}'),
            // Annex D: the space is also code 240 and the hyphen code 255 (octal)
            (Base::WinAnsi, 0xa0) => Some(' '),
            (Base::WinAnsi, 0xad) => Some('-'),
            (Base::WinAnsi, 0xa1..=0xff) => char::from_u32(u32::from(code)),
            (Base::MacRoman, 0x80..=0xff) => MAC_HIGH
                .chars()
                .nth(usize::from(code - 0x80))
                .filter(|c| *c != '\0'),
            _ => None,
        }
    }
}

/// `WinAnsiEncoding` codes 0x80–0x9F (`\0`: unused).
const WIN_SPECIALS: &str = "\u{20ac}\0\u{201a}\u{0192}\u{201e}\u{2026}\u{2020}\u{2021}\u{02c6}\u{2030}\u{0160}\u{2039}\u{0152}\0\u{017d}\0\
\0\u{2018}\u{2019}\u{201c}\u{201d}\u{2022}\u{2013}\u{2014}\u{02dc}\u{2122}\u{0161}\u{203a}\u{0153}\0\u{017e}\u{0178}";

/// `MacRomanEncoding` codes 0x80–0xFF (`\0`: not in the encoding).
const MAC_HIGH: &str = "ÄÅÇÉÑÖÜáàâäãåçéèêëíìîïñóòôöõúùûü†°¢£§•¶ß®©™´¨≠ÆØ∞±≤≥¥µ∂∑∏π∫ªºΩæø\
¿¡¬√ƒ≈∆«»… ÀÃÕŒœ–—“”‘’÷◊ÿŸ⁄¤‹›ﬁﬂ‡·‚„‰ÂÊÁËÈÍÎÏÌÓÔ\0ÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ";

/// `StandardEncoding` above 0x7E.
const STANDARD_HIGH: &[(u8, char)] = &[
    (0xa1, '¡'),
    (0xa2, '¢'),
    (0xa3, '£'),
    (0xa4, '\u{2044}'),
    (0xa5, '¥'),
    (0xa6, 'ƒ'),
    (0xa7, '§'),
    (0xa8, '¤'),
    (0xa9, '\''),
    (0xaa, '\u{201c}'),
    (0xab, '«'),
    (0xac, '\u{2039}'),
    (0xad, '\u{203a}'),
    (0xae, '\u{fb01}'),
    (0xaf, '\u{fb02}'),
    (0xb1, '\u{2013}'),
    (0xb2, '\u{2020}'),
    (0xb3, '\u{2021}'),
    (0xb4, '·'),
    (0xb6, '¶'),
    (0xb7, '\u{2022}'),
    (0xb8, '\u{201a}'),
    (0xb9, '\u{201e}'),
    (0xba, '\u{201d}'),
    (0xbb, '»'),
    (0xbc, '\u{2026}'),
    (0xbd, '\u{2030}'),
    (0xbf, '¿'),
    (0xc1, '`'),
    (0xc2, '´'),
    (0xc3, '\u{02c6}'),
    (0xc4, '\u{02dc}'),
    (0xc5, '¯'),
    (0xc6, '\u{02d8}'),
    (0xc7, '\u{02d9}'),
    (0xc8, '¨'),
    (0xca, '\u{02da}'),
    (0xcb, '¸'),
    (0xcd, '\u{02dd}'),
    (0xce, '\u{02db}'),
    (0xcf, '\u{02c7}'),
    (0xd0, '\u{2014}'),
    (0xe1, 'Æ'),
    (0xe3, 'ª'),
    (0xe8, 'Ł'),
    (0xe9, 'Ø'),
    (0xea, 'Œ'),
    (0xeb, 'º'),
    (0xf1, 'æ'),
    (0xf5, 'ı'),
    (0xf8, 'ł'),
    (0xf9, 'ø'),
    (0xfa, 'œ'),
    (0xfb, 'ß'),
];

/// Glyph names of the printable ASCII characters, 0x20–0x7E in order.
const ASCII_NAMES: [&str; 95] = [
    "space",
    "exclam",
    "quotedbl",
    "numbersign",
    "dollar",
    "percent",
    "ampersand",
    "quotesingle",
    "parenleft",
    "parenright",
    "asterisk",
    "plus",
    "comma",
    "hyphen",
    "period",
    "slash",
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "colon",
    "semicolon",
    "less",
    "equal",
    "greater",
    "question",
    "at",
    "A",
    "B",
    "C",
    "D",
    "E",
    "F",
    "G",
    "H",
    "I",
    "J",
    "K",
    "L",
    "M",
    "N",
    "O",
    "P",
    "Q",
    "R",
    "S",
    "T",
    "U",
    "V",
    "W",
    "X",
    "Y",
    "Z",
    "bracketleft",
    "backslash",
    "bracketright",
    "asciicircum",
    "underscore",
    "grave",
    "a",
    "b",
    "c",
    "d",
    "e",
    "f",
    "g",
    "h",
    "i",
    "j",
    "k",
    "l",
    "m",
    "n",
    "o",
    "p",
    "q",
    "r",
    "s",
    "t",
    "u",
    "v",
    "w",
    "x",
    "y",
    "z",
    "braceleft",
    "bar",
    "braceright",
    "asciitilde",
];

/// Glyph names of the Latin-1 characters, U+00A0–U+00FF in order.
const LATIN1_NAMES: [&str; 96] = [
    "nbspace",
    "exclamdown",
    "cent",
    "sterling",
    "currency",
    "yen",
    "brokenbar",
    "section",
    "dieresis",
    "copyright",
    "ordfeminine",
    "guillemotleft",
    "logicalnot",
    "sfthyphen",
    "registered",
    "macron",
    "degree",
    "plusminus",
    "twosuperior",
    "threesuperior",
    "acute",
    "mu",
    "paragraph",
    "periodcentered",
    "cedilla",
    "onesuperior",
    "ordmasculine",
    "guillemotright",
    "onequarter",
    "onehalf",
    "threequarters",
    "questiondown",
    "Agrave",
    "Aacute",
    "Acircumflex",
    "Atilde",
    "Adieresis",
    "Aring",
    "AE",
    "Ccedilla",
    "Egrave",
    "Eacute",
    "Ecircumflex",
    "Edieresis",
    "Igrave",
    "Iacute",
    "Icircumflex",
    "Idieresis",
    "Eth",
    "Ntilde",
    "Ograve",
    "Oacute",
    "Ocircumflex",
    "Otilde",
    "Odieresis",
    "multiply",
    "Oslash",
    "Ugrave",
    "Uacute",
    "Ucircumflex",
    "Udieresis",
    "Yacute",
    "Thorn",
    "germandbls",
    "agrave",
    "aacute",
    "acircumflex",
    "atilde",
    "adieresis",
    "aring",
    "ae",
    "ccedilla",
    "egrave",
    "eacute",
    "ecircumflex",
    "edieresis",
    "igrave",
    "iacute",
    "icircumflex",
    "idieresis",
    "eth",
    "ntilde",
    "ograve",
    "oacute",
    "ocircumflex",
    "otilde",
    "odieresis",
    "divide",
    "oslash",
    "ugrave",
    "uacute",
    "ucircumflex",
    "udieresis",
    "yacute",
    "thorn",
    "ydieresis",
];

/// The other glyph names of the standard encodings.
const OTHER_NAMES: &[(&str, char)] = &[
    ("quoteright", '\u{2019}'),
    ("quoteleft", '\u{2018}'),
    ("quotedblleft", '\u{201c}'),
    ("quotedblright", '\u{201d}'),
    ("quotesinglbase", '\u{201a}'),
    ("quotedblbase", '\u{201e}'),
    ("guilsinglleft", '\u{2039}'),
    ("guilsinglright", '\u{203a}'),
    ("endash", '\u{2013}'),
    ("emdash", '\u{2014}'),
    ("dagger", '\u{2020}'),
    ("daggerdbl", '\u{2021}'),
    ("bullet", '\u{2022}'),
    ("ellipsis", '\u{2026}'),
    ("perthousand", '\u{2030}'),
    ("fraction", '\u{2044}'),
    ("fi", '\u{fb01}'),
    ("fl", '\u{fb02}'),
    ("florin", '\u{0192}'),
    ("circumflex", '\u{02c6}'),
    ("tilde", '\u{02dc}'),
    ("breve", '\u{02d8}'),
    ("dotaccent", '\u{02d9}'),
    ("ring", '\u{02da}'),
    ("hungarumlaut", '\u{02dd}'),
    ("ogonek", '\u{02db}'),
    ("caron", '\u{02c7}'),
    ("Lslash", '\u{0141}'),
    ("lslash", '\u{0142}'),
    ("OE", '\u{0152}'),
    ("oe", '\u{0153}'),
    ("dotlessi", '\u{0131}'),
    ("Scaron", '\u{0160}'),
    ("scaron", '\u{0161}'),
    ("Zcaron", '\u{017d}'),
    ("zcaron", '\u{017e}'),
    ("Ydieresis", '\u{0178}'),
    ("trademark", '\u{2122}'),
    ("Euro", '\u{20ac}'),
    ("minus", '\u{2212}'),
    ("notequal", '\u{2260}'),
    ("infinity", '\u{221e}'),
    ("lessequal", '\u{2264}'),
    ("greaterequal", '\u{2265}'),
    ("partialdiff", '\u{2202}'),
    ("summation", '\u{2211}'),
    ("product", '\u{220f}'),
    ("pi", '\u{03c0}'),
    ("integral", '\u{222b}'),
    ("Omega", '\u{03a9}'),
    ("radical", '\u{221a}'),
    ("approxequal", '\u{2248}'),
    ("Delta", '\u{2206}'),
    ("lozenge", '\u{25ca}'),
    ("ff", '\u{fb00}'),
    ("ffi", '\u{fb03}'),
    ("ffl", '\u{fb04}'),
];

/// The text of a glyph name, `None` when it is not known.
pub(crate) fn glyph_text(name: &str) -> Option<String> {
    // a suffix after the first period is a variant of the same character
    let base = name.split('.').next().unwrap_or(name);
    if base.is_empty() {
        return None;
    }
    // components joined by underscores are a ligature of their characters
    if base.contains('_') {
        return base.split('_').map(single).collect::<Option<String>>();
    }
    single(base).map(String::from)
}

fn single(name: &str) -> Option<char> {
    if let Some(i) = ASCII_NAMES.iter().position(|n| *n == name) {
        return char::from_u32(0x20 + i as u32);
    }
    if let Some(i) = LATIN1_NAMES.iter().position(|n| *n == name) {
        return char::from_u32(0xa0 + i as u32);
    }
    if let Some((_, c)) = OTHER_NAMES.iter().find(|(n, _)| *n == name) {
        return Some(*c);
    }
    if let Some(c) = symbol::symbol_name(name) {
        return Some(c);
    }
    let hex = |s: &str| u32::from_str_radix(s, 16).ok().and_then(char::from_u32);
    if let Some(h) = name.strip_prefix("uni")
        && h.len() == 4
    {
        return hex(h);
    }
    if let Some(h) = name.strip_prefix('u')
        && (4..=6).contains(&h.len())
        && h.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return hex(h);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodings_differ_where_annex_d_says() {
        assert_eq!(Base::Standard.char(0x27), Some('\u{2019}'));
        assert_eq!(Base::WinAnsi.char(0x27), Some('\''));
        assert_eq!(Base::WinAnsi.char(0x80), Some('€'));
        assert_eq!(Base::WinAnsi.char(0xe9), Some('é'));
        assert_eq!(Base::MacRoman.char(0x8e), Some('é'));
        assert_eq!(Base::MacRoman.char(0xdb), Some('¤'));
        assert_eq!(Base::MacRoman.char(0xf0), None);
        assert_eq!(Base::Standard.char(0xe9), Some('Ø'));
        assert_eq!(Base::Standard.char(0x80), None);
        assert_eq!(MAC_HIGH.chars().count(), 128);
        assert_eq!(WIN_SPECIALS.chars().count(), 32);
        assert_eq!(Base::MacRoman.char(0xca), Some(' '));
        assert_eq!(Base::MacRoman.char(0xff), Some('ˇ'));
        assert_eq!(Base::WinAnsi.char(0x9f), Some('Ÿ'));
        assert_eq!(Base::WinAnsi.char(0x81), Some('\u{2022}'));
    }

    #[test]
    fn glyph_names_read_by_table_form_suffix_and_ligature() {
        assert_eq!(glyph_text("eacute").as_deref(), Some("é"));
        assert_eq!(glyph_text("uni20AC").as_deref(), Some("€"));
        assert_eq!(glyph_text("u1F600").as_deref(), Some("\u{1f600}"));
        assert_eq!(glyph_text("a.sc").as_deref(), Some("a"));
        assert_eq!(glyph_text("f_f_i").as_deref(), Some("ffi"));
        assert_eq!(glyph_text("ffi").as_deref(), Some("\u{fb03}"));
        assert_eq!(glyph_text("Sigma").as_deref(), Some("Σ"));
        assert_eq!(glyph_text("g123"), None);
    }
}
