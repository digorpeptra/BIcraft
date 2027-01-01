//! PDF output (`report.export_pdf`): the vector operations the canvases record under a
//! [`crate::canvas::VectorScope`] written as one PDF page per report page, at the page's aspect
//! ratio (one report pixel = 0.75 pt, 96 px per inch).
//!
//! Role: write pdf
//!
//! - Shapes, chart marks, lines and borders are vector paths; transparency is an `ExtGState`.
//! - Text is real text: each face used is embedded as a TrueType subset (`ttf_subset.rs`) under
//!   a `Type0`/`CIDFontType2` font with `Identity-H` encoding (glyph ids as codes) and a
//!   `ToUnicode` map, so it can be selected, searched and extracted. A face whose `OS/2`
//!   `fsType` forbids embedding a subset is drawn as glyph outlines with invisible Helvetica
//!   text over it, so it is still searchable.
//! - Images (and canvases too large to record, a visual at a time) are Flate-compressed RGB
//!   images with a soft mask for their transparency.
//!
//! The file layout follows ISO 32000-1 (PDF 1.7): header, numbered objects, the structure tree's in
//! compressed object streams (§7.5.7: they are many and alike), and a cross-reference stream
//! (§7.5.8). The output is deterministic: the same input gives the same
//! bytes (no dates, no random ids).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::Write as _;
use std::sync::Arc;

use tiny_skia::{PathSegment, Pixmap, Transform};

use crate::canvas::{CellTag, LayerBody, LinkTo, Op, Part, Rgb, TextOp};
use crate::fonts::FontBook;
use crate::told::Values;
use crate::ttf_subset::{self, FaceInfo};

/// Points per report pixel (72 / 96).
pub const PT_PER_PX: f32 = 0.75;

/// A font of the document: the face it embeds, or why it is drawn as outlines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfFont {
    /// PostScript name, with the subset tag when embedded (`ABCDEF+Selawik`).
    pub name: String,
    /// Embedded as a subset (else drawn as outlines: the licence forbids embedding, or the
    /// outlines are not TrueType).
    pub embedded: bool,
    /// Glyphs used.
    pub glyphs: usize,
}

/// A face in use: its font object and the glyphs drawn.
struct FaceUse {
    id: usize,
    name: String,
    info: FaceInfo,
    gids: BTreeSet<u16>,
    /// What each glyph stands for (the ToUnicode map).
    uni: BTreeMap<u16, String>,
    /// The codes after the last glyph's: each a glyph that stands for other letters than its own, with them
    /// and their width (font units).
    more: Vec<(u16, String, u16)>,
    /// Advance widths (font units), for the TJ adjustments.
    adv: BTreeMap<u16, u16>,
    /// A CFF face embedded whole: the face as a file of its own (else a TrueType subset).
    whole: Option<Vec<u8>>,
}

impl FaceUse {
    /// The code `glyph` is written with and its width (font units): its number, or a code of its own when it
    /// stands for other letters than the glyph does by itself, as wide as all that draws them, so that
    /// each letter is copied as it was written and no gap is taken for a space.
    fn code(&mut self, glyph: &crate::fonts::VecGlyph) -> (u16, u16) {
        let own = (glyph.gid, self.adv.get(&glyph.gid).copied().unwrap_or(0));
        let Some(said) = &glyph.text else { return own };
        // (a CFF face embedded whole takes its glyphs' numbers only)
        if self.whole.is_some() {
            let letters = self.uni.entry(glyph.gid);
            letters.or_insert_with(|| said.letters.to_string());
            return own;
        }
        let units = (said.wide * f32::from(self.info.upem.max(1))).round();
        let wide = units.clamp(0.0, f32::from(u16::MAX)) as u16;
        let same = |(g, t, w): &(u16, String, u16)| *g == glyph.gid && *w == wide && **t == *said.letters;
        let known = self.more.iter().position(same);
        let at = known.unwrap_or(self.more.len());
        let code = usize::from(self.info.num_glyphs).checked_add(at);
        let Some(code) = code.and_then(|c| u16::try_from(c).ok()) else {
            return own;
        };
        if known.is_none() {
            self.more.push((glyph.gid, said.letters.to_string(), wide));
        }
        (code, wide)
    }
}

struct Doc<'a> {
    objs: Vec<Option<Vec<u8>>>,
    /// The objects written in object streams.
    packed: BTreeSet<usize>,
    fonts: &'a FontBook,
    faces: BTreeMap<usize, Option<FaceUse>>,
    gstates: BTreeMap<(u16, u16), String>,
    /// Axial shadings by their end colours (top, bottom), from (0, 0) to (0, 1).
    shadings: BTreeMap<(Rgb, Rgb), String>,
    xobjects: Vec<(String, usize)>,
    /// The images shapes are filled with, and their names among those.
    pictures: Vec<(Arc<Pixmap>, String)>,
    resources: usize,
    helvetica: Option<usize>,
    /// The structure tree's elements (`elems[0]` is the `Document`).
    elems: Vec<Elem>,
    /// The elements open while a page is written (its section, then a visual's).
    stack: Vec<Frame>,
    /// The content stream being written: where its marked content's ids go.
    mark: Option<Mark>,
    /// The parent tree: for each content stream's `StructParents` key, the element of each
    /// marked-content id.
    parent_tree: Vec<(usize, Vec<usize>)>,
    next_key: usize,
    /// Where the canvas being written lies on its page, and what of the page it shows (left, top,
    /// right, bottom), in report pixels.
    origin: (f32, f32),
    shown: (f32, f32, f32, f32),
    /// The names of the document's pages: a link to another is not written.
    names: Vec<String>,
    links: Vec<LinkNote>,
    /// The parent tree's annotations: the `Link` element of each one's `StructParent` key.
    link_parents: Vec<(usize, usize)>,
}

/// A link annotation (ISO 32000-1 §12.5.6.5) of a page.
struct LinkNote {
    id: usize,
    /// The page's object, and its height in report pixels.
    page: usize,
    to: LinkTo,
    /// Left, top, right and bottom, in report pixels.
    rect: (f32, f32, f32, f32),
    /// Its `StructParent` key and its `Link` element.
    key: usize,
    elem: usize,
    /// What it is, for a reader that does not see it: the text it covers, else where it goes.
    label: String,
}

/// Most link annotations of a document.
const MAX_LINKS: usize = 100_000;

/// A web address as a PDF string: the characters an address cannot hold percent-encoded.
fn uri_string(url: &str) -> String {
    let mut out = String::from("(");
    for b in url.bytes() {
        match b {
            b'(' | b')' | b'\\' => {
                out.push('\\');
                out.push(char::from(b));
            }
            0x21..=0x7E => out.push(char::from(b)),
            _ => {
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out.push(')');
    out
}

/// A structure element (ISO 32000-1 §14.7.2).
struct Elem {
    id: usize,
    /// The standard structure type (`Document`, `Sect`, `P`, `Figure`, `Table`, `TR`, `TH`,
    /// `TD`).
    role: &'static str,
    parent: Option<usize>,
    title: Option<String>,
    alt: Option<String>,
    /// The text it stands for, when that is not (all) drawn (its `ActualText`).
    said: Option<String>,
    /// The texts drawn in it, and whether the glyphs do not read as them: a text cut to fit, letters
    /// laid from right to left. It then says them: beside the glyphs, that would change what a copy
    /// of the page gives.
    runs: String,
    unlike: bool,
    /// The language of its texts, when it is not the document's.
    lang: Option<&'static str>,
    /// What a table holds (its `Summary`).
    summary: Option<String>,
    /// The page object it is on.
    page: Option<usize>,
    /// Its place among its parent's elements in the reading order (smaller first; elements
    /// without one keep their drawing order, before the others).
    order: Option<(f32, f32, f32)>,
    kids: Vec<Kid>,
    /// A table cell's relation to the headers, with its table's element (cell keys are unique
    /// within a table).
    cell: Option<(usize, CellTag)>,
}

enum Kid {
    Elem(usize),
    /// Marked content `mcid` of the page's contents, or of form XObject `stm` drawn on it.
    Content {
        page: usize,
        stm: Option<usize>,
        mcid: usize,
    },
    /// Annotation `id` of a page.
    Object {
        page: usize,
        id: usize,
    },
}

/// An open element: the visual's alt text, and its `Figure` once its graphics need one.
#[derive(Clone)]
struct Frame {
    elem: usize,
    /// The element's type.
    role: &'static str,
    /// The alt text that stands for all the content (text included).
    alt: Option<String>,
    /// The alt text of the graphics' figure when there is no `alt` (a chart's title).
    label: Option<String>,
    /// The language of `alt` or `label`, when it is not the document's.
    lang: Option<&'static str>,
    /// How many of its elements are read before the others: its header and what is said of it.
    front: usize,
    figure: Option<usize>,
    /// The paragraph the last text run went to: its element, baseline and where the run ended.
    para: Option<(usize, f32, f32)>,
    /// A part that got no element of its own (inside a figure, a row outside a table, no room
    /// left): its content goes to the element around it, and closing it hands its figure and
    /// paragraph back to that element's frame.
    pass: bool,
}

impl Frame {
    fn new(elem: usize, role: &'static str) -> Frame {
        Frame {
            elem,
            role,
            alt: None,
            label: None,
            lang: None,
            front: 0,
            figure: None,
            para: None,
            pass: false,
        }
    }
}

/// The content stream being written: its `StructParents` key, the page it is on, the form
/// XObject it is (if any), and the element of each marked-content id so far.
struct Mark {
    key: usize,
    page: usize,
    stm: Option<usize>,
    parents: Vec<usize>,
}

/// Most structure elements a document gets; past it, text and graphics are artifacts.
const MAX_ELEMS: usize = 500_000;

/// Most objects of an object stream: a reader inflates a whole one to read any of its objects.
const PACK: usize = 500;

/// The bytes of a cross-reference stream's row: a kind, a place and an index (its `W`).
const XREF_ROW: usize = 7;

/// The row of an object: `kind` 1 at byte `place`, `kind` 2 the `index`th of object stream `place`,
/// `kind` 0 none.
fn xref_row(kind: u8, place: usize, index: u16) -> [u8; XREF_ROW] {
    let [a, b, c, d] = u32::try_from(place).unwrap_or(u32::MAX).to_be_bytes();
    let [e, f] = index.to_be_bytes();
    [kind, a, b, c, d, e, f]
}

/// A number as PDF writes it: up to 4 decimals, trailing zeros dropped, never NaN.
fn num(x: f32) -> String {
    let x = if x.is_finite() { x.clamp(-1e7, 1e7) } else { 0.0 };
    let s = format!("{x:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() {
        "0".into()
    } else {
        s.to_string()
    }
}

/// Most times an image is drawn in one shape; past them the rest of the shape has none.
const MAX_TILES: usize = 20_000;

/// The places (columns and rows, from the first) of an image of `size` pixels, put in the path's space by
/// `place`, that `path` may show: one when it does not repeat.
fn tiles_over(
    path: &tiny_skia::Path,
    place: &Transform,
    (w, h): (f32, f32),
    repeat: bool,
) -> Vec<(f32, f32)> {
    if !repeat {
        return vec![(0.0, 0.0)];
    }
    let Some(back) = place.invert() else {
        return Vec::new();
    };
    let Some(b) = path.bounds().transform(back) else {
        return Vec::new();
    };
    // (a shape that ends on an edge does not take the next image)
    let ends = |a: f32, b: f32, side: f32| {
        let (a, b) = ((a / side + 1e-3).floor(), (b / side - 1e-3).floor());
        (a, (b - a).clamp(0.0, MAX_TILES as f32) as usize)
    };
    let ((x0, nx), (y0, ny)) = (ends(b.left(), b.right(), w), ends(b.top(), b.bottom(), h));
    (0..=ny)
        .flat_map(|j| (0..=nx).map(move |i| (x0 + i as f32, y0 + j as f32)))
        .take(MAX_TILES)
        .collect()
}

fn matrix(t: &Transform) -> String {
    format!(
        "{} {} {} {} {} {}",
        num(t.sx),
        num(t.ky),
        num(t.kx),
        num(t.sy),
        num(t.tx),
        num(t.ty)
    )
}

fn color(c: Rgb) -> String {
    format!(
        "{} {} {}",
        num(f32::from(c.0) / 255.0),
        num(f32::from(c.1) / 255.0),
        num(f32::from(c.2) / 255.0)
    )
}

fn deflate(b: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    if e.write_all(b).is_err() {
        return Vec::new();
    }
    e.finish().unwrap_or_default()
}

/// A PDF text string: as it is when it holds ASCII's printable characters only, else UTF-16BE with
/// its byte order mark, in hex.
fn text_string(s: &str) -> String {
    if s.len() <= 4000 && s.bytes().all(|b| (b' '..=b'~').contains(&b)) {
        let mut out = String::with_capacity(s.len() + 2);
        out.push('(');
        for c in s.chars() {
            if matches!(c, '(' | ')' | '\\') {
                out.push('\\');
            }
            out.push(c);
        }
        out.push(')');
        return out;
    }
    let mut out = String::from("<FEFF");
    let mut left = 4000usize;
    for c in s.chars() {
        // (never the first half of a character alone)
        let Some(rest) = left.checked_sub(c.len_utf16()) else {
            break;
        };
        left = rest;
        for u in c.encode_utf16(&mut [0; 2]) {
            let _ = write!(out, "{u:04X}");
        }
    }
    out.push('>');
    out
}

/// A 6-letter subset tag from the glyphs used (deterministic).
fn subset_tag(face: usize, gids: &BTreeSet<u16>) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in face
        .to_le_bytes()
        .into_iter()
        .chain(gids.iter().flat_map(|g| g.to_le_bytes()))
    {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    (0..6)
        .map(|i| char::from(b'A' + ((h >> (i * 5)) % 26) as u8))
        .collect()
}

/// Appends a path's segments.
fn path_ops(out: &mut String, p: &tiny_skia::Path) {
    let mut last = (0.0f32, 0.0f32);
    for seg in p.segments() {
        match seg {
            PathSegment::MoveTo(a) => {
                let _ = write!(out, "{} {} m ", num(a.x), num(a.y));
                last = (a.x, a.y);
            }
            PathSegment::LineTo(a) => {
                let _ = write!(out, "{} {} l ", num(a.x), num(a.y));
                last = (a.x, a.y);
            }
            PathSegment::QuadTo(c, a) => {
                let (c1x, c1y) = (
                    last.0 + 2.0 / 3.0 * (c.x - last.0),
                    last.1 + 2.0 / 3.0 * (c.y - last.1),
                );
                let (c2x, c2y) = (a.x + 2.0 / 3.0 * (c.x - a.x), a.y + 2.0 / 3.0 * (c.y - a.y));
                let _ = write!(
                    out,
                    "{} {} {} {} {} {} c ",
                    num(c1x),
                    num(c1y),
                    num(c2x),
                    num(c2y),
                    num(a.x),
                    num(a.y)
                );
                last = (a.x, a.y);
            }
            PathSegment::CubicTo(c1, c2, a) => {
                let _ = write!(
                    out,
                    "{} {} {} {} {} {} c ",
                    num(c1.x),
                    num(c1.y),
                    num(c2.x),
                    num(c2.y),
                    num(a.x),
                    num(a.y)
                );
                last = (a.x, a.y);
            }
            PathSegment::Close => out.push_str("h "),
        }
    }
}

/// Glyph space → run space for a glyph at (`x`, `y` up) of a `size` px face with `upem` units.
fn glyph_tf(op: &TextOp, x: f32, y: f32, scale: f32) -> Transform {
    let k = if op.oblique { 0.2 } else { 0.0 };
    op.tf
        .pre_translate(x, -y)
        .pre_concat(Transform::from_row(scale, 0.0, k * scale, -scale, 0.0, 0.0))
}

impl<'a> Doc<'a> {
    fn reserve(&mut self) -> usize {
        self.objs.push(None);
        self.objs.len()
    }

    fn set(&mut self, id: usize, body: Vec<u8>) {
        if let Some(slot) = self.objs.get_mut(id.wrapping_sub(1)) {
            *slot = Some(body);
        }
    }

    fn add(&mut self, body: Vec<u8>) -> usize {
        let id = self.reserve();
        self.set(id, body);
        id
    }

    fn stream(&mut self, dict: &str, data: &[u8]) -> usize {
        let id = self.reserve();
        self.stream_at(id, dict, data);
        id
    }

    /// A stream written as object `id` (reserved earlier).
    fn stream_at(&mut self, id: usize, dict: &str, data: &[u8]) {
        let z = deflate(data);
        let mut b = format!("<< {dict} /Filter /FlateDecode /Length {} >>\nstream\n", z.len()).into_bytes();
        b.extend_from_slice(&z);
        b.extend_from_slice(b"\nendstream");
        self.set(id, b);
    }

    /// Writes the packed objects into object streams (ISO 32000-1 §7.5.7): each one's stream and its
    /// place there.
    fn pack(&mut self) -> BTreeMap<usize, (usize, u16)> {
        let ids: Vec<usize> = self.packed.iter().copied().collect();
        let mut places = BTreeMap::new();
        for chunk in ids.chunks(PACK) {
            let (mut head, mut body) = (String::new(), Vec::new());
            let stream = self.reserve();
            for (id, at) in chunk.iter().zip(0u16..) {
                let _ = write!(head, "{id} {} ", body.len());
                let object = self.objs.get_mut(id.wrapping_sub(1)).and_then(Option::take);
                body.extend_from_slice(object.as_deref().unwrap_or(b"null"));
                body.push(b'\n');
                places.insert(*id, (stream, at));
            }
            let dict = format!("/Type /ObjStm /N {} /First {}", chunk.len(), head.len());
            let data = [head.as_bytes(), &body].concat();
            self.stream_at(stream, &dict, &data);
        }
        places
    }

    /// The name of the graphics state with these fill and stroke opacities.
    fn gs(&mut self, fill: f32, stroke: f32) -> Option<String> {
        let q = |a: f32| (a.clamp(0.0, 1.0) * 1000.0).round() as u16;
        let key = (q(fill), q(stroke));
        if key == (1000, 1000) {
            return None;
        }
        let n = self.gstates.len();
        Some(
            self.gstates
                .entry(key)
                .or_insert_with(|| format!("GS{n}"))
                .clone(),
        )
    }

    fn with_gs(&mut self, out: &mut String, fill: f32, stroke: f32) {
        if let Some(g) = self.gs(fill, stroke) {
            let _ = write!(out, "/{g} gs ");
        }
    }

    /// A new structure element under `parent`, on the page being written.
    fn elem(
        &mut self,
        role: &'static str,
        parent: usize,
        title: Option<String>,
        alt: Option<String>,
    ) -> Option<usize> {
        if self.elems.len() >= MAX_ELEMS {
            return None;
        }
        let id = self.reserve();
        let i = self.elems.len();
        self.elems.push(Elem {
            id,
            role,
            parent: Some(parent),
            title,
            alt,
            said: None,
            runs: String::new(),
            unlike: false,
            lang: None,
            summary: None,
            page: self.mark.as_ref().map(|m| m.page),
            order: None,
            kids: Vec::new(),
            cell: None,
        });
        self.elems.get_mut(parent)?.kids.push(Kid::Elem(i));
        Some(i)
    }

    /// The next marked-content id of the stream being written, as content of element `elem`.
    fn mcid(&mut self, elem: usize) -> Option<usize> {
        let m = self.mark.as_mut()?;
        let n = m.parents.len();
        m.parents.push(elem);
        let kid = Kid::Content {
            page: m.page,
            stm: m.stm,
            mcid: n,
        };
        self.elems.get_mut(elem)?.kids.push(kid);
        Some(n)
    }

    /// An element of the open part read before its others, after those already in front.
    fn front(&mut self, role: &'static str) -> Option<usize> {
        let parent = self.stack.last()?.elem;
        let e = self.elem(role, parent, None, None)?;
        let top = self.stack.last_mut()?;
        let at = top.front;
        top.front += 1;
        let kids = &mut self.elems.get_mut(parent)?.kids;
        if let Some(k) = kids.pop() {
            kids.insert(at.min(kids.len()), k);
        }
        Some(e)
    }

    /// What element `elem` says without drawing it: `text` in language `lang` (`None`: the
    /// document's), over a marked content that holds nothing, which places it on its page.
    fn said(&mut self, out: &mut String, elem: usize, text: &str, lang: Option<&'static str>) {
        let Some(n) = self.mcid(elem) else { return };
        let Some(e) = self.elems.get_mut(elem) else {
            return;
        };
        e.said = Some(text.to_string());
        e.lang = lang;
        let _ = writeln!(out, "/{} <</MCID {n}>> BDC EMC", e.role);
    }

    /// A chart's values as a table that is read, not seen, after what the open part holds.
    fn values(&mut self, out: &mut String, v: &Values) {
        let Some(top) = self.stack.last().map(|f| f.elem) else {
            return;
        };
        let Some(table) = self.elem("Table", top, None, None) else {
            return;
        };
        if let Some(e) = self.elems.get_mut(table) {
            e.summary = Some(v.summary.clone()).filter(|s| !s.is_empty());
        }
        for (r, cells) in std::iter::once(&v.columns).chain(&v.rows).enumerate() {
            let Some(row) = self.elem("TR", table, None, None) else {
                return;
            };
            for (c, text) in cells.iter().enumerate() {
                let names = r > 0 && c == 0 && v.named_rows;
                let role = if r == 0 || names { "TH" } else { "TD" };
                let Some(cell) = self.elem(role, row, None, None) else {
                    return;
                };
                if names && let Some(e) = self.elems.get_mut(cell) {
                    let tag = CellTag {
                        row_scope: true,
                        ..CellTag::default()
                    };
                    e.cell = Some((table, tag));
                }
                if !text.is_empty() {
                    self.said(out, cell, text, None);
                }
            }
        }
    }

    /// Opens the marked content of text run `t`: part of the visual's figure when the visual has
    /// alt text (the alt text stands for it), else a paragraph of the open element; a run that
    /// goes on where the last one ended, on its baseline, joins its paragraph (a text box's
    /// words). An artifact when there is no structure to put it in. Closed with `EMC`. The element
    /// it is the text of (`None`: a figure's, or an artifact).
    fn open_text(&mut self, out: &mut String, t: &TextOp) -> Option<usize> {
        let (ty, x0) = (t.tf.ty, t.tf.tx);
        let near = t.size.max(1.0) * 0.5;
        let para = match self.stack.last() {
            Some(Frame { alt: Some(_), .. }) => {
                self.open_graphic(out);
                return None;
            }
            // the text of a table cell, a header or a link is its own content
            Some(Frame {
                elem,
                role: "TH" | "TD" | "Link" | "H2" | "P",
                ..
            }) => Some(*elem),
            Some(Frame {
                para: Some((p, y, end)),
                ..
            }) if (y - ty).abs() < 0.5 && (end - x0).abs() < near => Some(*p),
            Some(Frame { elem, .. }) => {
                let parent = *elem;
                self.elem("P", parent, None, None)
            }
            None => None,
        };
        if let Some(top) = self.stack.last_mut() {
            top.para = para.map(|p| (p, ty, x0 + t.width * t.tf.sx));
        }
        let tag = para.and_then(|p| self.elems.get(p)).map_or("P", |e| e.role);
        match para.and_then(|p| self.mcid(p)) {
            Some(n) => {
                let _ = writeln!(out, "/{tag} <</MCID {n}>> BDC");
                para
            }
            None => {
                out.push_str("/Artifact BMC\n");
                None
            }
        }
    }

    /// Opens the marked content of a graphic: part of the visual's figure when the visual has
    /// alt text, else an artifact (backgrounds, borders, the marks of a visual without alt text).
    fn open_graphic(&mut self, out: &mut String) {
        if let Some(top) = self.stack.last_mut() {
            top.para = None;
        }
        let fig = match self.stack.last() {
            Some(Frame { figure: Some(f), .. }) => Some(*f),
            Some(Frame {
                elem,
                alt,
                label,
                lang,
                figure: None,
                ..
            }) if alt.is_some() || label.is_some() => {
                let (elem, lang) = (*elem, *lang);
                let alt = alt.clone().or_else(|| label.clone());
                let f = self.elem("Figure", elem, None, alt);
                if let Some(e) = f.and_then(|f| self.elems.get_mut(f)) {
                    e.lang = lang;
                }
                if let Some(top) = self.stack.last_mut() {
                    top.figure = f;
                }
                f
            }
            _ => None,
        };
        match fig.and_then(|f| self.mcid(f)) {
            Some(n) => {
                let _ = writeln!(out, "/Figure <</MCID {n}>> BDC");
            }
            None => out.push_str("/Artifact BMC\n"),
        }
    }

    /// Starts writing a content stream (a page, or a form XObject `stm` on it): its key.
    fn begin_stream(&mut self, page: usize, stm: Option<usize>) -> (usize, Option<Mark>) {
        let key = self.next_key;
        self.next_key += 1;
        let prev = self.mark.replace(Mark {
            key,
            page,
            stm,
            parents: Vec::new(),
        });
        (key, prev)
    }

    /// Ends the stream [`Doc::begin_stream`] started: its parent tree entry.
    fn end_stream(&mut self, prev: Option<Mark>) {
        if let Some(m) = std::mem::replace(&mut self.mark, prev)
            && !m.parents.is_empty()
        {
            self.parent_tree.push((m.key, m.parents));
        }
    }

    /// The face's use record (`None` when it cannot be embedded).
    fn face(&mut self, i: usize) -> bool {
        if let Some(f) = self.faces.get(&i) {
            return f.is_some();
        }
        let use_ = self.fonts.face_bytes(i).and_then(|(data, index)| {
            let info = ttf_subset::info(&data, index)?;
            // TrueType faces are subset; CFF faces are embedded whole, when not too large
            if info.glyf {
                info.embeddable().then_some((info, None))
            } else if info.cff && info.embeddable_whole() {
                let whole = ttf_subset::opentype_face(&data, index)?;
                Some((info, Some(whole)))
            } else {
                None
            }
        });
        let rec = use_.map(|(info, whole)| {
            let id = self.reserve();
            FaceUse {
                id,
                name: format!("F{}", self.faces.len()),
                info,
                gids: BTreeSet::new(),
                uni: BTreeMap::new(),
                more: Vec::new(),
                adv: BTreeMap::new(),
                whole,
            }
        });
        let ok = rec.is_some();
        self.faces.insert(i, rec);
        ok
    }

    fn ops(&mut self, out: &mut String, ops: &[Op]) {
        for op in ops {
            self.op(out, op);
        }
    }

    fn fill(&mut self, out: &mut String, path: &tiny_skia::Path, tf: &Transform, c: Rgb, alpha: f32) {
        out.push_str("q ");
        if !tf.is_identity() {
            let _ = write!(out, "{} cm ", matrix(tf));
        }
        self.with_gs(out, alpha, 1.0);
        let _ = write!(out, "{} rg ", color(c));
        path_ops(out, path);
        out.push_str("f Q\n");
    }

    fn op(&mut self, out: &mut String, op: &Op) {
        match op {
            Op::Fill {
                path,
                tf,
                color: c,
                alpha,
            } => {
                self.open_graphic(out);
                self.fill(out, path, tf, *c, *alpha);
                out.push_str("EMC\n");
            }
            Op::Bands {
                bands,
                clip,
                tf,
                alpha,
            } => {
                self.open_graphic(out);
                out.push_str("q ");
                if !tf.is_identity() {
                    let _ = write!(out, "{} cm ", matrix(tf));
                }
                self.with_gs(out, *alpha, 1.0);
                if let Some(c) = clip {
                    path_ops(out, c);
                    out.push_str("W n ");
                }
                for (c, p) in bands {
                    let _ = write!(out, "{} rg ", color(*c));
                    path_ops(out, p);
                    out.push_str("f* ");
                }
                out.push_str("Q\nEMC\n");
            }
            Op::Gradient {
                path,
                tf,
                top,
                bottom,
                from: (x0, y0),
                to: (x1, y1),
                alpha,
            } => {
                self.open_graphic(out);
                let n = self.shadings.len();
                let name = self
                    .shadings
                    .entry((*top, *bottom))
                    .or_insert_with(|| format!("Sh{n}"))
                    .clone();
                out.push_str("q ");
                if !tf.is_identity() {
                    let _ = write!(out, "{} cm ", matrix(tf));
                }
                self.with_gs(out, *alpha, 1.0);
                path_ops(out, path);
                // (the shading goes up from 0 to 1: turned to go from one point to the other)
                let (dx, dy) = (*x1 - *x0, *y1 - *y0);
                let across = if dx == 0.0 { (1.0, 0.0) } else { (dy, -dx) };
                let _ = writeln!(
                    out,
                    "W n {} {} {} {} {} {} cm /{name} sh Q",
                    num(across.0),
                    num(across.1),
                    num(dx),
                    num(dy),
                    num(*x0),
                    num(*y0)
                );
                out.push_str(
                    "EMC
",
                );
            }
            Op::Picture {
                path,
                tf,
                img,
                place,
                repeat,
                alpha,
            } => {
                self.open_graphic(out);
                out.push_str("q ");
                if !tf.is_identity() {
                    let _ = write!(out, "{} cm ", matrix(tf));
                }
                self.with_gs(out, *alpha, *alpha);
                path_ops(out, path);
                out.push_str("W n ");
                let name = self.picture(img);
                let (w, h) = (img.width() as f32, img.height() as f32);
                for (i, j) in tiles_over(path, place, (w, h), *repeat) {
                    // (an image stands on its foot in a PDF)
                    let t = place.pre_concat(tiny_skia::Transform::from_row(
                        w,
                        0.0,
                        0.0,
                        -h,
                        i * w,
                        (j + 1.0) * h,
                    ));
                    let _ = write!(out, "q {} cm /{name} Do Q ", matrix(&t));
                }
                out.push_str("Q\nEMC\n");
            }
            Op::Stroke {
                path,
                tf,
                color: c,
                alpha,
                width,
                dash,
                round,
            } => {
                self.open_graphic(out);
                out.push_str("q ");
                if !tf.is_identity() {
                    let _ = write!(out, "{} cm ", matrix(tf));
                }
                self.with_gs(out, 1.0, *alpha);
                let _ = write!(out, "{} RG {} w ", color(*c), num(*width));
                out.push_str(if *round { "1 J 1 j " } else { "0 J 0 j 4 M " });
                if let Some((a, b)) = dash {
                    let _ = write!(out, "[{} {}] 0 d ", num(*a), num(*b));
                }
                path_ops(out, path);
                out.push_str("S Q\nEMC\n");
            }
            Op::Text(t) => {
                if t.glyphs.is_empty() || t.alpha <= 0.0 {
                    return;
                }
                if let Some(e) = self.open_text(out, t).and_then(|e| self.elems.get_mut(e)) {
                    e.runs
                        .push_str(crate::bidi::unmarked(t.whole.as_ref().unwrap_or(&t.text)));
                    e.unlike |= t.whole.is_some() || crate::bidi::reorders(&t.text);
                }
                let link = self.stack.last().filter(|f| f.role == "Link" && !f.pass);
                if let Some(elem) = link.map(|f| f.elem)
                    && let Some(l) = self.links.iter_mut().rev().find(|l| l.elem == elem)
                    && l.label.len() < 500
                {
                    l.label.push_str(&t.text);
                }
                // what the glyphs cannot say (boxes for the characters no face has, outlines) is
                // said beside them (ISO 32000-1 §14.9.4)
                let said = t.glyphs.iter().all(|g| g.face.is_some_and(|f| self.face(f)));
                if !said {
                    let _ = writeln!(out, "/Span <</ActualText {}>> BDC", text_string(&t.text));
                }
                self.text(out, t);
                out.push_str(if said { "EMC\n" } else { "EMC\nEMC\n" });
            }
            Op::Image {
                img,
                x,
                y,
                w,
                h,
                opacity,
            } => {
                self.open_graphic(out);
                self.image(out, img, *x, *y, *w, *h, *opacity);
                out.push_str("EMC\n");
            }
            Op::Layer {
                x,
                y,
                w,
                h,
                opacity,
                body,
            } => {
                // another coordinate space: no paragraph goes on across it
                if let Some(top) = self.stack.last_mut() {
                    top.para = None;
                }
                let (origin, shown) = (self.origin, self.shown);
                self.origin = (origin.0 + *x, origin.1 + *y);
                self.shown = self.clipped((0.0, 0.0, *w, *h));
                let _ = writeln!(
                    out,
                    "q 1 0 0 1 {} {} cm 0 0 {} {} re W n",
                    num(*x),
                    num(*y),
                    num(*w),
                    num(*h)
                );
                match body {
                    LayerBody::Raster(pm, links) => {
                        self.open_graphic(out);
                        self.image(out, pm, 0.0, 0.0, *w, *h, *opacity);
                        out.push_str("EMC\n");
                        // what it shows is a picture: a click still follows its links
                        for (to, rect) in links {
                            let link = Part::Link {
                                to: to.clone(),
                                rect: *rect,
                            };
                            self.op(out, &Op::Begin(link));
                            self.op(out, &Op::End);
                        }
                    }
                    LayerBody::Vector(inner) if *opacity >= 0.999 => self.ops(out, inner),
                    LayerBody::Vector(inner) => {
                        // a transparency group, painted at the layer's opacity; its marked
                        // content belongs to the page's structure through a key of its own
                        let id = self.reserve();
                        let page = self.mark.as_ref().map_or(0, |m| m.page);
                        let (key, prev) = self.begin_stream(page, Some(id));
                        let mut sub = String::new();
                        self.ops(&mut sub, inner);
                        let marked = self.mark.as_ref().is_some_and(|m| !m.parents.is_empty());
                        self.end_stream(prev);
                        let mut dict = format!(
                            "/Type /XObject /Subtype /Form /BBox [0 0 {} {}] /Group << /S /Transparency >> /Resources {} 0 R",
                            num(*w),
                            num(*h),
                            self.resources
                        );
                        if marked {
                            let _ = write!(dict, " /StructParents {key}");
                        }
                        self.stream_at(id, &dict, sub.as_bytes());
                        let name = format!("X{}", self.xobjects.len());
                        self.xobjects.push((name.clone(), id));
                        self.with_gs(out, *opacity, *opacity);
                        let _ = writeln!(out, "/{name} Do");
                    }
                }
                (self.origin, self.shown) = (origin, shown);
                out.push_str("Q\n");
            }
            Op::Begin(part) => {
                self.begin(part);
                // a cell drawn without its text says it
                if let Part::HeadCell(CellTag { said: Some(t), .. })
                | Part::Cell(CellTag { said: Some(t), .. }) = part
                    && let Some(cell) = self.stack.last().filter(|f| !f.pass).map(|f| f.elem)
                {
                    self.said(out, cell, t, None);
                }
            }
            Op::Say(text, lang) => {
                if let Some(e) = self.front("P") {
                    self.said(out, e, text, *lang);
                }
            }
            Op::Values(v) => self.values(out, v),
            Op::End => {
                // the page's own section stays open
                if self.stack.len() > 1
                    && let Some(f) = self.stack.pop()
                    && f.pass
                    && let Some(top) = self.stack.last_mut()
                {
                    top.figure = f.figure;
                    top.para = f.para;
                }
            }
        }
    }

    /// What a rectangle (`x`, `y`, `w`, `h`) of the canvas being written shows on its page: left,
    /// top, right, bottom.
    fn clipped(&self, (x, y, w, h): (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
        let (ox, oy) = self.origin;
        let (l, t, r, b) = self.shown;
        (
            (ox + x).max(l),
            (oy + y).max(t),
            (ox + x + w).min(r),
            (oy + y + h).min(b),
        )
    }

    /// Opens a link: its annotation, under a `Link` element that holds what is drawn (in the
    /// paragraph it goes on from, else in the open element `top`). What is hidden, or goes to a
    /// page the document does not have, is drawn as anything else.
    fn begin_link(&mut self, top: Frame, to: &LinkTo, rect: (f32, f32, f32, f32)) {
        let shown = self.clipped(rect);
        let near = rect.3 * 0.5;
        let para = top
            .para
            .filter(|(_, y, end)| (rect.1..=rect.1 + rect.3).contains(y) && (end - rect.0).abs() < near);
        let known = match to {
            LinkTo::Url(_) => true,
            LinkTo::Page(p) => self.names.iter().any(|n| n == p),
        };
        let visible = shown.2 - shown.0 > 0.5 && shown.3 - shown.1 > 0.5;
        let page = self.mark.as_ref().map(|m| m.page);
        let pass = Frame {
            pass: true,
            ..top.clone()
        };
        let (true, true, true, Some(page)) = (known, visible, self.links.len() < MAX_LINKS, page) else {
            self.stack.push(pass);
            return;
        };
        let parent = para.map_or(top.elem, |p| p.0);
        let Some(elem) = self.elem("Link", parent, None, None) else {
            self.stack.push(pass);
            return;
        };
        let id = self.reserve();
        let key = self.next_key;
        self.next_key += 1;
        if let Some(e) = self.elems.get_mut(elem) {
            e.kids.push(Kid::Object { page, id });
        }
        self.links.push(LinkNote {
            id,
            page,
            to: to.clone(),
            rect: shown,
            key,
            elem,
            label: String::new(),
        });
        if top.alt.is_some() {
            // the alt text stands for what is drawn
            self.stack.push(pass);
            return;
        }
        // the paragraph goes on after the link
        if let Some(t) = self.stack.last_mut() {
            t.para = para.map(|(p, y, _)| (p, y, rect.0 + rect.2));
        }
        self.stack.push(Frame {
            label: top.label,
            ..Frame::new(elem, "Link")
        });
    }

    /// Writes the link annotations and gives each page its own: page object to references.
    fn finish_links(&mut self, kids: &[(usize, String)], heights: &[f32]) -> BTreeMap<usize, String> {
        let mut out: BTreeMap<usize, String> = BTreeMap::new();
        for l in std::mem::take(&mut self.links) {
            let h = kids
                .iter()
                .position(|k| k.0 == l.page)
                .and_then(|i| heights.get(i))
                .copied()
                .unwrap_or(0.0);
            let (action, place) = match &l.to {
                LinkTo::Url(u) => (format!("/A << /S /URI /URI {} >>", uri_string(u)), u.clone()),
                LinkTo::Page(p) => {
                    let target = self.names.iter().position(|n| n == p).and_then(|i| kids.get(i));
                    let Some((page, title)) = target else { continue };
                    (format!("/Dest [{page} 0 R /Fit]"), title.clone())
                }
            };
            let label = if l.label.trim().is_empty() {
                &place
            } else {
                &l.label
            };
            let at = |x: f32| num(x * PT_PER_PX);
            let body = format!(
                "<< /Type /Annot /Subtype /Link /Rect [{} {} {} {}] /Border [0 0 0] /F 4 /P {} 0 R /StructParent {} /Contents {} {action} >>",
                at(l.rect.0),
                at(h - l.rect.3),
                at(l.rect.2),
                at(h - l.rect.1),
                l.page,
                l.key,
                text_string(label)
            );
            self.set(l.id, body.into_bytes());
            self.link_parents.push((l.key, l.elem));
            let _ = write!(out.entry(l.page).or_default(), "{} 0 R ", l.id);
        }
        out
    }

    /// Opens the element of part `part` under the open one: a `Sect` per visual, a `Table` with
    /// its `TR` rows of `TH` and `TD` cells. Inside a figure with alt text, or where the part
    /// does not fit (a row outside a table, no room left), the content goes to the open element.
    fn begin(&mut self, part: &Part) {
        let Some(top) = self.stack.last().cloned() else {
            return;
        };
        if let Part::Link { to, rect } = part {
            return self.begin_link(top, to, *rect);
        }
        let pass = Frame {
            pass: true,
            ..top.clone()
        };
        if let Part::Header { title, lang } = part {
            let role = if *title { "H2" } else { "P" };
            let e = self.front(role);
            if let Some(e) = e.and_then(|e| self.elems.get_mut(e)) {
                e.lang = *lang;
            }
            let frame = e.map_or(pass, |e| Frame::new(e, role));
            self.stack.push(frame);
            return;
        }
        if top.alt.is_some() {
            self.stack.push(pass);
            return;
        }
        let (role, title, frame_alt, label, order) = match part {
            Part::Visual {
                title,
                alt,
                label,
                order,
                ..
            } => (
                "Sect",
                Some(title.clone()).filter(|t| !t.trim().is_empty()),
                alt.clone(),
                label.clone(),
                Some(*order),
            ),
            Part::Table(_) => ("Table", None, None, None, None),
            Part::Row if top.role == "Table" => ("TR", None, None, None, None),
            Part::HeadCell(_) if top.role == "TR" => ("TH", None, None, None, None),
            Part::Cell(_) if top.role == "TR" => ("TD", None, None, None, None),
            Part::Row | Part::HeadCell(_) | Part::Cell(_) | Part::Link { .. } | Part::Header { .. } => {
                self.stack.push(pass);
                return;
            }
        };
        match self.elem(role, top.elem, title, None) {
            Some(elem) => {
                let table = self
                    .stack
                    .iter()
                    .rev()
                    .find(|f| f.role == "Table")
                    .map(|f| f.elem);
                if let Some(e) = self.elems.get_mut(elem) {
                    e.order = order;
                    if let Part::Table(rows) = part {
                        e.summary = rows.clone();
                    }
                    if let (Part::HeadCell(t) | Part::Cell(t), Some(table)) = (part, table) {
                        e.cell = Some((table, t.clone()));
                    }
                }
                if let Some(t) = self.stack.last_mut() {
                    t.para = None;
                }
                self.stack.push(Frame {
                    alt: frame_alt,
                    label,
                    lang: match part {
                        Part::Visual { lang, .. } => *lang,
                        _ => None,
                    },
                    ..Frame::new(elem, role)
                });
            }
            None => self.stack.push(pass),
        }
    }

    /// The name of an image many shapes are filled with, written once.
    fn picture(&mut self, img: &Arc<Pixmap>) -> String {
        if let Some((_, name)) = self.pictures.iter().find(|p| Arc::ptr_eq(&p.0, img)) {
            return name.clone();
        }
        let name = self.image_object(img);
        self.pictures.push((Arc::clone(img), name.clone()));
        name
    }

    fn image(&mut self, out: &mut String, img: &Pixmap, x: f32, y: f32, w: f32, h: f32, opacity: f32) {
        if img.width() == 0 || img.height() == 0 {
            return;
        }
        let name = self.image_object(img);
        out.push_str("q ");
        self.with_gs(out, opacity, opacity);
        let _ = writeln!(
            out,
            "{} 0 0 {} {} {} cm /{name} Do Q",
            num(w),
            num(-h),
            num(x),
            num(y + h)
        );
    }

    /// Writes `img` among the shared resources; its name.
    fn image_object(&mut self, img: &Pixmap) -> String {
        let (iw, ih) = (img.width(), img.height());
        let px = img.pixels();
        let mut rgb = Vec::with_capacity(px.len().saturating_mul(3));
        let mut alpha = Vec::with_capacity(px.len());
        for p in px {
            let c = p.demultiply();
            rgb.extend_from_slice(&[c.red(), c.green(), c.blue()]);
            alpha.push(c.alpha());
        }
        let smask = if alpha.iter().any(|a| *a < 255) {
            let d = format!(
                "/Type /XObject /Subtype /Image /Width {iw} /Height {ih} /ColorSpace /DeviceGray /BitsPerComponent 8"
            );
            Some(self.stream(&d, &alpha))
        } else {
            None
        };
        let mut d = format!(
            "/Type /XObject /Subtype /Image /Width {iw} /Height {ih} /ColorSpace /DeviceRGB /BitsPerComponent 8"
        );
        if let Some(m) = smask {
            let _ = write!(d, " /SMask {m} 0 R");
        }
        let id = self.stream(&d, &rgb);
        let name = format!("X{}", self.xobjects.len());
        self.xobjects.push((name.clone(), id));
        name
    }

    fn text(&mut self, out: &mut String, t: &TextOp) {
        if t.glyphs.is_empty() || t.alpha <= 0.0 {
            return;
        }
        let size = t.size.max(0.0);
        // the dots of a letter and the marks over it are shapes, drawn after the letters: its other glyph
        // says it, and a reader would take each for a letter of its own
        let (beside, letters): (Vec<_>, Vec<_>) = match t.glyphs.iter().any(|g| g.within) {
            true => t.glyphs.iter().cloned().partition(|g| g.within),
            false => (Vec::new(), Vec::new()),
        };
        let glyphs = if beside.is_empty() { &t.glyphs } else { &letters };
        // segments of one face and one baseline offset
        let mut i = 0usize;
        let mut outlined = false;
        while let Some(first) = glyphs.get(i) {
            let mut j = i + 1;
            while let Some(g) = glyphs.get(j) {
                if g.face != first.face || g.coloured != first.coloured || (g.y - first.y).abs() > 1e-3 {
                    break;
                }
                j += 1;
            }
            let seg = glyphs.get(i..j).unwrap_or(&[]);
            if first.coloured {
                self.in_colours(out, t, seg, size);
            }
            match first.face {
                Some(f) if self.face(f) => self.text_segment(out, t, f, seg, size),
                Some(_) if first.coloured => outlined = true,
                face => {
                    outlined |= face.is_some();
                    self.outlines(out, t, face, seg, size);
                }
            }
            i = j;
        }
        for g in beside.chunk_by(|a, b| a.face == b.face) {
            let face = g.first().and_then(|g| g.face);
            self.outlines(out, t, face, g, size);
        }
        if outlined {
            self.invisible(out, t, size);
        }
    }

    /// Draws glyphs that have colours of their own as images; their text is written over them, unseen.
    fn in_colours(&mut self, out: &mut String, t: &TextOp, seg: &[crate::fonts::VecGlyph], size: f32) {
        for g in seg {
            // (four times the pixels of the page, each picture written once)
            let em = ((size * 4.0 / 32.0).ceil() * 32.0).clamp(64.0, 512.0);
            let Some(p) = self.fonts.picture(g.face, g.gid, em, t.color) else {
                continue;
            };
            let name = self.picture(&p.img);
            let (w, h) = (p.img.width() as f32, p.img.height() as f32);
            let k = size / p.em.max(1.0);
            // an image fills the unit square, its first row at the top
            let at =
                t.tf.pre_translate(g.x, -g.y)
                    .pre_scale(k, k)
                    .pre_translate(p.at.0, p.at.1 + h)
                    .pre_scale(w, -h);
            out.push_str("q ");
            self.with_gs(out, t.alpha, t.alpha);
            let _ = writeln!(out, "{} cm /{name} Do Q", matrix(&at));
        }
    }

    fn text_segment(
        &mut self,
        out: &mut String,
        t: &TextOp,
        face: usize,
        seg: &[crate::fonts::VecGlyph],
        size: f32,
    ) {
        let Some(first) = seg.first() else { return };
        // the characters of the run that these glyphs stand for
        let mut uni: Vec<(u16, char)> = Vec::new();
        for c in t.text.chars().take(4000) {
            let c = if matches!(c, '\u{a0}' | '\u{202f}' | '\t') {
                ' '
            } else {
                c
            };
            // a bracket is drawn as the other of its pair in text written from right to left
            for c in [c, crate::bidi::mirrored(c)] {
                if let Some(g) = self.fonts.char_gid(face, c) {
                    uni.push((g, c));
                }
            }
        }
        let Some(Some(fu)) = self.faces.get_mut(&face) else {
            return;
        };
        let upem = f32::from(fu.info.upem.max(1));
        let (data, index) = match self.fonts.face_bytes(face) {
            Some(x) => x,
            None => return,
        };
        let new: BTreeSet<u16> = seg
            .iter()
            .map(|g| g.gid)
            .filter(|g| !fu.adv.contains_key(g))
            .collect();
        for (g, w) in ttf_subset::advances(&data, index, &new) {
            fu.adv.insert(g, w);
        }
        for g in seg {
            fu.gids.insert(g.gid);
        }
        for (g, c) in uni {
            if seg.iter().any(|x| x.gid == g) {
                fu.uni.entry(g).or_insert_with(|| c.to_string());
            }
        }
        let codes: Vec<(u16, u16)> = seg.iter().map(|g| fu.code(g)).collect();
        // (the glyphs stay in the order they are drawn: readers put text written from right to left back in
        // order from their places)
        let name = fu.name.clone();
        let mut tj = String::new();
        let mut prev: Option<(f32, u16)> = None;
        for (g, (code, wide)) in seg.iter().zip(codes) {
            if let Some((px, before)) = prev {
                let font_adv = f32::from(before) / upem;
                let want = if size > 0.0 { (g.x - px) / size } else { 0.0 };
                let adj = -(want - font_adv) * 1000.0;
                if adj.abs() > 0.05 {
                    let _ = write!(tj, "> {} <", num(adj));
                }
            }
            let _ = write!(tj, "{code:04X}");
            prev = Some((g.x, wide));
        }
        let tm = glyph_tf(t, first.x, first.y, size);
        out.push_str("q ");
        self.with_gs(out, t.alpha, t.alpha);
        let _ = writeln!(
            out,
            "{} rg BT {}/{name} 1 Tf {} Tm [<{tj}>] TJ ET Q",
            color(t.color),
            // (drawn already, in its colours)
            if first.coloured { "3 Tr " } else { "" },
            matrix(&tm)
        );
    }

    /// Glyphs drawn as filled outlines (the missing-glyph box, faces that cannot be embedded).
    fn outlines(
        &mut self,
        out: &mut String,
        t: &TextOp,
        face: Option<usize>,
        seg: &[crate::fonts::VecGlyph],
        size: f32,
    ) {
        for g in seg.iter().filter(|g| !g.coloured) {
            let Some((path, upem)) = self.fonts.glyph_outline(face, g.gid) else {
                continue;
            };
            let tf = glyph_tf(t, g.x, g.y, size / upem.max(1.0));
            // inside the run's own marked content
            self.fill(out, &path, &tf, t.color, t.alpha);
        }
    }

    /// Invisible Helvetica text over a run drawn as outlines, so it can still be searched.
    fn invisible(&mut self, out: &mut String, t: &TextOp, size: f32) {
        if self.helvetica.is_none() {
            let id = self.add(
                b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_vec(),
            );
            self.helvetica = Some(id);
        }
        let mut s = String::new();
        let mut n = 0usize;
        for c in t.text.chars().take(4000) {
            n += 1;
            match c {
                '(' | ')' | '\\' => {
                    s.push('\\');
                    s.push(c);
                }
                ' '..='~' => s.push(c),
                c if (0xa0..=0xff).contains(&u32::from(c)) => {
                    let _ = write!(s, "\\{:03o}", u32::from(c));
                }
                _ => s.push('?'),
            }
        }
        if n == 0 || size <= 0.0 {
            return;
        }
        // Helvetica's average advance is about half an em: stretch it to the run's width
        let tz = (t.width / (0.5 * size * n as f32) * 100.0).clamp(1.0, 1000.0);
        let tm = glyph_tf(t, 0.0, 0.0, size);
        let _ = writeln!(
            out,
            "q BT 3 Tr /FH 1 Tf {} Tz {} Tm ({s}) Tj ET Q",
            num(tz),
            matrix(&tm)
        );
    }

    /// Writes the embedded fonts (after every page: the glyph sets are known).
    fn finish_fonts(&mut self) -> Vec<PdfFont> {
        let mut notes = Vec::new();
        let faces = std::mem::take(&mut self.faces);
        for (i, f) in &faces {
            let Some(f) = f else {
                if let Some((data, index)) = self.fonts.face_bytes(*i)
                    && let Some(info) = ttf_subset::info(&data, index)
                {
                    notes.push(PdfFont {
                        name: info.ps_name,
                        embedded: false,
                        glyphs: 0,
                    });
                }
                continue;
            };
            let Some((data, index)) = self.fonts.face_bytes(*i) else {
                continue;
            };
            // a TrueType subset (`FontFile2`, named as a subset), or a CFF face whole
            // (`FontFile3` of subtype `OpenType`, under a `CIDFontType0` whose CIDs are glyph ids)
            let (prog, base, file_key, file_dict) = match &f.whole {
                Some(w) => (
                    w.clone(),
                    f.info.ps_name.clone(),
                    "FontFile3",
                    "/Subtype /OpenType".to_string(),
                ),
                None => {
                    let sub = ttf_subset::subset(&data, index, &f.gids).unwrap_or_default();
                    let len = sub.len();
                    (
                        sub,
                        format!("{}+{}", subset_tag(*i, &f.gids), f.info.ps_name),
                        "FontFile2",
                        format!("/Length1 {len}"),
                    )
                }
            };
            let file = {
                let z = deflate(&prog);
                let mut b = format!(
                    "<< {file_dict} /Filter /FlateDecode /Length {} >>\nstream\n",
                    z.len()
                )
                .into_bytes();
                b.extend_from_slice(&z);
                b.extend_from_slice(b"\nendstream");
                self.add(b)
            };
            let k = 1000.0 / f32::from(f.info.upem.max(1));
            let sc = |v: i16| num(f32::from(v) * k);
            let flags = if f.info.italic_angle != 0.0 { 4 | 64 } else { 4 };
            let desc = self.add(
                format!(
                    "<< /Type /FontDescriptor /FontName /{base} /Flags {flags} /FontBBox [{} {} {} {}] /ItalicAngle {} /Ascent {} /Descent {} /CapHeight {} /StemV 80 /{file_key} {file} 0 R >>",
                    sc(f.info.bbox[0]),
                    sc(f.info.bbox[1]),
                    sc(f.info.bbox[2]),
                    sc(f.info.bbox[3]),
                    num(f.info.italic_angle),
                    sc(f.info.ascent),
                    sc(f.info.descent),
                    sc(f.info.cap_height)
                )
                .into_bytes(),
            );
            let mut w = String::new();
            for (g, a) in &f.adv {
                let _ = write!(w, "{g} [{}] ", num(f32::from(*a) * k));
            }
            let code = |i: usize| u16::try_from(usize::from(f.info.num_glyphs).saturating_add(i)).ok();
            for (i, (_, _, a)) in f.more.iter().enumerate() {
                if let Some(c) = code(i) {
                    let _ = write!(w, "{c} [{}] ", num(f32::from(*a) * k));
                }
            }
            let (cid_type, gid_map) = if f.whole.is_some() {
                ("CIDFontType0", String::new())
            } else if f.more.is_empty() {
                ("CIDFontType2", " /CIDToGIDMap /Identity".to_string())
            } else {
                // each glyph at its number, then those of the codes past the last one
                let all = (0..f.info.num_glyphs).chain(f.more.iter().map(|(g, ..)| *g));
                let map: Vec<u8> = all.flat_map(u16::to_be_bytes).collect();
                (
                    "CIDFontType2",
                    format!(" /CIDToGIDMap {} 0 R", self.stream("", &map)),
                )
            };
            let cid = self.add(
                format!(
                    "<< /Type /Font /Subtype /{cid_type} /BaseFont /{base} /CIDSystemInfo << /Registry (Adobe) /Ordering (Identity) /Supplement 0 >> /FontDescriptor {desc} 0 R /DW 0 /W [{w}]{gid_map} >>"
                )
                .into_bytes(),
            );
            // every glyph drawn maps to text (a glyph that no character of its run maps to,
            // such as a ligature, reads as the replacement character)
            let mut uni = f.uni.clone();
            for (i, (g, text, _)) in f.more.iter().enumerate() {
                if let Some(c) = code(i) {
                    uni.insert(c, text.clone());
                }
                uni.entry(*g).or_insert_with(|| text.clone());
            }
            for g in &f.gids {
                uni.entry(*g).or_insert_with(|| "\u{fffd}".to_string());
            }
            let cmap = self.stream("", to_unicode(&uni).as_bytes());
            self.set(
                f.id,
                format!(
                    "<< /Type /Font /Subtype /Type0 /BaseFont /{base} /Encoding /Identity-H /DescendantFonts [{cid} 0 R] /ToUnicode {cmap} 0 R >>"
                )
                .into_bytes(),
            );
            notes.push(PdfFont {
                name: base,
                embedded: true,
                glyphs: f.gids.len(),
            });
        }
        self.faces = faces;
        notes
    }
}

/// What a PDF claims to conform to, beyond PDF 1.7 (`report.export_pdf`'s `pdf_ua` and
/// `pdf_a`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PdfConformance {
    /// Identified as PDF/UA-1 (ISO 14289-1) in its metadata. The structure tree is written
    /// either way.
    pub ua: bool,
    /// Identified as PDF/A-2b (ISO 19005-2, level B): metadata, an sRGB output intent.
    pub archive: bool,
}

impl Default for PdfConformance {
    fn default() -> Self {
        PdfConformance {
            ua: true,
            archive: false,
        }
    }
}

/// An uncompressed stream object (the metadata: PDF/A forbids filtering it).
fn raw_stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut b = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    b.extend_from_slice(data);
    b.extend_from_slice(b"\nendstream");
    b
}

/// `s` with XML's special characters escaped.
fn xml(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            c => o.push(c),
        }
    }
    o
}

/// The XMP metadata packet: the title, producer and creator as the information dictionary has
/// them, and the PDF/A and PDF/UA identification asked for. A PDF/A file that also claims
/// PDF/UA describes the PDF/UA schema, which PDF/A does not predefine.
fn xmp(title: &str, producer: &str, conf: PdfConformance) -> String {
    let mut s = String::from(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n",
    );
    let _ = write!(
        s,
        "<rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\">\n<dc:format>application/pdf</dc:format>\n<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:title>\n<pdf:Producer>{}</pdf:Producer>\n<xmp:CreatorTool>BIcraft</xmp:CreatorTool>\n</rdf:Description>\n",
        xml(title),
        xml(producer)
    );
    if conf.archive {
        s.push_str("<rdf:Description rdf:about=\"\" xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\">\n<pdfaid:part>2</pdfaid:part>\n<pdfaid:conformance>B</pdfaid:conformance>\n</rdf:Description>\n");
    }
    if conf.ua {
        s.push_str("<rdf:Description rdf:about=\"\" xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\">\n<pdfuaid:part>1</pdfuaid:part>\n</rdf:Description>\n");
    }
    if conf.archive && conf.ua {
        s.push_str(concat!(
            "<rdf:Description rdf:about=\"\" xmlns:pdfaExtension=\"http://www.aiim.org/pdfa/ns/extension/\" xmlns:pdfaSchema=\"http://www.aiim.org/pdfa/ns/schema#\" xmlns:pdfaProperty=\"http://www.aiim.org/pdfa/ns/property#\">\n",
            "<pdfaExtension:schemas><rdf:Bag><rdf:li rdf:parseType=\"Resource\">\n",
            "<pdfaSchema:schema>PDF/UA identification</pdfaSchema:schema>\n",
            "<pdfaSchema:namespaceURI>http://www.aiim.org/pdfua/ns/id/</pdfaSchema:namespaceURI>\n",
            "<pdfaSchema:prefix>pdfuaid</pdfaSchema:prefix>\n",
            "<pdfaSchema:property><rdf:Seq><rdf:li rdf:parseType=\"Resource\">\n",
            "<pdfaProperty:name>part</pdfaProperty:name>\n",
            "<pdfaProperty:valueType>Integer</pdfaProperty:valueType>\n",
            "<pdfaProperty:category>internal</pdfaProperty:category>\n",
            "<pdfaProperty:description>The part of ISO 14289 the file conforms to</pdfaProperty:description>\n",
            "</rdf:li></rdf:Seq></pdfaSchema:property>\n",
            "</rdf:li></rdf:Bag></pdfaExtension:schemas>\n",
            "</rdf:Description>\n",
        ));
    }
    s.push_str("</rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>");
    s
}

/// A 16-byte file identifier from the file's bytes (two FNV-1a digests), in hex.
fn file_id(b: &[u8]) -> String {
    let mut out = String::with_capacity(32);
    for seed in [0xcbf2_9ce4_8422_2325u64, 0x8422_2325_cbf2_9ce4] {
        let mut h = seed;
        for x in b {
            h ^= u64::from(*x);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        let _ = write!(out, "{h:016X}");
    }
    out
}

/// A ToUnicode CMap mapping glyph ids (2-byte codes) to their text.
fn to_unicode(uni: &BTreeMap<u16, String>) -> String {
    let mut s = String::from(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    let entries: Vec<(&u16, &String)> = uni.iter().collect();
    for chunk in entries.chunks(100) {
        let _ = writeln!(s, "{} beginbfchar", chunk.len());
        for (g, t) in chunk {
            let mut hex = String::new();
            for u in t.encode_utf16() {
                let _ = write!(hex, "{u:04X}");
            }
            let _ = writeln!(s, "<{g:04X}> <{hex}>");
        }
        s.push_str("endbfchar\n");
    }
    s.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    s
}

/// A document being written, a page at a time (a page's operations can be dropped once it is
/// written).
pub(crate) struct Writer<'a> {
    d: Doc<'a>,
    catalog: usize,
    tree: usize,
    info: usize,
    /// The structure tree's root.
    struct_root: usize,
    /// The pages written, with their titles (the outline's entries).
    kids: Vec<(usize, String)>,
    /// Each page's dictionary, written once its links are, and its height in report pixels.
    dicts: Vec<String>,
    heights: Vec<f32>,
}

impl<'a> Writer<'a> {
    /// A document of the report pages named `names`, in order.
    pub(crate) fn new(fonts: &'a FontBook, names: Vec<String>) -> Writer<'a> {
        let mut d = Doc {
            objs: Vec::new(),
            packed: BTreeSet::new(),
            fonts,
            faces: BTreeMap::new(),
            gstates: BTreeMap::new(),
            shadings: BTreeMap::new(),
            xobjects: Vec::new(),
            pictures: Vec::new(),
            resources: 0,
            helvetica: None,
            elems: Vec::new(),
            stack: Vec::new(),
            mark: None,
            parent_tree: Vec::new(),
            next_key: 0,
            origin: (0.0, 0.0),
            shown: (0.0, 0.0, 0.0, 0.0),
            names,
            links: Vec::new(),
            link_parents: Vec::new(),
        };
        let catalog = d.reserve();
        let tree = d.reserve();
        let info = d.reserve();
        d.resources = d.reserve();
        let struct_root = d.reserve();
        let doc = d.reserve();
        d.elems.push(Elem {
            id: doc,
            role: "Document",
            parent: None,
            title: None,
            alt: None,
            said: None,
            runs: String::new(),
            unlike: false,
            lang: None,
            summary: None,
            page: None,
            order: None,
            kids: Vec::new(),
            cell: None,
        });
        Writer {
            d,
            catalog,
            tree,
            info,
            struct_root,
            kids: Vec::new(),
            dicts: Vec::new(),
            heights: Vec::new(),
        }
    }

    /// Writes one page of `w`×`h` report pixels titled `title` (its outline entry and section).
    pub(crate) fn page(&mut self, ops: &[Op], w: f32, h: f32, title: &str) {
        let (d, tree) = (&mut self.d, self.tree);
        let (w, h) = (w.max(1.0), h.max(1.0));
        let page = d.reserve();
        let (key, prev) = d.begin_stream(page, None);
        let title: String = title.chars().take(500).collect();
        d.stack.clear();
        if let Some(sect) = d.elem("Sect", 0, Some(title.clone()), None) {
            d.stack.push(Frame::new(sect, "Sect"));
        }
        (d.origin, d.shown) = ((0.0, 0.0), (0.0, 0.0, w, h));
        let mut c = format!("{PT_PER_PX} 0 0 -{PT_PER_PX} 0 {} cm\n", num(h * PT_PER_PX));
        // the page's name, which the page does not draw, heads it
        if !title.trim().is_empty()
            && let Some(e) = d.front("H1")
        {
            d.said(&mut c, e, &title, None);
        }
        d.ops(&mut c, ops);
        d.stack.clear();
        let marked = d.mark.as_ref().is_some_and(|m| !m.parents.is_empty());
        d.end_stream(prev);
        let content = d.stream("", c.as_bytes());
        let structure = if marked {
            format!(" /StructParents {key} /Tabs /S")
        } else {
            String::new()
        };
        self.dicts.push(format!(
            "/Type /Page /Parent {tree} 0 R /MediaBox [0 0 {} {}] /Resources {} 0 R /Contents {content} 0 R{structure}",
            num(w * PT_PER_PX),
            num(h * PT_PER_PX),
            d.resources
        ));
        self.heights.push(h);
        self.kids.push((page, title));
    }

    /// The outline: an entry per page, titled as the page, that goes to it. Its object.
    fn outline(d: &mut Doc<'_>, kids: &[(usize, String)]) -> Option<usize> {
        if kids.is_empty() {
            return None;
        }
        let root = d.reserve();
        let ids: Vec<usize> = kids.iter().map(|_| d.reserve()).collect();
        for (i, ((page, title), id)) in kids.iter().zip(&ids).enumerate() {
            let mut b = format!(
                "<< /Title {} /Parent {root} 0 R /Dest [{page} 0 R /Fit]",
                text_string(if title.trim().is_empty() { "Page" } else { title })
            );
            if let Some(p) = i.checked_sub(1).and_then(|j| ids.get(j)) {
                let _ = write!(b, " /Prev {p} 0 R");
            }
            if let Some(n) = ids.get(i + 1) {
                let _ = write!(b, " /Next {n} 0 R");
            }
            b.push_str(" >>");
            d.set(*id, b.into_bytes());
        }
        let (first, last) = (ids.first().copied()?, ids.last().copied()?);
        d.set(
            root,
            format!(
                "<< /Type /Outlines /First {first} 0 R /Last {last} 0 R /Count {} >>",
                ids.len()
            )
            .into_bytes(),
        );
        Some(root)
    }

    /// The structure tree: the elements that hold content (others are left out), the parent
    /// tree, and the root.
    fn structure(d: &mut Doc<'_>, root: usize) {
        // an element is kept when it or an element under it holds content (children always
        // come after their parent)
        let n = d.elems.len();
        let mut keep = vec![false; n];
        for i in (0..n).rev() {
            let k = d.elems.get(i).is_some_and(|e| {
                e.kids.iter().any(|k| match k {
                    Kid::Content { .. } | Kid::Object { .. } => true,
                    Kid::Elem(c) => keep.get(*c).copied().unwrap_or(false),
                })
            });
            if let Some(slot) = keep.get_mut(i) {
                *slot = k || i == 0;
            }
        }
        // a row kept keeps all its cells, empty ones too, so the columns stay in place
        for i in 0..n {
            let cells: Vec<usize> = match d.elems.get(i) {
                Some(e) if e.role == "TR" && keep.get(i).copied().unwrap_or(false) => e
                    .kids
                    .iter()
                    .filter_map(|k| match k {
                        Kid::Elem(c) => Some(*c),
                        Kid::Content { .. } | Kid::Object { .. } => None,
                    })
                    .collect(),
                _ => continue,
            };
            for c in cells {
                if let Some(slot) = keep.get_mut(c) {
                    *slot = true;
                }
            }
        }
        // the reading order: elements that have a place in it (visuals) sorted by it
        let orders: Vec<Option<(f32, f32, f32)>> = d.elems.iter().map(|e| e.order).collect();
        let key = |k: &Kid| match k {
            Kid::Elem(c) => orders.get(*c).copied().flatten(),
            Kid::Content { .. } | Kid::Object { .. } => None,
        };
        for e in &mut d.elems {
            if e.kids.iter().any(|k| key(k).is_some()) {
                // a total order (NaN included): no place first, then by place
                e.kids.sort_by(|a, b| match (key(a), key(b)) {
                    (None, None) => std::cmp::Ordering::Equal,
                    (None, Some(_)) => std::cmp::Ordering::Less,
                    (Some(_), None) => std::cmp::Ordering::Greater,
                    (Some(x), Some(y)) => {
                        x.0.total_cmp(&y.0)
                            .then(x.1.total_cmp(&y.1))
                            .then(x.2.total_cmp(&y.2))
                    }
                });
            }
        }
        // the IDs of the header cells other cells name: (table, key) to ID, for the kept ones
        let mut ids: BTreeMap<(usize, usize), String> = BTreeMap::new();
        let mut own_id: BTreeMap<usize, String> = BTreeMap::new();
        let mut id_tree: Vec<(String, usize)> = Vec::new();
        for (i, e) in d.elems.iter().enumerate() {
            if let Some((table, CellTag { key: Some(k), .. })) = &e.cell
                && keep.get(i).copied().unwrap_or(false)
            {
                let id = format!("T{table}.{k}");
                ids.insert((*table, *k), id.clone());
                own_id.insert(e.id, id.clone());
                id_tree.push((id, e.id));
            }
        }
        let mut bodies: Vec<(usize, Vec<u8>)> = Vec::new();
        for e in &d.elems {
            let parent = e.parent.and_then(|p| d.elems.get(p)).map_or(root, |p| p.id);
            let mut b = format!("<< /S /{} /P {parent} 0 R", e.role);
            if let Some(pg) = e.page {
                let _ = write!(b, " /Pg {pg} 0 R");
            }
            // a column header heads the cells under it, a row header the cells of its row; a
            // cell may span columns and name its headers (ISO 32000-1 §14.8.5.7)
            let tag = e.cell.as_ref().map(|(_, t)| t);
            let mut attrs = String::new();
            if e.role == "TH" {
                let row = tag.is_some_and(|t| t.row_scope);
                attrs.push_str(if row { " /Scope /Row" } else { " /Scope /Column" });
            }
            if let Some(t) = tag {
                if t.col_span > 1 {
                    let _ = write!(attrs, " /ColSpan {}", t.col_span);
                }
                let heads: Vec<String> = t
                    .headers
                    .iter()
                    .filter_map(|h| e.cell.as_ref().and_then(|(table, _)| ids.get(&(*table, *h))))
                    .map(|id| format!("({id})"))
                    .collect();
                if !heads.is_empty() {
                    let _ = write!(attrs, " /Headers [{}]", heads.join(" "));
                }
            }
            if let Some(s) = &e.summary {
                let _ = write!(attrs, " /Summary {}", text_string(s));
            }
            if !attrs.is_empty() {
                let _ = write!(b, " /A << /O /Table{attrs} >>");
            }
            if let Some(id) = own_id.get(&e.id) {
                let _ = write!(b, " /ID ({id})");
            }
            if let Some(t) = &e.title {
                let _ = write!(b, " /T {}", text_string(t));
            }
            if let Some(a) = &e.alt {
                let _ = write!(b, " /Alt {}", text_string(a));
            }
            // (a link's own element says its own)
            let drawn = (e.unlike && !e.kids.iter().any(|k| matches!(k, Kid::Elem(_)))).then_some(&e.runs);
            if let Some(a) = e.said.as_ref().or(drawn) {
                let _ = write!(b, " /ActualText {}", text_string(a));
            }
            if let Some(l) = e.lang {
                let _ = write!(b, " /Lang ({l})");
            }
            b.push_str(" /K [");
            for k in &e.kids {
                match k {
                    Kid::Elem(c) => {
                        if keep.get(*c).copied().unwrap_or(false)
                            && let Some(ce) = d.elems.get(*c)
                        {
                            let _ = write!(b, "{} 0 R ", ce.id);
                        }
                    }
                    // content of the element's own page is its id alone
                    Kid::Content {
                        page,
                        stm: None,
                        mcid,
                    } if e.page == Some(*page) => {
                        let _ = write!(b, "{mcid} ");
                    }
                    Kid::Content { page, stm, mcid } => {
                        let _ = write!(b, "<< /Type /MCR /Pg {page} 0 R /MCID {mcid}");
                        if let Some(s) = stm {
                            let _ = write!(b, " /Stm {s} 0 R");
                        }
                        b.push_str(" >> ");
                    }
                    Kid::Object { page, id } => {
                        let _ = write!(b, "<< /Type /OBJR /Pg {page} 0 R /Obj {id} 0 R >> ");
                    }
                }
            }
            b.push_str("] >>");
            bodies.push((e.id, b.into_bytes()));
        }
        for (i, (id, b)) in bodies.into_iter().enumerate() {
            // an element left out is written as null (its object number is reserved)
            if keep.get(i).copied().unwrap_or(false) {
                d.set(id, b);
            }
            d.packed.insert(id);
        }
        let mut entries = std::mem::take(&mut d.parent_tree);
        entries.sort_by_key(|e| e.0);
        let mut nums = String::new();
        let mut places: Vec<(usize, usize)> = Vec::with_capacity(entries.len());
        for (key, parents) in &entries {
            let refs: Vec<String> = parents
                .iter()
                .filter_map(|p| d.elems.get(*p))
                .map(|e| format!("{} 0 R", e.id))
                .collect();
            let arr = d.add(format!("[{}]", refs.join(" ")).into_bytes());
            d.packed.insert(arr);
            places.push((*key, arr));
        }
        // an annotation's key goes to its element itself
        let links = d.link_parents.iter();
        places.extend(links.filter_map(|(key, e)| Some((*key, d.elems.get(*e)?.id))));
        places.sort_unstable();
        for (key, id) in places {
            let _ = write!(nums, "{key} {id} 0 R ");
        }
        let tree = d.add(format!("<< /Nums [{nums}] >>").into_bytes());
        // the IDTree: a name tree of one node, its keys in byte order (ISO 32000-1 §7.9.6)
        let id_tree_ref = if id_tree.is_empty() {
            String::new()
        } else {
            id_tree.sort();
            let mut names = String::new();
            for (id, obj) in &id_tree {
                let _ = write!(names, "({id}) {obj} 0 R ");
            }
            format!(
                " /IDTree {} 0 R",
                d.add(format!("<< /Names [{names}] >>").into_bytes())
            )
        };
        let doc = d.elems.first().map_or(0, |e| e.id);
        d.set(
            root,
            format!(
                "<< /Type /StructTreeRoot /K [{doc} 0 R] /ParentTree {tree} 0 R /ParentTreeNextKey {}{} >>",
                d.next_key, id_tree_ref
            )
            .into_bytes(),
        );
    }

    /// The file, and the fonts it embeds. `lang` is the document's language (`en-US`).
    pub(crate) fn finish(self, title: &str, lang: &str, conf: PdfConformance) -> (Vec<u8>, Vec<PdfFont>) {
        let Writer {
            mut d,
            catalog,
            tree,
            info,
            struct_root,
            kids,
            dicts,
            heights,
        } = self;
        // one title for the information dictionary and the metadata (control characters
        // dropped: XML cannot hold them)
        let title: String = title.chars().filter(|c| !c.is_control()).take(500).collect();
        let notes = d.finish_fonts();
        let links = d.finish_links(&kids, &heights);
        for ((page, _), dict) in kids.iter().zip(dicts) {
            let annots = links
                .get(page)
                .map(|a| {
                    // the tab order PDF/UA asks of a page with annotations
                    let tabs = if dict.contains("/Tabs") { "" } else { " /Tabs /S" };
                    format!("{tabs} /Annots [{}]", a.trim_end())
                })
                .unwrap_or_default();
            d.set(*page, format!("<< {dict}{annots} >>").into_bytes());
        }
        Self::structure(&mut d, struct_root);
        let outline = Self::outline(&mut d, &kids);
        let kids: Vec<usize> = kids.into_iter().map(|k| k.0).collect();
        // the shared resources
        let mut r = String::from("<< /ProcSet [/PDF /Text /ImageB /ImageC] /Font << ");
        for f in d.faces.values().flatten() {
            let _ = write!(r, "/{} {} 0 R ", f.name, f.id);
        }
        if let Some(h) = d.helvetica {
            let _ = write!(r, "/FH {h} 0 R ");
        }
        r.push_str(">> /ExtGState << ");
        for ((f, s), name) in &d.gstates {
            let _ = write!(
                r,
                "/{name} << /ca {} /CA {} >> ",
                num(f32::from(*f) / 1000.0),
                num(f32::from(*s) / 1000.0)
            );
        }
        r.push_str(">> /Shading << ");
        for ((top, bottom), name) in &d.shadings {
            let _ = write!(
                r,
                "/{name} << /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 0 1] /Extend [true true] /Function << /FunctionType 2 /Domain [0 1] /C0 [{}] /C1 [{}] /N 1 >> >> ",
                color(*top),
                color(*bottom)
            );
        }
        r.push_str(">> /XObject << ");
        for (name, id) in &d.xobjects {
            let _ = write!(r, "/{name} {id} 0 R ");
        }
        r.push_str(">> >>");
        let res = d.resources;
        d.set(res, r.into_bytes());
        let kids_s: Vec<String> = kids.iter().map(|k| format!("{k} 0 R")).collect();
        d.set(
            tree,
            format!(
                "<< /Type /Pages /Kids [{}] /Count {} >>",
                kids_s.join(" "),
                kids.len()
            )
            .into_bytes(),
        );
        // tagged (ISO 32000-1 §14.8): marked, a structure tree, the language, the title shown;
        // the outline open beside the pages when there are several
        let mut cat = format!(
            "<< /Type /Catalog /Pages {tree} 0 R /MarkInfo << /Marked true >> /StructTreeRoot {struct_root} 0 R /Lang {} /ViewerPreferences << /DisplayDocTitle true >>",
            text_string(lang.trim())
        );
        if let Some(o) = outline {
            let _ = write!(cat, " /Outlines {o} 0 R");
            if kids.len() > 1 {
                cat.push_str(" /PageMode /UseOutlines");
            }
        }
        let producer = format!("BIcraft {}", env!("CARGO_PKG_VERSION"));
        // the metadata (XMP, uncompressed as PDF/A asks) that says what the file conforms to
        if conf.ua || conf.archive {
            let xmp = xmp(&title, &producer, conf);
            let m = d.add(raw_stream("/Type /Metadata /Subtype /XML", xmp.as_bytes()));
            let _ = write!(cat, " /Metadata {m} 0 R");
        }
        // PDF/A: the colours are sRGB (an output intent with our sRGB profile)
        if conf.archive {
            let profile = d.stream("/N 3", &crate::icc::srgb_profile());
            let intent = d.add(
                format!(
                    "<< /Type /OutputIntent /S /GTS_PDFA1 /OutputConditionIdentifier {n} /Info {n} /DestOutputProfile {profile} 0 R >>",
                    n = text_string(crate::icc::SRGB_NAME)
                )
                .into_bytes(),
            );
            let _ = write!(cat, " /OutputIntents [{intent} 0 R]");
        }
        cat.push_str(" >>");
        d.set(catalog, cat.into_bytes());
        d.set(
            info,
            format!(
                "<< /Title {} /Producer ({producer}) /Creator (BIcraft) >>",
                text_string(&title)
            )
            .into_bytes(),
        );
        // the file
        let mut out: Vec<u8> = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let places = d.pack();
        // an entry per object, as `XREF_ROW` bytes: its kind, then where it is
        let mut rows: Vec<[u8; XREF_ROW]> = Vec::with_capacity(d.objs.len().saturating_add(2));
        rows.push(xref_row(0, 0, u16::MAX));
        for (i, o) in d.objs.iter().enumerate() {
            if let Some((stream, at)) = places.get(&(i + 1)) {
                rows.push(xref_row(2, *stream, *at));
                continue;
            }
            rows.push(xref_row(1, out.len(), 0));
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(o.as_deref().unwrap_or(b"null"));
            out.extend_from_slice(b"\nendobj\n");
        }
        // the file identifier: a digest of the body (deterministic)
        let id = file_id(&out);
        let xref = out.len();
        rows.push(xref_row(1, xref, 0));
        // each row less the one above it (PNG's Up predictor), which leaves little to store
        let mut table = Vec::with_capacity(rows.len().saturating_mul(XREF_ROW + 1));
        let mut above = [0u8; XREF_ROW];
        for r in &rows {
            table.push(2);
            table.extend(r.iter().zip(&above).map(|(x, y)| x.wrapping_sub(*y)));
            above = *r;
        }
        let table = deflate(&table);
        let n = d.objs.len() + 1;
        out.extend_from_slice(
            format!(
                "{n} 0 obj\n<< /Type /XRef /Size {} /W [1 4 2] /Root {catalog} 0 R /Info {info} 0 R /ID [<{id}> <{id}>] /Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns {XREF_ROW} >> /Length {} >>\nstream\n",
                n + 1,
                table.len()
            )
            .as_bytes(),
        );
        out.extend_from_slice(&table);
        out.extend_from_slice(format!("\nendstream\nendobj\nstartxref\n{xref}\n%%EOF\n").as_bytes());
        (out, notes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_pdf_numbers() {
        assert_eq!(num(1.0), "1");
        assert_eq!(num(0.5), "0.5");
        assert_eq!(num(-0.00001), "0");
        assert_eq!(num(f32::NAN), "0");
        assert_eq!(num(1e30), "10000000");
        assert_eq!(text_string("Aé"), "<FEFF004100E9>");
        // cut between two characters, not in one
        let long = text_string(&format!("a{}", "\u{1f600}".repeat(2_000)));
        assert!(long.ends_with("D83DDE00>"), "{}", long.len());
        let t = subset_tag(3, &[1u16, 2].into_iter().collect());
        assert!(t.len() == 6 && t.chars().all(|c| c.is_ascii_uppercase()));
    }

    /// An image that repeats is drawn where its shape is, once for each place, and once when it does not.
    #[test]
    fn a_repeated_image_covers_its_shape_and_no_more() {
        let r = tiny_skia::Rect::from_xywh(40.0, 20.0, 100.0, 50.0).unwrap();
        let path = tiny_skia::PathBuilder::from_rect(r);
        let half = Transform::from_scale(0.5, 0.5);
        // cells of 20 by 20 once placed: five across, from 40; 20 to 70 meets three rows
        let l = tiles_over(&path, &half, (40.0, 40.0), true);
        assert_eq!(l.len(), 15);
        assert!(
            l.iter()
                .all(|(i, j)| (2.0..7.0).contains(i) && (1.0..4.0).contains(j)),
            "{l:?}"
        );
        assert_eq!(tiles_over(&path, &half, (40.0, 40.0), false), [(0.0, 0.0)]);
        let tiny = tiles_over(&path, &Transform::from_scale(1e-4, 1e-4), (1.0, 1.0), true);
        assert!(tiny.len() <= MAX_TILES);
    }
}
