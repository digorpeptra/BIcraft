//! The encoding a font program carries in itself, for a file that names none: a Type 1 program's `Encoding`
//! array (Adobe Type 1 Font Format, chapter 2.2) and a Compact Font Format program's encoding and charset
//! (Adobe Technical Note 5176, sections 12 and 13).
//!
//! Role: parse font

use super::object::{Lexer, Tok};

/// Most glyphs looked at.
const MAX_GLYPHS: usize = 65_535;

/// The glyph name of each code of an embedded program that has a table of its own.
pub(crate) type Names = Vec<(u8, String)>;

/// What a font program says of its codes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Own {
    /// The standard encoding of Annex D.
    Standard,
    Table(Names),
}

/// The encoding of the Type 1 program `data`, written in clear before its encrypted part.
pub(crate) fn type1(data: &[u8]) -> Option<Own> {
    let end = super::doc::find(data, b"eexec", 0).unwrap_or(data.len());
    let clear = data.get(..end)?;
    let at = super::doc::find(clear, b"/Encoding", 0)?;
    let mut lex = Lexer::new(clear, at + b"/Encoding".len());
    let mut out: Names = Vec::new();
    // `dup 65 /A put`, up to a `def` past the array's own `for`
    let (mut code, mut name, mut started) = (None, None, false);
    for _ in 0..8_192 {
        match lex.token().ok()?? {
            Tok::Word(b"StandardEncoding") => return Some(Own::Standard),
            Tok::Word(b"dup") => (code, name, started) = (None, None, true),
            Tok::Int(c) => code = u8::try_from(c).ok(),
            Tok::Name(n) => name = Some(n),
            Tok::Word(b"put") => {
                if let (true, Some(c), Some(n)) = (started, code, name.take()) {
                    out.push((c, String::from_utf8_lossy(&n).into_owned()));
                }
            }
            Tok::Word(b"def" | b"readonly") => break,
            _ => {}
        }
    }
    (!out.is_empty()).then_some(Own::Table(out))
}

fn be(b: &[u8]) -> usize {
    b.iter().fold(0usize, |a, x| a.wrapping_shl(8) | usize::from(*x))
}

fn number(d: &[u8], at: usize, bytes: usize) -> Option<usize> {
    d.get(at..at.checked_add(bytes)?).map(be)
}

/// The items of an INDEX at `at`, each where it is, and where the INDEX ends.
fn index(d: &[u8], at: usize) -> Option<(Vec<(usize, usize)>, usize)> {
    let count = number(d, at, 2)?;
    if count == 0 {
        return Some((Vec::new(), at.checked_add(2)?));
    }
    let size = number(d, at.checked_add(2)?, 1)?;
    let first = at.checked_add(3)?;
    // offsets count from the byte before the data
    let base = first
        .checked_add(size.checked_mul(count.checked_add(1)?)?)?
        .checked_sub(1)?;
    let offset = |i: usize| -> Option<usize> {
        number(d, first.checked_add(size.checked_mul(i)?)?, size)?.checked_add(base)
    };
    let mut items = Vec::with_capacity(count);
    for i in 0..count {
        items.push((offset(i)?, offset(i + 1)?));
    }
    Some((items, offset(count)?))
}

/// The integer operands of the operators of a DICT that are one byte long.
fn dict(d: &[u8]) -> Option<Vec<(u8, Vec<i64>)>> {
    let (mut out, mut operands, mut i) = (Vec::new(), Vec::new(), 0usize);
    while let Some(&b) = d.get(i) {
        let next = |k: usize| d.get(i + k).map(|b| i64::from(*b));
        let (value, len) = match b {
            // (an operator of two bytes: none is looked for)
            12 => {
                operands.clear();
                i += 2;
                continue;
            }
            0..=21 => {
                out.push((b, std::mem::take(&mut operands)));
                i += 1;
                continue;
            }
            28 => (
                i64::from(i16::try_from(next(1)? * 256 + next(2)?).unwrap_or(-1)),
                3,
            ),
            29 => {
                let v = number(d, i + 1, 4)?;
                (i64::try_from(v).ok()?, 5)
            }
            30 => {
                // a real number: nibbles up to one of 0xf
                let mut n = 1;
                while d.get(i + n).is_some_and(|b| b & 0xf != 0xf && b >> 4 != 0xf) {
                    n += 1;
                }
                (0, n + 1)
            }
            32..=246 => (i64::from(b) - 139, 1),
            247..=250 => ((i64::from(b) - 247) * 256 + next(1)? + 108, 2),
            251..=254 => (-(i64::from(b) - 251) * 256 - next(1)? - 108, 2),
            _ => return None,
        };
        operands.push(value);
        i += len;
        if operands.len() > 64 {
            return None;
        }
    }
    Some(out)
}

/// The encoding of the Compact Font Format program `data`, an OpenType file or its table alone.
pub(crate) fn cff(data: &[u8]) -> Option<Own> {
    let d = match data.starts_with(b"OTTO") {
        false => data,
        true => {
            let tables = number(data, 4, 2)?;
            let at = (0..tables.min(64))
                .map(|i| 12 + 16 * i)
                .find(|at| data.get(*at..at + 4) == Some(b"CFF ".as_slice()))?;
            data.get(number(data, at + 8, 4)?..)?
        }
    };
    let (_, at) = index(d, number(d, 2, 1)?)?;
    let (tops, at) = index(d, at)?;
    let (strings, _) = index(d, at)?;
    let &(from, to) = tops.first()?;
    let top = dict(d.get(from..to)?)?;
    let of = |op: u8| {
        let (_, v) = top.iter().find(|(o, _)| *o == op)?;
        usize::try_from(*v.last()?).ok()
    };
    let glyphs = number(d, of(17)?, 2)?.min(MAX_GLYPHS);
    // the name of each glyph, by the number of its string
    let charset = of(15).unwrap_or(0);
    let mut sids: Vec<usize> = vec![0];
    match charset {
        0 => sids = (0..glyphs.min(229)).collect(),
        1 | 2 => return None,
        at => {
            let format = number(d, at, 1)?;
            let mut at = at + 1;
            while sids.len() < glyphs {
                let first = number(d, at, 2)?;
                let (left, size) = match format {
                    0 => (0, 2),
                    1 => (number(d, at + 2, 1)?, 3),
                    2 => (number(d, at + 2, 2)?, 4),
                    _ => return None,
                };
                sids.extend((first..=first + left).take(glyphs - sids.len()));
                at += size;
            }
        }
    }
    let standard: Vec<&str> = NAMES.split(' ').collect();
    let named = |sid: usize| -> String {
        let own = sid.checked_sub(standard.len()).and_then(|i| strings.get(i));
        let own = own.and_then(|(a, b)| d.get(*a..*b));
        match (standard.get(sid), own) {
            (Some(name), _) => (*name).to_string(),
            (None, Some(name)) => String::from_utf8_lossy(name).into_owned(),
            (None, None) => format!("SID{sid}"),
        }
    };
    let encoding = of(16).unwrap_or(0);
    let mut out: Names = Vec::new();
    match encoding {
        0 => return Some(Own::Standard),
        1 => return None,
        at => {
            let format = number(d, at, 1)?;
            let count = number(d, at + 1, 1)?;
            let mut put = |code: usize, glyph: usize| {
                if let (Ok(code), Some(sid)) = (u8::try_from(code), sids.get(glyph)) {
                    out.push((code, named(*sid)));
                }
            };
            let mut end = at + 2;
            let mut glyph = 1;
            for _ in 0..count {
                let first = number(d, end, 1)?;
                let left = match format & 0x7f {
                    0 => 0,
                    1 => number(d, end + 1, 1)?,
                    _ => return None,
                };
                for code in first..=first + left {
                    put(code, glyph);
                    glyph += 1;
                }
                end += 1 + (format & 0x7f);
            }
            // codes of glyphs that have one already
            if format & 0x80 != 0 {
                for i in 0..number(d, end, 1)? {
                    let at = end + 1 + 3 * i;
                    let (code, sid) = (number(d, at, 1)?, number(d, at + 1, 2)?);
                    if let Ok(code) = u8::try_from(code) {
                        out.push((code, named(sid)));
                    }
                }
            }
        }
    }
    (!out.is_empty()).then_some(Own::Table(out))
}

/// The strings the format gives a number to (Technical Note 5176, appendix A).
const NAMES: &str = ".notdef space exclam quotedbl numbersign dollar percent ampersand quoteright parenleft parenright \
    asterisk plus comma hyphen period slash zero one two three four five six seven eight nine colon \
    semicolon less equal greater question at A B C D E F G H I J K L M N O P Q R S T U V W X Y Z bracketleft \
    backslash bracketright asciicircum underscore quoteleft a b c d e f g h i j k l m n o p q r s t u v w x \
    y z braceleft bar braceright asciitilde exclamdown cent sterling fraction yen florin section currency \
    quotesingle quotedblleft guillemotleft guilsinglleft guilsinglright fi fl endash dagger daggerdbl \
    periodcentered paragraph bullet quotesinglbase quotedblbase quotedblright guillemotright ellipsis \
    perthousand questiondown grave acute circumflex tilde macron breve dotaccent dieresis ring cedilla \
    hungarumlaut ogonek caron emdash AE ordfeminine Lslash Oslash OE ordmasculine ae dotlessi lslash oslash \
    oe germandbls onesuperior logicalnot mu trademark Eth onehalf plusminus Thorn onequarter divide \
    brokenbar degree thorn threequarters twosuperior registered minus eth multiply threesuperior copyright \
    Aacute Acircumflex Adieresis Agrave Aring Atilde Ccedilla Eacute Ecircumflex Edieresis Egrave Iacute \
    Icircumflex Idieresis Igrave Ntilde Oacute Ocircumflex Odieresis Ograve Otilde Scaron Uacute Ucircumflex \
    Udieresis Ugrave Yacute Ydieresis Zcaron aacute acircumflex adieresis agrave aring atilde ccedilla \
    eacute ecircumflex edieresis egrave iacute icircumflex idieresis igrave ntilde oacute ocircumflex \
    odieresis ograve otilde scaron uacute ucircumflex udieresis ugrave yacute ydieresis zcaron exclamsmall \
    Hungarumlautsmall dollaroldstyle dollarsuperior ampersandsmall Acutesmall parenleftsuperior \
    parenrightsuperior twodotenleader onedotenleader zerooldstyle oneoldstyle twooldstyle threeoldstyle \
    fouroldstyle fiveoldstyle sixoldstyle sevenoldstyle eightoldstyle nineoldstyle commasuperior \
    threequartersemdash periodsuperior questionsmall asuperior bsuperior centsuperior dsuperior esuperior \
    isuperior lsuperior msuperior nsuperior osuperior rsuperior ssuperior tsuperior ff ffi ffl \
    parenleftinferior parenrightinferior Circumflexsmall hyphensuperior Gravesmall Asmall Bsmall Csmall \
    Dsmall Esmall Fsmall Gsmall Hsmall Ismall Jsmall Ksmall Lsmall Msmall Nsmall Osmall Psmall Qsmall Rsmall \
    Ssmall Tsmall Usmall Vsmall Wsmall Xsmall Ysmall Zsmall colonmonetary onefitted rupiah Tildesmall \
    exclamdownsmall centoldstyle Lslashsmall Scaronsmall Zcaronsmall Dieresissmall Brevesmall Caronsmall \
    Dotaccentsmall Macronsmall figuredash hypheninferior Ogoneksmall Ringsmall Cedillasmall \
    questiondownsmall oneeighth threeeighths fiveeighths seveneighths onethird twothirds zerosuperior \
    foursuperior fivesuperior sixsuperior sevensuperior eightsuperior ninesuperior zeroinferior oneinferior \
    twoinferior threeinferior fourinferior fiveinferior sixinferior seveninferior eightinferior nineinferior \
    centinferior dollarinferior periodinferior commainferior Agravesmall Aacutesmall Acircumflexsmall \
    Atildesmall Adieresissmall Aringsmall AEsmall Ccedillasmall Egravesmall Eacutesmall Ecircumflexsmall \
    Edieresissmall Igravesmall Iacutesmall Icircumflexsmall Idieresissmall Ethsmall Ntildesmall Ogravesmall \
    Oacutesmall Ocircumflexsmall Otildesmall Odieresissmall OEsmall Oslashsmall Ugravesmall Uacutesmall \
    Ucircumflexsmall Udieresissmall Yacutesmall Thornsmall Ydieresissmall 001.000 001.001 001.002 001.003 \
    Black Bold Book Light Medium Regular Roman Semibold";
