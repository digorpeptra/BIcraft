//! The encodings of the two standard fonts that hold no Latin text, `Symbol` and `ZapfDingbats`
//! (ISO 32000-1 Annex D.5, D.6), and the glyph names of the first, which other fonts'
//! `Differences` use for Greek letters and signs. The codes come from ReportLab's tables (BSD),
//! the characters from the Adobe Glyph List (BSD-3-Clause); where that list gives a private
//! character (bracket pieces, the serif and sans forms of ®, © and ™), Unicode's own is used.
//!
//! Role: parse font

/// The character of `code` in the `Symbol` font (none for 0x60, a piece of a drawn root sign).
pub(crate) fn symbol(code: u8) -> Option<char> {
    SYMBOL.iter().find(|(c, _, _)| *c == code).map(|(_, _, ch)| *ch)
}

/// The character a glyph name of the `Symbol` font stands for.
pub(crate) fn symbol_name(name: &str) -> Option<char> {
    SYMBOL.iter().find(|(_, n, _)| *n == name).map(|(_, _, ch)| *ch)
}

/// The character of `code` in the `ZapfDingbats` font. Unicode's Dingbats block keeps the font's
/// order, less the signs it already had elsewhere.
pub(crate) fn dingbat(code: u8) -> Option<char> {
    if let Some((_, ch)) = DINGBATS_ELSEWHERE.iter().find(|(c, _)| *c == code) {
        return Some(*ch);
    }
    let c = u32::from(code);
    match code {
        0x20 => Some(' '),
        0x21..=0x7e => char::from_u32(0x2700 + (c - 0x20)),
        0x80..=0x8d => char::from_u32(0x2768 + (c - 0x80)),
        0xa1..=0xef | 0xf1..=0xfe => char::from_u32(0x2761 + (c - 0xa1)),
        _ => None,
    }
}

/// `ZapfDingbats` codes whose character is outside the order of Unicode's Dingbats block.
const DINGBATS_ELSEWHERE: &[(u8, char)] = &[
    (0x25, '\u{260e}'),
    (0x2a, '\u{261b}'),
    (0x2b, '\u{261e}'),
    (0x48, '\u{2605}'),
    (0x6c, '\u{25cf}'),
    (0x6e, '\u{25a0}'),
    (0x73, '\u{25b2}'),
    (0x74, '\u{25bc}'),
    (0x75, '\u{25c6}'),
    (0x77, '\u{25d7}'),
    (0xa8, '\u{2663}'),
    (0xa9, '\u{2666}'),
    (0xaa, '\u{2665}'),
    (0xab, '\u{2660}'),
    (0xac, '\u{2460}'),
    (0xad, '\u{2461}'),
    (0xae, '\u{2462}'),
    (0xaf, '\u{2463}'),
    (0xb0, '\u{2464}'),
    (0xb1, '\u{2465}'),
    (0xb2, '\u{2466}'),
    (0xb3, '\u{2467}'),
    (0xb4, '\u{2468}'),
    (0xb5, '\u{2469}'),
    (0xd5, '\u{2192}'),
    (0xd6, '\u{2194}'),
    (0xd7, '\u{2195}'),
];

/// The `Symbol` font: code, glyph name, character.
const SYMBOL: &[(u8, &str, char)] = &[
    (0x20, "space", ' '),
    (0x21, "exclam", '!'),
    (0x22, "universal", '∀'),
    (0x23, "numbersign", '#'),
    (0x24, "existential", '∃'),
    (0x25, "percent", '%'),
    (0x26, "ampersand", '&'),
    (0x27, "suchthat", '∋'),
    (0x28, "parenleft", '('),
    (0x29, "parenright", ')'),
    (0x2a, "asteriskmath", '∗'),
    (0x2b, "plus", '+'),
    (0x2c, "comma", ','),
    (0x2d, "minus", '−'),
    (0x2e, "period", '.'),
    (0x2f, "slash", '/'),
    (0x30, "zero", '0'),
    (0x31, "one", '1'),
    (0x32, "two", '2'),
    (0x33, "three", '3'),
    (0x34, "four", '4'),
    (0x35, "five", '5'),
    (0x36, "six", '6'),
    (0x37, "seven", '7'),
    (0x38, "eight", '8'),
    (0x39, "nine", '9'),
    (0x3a, "colon", ':'),
    (0x3b, "semicolon", ';'),
    (0x3c, "less", '<'),
    (0x3d, "equal", '='),
    (0x3e, "greater", '>'),
    (0x3f, "question", '?'),
    (0x40, "congruent", '≅'),
    (0x41, "Alpha", 'Α'),
    (0x42, "Beta", 'Β'),
    (0x43, "Chi", 'Χ'),
    (0x44, "Delta", 'Δ'),
    (0x45, "Epsilon", 'Ε'),
    (0x46, "Phi", 'Φ'),
    (0x47, "Gamma", 'Γ'),
    (0x48, "Eta", 'Η'),
    (0x49, "Iota", 'Ι'),
    (0x4a, "theta1", 'ϑ'),
    (0x4b, "Kappa", 'Κ'),
    (0x4c, "Lambda", 'Λ'),
    (0x4d, "Mu", 'Μ'),
    (0x4e, "Nu", 'Ν'),
    (0x4f, "Omicron", 'Ο'),
    (0x50, "Pi", 'Π'),
    (0x51, "Theta", 'Θ'),
    (0x52, "Rho", 'Ρ'),
    (0x53, "Sigma", 'Σ'),
    (0x54, "Tau", 'Τ'),
    (0x55, "Upsilon", 'Υ'),
    (0x56, "sigma1", 'ς'),
    (0x57, "Omega", 'Ω'),
    (0x58, "Xi", 'Ξ'),
    (0x59, "Psi", 'Ψ'),
    (0x5a, "Zeta", 'Ζ'),
    (0x5b, "bracketleft", '['),
    (0x5c, "therefore", '∴'),
    (0x5d, "bracketright", ']'),
    (0x5e, "perpendicular", '⊥'),
    (0x5f, "underscore", '_'),
    (0x61, "alpha", 'α'),
    (0x62, "beta", 'β'),
    (0x63, "chi", 'χ'),
    (0x64, "delta", 'δ'),
    (0x65, "epsilon", 'ε'),
    (0x66, "phi", 'φ'),
    (0x67, "gamma", 'γ'),
    (0x68, "eta", 'η'),
    (0x69, "iota", 'ι'),
    (0x6a, "phi1", 'ϕ'),
    (0x6b, "kappa", 'κ'),
    (0x6c, "lambda", 'λ'),
    (0x6d, "mu", 'μ'),
    (0x6e, "nu", 'ν'),
    (0x6f, "omicron", 'ο'),
    (0x70, "pi", 'π'),
    (0x71, "theta", 'θ'),
    (0x72, "rho", 'ρ'),
    (0x73, "sigma", 'σ'),
    (0x74, "tau", 'τ'),
    (0x75, "upsilon", 'υ'),
    (0x76, "omega1", 'ϖ'),
    (0x77, "omega", 'ω'),
    (0x78, "xi", 'ξ'),
    (0x79, "psi", 'ψ'),
    (0x7a, "zeta", 'ζ'),
    (0x7b, "braceleft", '{'),
    (0x7c, "bar", '|'),
    (0x7d, "braceright", '}'),
    (0x7e, "similar", '∼'),
    (0xa0, "Euro", '€'),
    (0xa1, "Upsilon1", 'ϒ'),
    (0xa2, "minute", '′'),
    (0xa3, "lessequal", '≤'),
    (0xa4, "fraction", '⁄'),
    (0xa5, "infinity", '∞'),
    (0xa6, "florin", 'ƒ'),
    (0xa7, "club", '\u{2663}'),
    (0xa8, "diamond", '\u{2666}'),
    (0xa9, "heart", '\u{2665}'),
    (0xaa, "spade", '\u{2660}'),
    (0xab, "arrowboth", '↔'),
    (0xac, "arrowleft", '←'),
    (0xad, "arrowup", '↑'),
    (0xae, "arrowright", '→'),
    (0xaf, "arrowdown", '↓'),
    (0xb0, "degree", '°'),
    (0xb1, "plusminus", '±'),
    (0xb2, "second", '″'),
    (0xb3, "greaterequal", '≥'),
    (0xb4, "multiply", '×'),
    (0xb5, "proportional", '∝'),
    (0xb6, "partialdiff", '∂'),
    (0xb7, "bullet", '•'),
    (0xb8, "divide", '÷'),
    (0xb9, "notequal", '≠'),
    (0xba, "equivalence", '≡'),
    (0xbb, "approxequal", '≈'),
    (0xbc, "ellipsis", '…'),
    (0xbd, "arrowvertex", '\u{23d0}'),
    (0xbe, "arrowhorizex", '\u{23af}'),
    (0xbf, "carriagereturn", '↵'),
    (0xc0, "aleph", 'ℵ'),
    (0xc1, "Ifraktur", 'ℑ'),
    (0xc2, "Rfraktur", 'ℜ'),
    (0xc3, "weierstrass", '℘'),
    (0xc4, "circlemultiply", '⊗'),
    (0xc5, "circleplus", '⊕'),
    (0xc6, "emptyset", '∅'),
    (0xc7, "intersection", '∩'),
    (0xc8, "union", '∪'),
    (0xc9, "propersuperset", '⊃'),
    (0xca, "reflexsuperset", '⊇'),
    (0xcb, "notsubset", '⊄'),
    (0xcc, "propersubset", '⊂'),
    (0xcd, "reflexsubset", '⊆'),
    (0xce, "element", '∈'),
    (0xcf, "notelement", '∉'),
    (0xd0, "angle", '∠'),
    (0xd1, "gradient", '∇'),
    (0xd2, "registerserif", '®'),
    (0xd3, "copyrightserif", '©'),
    (0xd4, "trademarkserif", '™'),
    (0xd5, "product", '∏'),
    (0xd6, "radical", '√'),
    (0xd7, "dotmath", '⋅'),
    (0xd8, "logicalnot", '¬'),
    (0xd9, "logicaland", '∧'),
    (0xda, "logicalor", '∨'),
    (0xdb, "arrowdblboth", '⇔'),
    (0xdc, "arrowdblleft", '⇐'),
    (0xdd, "arrowdblup", '⇑'),
    (0xde, "arrowdblright", '⇒'),
    (0xdf, "arrowdbldown", '⇓'),
    (0xe0, "lozenge", '\u{25ca}'),
    (0xe1, "angleleft", '\u{2329}'),
    (0xe2, "registersans", '®'),
    (0xe3, "copyrightsans", '©'),
    (0xe4, "trademarksans", '™'),
    (0xe5, "summation", '∑'),
    (0xe6, "parenlefttp", '\u{239b}'),
    (0xe7, "parenleftex", '\u{239c}'),
    (0xe8, "parenleftbt", '\u{239d}'),
    (0xe9, "bracketlefttp", '\u{23a1}'),
    (0xea, "bracketleftex", '\u{23a2}'),
    (0xeb, "bracketleftbt", '\u{23a3}'),
    (0xec, "bracelefttp", '\u{23a7}'),
    (0xed, "braceleftmid", '\u{23a8}'),
    (0xee, "braceleftbt", '\u{23a9}'),
    (0xef, "braceex", '\u{23aa}'),
    (0xf1, "angleright", '\u{232a}'),
    (0xf2, "integral", '∫'),
    (0xf3, "integraltp", '\u{2320}'),
    (0xf4, "integralex", '\u{23ae}'),
    (0xf5, "integralbt", '\u{2321}'),
    (0xf6, "parenrighttp", '\u{239e}'),
    (0xf7, "parenrightex", '\u{239f}'),
    (0xf8, "parenrightbt", '\u{23a0}'),
    (0xf9, "bracketrighttp", '\u{23a4}'),
    (0xfa, "bracketrightex", '\u{23a5}'),
    (0xfb, "bracketrightbt", '\u{23a6}'),
    (0xfc, "bracerighttp", '\u{23ab}'),
    (0xfd, "bracerightmid", '\u{23ac}'),
    (0xfe, "bracerightbt", '\u{23ad}'),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbol_and_dingbats_follow_their_own_codes() {
        assert_eq!(symbol(b'a'), Some('α'));
        assert_eq!(symbol(b'S'), Some('Σ'));
        assert_eq!(symbol(0xb7), Some('\u{2022}'));
        assert_eq!(symbol(0x60), None);
        assert_eq!(symbol_name("Gamma"), Some('Γ'));
        // the tick and the cross of a check list, then signs Unicode has in other blocks
        assert_eq!(dingbat(b'4'), Some('\u{2714}'));
        assert_eq!(dingbat(b'8'), Some('\u{2718}'));
        assert_eq!(dingbat(b'n'), Some('\u{25a0}'));
        assert_eq!(dingbat(0xfe), Some('\u{27be}'));
        assert_eq!(dingbat(0xf0), None);
    }
}
