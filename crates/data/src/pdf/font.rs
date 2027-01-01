//! Fonts as text needs them (ISO 32000-1 §9.5–§9.10): how a string splits into character codes,
//! each code's Unicode text (a `ToUnicode` CMap first, else a simple font's encoding and its
//! `Differences`) and its width. A code whose text cannot be known gives the reason instead:
//! a CID font without `ToUnicode`, a built-in encoding of a TrueType font, an unknown glyph name.
//!
//! Role: parse font

use std::collections::HashMap;

use super::builtin::{self, Own};
use super::doc::Doc;
use super::encoding::{Base, glyph_text};
use super::metrics;
use super::object::{Dict, Lexer, Obj, Tok, get};
use super::{PdfError, R, bad};

/// A simple font code's text.
#[derive(Debug, Clone)]
enum Code {
    None,
    Text(String),
    Unknown(String),
}

/// A CMap's code space, Unicode values, CIDs and writing mode.
#[derive(Debug, Default)]
pub(crate) struct CMap {
    codespace: Vec<(Vec<u8>, Vec<u8>)>,
    uni: HashMap<u32, String>,
    cid: HashMap<u32, u32>,
    vertical: bool,
    uses_other: bool,
}

#[derive(Debug)]
pub(crate) struct Font {
    pub(crate) name: String,
    /// Code space ranges (empty: one byte per code).
    codespace: Vec<(Vec<u8>, Vec<u8>)>,
    to_unicode: Option<HashMap<u32, String>>,
    simple: Vec<Code>,
    /// Why a code without a `ToUnicode` value has no text.
    no_text: Option<String>,
    cid: bool,
    /// CIDs of codes (`None`: the code is the CID).
    cid_map: Option<HashMap<u32, u32>>,
    first_char: u32,
    widths: Vec<f64>,
    cid_widths: Vec<(u32, u32, f64)>,
    default_width: f64,
    /// Glyph units to text space units (1/1000, or a Type 3 font's matrix).
    scale: f64,
    pub(crate) vertical: bool,
}

/// The width (glyph units) given to a character of a font that carries no widths and is not a
/// standard text font: BIcraft's guess, used only to place the text that follows in the same string.
const UNKNOWN_WIDTH: f64 = 500.0;

fn be(b: &[u8]) -> u32 {
    b.iter().fold(0u32, |acc, &x| (acc << 8) | u32::from(x))
}

impl Font {
    pub(crate) fn load(doc: &mut Doc<'_>, d: &Dict, key: &str) -> R<Font> {
        let subtype = get(d, b"Subtype")
            .and_then(Obj::name)
            .unwrap_or_default()
            .to_vec();
        let base_font = match get(d, b"BaseFont").map(|o| doc.resolve(o)).transpose()? {
            Some(Obj::Name(n)) => String::from_utf8_lossy(&n).into_owned(),
            _ => key.to_string(),
        };
        // a subset's tag (`ABCDEF+`) is not part of the name
        let base = match base_font.split_once('+') {
            Some((tag, rest)) if tag.len() == 6 => rest.to_string(),
            _ => base_font.clone(),
        };
        let to_unicode = match get(d, b"ToUnicode") {
            Some(o) => match doc.resolve(o)? {
                s @ Obj::Stream(..) => {
                    let data = doc.stream_data(&s)?;
                    Some(parse_cmap(&data, doc.caps.max_cmap_entries)?)
                }
                _ => None,
            },
            None => None,
        };
        let mut font = Font {
            name: base.clone(),
            codespace: Vec::new(),
            to_unicode: None,
            simple: Vec::new(),
            no_text: None,
            cid: false,
            cid_map: None,
            first_char: 0,
            widths: Vec::new(),
            cid_widths: Vec::new(),
            default_width: 0.0,
            scale: 0.001,
            vertical: false,
        };
        if subtype == b"Type0" {
            font.load_type0(doc, d, to_unicode.as_ref())?;
        } else {
            font.load_simple(doc, d, &subtype, &base)?;
        }
        font.to_unicode = to_unicode.map(|c| c.uni);
        Ok(font)
    }

    fn load_type0(&mut self, doc: &mut Doc<'_>, d: &Dict, to_unicode: Option<&CMap>) -> R<()> {
        self.cid = true;
        self.no_text = Some(format!(
            "font {} is a CID font without a ToUnicode map, so its text is not known",
            self.name
        ));
        match get(d, b"Encoding").map(|o| doc.resolve(o)).transpose()? {
            Some(Obj::Name(n)) if n == b"Identity-H" || n == b"Identity-V" => {
                self.codespace = vec![(vec![0, 0], vec![0xff, 0xff])];
                self.vertical = n == b"Identity-V";
            }
            Some(s @ Obj::Stream(..)) => {
                let data = doc.stream_data(&s)?;
                let cmap = parse_cmap(&data, doc.caps.max_cmap_entries)?;
                if cmap.uses_other {
                    return Err(PdfError::Unsupported(format!(
                        "font {}'s encoding CMap builds on another CMap",
                        self.name
                    )));
                }
                self.vertical = cmap.vertical
                    || get(s.dict().unwrap_or(&Vec::new()), b"WMode").and_then(Obj::int) == Some(1);
                self.codespace = cmap.codespace;
                self.cid_map = Some(cmap.cid);
            }
            Some(Obj::Name(n)) => {
                // a predefined CMap: its code lengths from the ToUnicode map's code space, and
                // the descendant's default width (its CIDs are not known)
                self.vertical = n.ends_with(b"-V");
                self.codespace = to_unicode.map(|c| c.codespace.clone()).unwrap_or_default();
                if self.codespace.is_empty() {
                    self.codespace = vec![(vec![0, 0], vec![0xff, 0xff])];
                }
                self.cid_map = Some(HashMap::new());
            }
            _ => return bad(format!("font {} has no encoding", self.name)),
        }
        let desc = match get(d, b"DescendantFonts").map(|o| doc.resolve(o)).transpose()? {
            Some(Obj::Array(a)) => match a.first() {
                Some(f) => doc.dict(Some(f))?,
                None => None,
            },
            _ => None,
        };
        let desc = desc.unwrap_or_default();
        self.default_width = match get(&desc, b"DW").map(|o| doc.resolve(o)).transpose()? {
            Some(o) => o.number().unwrap_or(1000.0),
            None => 1000.0,
        };
        if let Some(Obj::Array(w)) = get(&desc, b"W").map(|o| doc.resolve(o)).transpose()? {
            let mut i = 0;
            while let Some(first) = w.get(i).and_then(Obj::int) {
                doc.tick(1)?;
                let Ok(first) = u32::try_from(first) else { break };
                match (w.get(i + 1), w.get(i + 2)) {
                    (Some(Obj::Array(list)), _) => {
                        for (k, v) in list.iter().enumerate() {
                            let cid = first.saturating_add(k as u32);
                            self.cid_widths
                                .push((cid, cid, v.number().unwrap_or(self.default_width)));
                        }
                        i += 2;
                    }
                    (Some(last), Some(v)) => {
                        let last = last.int().and_then(|l| u32::try_from(l).ok()).unwrap_or(first);
                        self.cid_widths
                            .push((first, last, v.number().unwrap_or(self.default_width)));
                        i += 3;
                    }
                    _ => break,
                }
                if self.cid_widths.len() > doc.caps.max_cmap_entries {
                    return Err(PdfError::Limit(format!("font {} has too many widths", self.name)));
                }
            }
        }
        Ok(())
    }

    fn load_simple(&mut self, doc: &mut Doc<'_>, d: &Dict, subtype: &[u8], base: &str) -> R<()> {
        let descriptor = doc.dict(get(d, b"FontDescriptor"))?.unwrap_or_default();
        let flags = get(&descriptor, b"Flags").and_then(Obj::int).unwrap_or(0);
        // a standard symbol font has its own encoding, known when the file does not embed another
        let embedded = [b"FontFile".as_slice(), b"FontFile2", b"FontFile3"]
            .iter()
            .any(|k| get(&descriptor, k).is_some());
        let own = match base {
            "Symbol" => Some(Base::Symbol),
            "ZapfDingbats" => Some(Base::ZapfDingbats),
            _ => None,
        };
        let symbolic = own.is_some() || (flags & 4 != 0 && flags & 32 == 0);
        if subtype == b"Type3"
            && let Some(Obj::Array(m)) = get(d, b"FontMatrix").map(|o| doc.resolve(o)).transpose()?
        {
            self.scale = m.first().and_then(Obj::number).unwrap_or(0.001);
        }
        let encoding = get(d, b"Encoding").map(|o| doc.resolve(o)).transpose()?;
        let (base_enc, differences) = match &encoding {
            Some(Obj::Name(n)) => (Base::from_name(n), None),
            Some(Obj::Dict(e)) => {
                let b = get(e, b"BaseEncoding")
                    .and_then(Obj::name)
                    .and_then(Base::from_name);
                let diffs = match get(e, b"Differences").map(|o| doc.resolve(o)).transpose()? {
                    Some(Obj::Array(a)) => Some(a),
                    _ => None,
                };
                (b, diffs)
            }
            _ => (None, None),
        };
        // the one encoding of Annex D BIcraft has no table of (small capitals, old-style figures)
        let expert = match &encoding {
            Some(Obj::Name(n)) => n == b"MacExpertEncoding",
            Some(Obj::Dict(e)) => {
                get(e, b"BaseEncoding").and_then(Obj::name) == Some(b"MacExpertEncoding".as_slice())
            }
            _ => false,
        };
        // no base encoding is named: the program's own, when it can be read
        let mut program = None;
        if base_enc.is_none() && !expert && embedded {
            for (key, read) in [
                (b"FontFile".as_slice(), builtin::type1 as fn(&[u8]) -> Option<Own>),
                (b"FontFile3", builtin::cff),
            ] {
                if let Some(s @ Obj::Stream(..)) =
                    get(&descriptor, key).map(|o| doc.resolve(o)).transpose()?
                {
                    program = match doc.stream_data(&s) {
                        Ok(data) => read(&data),
                        Err(PdfError::Limit(m)) => return Err(PdfError::Limit(m)),
                        Err(_) => None,
                    };
                }
            }
        }
        let base_enc = match base_enc {
            Some(b) => Some(b),
            None if expert || matches!(program, Some(Own::Table(_))) => None,
            None if program == Some(Own::Standard) => Some(Base::Standard),
            None if !symbolic && subtype != b"Type3" => Some(Base::Standard),
            None => own.filter(|_| !embedded),
        };
        self.simple = (0..=255u8)
            .map(|c| match base_enc.and_then(|b| b.char(c)) {
                Some(ch) => Code::Text(ch.to_string()),
                None => Code::None,
            })
            .collect();
        if let Some(Own::Table(names)) = program {
            for (code, name) in names {
                if let Some(slot) = self.simple.get_mut(usize::from(code)) {
                    *slot = match glyph_text(&name) {
                        Some(t) => Code::Text(t),
                        None => Code::Unknown(name),
                    };
                }
            }
        } else if base_enc.is_none() {
            self.no_text = Some(if expert {
                format!(
                    "font {} uses MacExpertEncoding, which BIcraft does not read",
                    self.name
                )
            } else {
                format!(
                    "font {} uses its own built-in encoding, which BIcraft does not read",
                    self.name
                )
            });
        }
        if let Some(diffs) = differences {
            let mut code: Option<usize> = None;
            for item in &diffs {
                match item {
                    Obj::Int(c) => code = usize::try_from(*c).ok(),
                    Obj::Name(n) => {
                        if let Some(c) = code {
                            let name = String::from_utf8_lossy(n).into_owned();
                            if let Some(slot) = self.simple.get_mut(c) {
                                *slot = match glyph_text(&name) {
                                    Some(t) => Code::Text(t),
                                    None => Code::Unknown(name),
                                };
                            }
                            code = Some(c + 1);
                        }
                    }
                    _ => {}
                }
            }
        }
        self.first_char = get(d, b"FirstChar")
            .and_then(Obj::int)
            .and_then(|c| u32::try_from(c).ok())
            .unwrap_or(0);
        if let Some(Obj::Array(w)) = get(d, b"Widths").map(|o| doc.resolve(o)).transpose()? {
            for v in w.iter().take(256) {
                let v = doc.resolve(v)?;
                self.widths.push(v.number().unwrap_or(0.0));
            }
        }
        self.default_width = get(&descriptor, b"MissingWidth")
            .and_then(Obj::number)
            .unwrap_or(0.0);
        if self.widths.is_empty() && self.default_width == 0.0 && subtype != b"Type3" {
            self.first_char = 0;
            self.widths = self
                .simple
                .iter()
                .map(|code| match code {
                    Code::Text(t) => t.chars().next().and_then(|c| metrics::width(base, c)),
                    _ => None,
                })
                .map(|w| w.unwrap_or(UNKNOWN_WIDTH))
                .collect();
        }
        Ok(())
    }

    /// The character codes of a string and their byte lengths.
    pub(crate) fn codes(&self, s: &[u8]) -> Vec<(u32, usize)> {
        if self.codespace.is_empty() {
            return s.iter().map(|&b| (u32::from(b), 1)).collect();
        }
        let mut out = Vec::new();
        let mut i = 0;
        while i < s.len() {
            let mut len = 0;
            for n in 1..=4usize {
                let Some(part) = s.get(i..i + n) else { break };
                let fits = self.codespace.iter().any(|(lo, hi)| {
                    lo.len() == n
                        && part
                            .iter()
                            .zip(lo.iter().zip(hi))
                            .all(|(b, (l, h))| l <= b && b <= h)
                });
                if fits {
                    len = n;
                    break;
                }
            }
            if len == 0 {
                // outside every range: the shortest range's length (or the rest)
                let n = self
                    .codespace
                    .iter()
                    .map(|(lo, _)| lo.len())
                    .min()
                    .unwrap_or(1)
                    .max(1);
                len = n.min(s.len() - i);
            }
            out.push((be(s.get(i..i + len).unwrap_or_default()), len));
            i += len;
        }
        out
    }

    /// The text of a code, or why it is not known.
    pub(crate) fn text(&self, code: u32) -> Result<String, String> {
        if let Some(t) = self.to_unicode.as_ref().and_then(|m| m.get(&code)) {
            return Ok(t.clone());
        }
        if self.cid {
            return Err(self.no_text.clone().unwrap_or_default());
        }
        match self.simple.get(code as usize) {
            Some(Code::Text(t)) => Ok(t.clone()),
            Some(Code::Unknown(n)) => Err(format!(
                "font {}'s glyph name {n} (code {code}) has no known character",
                self.name
            )),
            _ => Err(self.no_text.clone().unwrap_or_else(|| {
                format!(
                    "font {}'s code {code} has no character in its encoding",
                    self.name
                )
            })),
        }
    }

    /// A code's width in text space units (per unit of font size).
    pub(crate) fn width(&self, code: u32) -> f64 {
        let w = if self.cid {
            let cid = match &self.cid_map {
                None => Some(code),
                Some(m) => m.get(&code).copied(),
            };
            cid.and_then(|cid| {
                self.cid_widths
                    .iter()
                    .find(|(lo, hi, _)| *lo <= cid && cid <= *hi)
                    .map(|(_, _, w)| *w)
            })
            .unwrap_or(self.default_width)
        } else {
            code.checked_sub(self.first_char)
                .and_then(|i| self.widths.get(i as usize))
                .copied()
                .unwrap_or(self.default_width)
        };
        w * self.scale
    }
}

/// UTF-16BE bytes as text.
fn utf16(b: &[u8]) -> String {
    let units = b.chunks(2).map(|c| match c {
        [h, l] => u16::from_be_bytes([*h, *l]),
        [h] => u16::from(*h),
        _ => 0,
    });
    char::decode_utf16(units)
        .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

/// Reads a CMap (ISO 32000-1 §9.7.5, §9.10.3): code space ranges, `bfchar`/`bfrange` Unicode
/// values, `cidchar`/`cidrange` CIDs, the writing mode; at most `max` mapped codes.
pub(crate) fn parse_cmap(data: &[u8], max: usize) -> R<CMap> {
    let mut cmap = CMap::default();
    let mut lex = Lexer::new(data, 0);
    let mut prev_name: Option<Vec<u8>> = None;
    let limit = || PdfError::Limit(format!("a CMap maps more than {max} codes"));
    while let Some(t) = lex.token()? {
        let name = match &t {
            Tok::Name(n) => Some(n.clone()),
            _ => None,
        };
        match t {
            Tok::Word(b"begincodespacerange") => {
                while let Some(Tok::Str(lo)) = str_or_end(&mut lex)? {
                    let Some(Tok::Str(hi)) = lex.token()? else {
                        return bad("a code space range without its end");
                    };
                    if lo.len() == hi.len() && (1..=4).contains(&lo.len()) {
                        cmap.codespace.push((lo, hi));
                    }
                }
            }
            Tok::Word(b"beginbfchar") => {
                while let Some(Tok::Str(src)) = str_or_end(&mut lex)? {
                    let dst = match lex.token()? {
                        Some(Tok::Str(d)) => utf16(&d),
                        Some(Tok::Name(n)) => glyph_text(&String::from_utf8_lossy(&n)).unwrap_or_default(),
                        _ => return bad("a bfchar without its destination"),
                    };
                    cmap.uni.insert(be(&src), dst);
                    if cmap.uni.len() > max {
                        return Err(limit());
                    }
                }
            }
            Tok::Word(b"beginbfrange") => {
                while let Some(Tok::Str(lo)) = str_or_end(&mut lex)? {
                    let Some(Tok::Str(hi)) = lex.token()? else {
                        return bad("a bfrange without its end");
                    };
                    let (lo, hi) = (be(&lo), be(&hi));
                    if hi < lo || hi - lo > 0xffff {
                        return bad("a bfrange out of order or too wide");
                    }
                    match lex.token()? {
                        Some(Tok::Str(d)) => {
                            let mut units: Vec<u16> = d
                                .chunks(2)
                                .map(|c| match c {
                                    [h, l] => u16::from_be_bytes([*h, *l]),
                                    [h] => u16::from(*h),
                                    _ => 0,
                                })
                                .collect();
                            let last = units.pop().unwrap_or(0);
                            for (k, code) in (lo..=hi).enumerate() {
                                let Some(v) = u16::try_from(k).ok().and_then(|k| last.checked_add(k)) else {
                                    break;
                                };
                                let mut u = units.clone();
                                u.push(v);
                                let text: String = char::decode_utf16(u)
                                    .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
                                    .collect();
                                cmap.uni.insert(code, text);
                            }
                        }
                        Some(Tok::ArrOpen) => {
                            let mut code = lo;
                            loop {
                                match lex.token()? {
                                    Some(Tok::ArrClose) | None => break,
                                    Some(Tok::Str(d)) => {
                                        if code <= hi {
                                            cmap.uni.insert(code, utf16(&d));
                                        }
                                        code = code.saturating_add(1);
                                    }
                                    Some(_) => return bad("a bfrange array item that is not a string"),
                                }
                            }
                        }
                        _ => return bad("a bfrange without its destination"),
                    }
                    if cmap.uni.len() > max {
                        return Err(limit());
                    }
                }
            }
            Tok::Word(b"begincidrange") => {
                while let Some(Tok::Str(lo)) = str_or_end(&mut lex)? {
                    let (Some(Tok::Str(hi)), Some(Tok::Int(cid))) = (lex.token()?, lex.token()?) else {
                        return bad("a malformed cidrange");
                    };
                    let (lo, hi) = (be(&lo), be(&hi));
                    let Ok(cid) = u32::try_from(cid) else {
                        return bad("a negative CID");
                    };
                    if hi < lo || hi - lo > 0xffff {
                        return bad("a cidrange out of order or too wide");
                    }
                    for code in lo..=hi {
                        cmap.cid.insert(code, cid.saturating_add(code - lo));
                    }
                    if cmap.cid.len() > max {
                        return Err(limit());
                    }
                }
            }
            Tok::Word(b"begincidchar") => {
                while let Some(Tok::Str(src)) = str_or_end(&mut lex)? {
                    let Some(Tok::Int(cid)) = lex.token()? else {
                        return bad("a malformed cidchar");
                    };
                    if let Ok(cid) = u32::try_from(cid) {
                        cmap.cid.insert(be(&src), cid);
                    }
                    if cmap.cid.len() > max {
                        return Err(limit());
                    }
                }
            }
            Tok::Word(b"usecmap") => cmap.uses_other = true,
            Tok::Int(1) if prev_name.as_deref() == Some(b"WMode") => cmap.vertical = true,
            _ => {}
        }
        prev_name = name;
    }
    Ok(cmap)
}

/// The next string of a section, `None` at its `end…` keyword.
fn str_or_end<'a>(lex: &mut Lexer<'a>) -> R<Option<Tok<'a>>> {
    match lex.token()? {
        Some(t @ Tok::Str(_)) => Ok(Some(t)),
        Some(Tok::Word(w)) if w.starts_with(b"end") => Ok(None),
        None => Ok(None),
        Some(_) => bad("an unexpected token in a CMap section"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmaps_give_code_space_text_and_cids() {
        let src = b"/CIDInit /ProcSet findresource begin 12 dict begin begincmap /WMode 1 def\n\
            1 begincodespacerange <00> <7F> <8000> <FFFF> endcodespacerange\n\
            2 beginbfchar <41> <0058> <8001> <D83DDE00> endbfchar\n\
            2 beginbfrange <42> <44> <0061> <45> <46> [<0031> <00320033>] endbfrange\n\
            1 begincidrange <8000> <8010> 100 endcidrange endcmap";
        let c = parse_cmap(src, 1000).unwrap();
        assert_eq!(c.codespace.len(), 2);
        assert_eq!(c.uni.get(&0x41).map(String::as_str), Some("X"));
        assert_eq!(c.uni.get(&0x8001).map(String::as_str), Some("\u{1f600}"));
        assert_eq!(c.uni.get(&0x44).map(String::as_str), Some("c"));
        assert_eq!(c.uni.get(&0x46).map(String::as_str), Some("23"));
        assert_eq!(c.cid.get(&0x8002), Some(&102));
        assert!(c.vertical);
    }

    #[test]
    fn cmaps_are_capped() {
        let src = b"1 beginbfrange <0000> <FFFF> <0041> endbfrange";
        assert!(matches!(parse_cmap(src, 1000), Err(PdfError::Limit(_))));
    }
}
