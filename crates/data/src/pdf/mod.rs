//! PDF text for `Pdf.Tables`: a bounded reader of unencrypted PDF files, written from ISO 32000-1
//! (`docs/formats/pdf.md`), that gives each page's text as rows and columns and the tables
//! found in it (ruled grids, aligned text, joined across pages). No PDF crate:
//! objects, cross-references, filters, fonts and content streams are read here, with caps on
//! objects, decoded bytes, operators, glyphs and nesting, since files are hostile input.
//!
//! Role: parse pdf

mod doc;
mod encoding;
mod filter;
mod font;
mod layout;
mod object;
mod tables;
mod text;

#[cfg(test)]
pub(crate) mod testpdf;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::fmt;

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
    /// Objects fetched, cross-reference entries and content operators together.
    pub max_ops: u64,
    /// Pages in the page tree.
    pub max_pages: usize,
    /// Characters one page shows.
    pub max_glyphs: usize,
    /// Codes one CMap maps.
    pub max_cmap_entries: usize,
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
}

/// The tables of `pages` in order, joined across pages when `multi` (a page's first table
/// continues the previous page's last one when their columns line up).
pub fn tables(pages: &[Page], multi: bool) -> Vec<Table> {
    tables::join(
        pages.iter().flat_map(|p| p.tables.iter().cloned()).collect(),
        multi,
    )
}

/// The pages `first..=last` (from 1; `None`: to the end) of a PDF file, each as text in rows and
/// columns.
pub fn pages(bytes: &[u8], caps: &Caps, first: usize, last: Option<usize>) -> Result<Vec<Page>, PdfError> {
    let mut doc = Doc::open(bytes, *caps)?;
    let refs = page_list(&mut doc)?;
    let mut out = Vec::new();
    for (i, (page, resources)) in refs.into_iter().enumerate() {
        let number = i + 1;
        if number < first || last.is_some_and(|l| number > l) {
            continue;
        }
        let (rows, tables) = match page_text(&mut doc, &page, resources.as_ref()) {
            Ok(t) => match t.problem {
                Some(why) => (Err(format!("page {number}: {why}")), Vec::new()),
                None if t.glyphs.is_empty() && t.images => (
                    Err(format!(
                        "page {number} has no text, only images (a scanned page?); BIcraft does not read text from images"
                    )),
                    Vec::new(),
                ),
                None => (
                    Ok(layout::grid(&t.glyphs)),
                    tables::find(number, &t.glyphs, &t.rules),
                ),
            },
            Err(PdfError::Limit(m)) => return Err(PdfError::Limit(m)),
            Err(e) => (Err(format!("page {number}: {e}")), Vec::new()),
        };
        out.push(Page { number, rows, tables });
    }
    Ok(out)
}

/// The page dictionaries in order, each with its inherited resources.
fn page_list(doc: &mut Doc<'_>) -> R<Vec<(Dict, Option<Obj>)>> {
    let root = doc.dict(get(&doc.trailer.clone(), b"Root"))?;
    let Some(root) = root else {
        return bad("no document catalog");
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut stack: Vec<(Obj, Option<Obj>, usize)> = match get(&root, b"Pages") {
        Some(p) => vec![(p.clone(), None, 0)],
        None => return bad("the catalog has no page tree"),
    };
    while let Some((node, inherited, depth)) = stack.pop() {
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
                out.push((d, resources));
            }
            (_, Some(kids)) => {
                for k in kids.into_iter().rev() {
                    stack.push((k, resources.clone(), depth + 1));
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

fn page_text(doc: &mut Doc<'_>, page: &Dict, resources: Option<&Obj>) -> R<text::PageText> {
    let resources = doc.dict(resources)?.unwrap_or_default();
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
    let mut run = text::Run::new(doc);
    run.content(&data, &resources, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], 0)?;
    Ok(run.finish())
}
