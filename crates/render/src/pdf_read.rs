//! A structural reader of PDF files, so tests and agents can check a PDF without other tools:
//! the header, the cross-reference table and every object it lists, the page tree with each
//! page's size, the fonts (embedded or not, with a `ToUnicode` map or not), and the text of each
//! page extracted through those maps (`report.export_pdf`'s check, `docs/dev/render.md`, "PDF and printing").
//!
//! It reads one cross-reference table or stream, and object streams (ISO 32000-1 §7.5.4, §7.5.7,
//! §7.5.8), not incremental updates. Input is hostile: every read is bounded
//! (nesting, sizes, object counts, decompressed bytes) and errors are returned, never panics.

use std::collections::{BTreeMap, HashMap};
use std::io::Read as _;

/// Most objects read.
const MAX_OBJECTS: usize = 1_000_000;
/// Most bytes one stream decompresses to.
const MAX_STREAM: u64 = 256 << 20;
/// Nesting of arrays, dictionaries, page trees and forms.
const MAX_DEPTH: usize = 64;
/// Most text extracted per page (characters).
const MAX_PAGE_TEXT: usize = 2_000_000;
/// Most fill colours noted per page (shapes and text each).
pub const MAX_COLORS: usize = 4096;

/// A PDF value.
#[derive(Debug, Clone, PartialEq)]
pub enum Obj {
    Null,
    Bool(bool),
    Num(f64),
    Name(String),
    Str(Vec<u8>),
    Array(Vec<Obj>),
    Dict(BTreeMap<String, Obj>),
    Ref(usize, u16),
    /// A stream: its dictionary and its raw (still encoded) bytes.
    Stream(BTreeMap<String, Obj>, Vec<u8>),
}

impl Obj {
    fn dict(&self) -> Option<&BTreeMap<String, Obj>> {
        match self {
            Obj::Dict(d) | Obj::Stream(d, _) => Some(d),
            _ => None,
        }
    }
    fn get(&self, k: &str) -> Option<&Obj> {
        self.dict()?.get(k)
    }
    fn name(&self) -> Option<&str> {
        match self {
            Obj::Name(n) => Some(n),
            _ => None,
        }
    }
    fn num(&self) -> Option<f64> {
        match self {
            Obj::Num(n) => Some(*n),
            _ => None,
        }
    }
}

/// A font a page uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontInfo {
    /// The resource name (`F0`).
    pub resource: String,
    pub base_font: String,
    pub subtype: String,
    /// A font file (`FontFile`, `FontFile2` or `FontFile3`) is embedded.
    pub embedded: bool,
    pub to_unicode: bool,
    /// The embedded font file's key, with its `Subtype` when it has one (`FontFile2`,
    /// `FontFile3/OpenType`).
    pub file: Option<String>,
    /// The descendant font's subtype for a `Type0` font (`CIDFontType2`, `CIDFontType0`).
    pub cid_subtype: Option<String>,
    /// Every text shown with it is invisible (render mode 3), so it is not drawn.
    pub invisible_only: bool,
}

/// One page.
#[derive(Debug, Clone, PartialEq)]
pub struct PageInfo {
    /// `MediaBox` width and height (points).
    pub width: f64,
    pub height: f64,
    /// The text drawn, one line per text object.
    pub text: String,
    /// Images drawn (image XObjects painted, forms followed).
    pub images: usize,
    /// The text drawn outside any marked content (neither tagged nor an artifact).
    pub untagged_text: String,
    /// Marked content that does not nest (an `EMC` without its start, a sequence left open).
    pub unbalanced_marks: bool,
    /// The fill colour (`rg`, RGB from 0 to 1) of each path filled, in drawing order (forms
    /// followed; at most [`MAX_COLORS`]).
    pub fills: Vec<[f64; 3]>,
    /// The fill colour of each visible text-showing operator, in drawing order (at most
    /// [`MAX_COLORS`]).
    pub text_fills: Vec<[f64; 3]>,
    /// Its link annotations.
    pub links: Vec<LinkInfo>,
}

/// A link annotation.
#[derive(Debug, Clone, PartialEq)]
pub struct LinkInfo {
    /// The web address it opens.
    pub url: Option<String>,
    /// The page (0-based) it goes to.
    pub page: Option<usize>,
    /// Left, bottom, right and top, in points from the page's bottom left corner.
    pub rect: [f64; 4],
    /// What it is, for a reader that does not see it.
    pub contents: String,
    /// The type of the structure element its `StructParent` key gives, when that element holds it.
    pub element: Option<String>,
}

/// An outline entry (a bookmark), in the outline's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlineEntry {
    /// 0 for the outline's top level.
    pub depth: usize,
    pub title: String,
    /// The page it goes to (0-based), when its destination is a page of the document.
    pub page: Option<usize>,
}

/// A structure element, in the tree's order (ISO 32000-1 §14.7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructNode {
    /// 0 for the elements directly under the root.
    pub depth: usize,
    /// The structure type (`Document`, `Sect`, `P`, `Figure`).
    pub role: String,
    pub title: Option<String>,
    pub alt: Option<String>,
    /// The text it stands for (its `ActualText`).
    pub said: Option<String>,
    /// The language of its texts, when it gives one.
    pub lang: Option<String>,
    /// Its `Summary` attribute (what a table holds).
    pub summary: Option<String>,
    /// The page it is on (0-based), from its `Pg`.
    pub page: Option<usize>,
    /// The text of its own marked content.
    pub text: String,
    /// Its `Scope` attribute (a table header cell's `Column` or `Row`).
    pub scope: Option<String>,
    /// Its `ColSpan` attribute (the columns a table cell spans), when it has one.
    pub col_span: Option<usize>,
    /// Its `ID`, which other cells' `Headers` name.
    pub id: Option<String>,
    /// Its `Headers` attribute: the `ID`s of the header cells that head it.
    pub headers: Vec<String>,
}

/// The ICC profile of an output intent: what its header says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IccInfo {
    /// The profile's major version.
    pub version: u8,
    /// Device class (`mntr`) and data colour space (`RGB `).
    pub class: String,
    pub colour_space: String,
    /// The stream's `N` (its number of components).
    pub n: Option<usize>,
    /// The size its header gives is its length.
    pub size_ok: bool,
}

/// An output intent of the catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputIntentInfo {
    /// Its `S` (`GTS_PDFA1`).
    pub subtype: String,
    pub profile: Option<IccInfo>,
}

/// What a file says it conforms to, and what PDF/A and PDF/UA look at.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Conformance {
    /// The catalog's XMP metadata packet.
    pub xmp: Option<String>,
    /// The metadata stream is filtered (PDF/A forbids it).
    pub xmp_filtered: bool,
    /// The metadata's `dc:title` (its default language).
    pub xmp_title: Option<String>,
    /// `pdfaid:part` and `pdfaid:conformance` (`"2B"`).
    pub pdf_a: Option<String>,
    /// `pdfuaid:part` (`"1"`).
    pub pdf_ua: Option<String>,
    /// The metadata describes the PDF/UA identification schema (an extension schema).
    pub ua_schema_described: bool,
    /// The information dictionary's `Producer`, and the metadata's `pdf:Producer`.
    pub producer: Option<String>,
    pub xmp_producer: Option<String>,
    /// The viewer is asked to show the title (`ViewerPreferences` `DisplayDocTitle`).
    pub display_doc_title: bool,
    pub output_intents: Vec<OutputIntentInfo>,
    /// The trailer has a file identifier (`ID`).
    pub file_id: bool,
    /// The trailer has an `Encrypt` dictionary.
    pub encrypted: bool,
    /// The header's second line is a comment of bytes 128 and above.
    pub binary_comment: bool,
}

/// What [`inspect`] found.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfInfo {
    pub version: String,
    /// Objects in the cross-reference table (in use).
    pub objects: usize,
    pub pages: Vec<PageInfo>,
    /// The fonts of every page, once each (by object).
    pub fonts: Vec<FontInfo>,
    /// The information dictionary's `Title`.
    pub title: Option<String>,
    /// The catalog's `Lang`.
    pub lang: Option<String>,
    /// The catalog's `MarkInfo` says the document is tagged.
    pub marked: bool,
    /// The outline (bookmarks).
    pub outline: Vec<OutlineEntry>,
    /// The structure tree (empty when the document has none).
    pub structure: Vec<StructNode>,
    /// What does not hold together in the structure tree: a marked-content reference that the
    /// parent tree does not map back to its element, or that no content has.
    pub structure_issues: Vec<String>,
    pub conformance: Conformance,
}

impl PdfInfo {
    /// The fonts that are drawn without being embedded (a font only shown invisibly is not
    /// drawn).
    fn unembedded_drawn(&self) -> Vec<String> {
        self.fonts
            .iter()
            .filter(|f| !f.embedded && !f.invisible_only)
            .map(|f| format!("font {} is drawn but not embedded", f.base_font))
            .collect()
    }

    /// What breaks the machine-checkable PDF/UA-1 requirements this reader can see (ISO 14289-1
    /// §7: identification, title, language, tagged content, alternative text, tables, fonts).
    /// Empty when none does; it is not a full validator (the meaning of the tags, the colours'
    /// contrast and the like need a person or a validator such as veraPDF or PAC).
    pub fn ua_issues(&self) -> Vec<String> {
        let c = &self.conformance;
        let mut out = Vec::new();
        if c.pdf_ua.as_deref() != Some("1") {
            out.push("no PDF/UA-1 identification (pdfuaid:part) in the metadata".to_string());
        }
        if c.xmp_title.as_deref().is_none_or(|t| t.trim().is_empty()) {
            out.push("the metadata has no dc:title".into());
        }
        if !c.display_doc_title {
            out.push("DisplayDocTitle is not true".into());
        }
        if !self.marked {
            out.push("MarkInfo does not say the file is tagged".into());
        }
        if self.lang.as_deref().is_none_or(|l| l.trim().is_empty()) {
            out.push("the catalog has no Lang".into());
        }
        if self.structure.is_empty() {
            out.push("no structure tree".into());
        }
        out.extend(self.structure_issues.iter().cloned());
        for (i, p) in self.pages.iter().enumerate() {
            if !p.untagged_text.is_empty() {
                out.push(format!("page {i}: text outside marked content"));
            }
            if p.unbalanced_marks {
                out.push(format!("page {i}: marked content does not nest"));
            }
            for l in &p.links {
                if l.element.as_deref() != Some("Link") || l.contents.trim().is_empty() {
                    out.push(format!(
                        "page {i}: a link annotation without its Link element or a description"
                    ));
                }
            }
        }
        // the parent of each element (the tree is depth first)
        let mut stack: Vec<&str> = Vec::new();
        for n in &self.structure {
            stack.truncate(n.depth);
            let parent = stack.last().copied().unwrap_or("");
            match n.role.as_str() {
                "Figure" if n.alt.as_deref().is_none_or(|a| a.trim().is_empty()) => {
                    out.push("a Figure without alternative text".into());
                }
                "TR" if !matches!(parent, "Table" | "THead" | "TBody" | "TFoot") => {
                    out.push(format!("a TR under {parent}"));
                }
                "TH" | "TD" if parent != "TR" => {
                    out.push(format!("a {} under {parent}", n.role));
                }
                _ => {}
            }
            if n.role == "TH" && n.scope.is_none() {
                out.push("a TH without Scope".into());
            }
            for h in &n.headers {
                if !self
                    .structure
                    .iter()
                    .any(|m| m.id.as_ref() == Some(h) && m.role == "TH")
                {
                    out.push(format!("Headers names `{h}`, which is no TH's ID"));
                }
            }
            stack.push(n.role.as_str());
        }
        out.extend(self.unembedded_drawn());
        for f in &self.fonts {
            if f.embedded && !f.to_unicode {
                out.push(format!("font {} has no ToUnicode map", f.base_font));
            }
        }
        out
    }

    /// What breaks the PDF/A-2b requirements this reader can see (ISO 19005-2: identification
    /// and metadata, the output intent and its profile, the file identifier, encryption, fonts
    /// embedded). Empty when none does; not a full validator.
    pub fn pdfa_issues(&self) -> Vec<String> {
        let c = &self.conformance;
        let mut out = Vec::new();
        if c.pdf_a.as_deref() != Some("2B") {
            out.push("no PDF/A-2b identification (pdfaid) in the metadata".to_string());
        }
        if c.xmp_filtered {
            out.push("the metadata stream is filtered".into());
        }
        if c.pdf_ua.is_some() && !c.ua_schema_described {
            out.push("pdfuaid is used without its extension schema".into());
        }
        if self.title.is_some() && self.title != c.xmp_title {
            out.push("the information dictionary's Title differs from dc:title".into());
        }
        if c.producer.is_some() && c.producer != c.xmp_producer {
            out.push("the information dictionary's Producer differs from pdf:Producer".into());
        }
        let ok_intent = c.output_intents.iter().any(|o| {
            o.subtype == "GTS_PDFA1"
                && o.profile.as_ref().is_some_and(|p| {
                    p.size_ok
                        && (2..=4).contains(&p.version)
                        && p.colour_space == "RGB "
                        && p.n == Some(3)
                        && matches!(p.class.as_str(), "mntr" | "prtr" | "scnr")
                })
        });
        if !ok_intent {
            out.push("no GTS_PDFA1 output intent with an RGB ICC profile".into());
        }
        if !c.file_id {
            out.push("the trailer has no ID".into());
        }
        if c.encrypted {
            out.push("the file is encrypted".into());
        }
        if !c.binary_comment {
            out.push("the header has no binary comment line".into());
        }
        out.extend(self.unembedded_drawn());
        out
    }
}

/// A PDF text string: UTF-16BE after its byte order mark, else bytes as Latin-1.
fn text_of(o: &Obj) -> Option<String> {
    match o {
        Obj::Str(s) if s.starts_with(&[0xfe, 0xff]) => Some(utf16(s.get(2..).unwrap_or(&[]))),
        Obj::Str(s) => Some(s.iter().map(|b| char::from(*b)).collect()),
        _ => None,
    }
}

/// Most outline entries and structure elements read.
const MAX_NODES: usize = 1_000_000;

struct Lexer<'a> {
    b: &'a [u8],
    i: usize,
}

fn is_ws(c: u8) -> bool {
    matches!(c, b' ' | b'\n' | b'\r' | b'\t' | b'\x0c' | 0)
}

fn is_delim(c: u8) -> bool {
    matches!(
        c,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}

impl<'a> Lexer<'a> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(c) = self.peek() {
            if is_ws(c) {
                self.i += 1;
            } else if c == b'%' {
                while let Some(c) = self.peek() {
                    if c == b'\n' || c == b'\r' {
                        break;
                    }
                    self.i += 1;
                }
            } else {
                break;
            }
        }
    }

    /// A bare word (a number, a keyword, `R`).
    fn word(&mut self) -> &'a [u8] {
        let s = self.i;
        while let Some(c) = self.peek() {
            if is_ws(c) || is_delim(c) {
                break;
            }
            self.i += 1;
        }
        self.b.get(s..self.i).unwrap_or(&[])
    }

    fn literal(&mut self) -> Result<Vec<u8>, String> {
        // after '('
        let mut out = Vec::new();
        let mut depth = 1usize;
        loop {
            let c = self.peek().ok_or("unterminated string")?;
            self.i += 1;
            match c {
                b'\\' => {
                    let e = self.peek().ok_or("unterminated string")?;
                    self.i += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'0'..=b'7' => {
                            let mut v = u32::from(e - b'0');
                            for _ in 0..2 {
                                match self.peek() {
                                    Some(d @ b'0'..=b'7') => {
                                        v = v * 8 + u32::from(d - b'0');
                                        self.i += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push((v & 0xff) as u8);
                        }
                        b'\r' | b'\n' => {}
                        other => out.push(other),
                    }
                }
                b'(' => {
                    depth += 1;
                    out.push(c);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(out);
                    }
                    out.push(c);
                }
                _ => out.push(c),
            }
        }
    }

    fn hex(&mut self) -> Result<Vec<u8>, String> {
        // after '<'
        let mut digits = Vec::new();
        loop {
            let c = self.peek().ok_or("unterminated hex string")?;
            self.i += 1;
            if c == b'>' {
                break;
            }
            if let Some(d) = (c as char).to_digit(16) {
                digits.push(d as u8);
            } else if !is_ws(c) {
                return Err("bad hex string".into());
            }
        }
        if digits.len() % 2 == 1 {
            digits.push(0);
        }
        Ok(digits
            .chunks(2)
            .map(|p| (p.first().copied().unwrap_or(0) << 4) | p.get(1).copied().unwrap_or(0))
            .collect())
    }

    fn name(&mut self) -> String {
        // after '/'
        let w = self.word();
        let mut out = Vec::new();
        let mut i = 0usize;
        while let Some(&c) = w.get(i) {
            if c == b'#'
                && let (Some(a), Some(b)) = (w.get(i + 1), w.get(i + 2))
                && let (Some(a), Some(b)) = ((*a as char).to_digit(16), (*b as char).to_digit(16))
            {
                out.push((a * 16 + b) as u8);
                i += 3;
                continue;
            }
            out.push(c);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    /// One value; `R` references are folded from `n g R`.
    fn value(&mut self, depth: usize) -> Result<Obj, String> {
        if depth > MAX_DEPTH {
            return Err("nesting too deep".into());
        }
        self.skip_ws();
        let c = self.peek().ok_or("unexpected end of file")?;
        match c {
            b'/' => {
                self.i += 1;
                Ok(Obj::Name(self.name()))
            }
            b'(' => {
                self.i += 1;
                Ok(Obj::Str(self.literal()?))
            }
            b'<' if self.b.get(self.i + 1) == Some(&b'<') => {
                self.i += 2;
                let mut d = BTreeMap::new();
                loop {
                    self.skip_ws();
                    match self.peek() {
                        Some(b'>') => {
                            self.i += 2;
                            break;
                        }
                        Some(b'/') => {
                            self.i += 1;
                            let k = self.name();
                            let v = self.value(depth + 1)?;
                            d.insert(k, v);
                        }
                        _ => return Err("bad dictionary".into()),
                    }
                }
                Ok(Obj::Dict(d))
            }
            b'<' => {
                self.i += 1;
                Ok(Obj::Str(self.hex()?))
            }
            b'[' => {
                self.i += 1;
                let mut a = Vec::new();
                loop {
                    self.skip_ws();
                    match self.peek() {
                        Some(b']') => {
                            self.i += 1;
                            break;
                        }
                        None => return Err("unterminated array".into()),
                        _ => a.push(self.value(depth + 1)?),
                    }
                    if a.len() > 10_000_000 {
                        return Err("array too long".into());
                    }
                }
                Ok(Obj::Array(a))
            }
            _ => {
                let w = self.word();
                if w.is_empty() {
                    self.i += 1;
                    return Err(format!("unexpected byte {c:#x}"));
                }
                match w {
                    b"null" => return Ok(Obj::Null),
                    b"true" => return Ok(Obj::Bool(true)),
                    b"false" => return Ok(Obj::Bool(false)),
                    _ => {}
                }
                let s = std::str::from_utf8(w).map_err(|_| "bad token")?;
                let n: f64 = s
                    .parse()
                    .map_err(|_| format!("bad token `{}`", s.chars().take(20).collect::<String>()))?;
                // `n g R`?
                let save = self.i;
                if n >= 0.0 && n.fract() == 0.0 {
                    self.skip_ws();
                    let g = self.word();
                    self.skip_ws();
                    if let Ok(g) = std::str::from_utf8(g).unwrap_or("x").parse::<u16>()
                        && self.peek() == Some(b'R')
                        && self.b.get(self.i + 1).is_none_or(|c| is_ws(*c) || is_delim(*c))
                    {
                        self.i += 1;
                        return Ok(Obj::Ref(n as usize, g));
                    }
                }
                self.i = save;
                Ok(Obj::Num(n))
            }
        }
    }
}

struct File<'a> {
    b: &'a [u8],
    offsets: HashMap<usize, usize>,
    /// The objects held in object streams: the stream's number and the place there.
    packed: HashMap<usize, (usize, usize)>,
    /// The object streams read: their bytes, and where each of their objects starts.
    streams: std::cell::RefCell<HashMap<usize, std::rc::Rc<Unpacked>>>,
    cache: std::cell::RefCell<HashMap<usize, Obj>>,
}

/// An object stream, inflated.
struct Unpacked {
    data: Vec<u8>,
    /// Its objects: number and offset in `data`.
    at: Vec<(usize, usize)>,
}

/// The number `lx` is at.
fn whole(lx: &mut Lexer<'_>) -> Option<usize> {
    lx.skip_ws();
    std::str::from_utf8(lx.word()).ok()?.parse().ok()
}

/// A cross-reference stream's rows, their predictor undone (none, or PNG's Up).
fn xref_rows(d: &BTreeMap<String, Obj>, data: Vec<u8>, width: usize) -> Result<Vec<u8>, String> {
    let parm = |k: &str| d.get("DecodeParms").and_then(|p| p.get(k)).and_then(Obj::num);
    match parm("Predictor") {
        None => return Ok(data),
        Some(p) if p >= 10.0 && parm("Columns") == Some(width as f64) => {}
        Some(_) => return Err("a cross-reference stream's predictor is not read".into()),
    }
    let mut out = Vec::with_capacity(data.len());
    let mut above = vec![0u8; width];
    for row in data.chunks_exact(width + 1) {
        let Some((2, cells)) = row.split_first() else {
            return Err("a cross-reference stream's predictor is not read".into());
        };
        for (a, x) in above.iter_mut().zip(cells) {
            *a = a.wrapping_add(*x);
        }
        out.extend_from_slice(&above);
    }
    Ok(out)
}

fn find_last(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    (0..=hay.len() - needle.len())
        .rev()
        .find(|&i| hay.get(i..i + needle.len()) == Some(needle))
}

impl<'a> File<'a> {
    /// Object `n` (direct values pass through `resolve`).
    fn object(&self, n: usize) -> Result<Obj, String> {
        if let Some(o) = self.cache.borrow().get(&n) {
            return Ok(o.clone());
        }
        let v = match (self.offsets.get(&n), self.packed.get(&n)) {
            (Some(at), _) => self.object_at(n, *at)?,
            (None, Some((stream, place))) => self.unpacked(n, *stream, *place)?,
            (None, None) => return Err(format!("object {n} is not in the cross-reference table")),
        };
        if self.cache.borrow().len() < 100_000 {
            self.cache.borrow_mut().insert(n, v.clone());
        }
        Ok(v)
    }

    /// Object `n`, the `place`th of object stream `stream`.
    fn unpacked(&self, n: usize, stream: usize, place: usize) -> Result<Obj, String> {
        let known = self.streams.borrow().get(&stream).cloned();
        let s = match known {
            Some(s) => s,
            None => {
                let at = *self
                    .offsets
                    .get(&stream)
                    .ok_or_else(|| format!("object {n}: no object stream {stream}"))?;
                let o = self.object_at(stream, at)?;
                if o.get("Type").and_then(Obj::name) != Some("ObjStm") {
                    return Err(format!("object {stream} is not an object stream"));
                }
                let count = |k: &str| o.get(k).and_then(Obj::num).filter(|x| *x >= 0.0);
                let (Some(held), Some(first)) = (count("N"), count("First")) else {
                    return Err(format!("object stream {stream} has no N or First"));
                };
                let data = self.decode(&o)?;
                let mut lx = Lexer { b: &data, i: 0 };
                let mut at = Vec::new();
                while (at.len() as f64) < held {
                    let (Some(id), Some(off)) = (whole(&mut lx), whole(&mut lx)) else {
                        return Err(format!("object stream {stream}: bad object places"));
                    };
                    at.push((id, off.saturating_add(first as usize)));
                }
                let s = std::rc::Rc::new(Unpacked { data, at });
                let mut kept = self.streams.borrow_mut();
                let size: usize = kept.values().map(|s| s.data.len()).sum();
                if (size.saturating_add(s.data.len()) as u64) > MAX_STREAM {
                    return Err("the object streams are too large".into());
                }
                kept.insert(stream, std::rc::Rc::clone(&s));
                s
            }
        };
        match s.at.get(place) {
            Some((id, at)) if *id == n && *at < s.data.len() => Lexer { b: &s.data, i: *at }.value(0),
            _ => Err(format!("object stream {stream} does not hold object {n}")),
        }
    }

    /// Object `n`, at byte `at` of the file.
    fn object_at(&self, n: usize, at: usize) -> Result<Obj, String> {
        let mut lx = Lexer { b: self.b, i: at };
        lx.skip_ws();
        let num = lx.word();
        lx.skip_ws();
        let _gen = lx.word();
        lx.skip_ws();
        let kw = lx.word();
        if std::str::from_utf8(num)
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            != Some(n)
            || kw != b"obj"
        {
            return Err(format!(
                "the cross-reference offset of object {n} does not point at it"
            ));
        }
        let v = lx.value(0)?;
        lx.skip_ws();
        let v = if self.b.get(lx.i..lx.i + 6) == Some(b"stream") {
            lx.i += 6;
            if self.b.get(lx.i) == Some(&b'\r') {
                lx.i += 1;
            }
            if self.b.get(lx.i) == Some(&b'\n') {
                lx.i += 1;
            }
            let Obj::Dict(d) = v else {
                return Err(format!("object {n}: a stream without a dictionary"));
            };
            let len = match d.get("Length") {
                Some(Obj::Num(x)) => *x,
                Some(Obj::Ref(r, _)) if *r != n => self.object(*r)?.num().unwrap_or(-1.0),
                _ => -1.0,
            };
            if !(0.0..=self.b.len() as f64).contains(&len) {
                return Err(format!("object {n}: bad stream length"));
            }
            let end = lx.i.checked_add(len as usize).ok_or("bad stream length")?;
            let data = self
                .b
                .get(lx.i..end)
                .ok_or_else(|| format!("object {n}: the stream runs past the file"))?;
            let mut tail = Lexer { b: self.b, i: end };
            tail.skip_ws();
            if tail.word() != b"endstream" {
                return Err(format!("object {n}: no endstream after its Length"));
            }
            Obj::Stream(d, data.to_vec())
        } else {
            v
        };
        Ok(v)
    }

    /// The objects a cross-reference stream (at byte `at`) lists, into `offsets` and `packed`: its
    /// dictionary, which is the trailer.
    fn xref_stream(&mut self, at: usize) -> Result<Obj, String> {
        let not = || "startxref does not point at a cross-reference table or stream".to_string();
        let n = whole(&mut Lexer { b: self.b, i: at }).ok_or_else(not)?;
        let o = self.object_at(n, at)?;
        if o.get("Type").and_then(Obj::name) != Some("XRef") {
            return Err(not());
        }
        if o.get("Prev").is_some() || o.get("Index").is_some() {
            return Err("an updated cross-reference stream is not read".into());
        }
        let Some(Obj::Array(w)) = o.get("W") else {
            return Err("a cross-reference stream without W".into());
        };
        let w: Vec<usize> = w
            .iter()
            .filter_map(Obj::num)
            .filter(|x| (0.0..=8.0).contains(x))
            .map(|x| x as usize)
            .collect();
        let &[kind, place, index] = w.as_slice() else {
            return Err("a cross-reference stream's W is not three widths".into());
        };
        let width = kind + place + index;
        if width == 0 {
            return Err("a cross-reference stream's rows are empty".into());
        }
        let dict = o.dict().cloned().unwrap_or_default();
        let rows = xref_rows(&dict, self.decode(&o)?, width)?;
        if rows.len() / width > MAX_OBJECTS {
            return Err("too many objects".into());
        }
        let number = |b: &[u8]| b.iter().fold(0usize, |n, x| (n << 8) | usize::from(*x));
        for (n, row) in rows.chunks_exact(width).enumerate() {
            let (a, rest) = row.split_at(kind);
            let (b, c) = rest.split_at(place);
            match if kind == 0 { 1 } else { number(a) } {
                1 if number(b) >= self.b.len() => {
                    return Err(format!("object {n} lies past the end of the file"));
                }
                1 => {
                    self.offsets.insert(n, number(b));
                }
                2 => {
                    self.packed.insert(n, (number(b), number(c)));
                }
                _ => {}
            }
        }
        Ok(Obj::Dict(dict))
    }

    fn resolve(&self, o: &Obj) -> Result<Obj, String> {
        match o {
            Obj::Ref(n, _) => self.object(*n),
            x => Ok(x.clone()),
        }
    }

    fn get(&self, o: &Obj, k: &str) -> Result<Obj, String> {
        match o.get(k) {
            Some(v) => self.resolve(v),
            None => Ok(Obj::Null),
        }
    }

    /// A stream's decoded bytes (no filter, or FlateDecode).
    fn decode(&self, o: &Obj) -> Result<Vec<u8>, String> {
        let Obj::Stream(d, data) = o else {
            return Err("not a stream".into());
        };
        match d.get("Filter") {
            None => Ok(data.clone()),
            Some(Obj::Name(f)) if f == "FlateDecode" => inflate(data),
            Some(Obj::Array(a)) if a.len() == 1 && a.first().and_then(Obj::name) == Some("FlateDecode") => {
                inflate(data)
            }
            Some(f) => Err(format!("unsupported filter {f:?}")),
        }
    }
}

fn inflate(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(data)
        .take(MAX_STREAM)
        .read_to_end(&mut out)
        .map_err(|e| format!("cannot inflate a stream: {e}"))?;
    Ok(out)
}

/// A font's code → text map (`ToUnicode`), and its code width (1 or 2 bytes).
struct Decoder {
    two: bool,
    map: HashMap<u32, String>,
}

impl Decoder {
    fn text(&self, s: &[u8]) -> String {
        if self.two {
            s.chunks(2)
                .map(|p| {
                    let c = (u32::from(p.first().copied().unwrap_or(0)) << 8)
                        | u32::from(p.get(1).copied().unwrap_or(0));
                    self.map.get(&c).cloned().unwrap_or_else(|| "\u{fffd}".into())
                })
                .collect()
        } else {
            s.iter()
                .map(|b| {
                    self.map
                        .get(&u32::from(*b))
                        .cloned()
                        .unwrap_or_else(|| char::from(*b).to_string())
                })
                .collect()
        }
    }
}

fn utf16(b: &[u8]) -> String {
    let u: Vec<u16> = b
        .chunks(2)
        .map(|p| {
            (u16::from(p.first().copied().unwrap_or(0)) << 8) | u16::from(p.get(1).copied().unwrap_or(0))
        })
        .collect();
    String::from_utf16_lossy(&u)
}

fn code(b: &[u8]) -> u32 {
    b.iter().take(4).fold(0u32, |a, x| (a << 8) | u32::from(*x))
}

/// Parses a ToUnicode CMap's `bfchar` and `bfrange` sections.
fn parse_cmap(text: &[u8]) -> HashMap<u32, String> {
    let mut map = HashMap::new();
    let mut lx = Lexer { b: text, i: 0 };
    let mut toks: Vec<Obj> = Vec::new();
    let mut guard = 0usize;
    while lx.i < text.len() && guard < 2_000_000 {
        guard += 1;
        lx.skip_ws();
        let Some(c) = lx.peek() else { break };
        if c == b'<' || c == b'[' || c == b'/' || c == b'(' {
            match lx.value(0) {
                Ok(v) => toks.push(v),
                Err(_) => break,
            }
            continue;
        }
        let w = lx.word();
        if w.is_empty() {
            lx.i += 1;
            continue;
        }
        match w {
            b"endbfchar" => {
                for p in toks.chunks(2) {
                    if let [Obj::Str(src), Obj::Str(dst)] = p
                        && map.len() < 1_000_000
                    {
                        map.insert(code(src), utf16(dst));
                    }
                }
                toks.clear();
            }
            b"endbfrange" => {
                for p in toks.chunks(3) {
                    if let [Obj::Str(lo), Obj::Str(hi), dst] = p {
                        let (lo, hi) = (code(lo), code(hi));
                        for (k, c) in (lo..=hi.min(lo.saturating_add(65_535))).enumerate() {
                            let t = match dst {
                                Obj::Str(d) => {
                                    let mut u: Vec<u16> = d
                                        .chunks(2)
                                        .map(|p| {
                                            (u16::from(p.first().copied().unwrap_or(0)) << 8)
                                                | u16::from(p.get(1).copied().unwrap_or(0))
                                        })
                                        .collect();
                                    if let Some(last) = u.last_mut() {
                                        *last = last.wrapping_add(k as u16);
                                    }
                                    String::from_utf16_lossy(&u)
                                }
                                Obj::Array(a) => match a.get(k) {
                                    Some(Obj::Str(d)) => utf16(d),
                                    _ => continue,
                                },
                                _ => continue,
                            };
                            if map.len() < 1_000_000 {
                                map.insert(c, t);
                            }
                        }
                    }
                }
                toks.clear();
            }
            _ => {
                if !matches!(w, b"beginbfchar" | b"beginbfrange") {
                    toks.clear();
                }
            }
        }
    }
    map
}

struct Walk<'f, 'a> {
    f: &'f File<'a>,
    fonts: BTreeMap<String, FontInfo>,
    decoders: HashMap<String, std::rc::Rc<Decoder>>,
    /// The text of each marked-content id, by the `StructParents` key of its stream.
    mcid_text: HashMap<(i64, i64), String>,
}

/// The marked content of the stream being walked.
struct Marks<'u> {
    /// The stream's `StructParents` key.
    key: Option<i64>,
    /// The open sequences, with their MCID when they have one.
    stack: Vec<Option<i64>>,
    /// Painted from inside marked content of the stream that painted it.
    inside: bool,
    /// An `EMC` without its start, or a sequence left open.
    unbalanced: bool,
    /// The depth of the marked content whose `ActualText` stands for what it draws.
    said: Option<usize>,
    untagged: &'u mut String,
    /// The fill colour in effect where the stream starts (a form inherits its caller's).
    fill: [f64; 3],
    /// Where the fill colours of shapes and text are noted.
    colors: &'u mut Colors,
}

/// The fill colours of one page (see [`PageInfo::fills`]).
#[derive(Default)]
struct Colors {
    fills: Vec<[f64; 3]>,
    text: Vec<[f64; 3]>,
}

impl Walk<'_, '_> {
    fn font(&mut self, key: &str, fo: &Obj) -> Result<std::rc::Rc<Decoder>, String> {
        if let Some(d) = self.decoders.get(key) {
            return Ok(std::rc::Rc::clone(d));
        }
        let subtype = self.f.get(fo, "Subtype")?.name().unwrap_or("").to_string();
        let base = self.f.get(fo, "BaseFont")?.name().unwrap_or("").to_string();
        let tu = self.f.get(fo, "ToUnicode")?;
        let map = match &tu {
            Obj::Stream(..) => parse_cmap(&self.f.decode(&tu)?),
            _ => HashMap::new(),
        };
        let two = subtype == "Type0";
        let mut cid_subtype = None;
        let descriptor = if two {
            let desc = self.f.get(fo, "DescendantFonts")?;
            let first = match &desc {
                Obj::Array(a) => a
                    .first()
                    .map(|x| self.f.resolve(x))
                    .transpose()?
                    .unwrap_or(Obj::Null),
                _ => Obj::Null,
            };
            cid_subtype = first.get("Subtype").and_then(Obj::name).map(str::to_string);
            self.f.get(&first, "FontDescriptor")?
        } else {
            self.f.get(fo, "FontDescriptor")?
        };
        let file_key = ["FontFile", "FontFile2", "FontFile3"]
            .into_iter()
            .find(|k| matches!(descriptor.get(k), Some(Obj::Ref(..))));
        let embedded = file_key.is_some();
        let file = match file_key {
            Some(k) => {
                let ff = self.f.get(&descriptor, k)?;
                Some(match ff.get("Subtype").and_then(Obj::name) {
                    Some(st) => format!("{k}/{st}"),
                    None => k.to_string(),
                })
            }
            None => None,
        };
        self.fonts.insert(
            key.to_string(),
            FontInfo {
                resource: String::new(),
                base_font: base,
                subtype,
                embedded,
                to_unicode: matches!(tu, Obj::Stream(..)),
                file,
                cid_subtype,
                invisible_only: true,
            },
        );
        let d = std::rc::Rc::new(Decoder { two, map });
        self.decoders.insert(key.to_string(), std::rc::Rc::clone(&d));
        Ok(d)
    }

    /// Text drawn: to the page's text, to its marked content's (the innermost with an `MCID`),
    /// or to the page's untagged text when it is in no marked content at all.
    fn put(&mut self, s: &str, out: &mut String, ctx: &mut Marks<'_>) {
        if ctx.said.is_some() {
            return;
        }
        if out.len() < MAX_PAGE_TEXT {
            out.push_str(s);
        }
        match (ctx.stack.iter().rev().find_map(|m| *m), ctx.key) {
            (Some(mcid), Some(key)) => {
                let t = self.mcid_text.entry((key, mcid)).or_default();
                if t.len() < MAX_PAGE_TEXT {
                    t.push_str(s);
                }
            }
            _ if ctx.stack.is_empty() && !ctx.inside && ctx.untagged.len() < MAX_PAGE_TEXT => {
                ctx.untagged.push_str(s);
            }
            _ => {}
        }
    }

    /// Walks a content stream: text to `out`, images counted, forms followed.
    fn content(
        &mut self,
        data: &[u8],
        res: &Obj,
        out: &mut String,
        images: &mut usize,
        depth: usize,
        marks: &mut Marks<'_>,
    ) -> Result<(), String> {
        if depth > 16 {
            return Err("forms nested too deep".into());
        }
        let fonts = self.f.get(res, "Font")?;
        let xobjects = self.f.get(res, "XObject")?;
        let mut lx = Lexer { b: data, i: 0 };
        let mut stack: Vec<Obj> = Vec::new();
        let mut font: Option<std::rc::Rc<Decoder>> = None;
        // the font's key, and the text render mode and fill colour with the ones `q` saved
        let mut font_key: Option<String> = None;
        let mut mode = 0i64;
        let mut fill = marks.fill;
        let mut saved: Vec<(i64, [f64; 3])> = Vec::new();
        let mut line_y: Option<f64> = None;
        let mut guard = 0usize;
        while lx.i < data.len() {
            guard += 1;
            if guard > 50_000_000 {
                return Err("content stream too long".into());
            }
            lx.skip_ws();
            let Some(c) = lx.peek() else { break };
            if matches!(c, b'/' | b'(' | b'<' | b'[')
                || c.is_ascii_digit()
                || c == b'-'
                || c == b'.'
                || c == b'+'
            {
                stack.push(lx.value(0)?);
                if stack.len() > 100_000 {
                    return Err("operand stack too deep".into());
                }
                continue;
            }
            let op = lx.word();
            if op.is_empty() {
                lx.i += 1;
                continue;
            }
            // text shown visibly: its fill colour is noted
            if matches!(op, b"Tj" | b"'" | b"\"" | b"TJ") && mode != 3 && marks.colors.text.len() < MAX_COLORS
            {
                marks.colors.text.push(fill);
            }
            // text shown visibly: its font is drawn
            if matches!(op, b"Tj" | b"'" | b"\"" | b"TJ")
                && mode != 3
                && let Some(fi) = font_key.as_ref().and_then(|k| self.fonts.get_mut(k))
            {
                fi.invisible_only = false;
            }
            match op {
                b"Tf" => {
                    if let Some(Obj::Name(n)) = stack.first() {
                        let key = match fonts.get(n) {
                            Some(Obj::Ref(r, _)) => format!("{r}"),
                            _ => n.clone(),
                        };
                        let fo = self.f.get(&fonts, n)?;
                        let d = self.font(&key, &fo)?;
                        if let Some(fi) = self.fonts.get_mut(&key)
                            && fi.resource.is_empty()
                        {
                            fi.resource = n.clone();
                        }
                        font = Some(d);
                        font_key = Some(key);
                    }
                }
                b"Tr" => {
                    mode = stack.first().and_then(Obj::num).map_or(0, |m| m as i64);
                }
                b"q" if saved.len() < 1024 => saved.push((mode, fill)),
                b"Q" => (mode, fill) = saved.pop().unwrap_or((0, marks.fill)),
                // the fill colour (DeviceRGB)
                b"rg" => {
                    let c = |i: usize| stack.get(i).and_then(Obj::num).unwrap_or(0.0);
                    fill = [c(0), c(1), c(2)];
                }
                b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*"
                    if marks.colors.fills.len() < MAX_COLORS =>
                {
                    marks.colors.fills.push(fill);
                }
                b"Tj" | b"'" | b"\"" => {
                    if let (Some(Obj::Str(s)), Some(d)) = (stack.last(), &font) {
                        let t = d.text(s);
                        self.put(&t, out, marks);
                    }
                }
                b"TJ" => {
                    if let (Some(Obj::Array(a)), Some(d)) = (stack.last(), &font) {
                        let d = std::rc::Rc::clone(d);
                        for x in a {
                            match x {
                                Obj::Str(s) => {
                                    let t = d.text(s);
                                    self.put(&t, out, marks);
                                }
                                Obj::Num(n) if *n < -250.0 && !out.ends_with(' ') => {
                                    self.put(" ", out, marks);
                                }
                                _ => {}
                            }
                        }
                    }
                }
                // marked content (ISO 32000-1 §14.6): its MCID, if any
                b"BDC" => {
                    if marks.stack.len() > 1024 {
                        return Err("marked content nested too deep".into());
                    }
                    let mcid = stack
                        .last()
                        .and_then(|p| p.get("MCID"))
                        .and_then(Obj::num)
                        .map(|n| n as i64);
                    marks.stack.push(mcid);
                    // its own text stands for what it draws
                    let said = stack.last().and_then(|p| p.get("ActualText")).and_then(text_of);
                    if let Some(t) = said.filter(|_| marks.said.is_none()) {
                        self.put(&t, out, marks);
                        marks.said = Some(marks.stack.len());
                    }
                }
                b"BMC" => {
                    if marks.stack.len() > 1024 {
                        return Err("marked content nested too deep".into());
                    }
                    marks.stack.push(None);
                }
                b"EMC" => {
                    if marks.said == Some(marks.stack.len()) {
                        marks.said = None;
                    }
                    if marks.stack.pop().is_none() {
                        marks.unbalanced = true;
                    }
                }
                b"Tm" => {
                    // a new line when the baseline moves (the runs of one line join)
                    let y = stack.get(5).and_then(Obj::num);
                    if let (Some(y), Some(prev)) = (y, line_y)
                        && (y - prev).abs() > 0.5
                        && !out.is_empty()
                        && !out.ends_with('\n')
                    {
                        out.push('\n');
                    }
                    line_y = y.or(line_y);
                }
                b"Do" => {
                    if let Some(Obj::Name(n)) = stack.first() {
                        let x = self.f.get(&xobjects, n)?;
                        match self.f.get(&x, "Subtype")?.name() {
                            Some("Image") => *images += 1,
                            Some("Form") => {
                                let inner = self.f.decode(&x)?;
                                let r = match self.f.get(&x, "Resources")? {
                                    Obj::Null => res.clone(),
                                    r => r,
                                };
                                // a form's marked content has its own key (else its caller's)
                                let key = self
                                    .f
                                    .get(&x, "StructParents")?
                                    .num()
                                    .map(|k| k as i64)
                                    .or(marks.key);
                                let inside = marks.inside || !marks.stack.is_empty();
                                let mut inner_marks = Marks {
                                    key,
                                    stack: Vec::new(),
                                    inside,
                                    unbalanced: false,
                                    said: None,
                                    untagged: &mut *marks.untagged,
                                    fill,
                                    colors: &mut *marks.colors,
                                };
                                self.content(&inner, &r, out, images, depth + 1, &mut inner_marks)?;
                                let bad = inner_marks.unbalanced || !inner_marks.stack.is_empty();
                                marks.unbalanced |= bad;
                            }
                            _ => {}
                        }
                    }
                }
                b"BI" => return Err("inline images are not read".into()),
                _ => {}
            }
            stack.clear();
        }
        Ok(())
    }
}

/// The objects a cross-reference table (at byte `at`) lists, into `offsets`: the trailer.
fn xref_table(bytes: &[u8], at: usize, offsets: &mut HashMap<usize, usize>) -> Result<Obj, String> {
    let mut lx = Lexer { b: bytes, i: at };
    let _xref = lx.word();
    loop {
        lx.skip_ws();
        if bytes.get(lx.i..lx.i + 7) == Some(b"trailer") {
            lx.i += 7;
            break;
        }
        let start: usize = std::str::from_utf8(lx.word())
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or("bad xref subsection")?;
        lx.skip_ws();
        let count: usize = std::str::from_utf8(lx.word())
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or("bad xref subsection")?;
        if count > MAX_OBJECTS || offsets.len() + count > MAX_OBJECTS {
            return Err("too many objects".into());
        }
        for k in 0..count {
            lx.skip_ws();
            let off: usize = std::str::from_utf8(lx.word())
                .ok()
                .and_then(|s| s.parse().ok())
                .ok_or("bad xref entry")?;
            lx.skip_ws();
            let _gen = lx.word();
            lx.skip_ws();
            let kind = lx.word();
            if kind == b"n" {
                if off >= bytes.len() {
                    return Err(format!("object {} lies past the end of the file", start + k));
                }
                offsets.insert(start + k, off);
            } else if kind != b"f" {
                return Err("bad xref entry".into());
            }
        }
    }
    lx.value(0)
}

/// Reads `bytes` as a PDF: the structure, the pages and their text. Errors name what is wrong.
pub fn inspect(bytes: &[u8]) -> Result<PdfInfo, String> {
    let head = bytes.get(..8).ok_or("not a PDF: too short")?;
    if !head.starts_with(b"%PDF-") {
        return Err("not a PDF: no %PDF- header".into());
    }
    let version = String::from_utf8_lossy(head.get(5..8).unwrap_or(&[])).into_owned();
    let tail_from = bytes.len().saturating_sub(1024);
    let tail = bytes.get(tail_from..).unwrap_or(&[]);
    if find_last(tail, b"%%EOF").is_none() {
        return Err("no %%EOF at the end".into());
    }
    let sx = find_last(tail, b"startxref").ok_or("no startxref")? + tail_from;
    let mut lx = Lexer { b: bytes, i: sx + 9 };
    lx.skip_ws();
    let xref: usize = std::str::from_utf8(lx.word())
        .ok()
        .and_then(|s| s.parse().ok())
        .ok_or("bad startxref offset")?;
    let mut f = File {
        b: bytes,
        offsets: HashMap::new(),
        packed: HashMap::new(),
        streams: Default::default(),
        cache: Default::default(),
    };
    let trailer = if (Lexer { b: bytes, i: xref }).word() == b"xref" {
        xref_table(bytes, xref, &mut f.offsets)?
    } else {
        f.xref_stream(xref)?
    };
    // every object listed reads
    let mut ids: Vec<usize> = f.offsets.keys().chain(f.packed.keys()).copied().collect();
    ids.sort_unstable();
    for n in &ids {
        f.object(*n)?;
    }
    let root = f.get(&trailer, "Root")?;
    if root.get("Type").and_then(Obj::name) != Some("Catalog") {
        return Err("the trailer's Root is not a Catalog".into());
    }
    let title = text_of(&f.get(&f.get(&trailer, "Info")?, "Title")?);
    // the page tree, in order (with each page's object number)
    let mut leaves: Vec<Obj> = Vec::new();
    let mut page_ids: HashMap<usize, usize> = HashMap::new();
    let mut todo: Vec<(Obj, usize, Option<usize>)> = vec![(f.get(&root, "Pages")?, 0, None)];
    while let Some((node, depth, id)) = todo.pop() {
        if depth > MAX_DEPTH || leaves.len() > 100_000 {
            return Err("page tree too deep or too large".into());
        }
        match node.get("Type").and_then(Obj::name) {
            Some("Pages") => {
                let kids = f.get(&node, "Kids")?;
                let Obj::Array(k) = kids else {
                    return Err("a Pages node without Kids".into());
                };
                for kid in k.iter().rev() {
                    let kid_id = match kid {
                        Obj::Ref(n, _) => Some(*n),
                        _ => None,
                    };
                    todo.push((f.resolve(kid)?, depth + 1, kid_id));
                }
            }
            Some("Page") => {
                if let Some(id) = id {
                    page_ids.entry(id).or_insert(leaves.len());
                }
                leaves.push(node);
            }
            _ => return Err("a page tree node that is neither Pages nor Page".into()),
        }
    }
    let count = f.get(&f.get(&root, "Pages")?, "Count")?.num().unwrap_or(-1.0);
    if count != leaves.len() as f64 {
        return Err(format!(
            "the page tree's Count ({count}) is not its number of pages ({})",
            leaves.len()
        ));
    }
    let mut walk = Walk {
        f: &f,
        fonts: BTreeMap::new(),
        decoders: HashMap::new(),
        mcid_text: HashMap::new(),
    };
    let mut parents = HashMap::new();
    let tree = f.get(&f.get(&root, "StructTreeRoot")?, "ParentTree")?;
    parent_tree(&f, &tree, &mut parents, 0)?;
    let mut pages = Vec::new();
    for p in &leaves {
        let links = links(&f, p, &page_ids, &parents)?;
        let mb = f.get(p, "MediaBox")?;
        let Obj::Array(m) = &mb else {
            return Err("a page without a MediaBox".into());
        };
        let n = |i: usize| m.get(i).and_then(Obj::num).unwrap_or(0.0);
        let res = f.get(p, "Resources")?;
        let mut data = Vec::new();
        match f.get(p, "Contents")? {
            s @ Obj::Stream(..) => data = f.decode(&s)?,
            Obj::Array(a) => {
                for x in &a {
                    data.extend(f.decode(&f.resolve(x)?)?);
                    data.push(b'\n');
                }
            }
            _ => {}
        }
        let mut text = String::new();
        let mut images = 0usize;
        let mut untagged = String::new();
        let mut colors = Colors::default();
        let key = f.get(p, "StructParents")?.num().map(|k| k as i64);
        let mut marks = Marks {
            key,
            stack: Vec::new(),
            inside: false,
            unbalanced: false,
            said: None,
            untagged: &mut untagged,
            fill: [0.0, 0.0, 0.0],
            colors: &mut colors,
        };
        walk.content(&data, &res, &mut text, &mut images, 0, &mut marks)?;
        let unbalanced = marks.unbalanced || !marks.stack.is_empty();
        pages.push(PageInfo {
            width: n(2) - n(0),
            height: n(3) - n(1),
            text,
            images,
            untagged_text: untagged,
            unbalanced_marks: unbalanced,
            fills: colors.fills,
            text_fills: colors.text,
            links,
        });
    }
    let lang = text_of(&f.get(&root, "Lang")?);
    let marked = f.get(&f.get(&root, "MarkInfo")?, "Marked")? == Obj::Bool(true);
    let outline = outline(&f, &f.get(&root, "Outlines")?, &page_ids)?;
    let mut issues = Vec::new();
    let structure = structure(
        &f,
        &f.get(&root, "StructTreeRoot")?,
        &page_ids,
        &walk.mcid_text,
        &mut issues,
    )?;
    let conformance = conformance(&f, bytes, &trailer, &root)?;
    Ok(PdfInfo {
        conformance,
        version,
        objects: ids.len(),
        pages,
        fonts: walk.fonts.into_values().collect(),
        title,
        lang,
        marked,
        outline,
        structure,
        structure_issues: issues,
    })
}

/// The text between `<tag>` (or `<tag …>`) and `</tag>` in `xml`, unescaped; or the value of
/// an attribute `tag="…"`.
fn xml_value(xml: &str, tag: &str) -> Option<String> {
    let unescape = |v: &str| {
        v.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&amp;", "&")
    };
    let open = format!("<{tag}");
    if let Some(at) = xml.find(&open) {
        let rest = xml.get(at + open.len()..)?;
        if rest.starts_with('>') || rest.starts_with(' ') {
            let body = rest.get(rest.find('>')? + 1..)?;
            let end = body.find(&format!("</{tag}>"))?;
            return Some(unescape(body.get(..end)?.trim()));
        }
    }
    let attr = format!("{tag}=\"");
    let at = xml.find(&attr)? + attr.len();
    let rest = xml.get(at..)?;
    Some(unescape(rest.get(..rest.find('"')?)?))
}

/// What the file says it conforms to (its metadata), and the parts PDF/A and PDF/UA look at.
fn conformance(f: &File<'_>, bytes: &[u8], trailer: &Obj, root: &Obj) -> Result<Conformance, String> {
    let mut c = Conformance {
        file_id: matches!(trailer.get("ID"), Some(Obj::Array(a)) if a.len() == 2),
        encrypted: trailer.get("Encrypt").is_some(),
        binary_comment: bytes.split(|b| *b == b'\n').nth(1).is_some_and(|l| {
            l.first() == Some(&b'%') && l.len() >= 5 && l.iter().skip(1).take(4).all(|b| *b >= 128)
        }),
        display_doc_title: f.get(&f.get(root, "ViewerPreferences")?, "DisplayDocTitle")? == Obj::Bool(true),
        producer: text_of(&f.get(&f.get(trailer, "Info")?, "Producer")?),
        ..Conformance::default()
    };
    let meta = f.get(root, "Metadata")?;
    if let Obj::Stream(d, _) = &meta {
        c.xmp_filtered = d.contains_key("Filter");
        let x = String::from_utf8_lossy(&f.decode(&meta)?).into_owned();
        c.xmp_title = x
            .find("<dc:title")
            .and_then(|at| x.get(at..))
            .and_then(|t| xml_value(t, "rdf:li"));
        c.xmp_producer = xml_value(&x, "pdf:Producer");
        c.pdf_a = match (xml_value(&x, "pdfaid:part"), xml_value(&x, "pdfaid:conformance")) {
            (Some(p), Some(l)) => Some(format!("{p}{l}")),
            (Some(p), None) => Some(p),
            _ => None,
        };
        c.pdf_ua = xml_value(&x, "pdfuaid:part");
        c.ua_schema_described =
            x.contains("<pdfaSchema:namespaceURI>http://www.aiim.org/pdfua/ns/id/</pdfaSchema:namespaceURI>");
        c.xmp = Some(x);
    }
    if let Obj::Array(intents) = f.get(root, "OutputIntents")? {
        for i in intents.iter().take(64) {
            let i = f.resolve(i)?;
            let prof = f.get(&i, "DestOutputProfile")?;
            let profile = match &prof {
                Obj::Stream(..) => {
                    let b = f.decode(&prof)?;
                    let tag =
                        |at: usize| String::from_utf8_lossy(b.get(at..at + 4).unwrap_or(&[])).into_owned();
                    let size = b
                        .get(0..4)
                        .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]) as usize);
                    Some(IccInfo {
                        version: b.get(8).copied().unwrap_or(0),
                        class: tag(12),
                        colour_space: tag(16),
                        n: prof.get("N").and_then(Obj::num).map(|n| n as usize),
                        size_ok: size == Some(b.len()) && b.get(36..40) == Some(b"acsp"),
                    })
                }
                _ => None,
            };
            c.output_intents.push(OutputIntentInfo {
                subtype: i.get("S").and_then(Obj::name).unwrap_or("").to_string(),
                profile,
            });
        }
    }
    Ok(c)
}

/// The page a destination goes to (an explicit destination: `[page …]`).
fn dest_page(f: &File<'_>, item: &Obj, pages: &HashMap<usize, usize>) -> Result<Option<usize>, String> {
    let mut dest = f.get(item, "Dest")?;
    if dest == Obj::Null {
        // a GoTo action
        dest = f.get(&f.get(item, "A")?, "D")?;
    }
    Ok(match dest {
        Obj::Array(a) => match a.first() {
            Some(Obj::Ref(n, _)) => pages.get(n).copied(),
            _ => None,
        },
        _ => None,
    })
}

/// Most annotations read on a page.
const MAX_ANNOTS: usize = 10_000;

/// The link annotations of page `page`.
fn links(
    f: &File<'_>,
    page: &Obj,
    pages: &HashMap<usize, usize>,
    parents: &HashMap<i64, Obj>,
) -> Result<Vec<LinkInfo>, String> {
    let Obj::Array(annots) = f.get(page, "Annots")? else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for r in annots.iter().take(MAX_ANNOTS) {
        let a = f.resolve(r)?;
        if a.get("Subtype").and_then(Obj::name) != Some("Link") {
            continue;
        }
        let rect = match f.get(&a, "Rect")? {
            Obj::Array(x) => [0, 1, 2, 3].map(|i| x.get(i).and_then(Obj::num).unwrap_or(0.0)),
            _ => [0.0; 4],
        };
        let key = a.get("StructParent").and_then(Obj::num).map(|k| k as i64);
        let element = match key.and_then(|k| parents.get(&k)) {
            Some(e) => f.resolve(e)?,
            None => Obj::Null,
        };
        let holds = match element.get("K") {
            Some(Obj::Array(k)) => k.iter().any(|k| k.get("Obj") == Some(r)),
            _ => false,
        };
        out.push(LinkInfo {
            url: text_of(&f.get(&f.get(&a, "A")?, "URI")?),
            page: dest_page(f, &a, pages)?,
            rect,
            contents: text_of(&f.get(&a, "Contents")?).unwrap_or_default(),
            element: element
                .get("S")
                .and_then(Obj::name)
                .filter(|_| holds)
                .map(str::to_string),
        });
    }
    Ok(out)
}

/// The outline's entries, depth first.
fn outline(f: &File<'_>, root: &Obj, pages: &HashMap<usize, usize>) -> Result<Vec<OutlineEntry>, String> {
    let mut out = Vec::new();
    // (the first child of a level, its depth)
    let mut todo: Vec<(Obj, usize)> = Vec::new();
    if let o @ Obj::Dict(_) = f.get(root, "First")? {
        todo.push((o, 0));
    }
    let mut seen = std::collections::HashSet::new();
    while let Some((item, depth)) = todo.pop() {
        if depth > MAX_DEPTH || out.len() >= MAX_NODES {
            return Err("outline too deep or too large".into());
        }
        out.push(OutlineEntry {
            depth,
            title: text_of(&f.get(&item, "Title")?).unwrap_or_default(),
            page: dest_page(f, &item, pages)?,
        });
        // the next sibling after this entry's children
        if let Some(Obj::Ref(n, _)) = item.get("Next")
            && seen.insert(*n)
        {
            todo.push((f.object(*n)?, depth));
        }
        if let Some(Obj::Ref(n, _)) = item.get("First")
            && seen.insert(*n)
        {
            todo.push((f.object(*n)?, depth + 1));
        }
    }
    Ok(out)
}

/// The parent tree: for each key, the elements of its marked-content ids (or the element of an
/// object reference).
fn parent_tree(f: &File<'_>, node: &Obj, out: &mut HashMap<i64, Obj>, depth: usize) -> Result<(), String> {
    if depth > MAX_DEPTH || out.len() > MAX_NODES {
        return Err("parent tree too deep or too large".into());
    }
    if let Obj::Array(nums) = f.get(node, "Nums")? {
        for pair in nums.chunks(2) {
            if let (Some(Obj::Num(k)), Some(v)) = (pair.first(), pair.get(1)) {
                out.insert(*k as i64, f.resolve(v)?);
            }
        }
    }
    if let Obj::Array(kids) = f.get(node, "Kids")? {
        for k in &kids {
            parent_tree(f, &f.resolve(k)?, out, depth + 1)?;
        }
    }
    Ok(())
}

/// The entries of the structure tree's `IDTree` (a name tree, ISO 32000-1 §7.9.6): element
/// `ID` to the element's reference.
fn id_tree(f: &File<'_>, node: &Obj, out: &mut HashMap<Vec<u8>, Obj>, depth: usize) -> Result<(), String> {
    if depth > MAX_DEPTH || out.len() >= MAX_NODES {
        return Err("IDTree too deep or too large".into());
    }
    if let Some(Obj::Array(a)) = node.get("Names").map(|n| f.resolve(n)).transpose()? {
        for pair in a.chunks(2) {
            if let [Obj::Str(k), v] = pair {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    if let Some(Obj::Array(kids)) = node.get("Kids").map(|n| f.resolve(n)).transpose()? {
        for k in &kids {
            id_tree(f, &f.resolve(k)?, out, depth + 1)?;
        }
    }
    Ok(())
}

/// The structure tree, depth first, with the text of each element's marked content; what does
/// not hold together goes to `issues`.
fn structure(
    f: &File<'_>,
    root: &Obj,
    pages: &HashMap<usize, usize>,
    mcid_text: &HashMap<(i64, i64), String>,
    issues: &mut Vec<String>,
) -> Result<Vec<StructNode>, String> {
    let mut out = Vec::new();
    if *root == Obj::Null {
        return Ok(out);
    }
    let mut parents = HashMap::new();
    parent_tree(f, &f.get(root, "ParentTree")?, &mut parents, 0)?;
    let mut ids = HashMap::new();
    id_tree(f, &f.get(root, "IDTree")?, &mut ids, 0)?;
    let page_of = |o: &Obj| match o {
        Obj::Ref(n, _) => pages.get(n).copied(),
        _ => None,
    };
    let kids = |o: &Obj| -> Vec<Obj> {
        match o.get("K") {
            Some(Obj::Array(a)) => a.clone(),
            Some(x) => vec![x.clone()],
            None => Vec::new(),
        }
    };
    // (an element's reference, its depth), in reverse document order
    let mut todo: Vec<(Obj, usize)> = kids(root).into_iter().rev().map(|k| (k, 0)).collect();
    let mut seen = std::collections::HashSet::new();
    while let Some((r, depth)) = todo.pop() {
        if depth > MAX_DEPTH || out.len() >= MAX_NODES {
            return Err("structure tree too deep or too large".into());
        }
        let id = match &r {
            Obj::Ref(n, _) => {
                if !seen.insert(*n) {
                    issues.push(format!("element {n} is reached twice"));
                    continue;
                }
                Some(*n)
            }
            _ => None,
        };
        let e = f.resolve(&r)?;
        if e.get("S").is_none() {
            continue;
        }
        let pg = e.get("Pg").cloned();
        let mut text = String::new();
        let mut children = Vec::new();
        for k in kids(&e) {
            let (mcid, kpg, stm) = match &k {
                Obj::Num(n) => (Some(*n as i64), pg.clone(), None),
                Obj::Dict(d) if d.get("Type").and_then(Obj::name) == Some("MCR") => (
                    d.get("MCID").and_then(Obj::num).map(|n| n as i64),
                    d.get("Pg").cloned().or_else(|| pg.clone()),
                    d.get("Stm").cloned(),
                ),
                Obj::Ref(..) => {
                    children.push(k);
                    continue;
                }
                _ => continue,
            };
            let Some(mcid) = mcid else { continue };
            // the key of the stream that holds the content
            let holder = match &stm {
                Some(s) => f.resolve(s)?,
                None => match &kpg {
                    Some(p) => f.resolve(p)?,
                    None => Obj::Null,
                },
            };
            let key = holder.get("StructParents").and_then(Obj::num).map(|k| k as i64);
            let Some(key) = key else {
                issues.push(format!(
                    "marked content {mcid} is in a stream without StructParents"
                ));
                continue;
            };
            // (graphics have no text; their id must still be in the parent tree)
            if let Some(t) = mcid_text.get(&(key, mcid)) {
                text.push_str(t);
            }
            let back = match parents.get(&key) {
                Some(Obj::Array(a)) => a.get(usize::try_from(mcid).unwrap_or(usize::MAX)).cloned(),
                _ => None,
            };
            let ok = matches!((&back, id), (Some(Obj::Ref(b, _)), Some(id)) if *b == id);
            if !ok {
                issues.push(format!(
                    "the parent tree does not map marked content {mcid} of key {key} back to its element"
                ));
            }
        }
        // the Scope of its attributes (a dictionary, or an array of them)
        let attrs = match e.get("A") {
            Some(a) => f.resolve(a)?,
            None => Obj::Null,
        };
        let attr = |key: &str| -> Option<Obj> {
            match &attrs {
                Obj::Array(a) => a
                    .iter()
                    .filter_map(|x| f.resolve(x).ok())
                    .find_map(|d| d.get(key).cloned()),
                d => d.get(key).cloned(),
            }
        };
        let scope = attr("Scope").and_then(|o| o.name().map(str::to_string));
        let col_span = attr("ColSpan")
            .and_then(|o| o.num())
            .filter(|n| *n >= 0.0)
            .map(|n| n as usize);
        let headers = match attr("Headers").map(|h| f.resolve(&h)) {
            Some(Ok(Obj::Array(a))) => a.iter().filter_map(text_of).collect(),
            _ => Vec::new(),
        };
        let elem_id = e.get("ID").and_then(text_of);
        if let Some(i) = &elem_id {
            let mapped = matches!((ids.get(i.as_bytes()), id), (Some(Obj::Ref(b, _)), Some(me)) if *b == me);
            if !mapped {
                issues.push(format!("the IDTree does not map ID `{i}` to its element"));
            }
        }
        out.push(StructNode {
            depth,
            role: e.get("S").and_then(Obj::name).unwrap_or("").to_string(),
            title: e.get("T").and_then(text_of),
            alt: e.get("Alt").and_then(text_of),
            said: e.get("ActualText").and_then(text_of),
            lang: e.get("Lang").and_then(text_of),
            summary: attr("Summary").as_ref().and_then(text_of),
            page: pg.as_ref().and_then(page_of),
            text,
            scope,
            col_span,
            id: elem_id,
            headers,
        });
        for c in children.into_iter().rev() {
            todo.push((c, depth + 1));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_bytes_are_errors() {
        for b in [
            &b""[..],
            b"%PDF-1.7",
            b"%PDF-1.7\nstartxref\n99999\n%%EOF",
            b"%PDF-1.7\nxref\n0 1\n0000000000 65535 f \ntrailer\n<< /Root 9 0 R >>\nstartxref\n9\n%%EOF",
            b"%PDF-1.7\n1 0 obj\n<< /Length 999 >>\nstream\nab\nendstream\nendobj\nxref\n0 2\n0000000000 65535 f \n0000000009 00000 n \ntrailer\n<< >>\nstartxref\n62\n%%EOF",
            b"%PDF-1.7\n1 0 obj\n[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[\nendobj\nxref\n0 2\n0000000000 65535 f \n0000000009 00000 n \ntrailer\n<< >>\nstartxref\n93\n%%EOF",
        ] {
            assert!(inspect(b).is_err(), "{}", String::from_utf8_lossy(b));
        }
    }

    #[test]
    fn cmaps_parse() {
        let m = parse_cmap(b"2 beginbfchar\n<0003> <0020>\n<0024> <0041>\nendbfchar\n1 beginbfrange\n<0030> <0032> <0061>\nendbfrange\n");
        assert_eq!(m.get(&3).map(String::as_str), Some(" "));
        assert_eq!(m.get(&0x24).map(String::as_str), Some("A"));
        assert_eq!(m.get(&0x32).map(String::as_str), Some("c"));
    }
}
