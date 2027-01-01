//! What a TrueType or OpenType program says of its own glyphs, for a font the file gives no encoding or no
//! `ToUnicode` map: the glyph of each code (`cmap`, as ISO 32000-1 §9.6.6.4 has a symbolic font read) and the
//! character of each glyph (the Unicode subtables of `cmap`, else the names of `post`). Written from the
//! OpenType specification's pages of these two tables.
//!
//! Role: parse font

use std::collections::HashMap;

use super::encoding::glyph_text;

/// Most codes read of one subtable: every character of Unicode's basic plane, and as many again.
const MAX_CODES: usize = 1 << 17;

fn number(d: &[u8], at: usize, bytes: usize) -> Option<usize> {
    let b = d.get(at..at.checked_add(bytes)?)?;
    Some(b.iter().fold(0usize, |a, x| a.wrapping_shl(8) | usize::from(*x)))
}

/// The table `tag` of a font program.
pub(crate) fn table<'a>(d: &'a [u8], tag: &[u8]) -> Option<&'a [u8]> {
    // a collection: its first font
    let start = match d.starts_with(b"ttcf") {
        true => number(d, 12, 4)?,
        false => 0,
    };
    let tables = number(d, start.checked_add(4)?, 2)?;
    for i in 0..tables.min(256) {
        let at = start.checked_add(12 + 16 * i)?;
        if d.get(at..at.checked_add(4)?)? == tag {
            let from = number(d, at + 8, 4)?;
            let to = from.checked_add(number(d, at + 12, 4)?)?.min(d.len());
            return d.get(from..to);
        }
    }
    None
}

/// The codes and glyphs of the subtable at the start of `d`, those of glyph 0 (no such character) left out.
fn subtable(d: &[u8]) -> Option<Vec<(u32, u32)>> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    let mut put = |code: usize, glyph: usize| -> Option<()> {
        if glyph != 0 {
            out.push((u32::try_from(code).ok()?, u32::try_from(glyph).ok()?));
        }
        Some(())
    };
    match number(d, 0, 2)? {
        0 => {
            for code in 0..256 {
                put(code, number(d, 6 + code, 1)?)?;
            }
        }
        4 => {
            let segments = number(d, 6, 2)? / 2;
            let (ends, starts) = (14, 16 + 2 * segments);
            let (deltas, offsets) = (starts + 2 * segments, starts + 4 * segments);
            let mut read = 0usize;
            for i in 0..segments {
                let (end, start) = (number(d, ends + 2 * i, 2)?, number(d, starts + 2 * i, 2)?);
                let delta = number(d, deltas + 2 * i, 2)?;
                let offset = number(d, offsets + 2 * i, 2)?;
                for code in start..=end {
                    read += 1;
                    if read > MAX_CODES {
                        return None;
                    }
                    let glyph = match offset {
                        0 => code.wrapping_add(delta) & 0xffff,
                        // (an offset from its own place in the table; the last segment's may lead nowhere)
                        _ => match number(d, offsets + 2 * i + offset + 2 * (code - start), 2) {
                            None | Some(0) => 0,
                            Some(g) => g.wrapping_add(delta) & 0xffff,
                        },
                    };
                    if code != 0xffff {
                        put(code, glyph)?;
                    }
                }
            }
        }
        6 => {
            let first = number(d, 6, 2)?;
            for i in 0..number(d, 8, 2)? {
                put(first + i, number(d, 10 + 2 * i, 2)?)?;
            }
        }
        12 => {
            let mut read = 0usize;
            for i in 0..number(d, 12, 4)? {
                let at = 16usize.checked_add(i.checked_mul(12)?)?;
                let (start, end) = (number(d, at, 4)?, number(d, at + 4, 4)?);
                let glyph = number(d, at + 8, 4)?;
                read = read.checked_add(end.checked_sub(start)?)?.checked_add(1)?;
                if read > MAX_CODES {
                    return None;
                }
                for k in 0..=end - start {
                    put(start + k, glyph.checked_add(k)?)?;
                }
            }
        }
        _ => return None,
    }
    Some(out)
}

/// The subtable of `cmap` of a platform and one of its encodings.
fn cmap(d: &[u8], wanted: &[(usize, usize)]) -> Option<Vec<(u32, u32)>> {
    let t = table(d, b"cmap")?;
    let count = number(t, 2, 2)?.min(64);
    wanted.iter().find_map(|(platform, encoding)| {
        (0..count).find_map(|i| {
            let at = 4 + 8 * i;
            let same = number(t, at, 2)? == *platform && number(t, at + 2, 2)? == *encoding;
            same.then(|| subtable(t.get(number(t, at + 4, 4)?..)?))?
        })
    })
}

/// A character of a private area says nothing of what is drawn.
fn meant(code: u32) -> Option<char> {
    let c = char::from_u32(code)?;
    let private = matches!(code, 0xe000..=0xf8ff | 0xf_0000..);
    (!private && !c.is_control()).then_some(c)
}

/// The text of each glyph the program names, by its number.
pub(crate) fn texts(d: &[u8]) -> HashMap<u32, String> {
    let mut out: HashMap<u32, String> = HashMap::new();
    let unicode = [(3, 10), (0, 6), (0, 4), (3, 1), (0, 3), (0, 2), (0, 1), (0, 0)];
    for (code, glyph) in cmap(d, &unicode).unwrap_or_default() {
        // (a glyph of several characters, as the two spaces: the first one)
        if let Some(c) = meant(code) {
            out.entry(glyph).or_insert_with(|| c.to_string());
        }
    }
    for (glyph, name) in names(d).unwrap_or_default() {
        if !out.contains_key(&glyph)
            && let Some(text) = glyph_text(&name)
        {
            out.insert(glyph, text);
        }
    }
    out
}

/// The names `post` gives the glyphs.
fn names(d: &[u8]) -> Option<Vec<(u32, String)>> {
    let t = table(d, b"post")?;
    let standard: Vec<&str> = NAMES.split(' ').collect();
    match number(t, 0, 4)? {
        0x1_0000 => Some((0u32..).zip(standard.iter().map(|n| (*n).to_string())).collect()),
        0x2_0000 => {
            let count = number(t, 32, 2)?;
            let mut own: Vec<&[u8]> = Vec::new();
            let mut at = 34 + 2 * count;
            while let Some(len) = number(t, at, 1) {
                let Some(name) = t.get(at + 1..at + 1 + len) else {
                    break;
                };
                own.push(name);
                at += 1 + len;
            }
            let mut out = Vec::new();
            for (glyph, i) in (0u32..).zip(0..count) {
                let index = number(t, 34 + 2 * i, 2)?;
                let name = match index.checked_sub(standard.len()) {
                    None => standard.get(index).map(|n| (*n).to_string()),
                    Some(k) => own.get(k).map(|n| String::from_utf8_lossy(n).into_owned()),
                };
                out.extend(name.map(|n| (glyph, n)));
            }
            Some(out)
        }
        _ => None,
    }
}

/// What each code of a symbolic font writes: its text, or the number of a glyph the program does not name.
pub(crate) fn codes(d: &[u8]) -> Option<Vec<(u8, Result<String, u32>)>> {
    let texts = texts(d);
    if texts.is_empty() {
        return None;
    }
    // the symbol subtable keeps its codes at one of four places of a private area
    let glyphs = match cmap(d, &[(3, 0)]) {
        Some(t) => t
            .into_iter()
            .filter(|(c, _)| matches!(c >> 8, 0 | 0xf0..=0xf2))
            .collect(),
        None => cmap(d, &[(1, 0)])?,
    };
    let mut out: Vec<(u8, Result<String, u32>)> = Vec::new();
    for (code, glyph) in glyphs {
        if let Ok(code) = u8::try_from(code & 0xff) {
            out.push((code, texts.get(&glyph).cloned().ok_or(glyph)));
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The names the format gives a number to (OpenType, the `post` table's page: the glyphs of the Macintosh set).
const NAMES: &str = ".notdef .null nonmarkingreturn space exclam quotedbl numbersign dollar percent ampersand quotesingle \
    parenleft parenright asterisk plus comma hyphen period slash zero one two three four five six seven \
    eight nine colon semicolon less equal greater question at A B C D E F G H I J K L M N O P Q R S T U V W \
    X Y Z bracketleft backslash bracketright asciicircum underscore grave a b c d e f g h i j k l m n o p q \
    r s t u v w x y z braceleft bar braceright asciitilde Adieresis Aring Ccedilla Eacute Ntilde Odieresis \
    Udieresis aacute agrave acircumflex adieresis atilde aring ccedilla eacute egrave ecircumflex edieresis \
    iacute igrave icircumflex idieresis ntilde oacute ograve ocircumflex odieresis otilde uacute ugrave \
    ucircumflex udieresis dagger degree cent sterling section bullet paragraph germandbls registered \
    copyright trademark acute dieresis notequal AE Oslash infinity plusminus lessequal greaterequal yen mu \
    partialdiff summation product pi integral ordfeminine ordmasculine Omega ae oslash questiondown \
    exclamdown logicalnot radical florin approxequal Delta guillemotleft guillemotright ellipsis \
    nonbreakingspace Agrave Atilde Otilde OE oe endash emdash quotedblleft quotedblright quoteleft \
    quoteright divide lozenge ydieresis Ydieresis fraction currency guilsinglleft guilsinglright fi fl \
    daggerdbl periodcentered quotesinglbase quotedblbase perthousand Acircumflex Ecircumflex Aacute \
    Edieresis Egrave Iacute Icircumflex Idieresis Igrave Oacute Ocircumflex apple Ograve Uacute Ucircumflex \
    Ugrave dotlessi circumflex tilde macron breve dotaccent ring cedilla hungarumlaut ogonek caron Lslash \
    lslash Scaron scaron Zcaron zcaron brokenbar Eth eth Yacute yacute Thorn thorn minus multiply \
    onesuperior twosuperior threesuperior onehalf onequarter threequarters franc Gbreve gbreve Idotaccent \
    Scedilla scedilla Cacute cacute Ccaron ccaron dcroat";
