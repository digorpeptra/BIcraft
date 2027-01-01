//! PDF text for `Pdf.Tables`: a bounded reader of PDF files that open without a password, written from ISO 32000-1
//! (`docs/formats/pdf.md`), that gives each page's text as rows and columns and the tables
//! found in it (ruled grids, aligned text, joined across pages). No PDF crate:
//! objects, cross-references, filters, fonts and content streams are read here, with caps on
//! objects, decoded bytes, operators, glyphs and nesting, since files are hostile input.
//!
//! Role: parse pdf

mod builtin;
mod cjk;
mod crypt;
mod doc;
mod encoding;
mod filter;
mod font;
mod layout;
mod metrics;
mod object;
mod reading;
mod ruled;
mod symbol;
mod tables;
mod text;
mod truetype;
mod turn;

#[cfg(test)]
pub(crate) mod testpdf;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::fmt;
use std::rc::Rc;
use std::time::Instant;

use doc::Doc;
use object::{Dict, Obj, get};
pub use tables::Table;

/// A malformed, unsupported or too large PDF file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfError {
    Malformed(String),
    Unsupported(String),
    Limit(String),
}

impl fmt::Display for PdfError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PdfError::Malformed(m) => write!(f, "not a valid PDF file: {m}"),
            PdfError::Unsupported(m) | PdfError::Limit(m) => write!(f, "{m}"),
        }
    }
}

pub(crate) type R<T> = Result<T, PdfError>;

pub(crate) fn bad<T>(m: impl Into<String>) -> R<T> {
    Err(PdfError::Malformed(m.into()))
}

/// The reader's caps.
#[derive(Debug, Clone, Copy)]
pub struct Caps {
    /// Objects in the cross-reference.
    pub max_objects: usize,
    /// Bytes one stream decodes to.
    pub max_stream_bytes: usize,
    /// Bytes all streams decode to together.
    pub max_total_bytes: usize,
    /// Objects fetched, cross-reference entries, content operators, characters shown and lines
    /// compared (by 64) together.
    pub max_ops: u64,
    /// Pages in the page tree.
    pub max_pages: usize,
    /// Characters one page shows.
    pub max_glyphs: usize,
    /// Codes one CMap maps.
    pub max_cmap_entries: usize,
    /// When reading stops, whatever is left to read.
    pub deadline: Option<Instant>,
}

impl Default for Caps {
    fn default() -> Self {
        Caps {
            max_objects: 1 << 20,
            max_stream_bytes: 64 << 20,
            max_total_bytes: 512 << 20,
            max_ops: 50_000_000,
            max_pages: 100_000,
            max_glyphs: 1 << 20,
            max_cmap_entries: 1 << 20,
            deadline: None,
        }
    }
}

/// The pages to read, and how.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// The first page, from 1.
    pub first: usize,
    /// The last page (`None`: to the end).
    pub last: Option<usize>,
    /// Ruled lines are a table's only cell boundaries, not one hint among others.
    pub enforce_border_lines: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            first: 1,
            last: None,
            enforce_border_lines: false,
        }
    }
}

/// One page's text, or why it cannot be given.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// The page's number, from 1.
    pub number: usize,
    /// Rows of cells, each row as wide as the widest (`None`: no text in that cell); or the
    /// reason the text is not read.
    pub rows: Result<Vec<Vec<Option<String>>>, String>,
    /// The tables found in the page, top to bottom (none when its text is not read).
    pub tables: Vec<Table>,
    /// A single ruled row above them, which may continue the previous page's last table.
    lead: Option<Table>,
}

/// The tables of `pages` in order, joined across pages when `multi` (a page's first table
/// continues the previous page's last one when their columns line up).
pub fn tables(pages: &[Page], multi: bool) -> Vec<Table> {
    tables::join(pages, multi)
}

/// The pages of a PDF file that `options` select, each as text in rows and columns, with the
/// tables found in it.
pub fn pages(bytes: &[u8], caps: &Caps, options: &Options) -> Result<Vec<Page>, PdfError> {
    let mut doc = Doc::open(bytes, *caps)?;
    let refs = page_list(&mut doc)?;
    let off = Rc::new(layers_off(&mut doc)?);
    let mut out = Vec::new();
    for (i, leaf) in refs.into_iter().enumerate() {
        let number = i + 1;
        if number < options.first || options.last.is_some_and(|l| number > l) {
            continue;
        }
        let (rows, found) = match page_text(&mut doc, &leaf, Rc::clone(&off)) {
            Ok(t) => match t.problem {
                Some(why) => (Err(format!("page {number}: {why}")), tables::Found::default()),
                None if t.glyphs.is_empty() && t.images => (
                    Err(format!(
                        "page {number} has no text, only images (a scanned page?); BIcraft does not read text from images"
                    )),
                    tables::Found::default(),
                ),
                None => {
                    let rules = if t.too_many_rules { Vec::new() } else { t.rules };
                    let text = turn::upright(t.glyphs, rules);
                    let mut tick = |n: usize| doc.tick(n as u64);
                    let found = tables::find(number, &text, options.enforce_border_lines, &mut tick)?;
                    (Ok(layout::grid(&text)), found)
                }
            },
            Err(PdfError::Limit(m)) => return Err(PdfError::Limit(m)),
            Err(e) => (Err(format!("page {number}: {e}")), tables::Found::default()),
        };
        out.push(Page {
            number,
            rows,
            tables: found.tables,
            lead: found.lead,
        });
    }
    Ok(out)
}

/// The pages in order, each with what it inherits.
fn page_list(doc: &mut Doc<'_>) -> R<Vec<Leaf>> {
    let root = doc.dict(get(&doc.trailer.clone(), b"Root"))?;
    let Some(root) = root else {
        return bad("no document catalog");
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut stack: Vec<(Obj, Option<Obj>, Boxes, usize)> = match get(&root, b"Pages") {
        Some(p) => vec![(p.clone(), None, [None, None], 0)],
        None => return bad("the catalog has no page tree"),
    };
    while let Some((node, inherited, boxes, depth)) = stack.pop() {
        doc.tick(1)?;
        if depth > 64 {
            return bad("the page tree is too deep");
        }
        if let Obj::Ref(r) = node
            && !seen.insert(r)
        {
            continue;
        }
        let Some(d) = doc.dict(Some(&node))? else {
            continue;
        };
        let resources = get(&d, b"Resources").cloned().or(inherited);
        let boxes = shown_area(doc, &d, boxes)?;
        let kids = match get(&d, b"Kids").map(|k| doc.resolve(k)).transpose()? {
            Some(Obj::Array(k)) => Some(k),
            _ => None,
        };
        match (get(&d, b"Type").and_then(Obj::name), kids) {
            (Some(b"Page"), _) | (None, None) => {
                if out.len() >= doc.caps.max_pages {
                    return Err(PdfError::Limit(format!(
                        "the PDF has more than {} pages",
                        doc.caps.max_pages
                    )));
                }
                out.push(Leaf {
                    page: d,
                    resources,
                    boxes,
                });
            }
            (_, Some(kids)) => {
                for k in kids.into_iter().rev() {
                    stack.push((k, resources.clone(), boxes, depth + 1));
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

/// The layers that are off when the file opens (ISO 32000-1 §8.11.4), by their object.
fn layers_off(doc: &mut Doc<'_>) -> R<HashSet<u32>> {
    let root = doc.dict(get(&doc.trailer.clone(), b"Root"))?.unwrap_or_default();
    let all = doc.dict(get(&root, b"OCProperties"))?.unwrap_or_default();
    let shown = doc.dict(get(&all, b"D"))?.unwrap_or_default();
    let mut listed = |d: &Dict, key: &[u8]| -> R<Vec<u32>> {
        let list = get(d, key).map(|o| doc.resolve(o)).transpose()?;
        let of = |o: &Obj| match o {
            Obj::Ref(n) => Some(*n),
            _ => None,
        };
        Ok(match list {
            Some(Obj::Array(a)) => a.iter().filter_map(of).collect(),
            _ => Vec::new(),
        })
    };
    let mut off: HashSet<u32> = listed(&shown, b"OFF")?.into_iter().collect();
    if get(&shown, b"BaseState").and_then(Obj::name) == Some(b"OFF") {
        off.extend(listed(&all, b"OCGs")?);
        for on in listed(&shown, b"ON")? {
            off.remove(&on);
        }
    }
    Ok(off)
}

/// The part of the page `d` that shows: its crop box within its media box, each its own or its parents' in
/// `inherited`; `None` when it has none that holds something.
fn shown_area(doc: &mut Doc<'_>, d: &Dict, inherited: Boxes) -> R<Boxes> {
    let mut read = |key: &[u8], parent: Option<text::Area>| -> R<Option<text::Area>> {
        let Some(Obj::Array(a)) = get(d, key).map(|o| doc.resolve(o)).transpose()? else {
            return Ok(parent);
        };
        let mut n = Vec::with_capacity(4);
        for v in a.iter().take(4) {
            n.extend(doc.resolve(v)?.number());
        }
        let [x0, y0, x1, y1] = n.as_slice() else {
            return Ok(parent);
        };
        let area = [x0.min(*x1), y0.min(*y1), x0.max(*x1), y0.max(*y1)];
        let holds = area[2] - area[0] > 1.0 && area[3] - area[1] > 1.0;
        Ok(if holds { Some(text::Area(area)) } else { parent })
    };
    Ok([read(b"MediaBox", inherited[0])?, read(b"CropBox", inherited[1])?])
}

/// A page's media box and crop box.
type Boxes = [Option<text::Area>; 2];

/// A page: its dictionary, the resources and the boxes it has or takes from its parents.
struct Leaf {
    page: Dict,
    resources: Option<Obj>,
    boxes: Boxes,
}

fn page_text(doc: &mut Doc<'_>, leaf: &Leaf, off: Rc<HashSet<u32>>) -> R<text::PageText> {
    let page = &leaf.page;
    let resources = doc.dict(leaf.resources.as_ref())?.unwrap_or_default();
    let area = match leaf.boxes {
        [Some(media), Some(crop)] => Some(media.and(crop)),
        [media, crop] => crop.or(media),
    };
    let mut data = Vec::new();
    match get(page, b"Contents").map(|c| doc.resolve(c)).transpose()? {
        Some(s @ Obj::Stream(..)) => data = doc.stream_data(&s)?,
        Some(Obj::Array(parts)) => {
            for p in &parts {
                data.extend(doc.stream_data(p)?);
                data.push(b'\n');
            }
        }
        _ => {}
    }
    let mut run = text::Run::new(doc, area, off);
    run.content(&data, &resources)?;
    Ok(run.finish())
}
