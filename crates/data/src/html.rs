//! A tolerant HTML reader for `Web.Page` and `Html.Table` (G69, 2026-12-01): a tokenizer, a
//! small tree builder that closes the elements HTML lets a page leave open (paragraphs, list
//! items, table rows and cells, …), the tables of a page as grids (`rowspan` and `colspan`
//! spread, header rows found) and a subset of CSS selectors.
//!
//! Written for BIcraft from the public HTML and CSS Selectors standards' descriptions of what a
//! page means; it is not a conforming HTML5 parser (no foster parenting, no adoption agency, a
//! short list of named character references). Input is hostile: the node count is capped,
//! elements nest at most [`Limits::max_depth`] deep (deeper ones are kept flat), a table's grid
//! and a selector's matching work are bounded, and nothing recurses on the input's nesting
//! beyond the depth cap. See docs/formats/data-sources.md, the row *Web pages*.

use std::fmt;
use std::rc::Rc;

/// The caps of one parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Most nodes (elements and texts) a document may have.
    pub max_nodes: usize,
    /// Deepest element nesting kept; deeper elements are added flat.
    pub max_depth: usize,
    /// Most cells of one table's grid (rows × columns).
    pub max_cells: usize,
    /// Most columns of one table.
    pub max_columns: usize,
    /// Longest text read from one element, in bytes (longer: cut).
    pub max_text: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_nodes: 4_000_000,
            max_depth: 256,
            max_cells: 16_000_000,
            max_columns: 4096,
            max_text: 1 << 20,
        }
    }
}

/// Why a page, a table or a selector could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// More nodes than [`Limits::max_nodes`].
    TooManyNodes(usize),
    /// A table larger than [`Limits::max_cells`] or [`Limits::max_columns`].
    TableTooLarge(String),
    /// A selector BIcraft does not read.
    Selector(String),
    /// Reading tables, texts or selector matches needed more work than allowed.
    Work,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::TooManyNodes(n) => write!(f, "the HTML document has more than {n} nodes"),
            Error::TableTooLarge(m) => write!(f, "an HTML table is too large: {m}"),
            Error::Selector(m) => write!(f, "the selector is not supported: {m}"),
            Error::Work => f.write_str("reading the HTML document needs too much work"),
        }
    }
}

/// What a node is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    /// The document itself (node 0).
    Document,
    /// An element: its lower-case name and its attributes (lower-case names, decoded values).
    Element {
        name: String,
        attrs: Vec<(String, String)>,
    },
    /// Text, character references decoded.
    Text(String),
}

/// A node of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub kind: Kind,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
}

/// A parsed page. Node ids follow document order (an element's id is smaller than its
/// descendants' and than every node after it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub nodes: Vec<Node>,
}

/// Elements that never have content.
const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track",
    "wbr", "keygen",
];

/// Elements whose content is text up to their end tag; the first two keep no text.
const RAW: &[&str] = &[
    "script", "style", "xmp", "iframe", "noembed", "noframes", "textarea", "title",
];

/// Elements a start tag of which closes an open `p`.
const CLOSES_P: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "center",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "main",
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "summary",
    "table",
    "ul",
    "li",
    "dd",
    "dt",
];

/// Named character references read (the others stay as written, as HTML does for unknown
/// names): the markup ones, spaces and punctuation, and Latin-1's letters and signs.
const ENTITIES: &[(&str, u32)] = &[
    ("amp", 38),
    ("lt", 60),
    ("gt", 62),
    ("quot", 34),
    ("apos", 39),
    ("nbsp", 160),
    ("iexcl", 161),
    ("cent", 162),
    ("pound", 163),
    ("curren", 164),
    ("yen", 165),
    ("brvbar", 166),
    ("sect", 167),
    ("uml", 168),
    ("copy", 169),
    ("ordf", 170),
    ("laquo", 171),
    ("not", 172),
    ("shy", 173),
    ("reg", 174),
    ("macr", 175),
    ("deg", 176),
    ("plusmn", 177),
    ("sup2", 178),
    ("sup3", 179),
    ("acute", 180),
    ("micro", 181),
    ("para", 182),
    ("middot", 183),
    ("cedil", 184),
    ("sup1", 185),
    ("ordm", 186),
    ("raquo", 187),
    ("frac14", 188),
    ("frac12", 189),
    ("frac34", 190),
    ("iquest", 191),
    ("Agrave", 192),
    ("Aacute", 193),
    ("Acirc", 194),
    ("Atilde", 195),
    ("Auml", 196),
    ("Aring", 197),
    ("AElig", 198),
    ("Ccedil", 199),
    ("Egrave", 200),
    ("Eacute", 201),
    ("Ecirc", 202),
    ("Euml", 203),
    ("Igrave", 204),
    ("Iacute", 205),
    ("Icirc", 206),
    ("Iuml", 207),
    ("ETH", 208),
    ("Ntilde", 209),
    ("Ograve", 210),
    ("Oacute", 211),
    ("Ocirc", 212),
    ("Otilde", 213),
    ("Ouml", 214),
    ("times", 215),
    ("Oslash", 216),
    ("Ugrave", 217),
    ("Uacute", 218),
    ("Ucirc", 219),
    ("Uuml", 220),
    ("Yacute", 221),
    ("THORN", 222),
    ("szlig", 223),
    ("agrave", 224),
    ("aacute", 225),
    ("acirc", 226),
    ("atilde", 227),
    ("auml", 228),
    ("aring", 229),
    ("aelig", 230),
    ("ccedil", 231),
    ("egrave", 232),
    ("eacute", 233),
    ("ecirc", 234),
    ("euml", 235),
    ("igrave", 236),
    ("iacute", 237),
    ("icirc", 238),
    ("iuml", 239),
    ("eth", 240),
    ("ntilde", 241),
    ("ograve", 242),
    ("oacute", 243),
    ("ocirc", 244),
    ("otilde", 245),
    ("ouml", 246),
    ("divide", 247),
    ("oslash", 248),
    ("ugrave", 249),
    ("uacute", 250),
    ("ucirc", 251),
    ("uuml", 252),
    ("yacute", 253),
    ("thorn", 254),
    ("yuml", 255),
    ("OElig", 338),
    ("oelig", 339),
    ("Scaron", 352),
    ("scaron", 353),
    ("Yuml", 376),
    ("fnof", 402),
    ("circ", 710),
    ("tilde", 732),
    ("ensp", 8194),
    ("emsp", 8195),
    ("thinsp", 8201),
    ("zwnj", 8204),
    ("zwj", 8205),
    ("lrm", 8206),
    ("rlm", 8207),
    ("ndash", 8211),
    ("mdash", 8212),
    ("lsquo", 8216),
    ("rsquo", 8217),
    ("sbquo", 8218),
    ("ldquo", 8220),
    ("rdquo", 8221),
    ("bdquo", 8222),
    ("dagger", 8224),
    ("Dagger", 8225),
    ("bull", 8226),
    ("hellip", 8230),
    ("permil", 8240),
    ("prime", 8242),
    ("Prime", 8243),
    ("lsaquo", 8249),
    ("rsaquo", 8250),
    ("euro", 8364),
    ("trade", 8482),
    ("larr", 8592),
    ("uarr", 8593),
    ("rarr", 8594),
    ("darr", 8595),
    ("minus", 8722),
];

/// Decodes character references (`&amp;`, `&#233;`, `&#xE9;`). A reference that does not
/// read stays as written.
pub fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(rest.get(..at).unwrap_or(""));
        let tail = rest.get(at + 1..).unwrap_or("");
        match reference(tail) {
            Some((c, used)) => {
                out.push(c);
                rest = tail.get(used..).unwrap_or("");
            }
            None => {
                out.push('&');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The character a reference after `&` stands for, and the bytes it used.
fn reference(t: &str) -> Option<(char, usize)> {
    let b = t.as_bytes();
    if b.first() == Some(&b'#') {
        let (hex, start) = match b.get(1) {
            Some(b'x' | b'X') => (true, 2),
            _ => (false, 1),
        };
        let digits = b
            .get(start..)?
            .iter()
            .take_while(|c| {
                if hex {
                    c.is_ascii_hexdigit()
                } else {
                    c.is_ascii_digit()
                }
            })
            .count();
        if digits == 0 {
            return None;
        }
        let text = t.get(start..start + digits)?;
        let n = if digits > 8 {
            u32::MAX
        } else {
            u32::from_str_radix(text, if hex { 16 } else { 10 }).unwrap_or(u32::MAX)
        };
        let used = start + digits + usize::from(b.get(start + digits) == Some(&b';'));
        let c = match n {
            0 => '\u{FFFD}',
            n => char::from_u32(n).unwrap_or('\u{FFFD}'),
        };
        return Some((c, used));
    }
    let len = b
        .iter()
        .take(32)
        .take_while(|c| c.is_ascii_alphanumeric())
        .count();
    let name = t.get(..len)?;
    let semi = b.get(len) == Some(&b';');
    let (_, code) = ENTITIES.iter().find(|(n, _)| *n == name)?;
    // only the oldest references may leave out the semicolon
    if !semi && !matches!(name, "amp" | "lt" | "gt" | "quot" | "nbsp" | "copy" | "reg") {
        return None;
    }
    Some((char::from_u32(*code)?, len + usize::from(semi)))
}

fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c')
}

struct Builder<'l> {
    nodes: Vec<Node>,
    open: Vec<usize>,
    limits: &'l Limits,
}

impl Builder<'_> {
    fn name(&self, id: usize) -> &str {
        match self.nodes.get(id).map(|n| &n.kind) {
            Some(Kind::Element { name, .. }) => name,
            _ => "",
        }
    }

    fn current(&self) -> usize {
        self.open.last().copied().unwrap_or(0)
    }

    fn add(&mut self, kind: Kind) -> Result<usize, Error> {
        if self.nodes.len() >= self.limits.max_nodes {
            return Err(Error::TooManyNodes(self.limits.max_nodes));
        }
        let parent = self.current();
        let id = self.nodes.len();
        self.nodes.push(Node {
            kind,
            parent: Some(parent),
            children: Vec::new(),
        });
        if let Some(p) = self.nodes.get_mut(parent) {
            p.children.push(id);
        }
        Ok(id)
    }

    fn text(&mut self, t: &str) -> Result<(), Error> {
        if t.is_empty() {
            return Ok(());
        }
        let cur = self.current();
        let last = self.nodes.get(cur).and_then(|n| n.children.last().copied());
        if let Some(Node {
            kind: Kind::Text(s), ..
        }) = last.and_then(|l| self.nodes.get_mut(l))
        {
            s.push_str(t);
            return Ok(());
        }
        self.add(Kind::Text(t.to_string())).map(|_| ())
    }

    /// Closes the nearest open element `pred` accepts, unless an element `stop` accepts is
    /// nearer. Whether one was closed.
    fn close(&mut self, pred: impl Fn(&str) -> bool, stop: impl Fn(&str) -> bool) -> bool {
        for i in (1..self.open.len()).rev() {
            let Some(&id) = self.open.get(i) else { break };
            let n = self.name(id);
            if pred(n) {
                self.open.truncate(i);
                return true;
            }
            if stop(n) {
                return false;
            }
        }
        false
    }

    /// The nearest open element among `names`.
    fn nearest(&self, names: &[&str]) -> Option<&str> {
        self.open
            .iter()
            .rev()
            .map(|&id| self.name(id))
            .find(|n| names.contains(n))
    }

    fn start(&mut self, name: &str, attrs: Vec<(String, String)>) -> Result<Option<usize>, Error> {
        let table_stop = |n: &str| n == "table";
        let cell_stop = |n: &str| matches!(n, "table" | "td" | "th" | "caption");
        match name {
            "td" | "th" => {
                self.close(|n| n == "td" || n == "th", |n| matches!(n, "tr" | "table"));
                if self.nearest(&["tr", "table"]) == Some("table") {
                    self.close(|n| n == "caption" || n == "colgroup", table_stop);
                    self.start("tr", Vec::new())?;
                }
            }
            "tr" => {
                self.close(
                    |n| matches!(n, "tr" | "caption" | "colgroup"),
                    |n| matches!(n, "table" | "thead" | "tbody" | "tfoot"),
                );
                // a row directly in a table goes into an implied body, as HTML has it
                if self.nearest(&["table", "thead", "tbody", "tfoot"]) == Some("table") {
                    self.start("tbody", Vec::new())?;
                }
            }
            "thead" | "tbody" | "tfoot" | "caption" | "colgroup" => {
                self.close(
                    |n| matches!(n, "thead" | "tbody" | "tfoot" | "caption" | "colgroup"),
                    table_stop,
                );
            }
            "table" => {
                if matches!(self.nearest(&["table", "td", "th", "caption"]), Some("table")) {
                    self.close(|n| n == "table", |_| false);
                }
            }
            "li" => {
                self.close(
                    |n| n == "li",
                    |n| matches!(n, "ul" | "ol" | "menu") || cell_stop(n),
                );
            }
            "dt" | "dd" => {
                self.close(|n| n == "dt" || n == "dd", |n| n == "dl" || cell_stop(n));
            }
            "option" => {
                self.close(|n| n == "option", |n| n != "option");
            }
            "optgroup" => {
                self.close(|n| n == "option" || n == "optgroup", |n| n == "select");
            }
            _ => {}
        }
        if CLOSES_P.contains(&name) {
            self.close(|n| n == "p", |n| cell_stop(n) || n == "button");
        }
        if matches!(name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
            && matches!(self.name(self.current()), "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
        {
            self.open.pop();
        }
        let id = self.add(Kind::Element {
            name: name.to_string(),
            attrs,
        })?;
        if VOID.contains(&name) {
            return Ok(None);
        }
        // the root counts for one: `open.len() - 1` elements are open
        if self.open.len() <= self.limits.max_depth {
            self.open.push(id);
            Ok(Some(id))
        } else {
            Ok(None)
        }
    }

    fn end(&mut self, name: &str) -> Result<(), Error> {
        match name {
            "br" => {
                self.start("br", Vec::new())?;
            }
            "table" => {
                self.close(|n| n == "table", |_| false);
            }
            "td" | "th" | "tr" | "thead" | "tbody" | "tfoot" | "caption" | "colgroup" => {
                self.close(|n| n == name, |n| n == "table");
            }
            _ => {
                self.close(|n| n == name, |n| matches!(n, "table" | "td" | "th" | "caption"));
            }
        }
        Ok(())
    }
}

/// A tag name: lower-case, up to whitespace, `/` or `>`.
fn tag_name(b: &[u8], mut i: usize) -> (String, usize) {
    let start = i;
    while let Some(&c) = b.get(i) {
        if is_space(c) || c == b'/' || c == b'>' {
            break;
        }
        i += 1;
    }
    let name = String::from_utf8_lossy(b.get(start..i).unwrap_or_default()).to_ascii_lowercase();
    (name, i)
}

/// The attributes of a start tag from `i`, and where the tag ends (after `>`) and whether it
/// closed itself.
fn attributes(text: &str, mut i: usize) -> (Vec<(String, String)>, usize, bool) {
    let b = text.as_bytes();
    let mut attrs: Vec<(String, String)> = Vec::new();
    loop {
        while b.get(i).is_some_and(|c| is_space(*c)) {
            i += 1;
        }
        match b.get(i) {
            None => return (attrs, i, false),
            Some(b'>') => return (attrs, i + 1, false),
            Some(b'/') => {
                if b.get(i + 1) == Some(&b'>') {
                    return (attrs, i + 2, true);
                }
                i += 1;
                continue;
            }
            _ => {}
        }
        let start = i;
        i += 1;
        while let Some(&c) = b.get(i) {
            if is_space(c) || matches!(c, b'/' | b'>' | b'=') {
                break;
            }
            i += 1;
        }
        let name = text.get(start..i).unwrap_or("").to_ascii_lowercase();
        while b.get(i).is_some_and(|c| is_space(*c)) {
            i += 1;
        }
        let mut value = String::new();
        if b.get(i) == Some(&b'=') {
            i += 1;
            while b.get(i).is_some_and(|c| is_space(*c)) {
                i += 1;
            }
            match b.get(i) {
                Some(&q @ (b'"' | b'\'')) => {
                    let from = i + 1;
                    let end = b
                        .get(from..)
                        .and_then(|r| r.iter().position(|&c| c == q))
                        .map_or(b.len(), |p| from + p);
                    value = decode_entities(text.get(from..end).unwrap_or(""));
                    i = (end + 1).min(b.len());
                }
                _ => {
                    let from = i;
                    while let Some(&c) = b.get(i) {
                        if is_space(c) || c == b'>' {
                            break;
                        }
                        i += 1;
                    }
                    value = decode_entities(text.get(from..i).unwrap_or(""));
                }
            }
        }
        if !name.is_empty() && !attrs.iter().any(|(n, _)| *n == name) && attrs.len() < 1024 {
            attrs.push((name, value));
        }
    }
}

/// Where the end tag `</name` of a raw text element starts at or after `from`, case
/// insensitively (the text's end when there is none).
fn raw_end(text: &str, from: usize, name: &str) -> usize {
    let b = text.as_bytes();
    let n = name.as_bytes();
    let mut i = from;
    while let Some(off) = b.get(i..).and_then(|r| r.iter().position(|&c| c == b'<')) {
        let at = i + off;
        if b.get(at + 1) == Some(&b'/')
            && b.get(at + 2..at + 2 + n.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(n))
            && b.get(at + 2 + n.len())
                .is_none_or(|c| is_space(*c) || matches!(c, b'>' | b'/'))
        {
            return at;
        }
        i = at + 1;
    }
    b.len()
}

/// Parses a page.
pub fn parse(text: &str, limits: &Limits) -> Result<Document, Error> {
    let text = text.trim_start_matches('\u{feff}');
    let mut bld = Builder {
        nodes: vec![Node {
            kind: Kind::Document,
            parent: None,
            children: Vec::new(),
        }],
        open: vec![0],
        limits,
    };
    let b = text.as_bytes();
    let mut i = 0usize;
    let mut text_from = 0usize;
    while let Some(off) = b.get(i..).and_then(|r| r.iter().position(|&c| c == b'<')) {
        let at = i + off;
        let next = b.get(at + 1).copied();
        let markup = match next {
            Some(c) if c.is_ascii_alphabetic() => true,
            Some(b'/') => b.get(at + 2).is_some_and(u8::is_ascii_alphabetic),
            Some(b'!' | b'?') => true,
            _ => false,
        };
        if !markup {
            i = at + 1;
            continue;
        }
        bld.text(&decode_entities(text.get(text_from..at).unwrap_or("")))?;
        match next {
            Some(b'!') if b.get(at + 2..at + 4) == Some(b"--") => {
                let body = at + 4;
                i = b
                    .get(body..)
                    .and_then(|r| r.windows(3).position(|w| w == b"-->"))
                    .map_or(b.len(), |p| body + p + 3);
            }
            Some(b'!' | b'?') => {
                i = b
                    .get(at..)
                    .and_then(|r| r.iter().position(|&c| c == b'>'))
                    .map_or(b.len(), |p| at + p + 1);
            }
            Some(b'/') => {
                let (name, after) = tag_name(b, at + 2);
                i = b
                    .get(after..)
                    .and_then(|r| r.iter().position(|&c| c == b'>'))
                    .map_or(b.len(), |p| after + p + 1);
                bld.end(&name)?;
            }
            _ => {
                let (name, after) = tag_name(b, at + 1);
                let (attrs, end, _) = attributes(text, after);
                i = end;
                let opened = bld.start(&name, attrs)?;
                if RAW.contains(&name.as_str()) {
                    let stop = raw_end(text, i, &name);
                    if matches!(name.as_str(), "textarea" | "title") && opened.is_some() {
                        bld.text(&decode_entities(text.get(i..stop).unwrap_or("")))?;
                    }
                    i = stop;
                }
            }
        }
        text_from = i;
    }
    bld.text(&decode_entities(text.get(text_from..).unwrap_or("")))?;
    Ok(Document { nodes: bld.nodes })
}

/// A cell of a table's grid while it is built: its text and whether it is a header cell.
type Slot = Option<(Rc<str>, bool)>;

/// A table of a page as a grid of texts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    /// The `table` element's node id.
    pub node: usize,
    pub caption: Option<String>,
    pub id: Option<String>,
    pub class: Option<String>,
    /// Column names from the header rows (`Column1`, … where none says).
    pub columns: Vec<String>,
    /// Whether header rows named the columns.
    pub has_header: bool,
    /// The rows below the header; a cell a row does not reach is `None`.
    pub rows: Vec<Vec<Option<Rc<str>>>>,
}

impl Document {
    /// The element name of a node (`""` for others).
    pub fn name(&self, id: usize) -> &str {
        match self.nodes.get(id).map(|n| &n.kind) {
            Some(Kind::Element { name, .. }) => name,
            _ => "",
        }
    }

    /// An attribute of an element.
    pub fn attr(&self, id: usize, attr: &str) -> Option<&str> {
        match self.nodes.get(id).map(|n| &n.kind) {
            Some(Kind::Element { attrs, .. }) => {
                attrs.iter().find(|(n, _)| n == attr).map(|(_, v)| v.as_str())
            }
            _ => None,
        }
    }

    fn children(&self, id: usize) -> &[usize] {
        self.nodes.get(id).map_or(&[], |n| n.children.as_slice())
    }

    /// The elements under `id` in document order (not `id` itself), without recursion.
    pub fn descendants(&self, id: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut stack: Vec<usize> = self.children(id).iter().rev().copied().collect();
        while let Some(n) = stack.pop() {
            if matches!(self.nodes.get(n).map(|x| &x.kind), Some(Kind::Element { .. })) {
                out.push(n);
            }
            stack.extend(self.children(n).iter().rev());
        }
        out
    }

    /// The text of a node with runs of white space made one space, a `<br>` a line break,
    /// trimmed (script and style content is never kept), cut after `max` bytes. Each node
    /// visited costs one unit of `budget`.
    pub fn text(&self, id: usize, max: usize, budget: &mut u64) -> Result<String, Error> {
        let mut raw = String::new();
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            *budget = budget.checked_sub(1).ok_or(Error::Work)?;
            if raw.len() > max {
                break;
            }
            match self.nodes.get(n).map(|x| &x.kind) {
                Some(Kind::Text(t)) => raw.push_str(t),
                Some(Kind::Element { name, .. }) if name == "br" => raw.push('\n'),
                _ => stack.extend(self.children(n).iter().rev()),
            }
        }
        if raw.len() > max {
            let mut cut = max;
            while !raw.is_char_boundary(cut) {
                cut -= 1;
            }
            raw.truncate(cut);
        }
        let mut out = String::with_capacity(raw.len());
        for (k, line) in raw.split('\n').enumerate() {
            if k > 0 {
                out.push('\n');
            }
            let words: Vec<&str> = line
                .split(|c: char| c.is_ascii_whitespace())
                .filter(|w| !w.is_empty())
                .collect();
            out.push_str(&words.join(" "));
        }
        Ok(out.trim_matches(|c: char| c.is_ascii_whitespace()).to_string())
    }

    /// The elements named `name` under `id`, not looking inside `stop` elements.
    fn under(&self, id: usize, name: &[&str], stop: &[&str]) -> Vec<usize> {
        let mut out = Vec::new();
        let mut stack: Vec<usize> = self.children(id).iter().rev().copied().collect();
        while let Some(n) = stack.pop() {
            let nm = self.name(n);
            if name.contains(&nm) {
                out.push(n);
            } else if !nm.is_empty() && !stop.contains(&nm) {
                stack.extend(self.children(n).iter().rev());
            }
        }
        out
    }

    /// Every `table` element, in document order.
    pub fn table_nodes(&self) -> Vec<usize> {
        (0..self.nodes.len())
            .filter(|&n| self.name(n) == "table")
            .collect()
    }

    /// The table of a `table` element; `budget` bounds the work (see [`Document::text`]).
    pub fn table(&self, node: usize, limits: &Limits, budget: &mut u64) -> Result<Table, Error> {
        const NESTED: &[&str] = &["table"];
        // row groups in the order a page shows them: header, bodies, footer
        let mut head = Vec::new();
        let mut body: Vec<Vec<usize>> = Vec::new();
        let mut foot = Vec::new();
        let mut caption = None;
        let mut loose = Vec::new();
        for g in self.under(node, &["thead", "tbody", "tfoot", "tr", "caption"], NESTED) {
            match self.name(g) {
                "thead" => head.push(self.under(g, &["tr"], NESTED)),
                "tfoot" => foot.push(self.under(g, &["tr"], NESTED)),
                "tbody" => {
                    if !loose.is_empty() {
                        body.push(std::mem::take(&mut loose));
                    }
                    body.push(self.under(g, &["tr"], NESTED));
                }
                "tr" => loose.push(g),
                _ if caption.is_none() => caption = Some(self.text(g, limits.max_text, budget)?),
                _ => {}
            }
        }
        if !loose.is_empty() {
            body.push(loose);
        }
        let head_rows: usize = head.iter().map(Vec::len).sum();
        let groups: Vec<Vec<usize>> = head.into_iter().chain(body).chain(foot).collect();
        let mut grid: Vec<Vec<Slot>> = Vec::new();
        let mut width = 0usize;
        for g in &groups {
            let top = grid.len();
            let end = top + g.len();
            grid.resize_with(end, Vec::new);
            for (k, &tr) in g.iter().enumerate() {
                let r = top + k;
                let mut c = 0usize;
                for cell in self.under(tr, &["td", "th"], &["table", "tr"]) {
                    while grid
                        .get(r)
                        .and_then(|row| row.get(c))
                        .is_some_and(Option::is_some)
                    {
                        c += 1;
                    }
                    let span = |a: &str, max: usize, zero: usize| match self.attr(cell, a).map(str::trim) {
                        Some(v) => match v
                            .bytes()
                            .take_while(u8::is_ascii_digit)
                            .take(9)
                            .fold(None, |acc: Option<usize>, d| {
                                Some(acc.unwrap_or(0) * 10 + usize::from(d - b'0'))
                            }) {
                            Some(0) => zero,
                            Some(n) => n.min(max),
                            None => 1,
                        },
                        None => 1,
                    };
                    let cols = span("colspan", 1000, 1);
                    let rows = span("rowspan", 65_534, end - r).min(end - r).max(1);
                    if c.saturating_add(cols) > limits.max_columns {
                        return Err(Error::TableTooLarge(format!(
                            "more than {} columns",
                            limits.max_columns
                        )));
                    }
                    width = width.max(c + cols);
                    if grid.len().saturating_mul(width) > limits.max_cells {
                        return Err(Error::TableTooLarge(format!(
                            "more than {} cells",
                            limits.max_cells
                        )));
                    }
                    let text: Rc<str> = Rc::from(self.text(cell, limits.max_text, budget)?);
                    let th = self.name(cell) == "th";
                    for rr in r..r + rows {
                        let Some(row) = grid.get_mut(rr) else { break };
                        if row.len() < c + cols {
                            row.resize(c + cols, None);
                        }
                        for slot in row.iter_mut().skip(c).take(cols) {
                            *slot = Some((Rc::clone(&text), th));
                        }
                    }
                    c += cols;
                }
            }
        }
        // header rows: the `thead`'s, else the leading rows made only of `th` cells
        let header = if head_rows > 0 {
            head_rows
        } else {
            grid.iter()
                .take_while(|row| {
                    !row.is_empty() && row.iter().all(|c| c.as_ref().is_some_and(|(_, th)| *th))
                })
                .count()
        };
        let mut columns: Vec<String> = Vec::with_capacity(width);
        for c in 0..width {
            let mut parts: Vec<&str> = Vec::new();
            for row in grid.iter().take(header) {
                if let Some(Some((t, _))) = row.get(c)
                    && !t.is_empty()
                    && parts.last() != Some(&&**t)
                {
                    parts.push(t);
                }
            }
            let base = if parts.is_empty() {
                format!("Column{}", c + 1)
            } else {
                parts.join(" ")
            };
            let mut name = base.clone();
            let mut k = 0usize;
            while columns.contains(&name) {
                k += 1;
                name = format!("{base}_{k}");
            }
            columns.push(name);
        }
        let rows = grid
            .into_iter()
            .skip(header)
            .map(|row| {
                let mut out: Vec<Option<Rc<str>>> = row.into_iter().map(|c| c.map(|(t, _)| t)).collect();
                out.resize(width, None);
                out
            })
            .collect();
        Ok(Table {
            node,
            caption: caption.filter(|c| !c.is_empty()),
            id: self.attr(node, "id").map(str::to_string),
            class: self.attr(node, "class").map(str::to_string),
            columns,
            has_header: header > 0,
            rows,
        })
    }

    /// The elements `selector` matches, in document order, among `scope`'s descendants
    /// (`scope` 0: the whole document). `budget` bounds the matching work.
    pub fn select(&self, scope: usize, selector: &Selector, budget: &mut u64) -> Result<Vec<usize>, Error> {
        let mut out = Vec::new();
        for el in self.descendants(scope) {
            if selector.matches(self, el, budget)? {
                out.push(el);
            }
        }
        Ok(out)
    }

    fn parent_element(&self, id: usize) -> Option<usize> {
        let p = self.nodes.get(id)?.parent?;
        matches!(self.nodes.get(p)?.kind, Kind::Element { .. }).then_some(p)
    }

    /// The element siblings before `id`, nearest first.
    fn previous_elements(&self, id: usize) -> Vec<usize> {
        let Some(p) = self.nodes.get(id).and_then(|n| n.parent) else {
            return Vec::new();
        };
        let kids = self.children(p);
        let at = kids.iter().position(|&k| k == id).unwrap_or(0);
        kids.iter()
            .take(at)
            .rev()
            .copied()
            .filter(|&k| !self.name(k).is_empty())
            .collect()
    }

    /// The element siblings of `id` (itself included), in order.
    fn sibling_elements(&self, id: usize) -> Vec<usize> {
        let Some(p) = self.nodes.get(id).and_then(|n| n.parent) else {
            return vec![id];
        };
        self.children(p)
            .iter()
            .copied()
            .filter(|&k| !self.name(k).is_empty())
            .collect()
    }
}

// ---------------------------------------------------------------------------------------------
// Selectors
// ---------------------------------------------------------------------------------------------

/// How a compound selector relates to the one on its left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Comb {
    Descendant,
    Child,
    Next,
    Later,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum AttrOp {
    Exists,
    Equals(String),
    Word(String),
    Prefix(String),
    Suffix(String),
    Contains(String),
    Dash(String),
}

impl AttrOp {
    /// The test with its text in lower case (ASCII).
    fn lower(&self) -> Self {
        let l = |x: &String| x.to_ascii_lowercase();
        match self {
            AttrOp::Exists => AttrOp::Exists,
            AttrOp::Equals(x) => AttrOp::Equals(l(x)),
            AttrOp::Word(x) => AttrOp::Word(l(x)),
            AttrOp::Prefix(x) => AttrOp::Prefix(l(x)),
            AttrOp::Suffix(x) => AttrOp::Suffix(l(x)),
            AttrOp::Contains(x) => AttrOp::Contains(l(x)),
            AttrOp::Dash(x) => AttrOp::Dash(l(x)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Pseudo {
    /// `:nth-child(an+b)`, `:first-child`
    Child(i64, i64),
    /// `:nth-last-child(an+b)`, `:last-child`
    LastChild(i64, i64),
    OfType(i64, i64),
    LastOfType(i64, i64),
    /// `:not(a, b)` (`false`) and `:is(a, b)`, `:where(a, b)` (`true`): whether the element is
    /// one of these compounds
    Is(bool, Vec<Compound>),
    /// `:empty`: no element and no text inside
    Empty,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Compound {
    tag: Option<String>,
    ids: Vec<String>,
    classes: Vec<String>,
    /// The name, the test and whether it ignores ASCII case (the `i` flag).
    attrs: Vec<(String, AttrOp, bool)>,
    pseudos: Vec<Pseudo>,
}

/// A parsed selector list (`a, b`): compound selectors joined by descendant, `>`, `+` and `~`
/// combinators; type, `*`, `#id`, `.class`, `[attr]`, `[attr=v]` (and `~= ^= $= *= |=`),
/// `:nth-child`, `:nth-last-child`, `:nth-of-type`, `:nth-last-of-type`, `:first-child`,
/// `:last-child`, `:only-child`, `:first-of-type`, `:last-of-type`, `:only-of-type`, `:empty`,
/// and `:not(…)`, `:is(…)` and `:where(…)` of compound selectors (no combinator inside).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selector {
    /// Each alternative: compounds left to right, each with the combinator to its left.
    alts: Vec<Vec<(Comb, Compound)>>,
}

/// Longest selector text read.
const MAX_SELECTOR: usize = 4096;
/// Most compounds in one alternative.
const MAX_COMPOUNDS: usize = 64;

fn ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '-' || c == '_' || !c.is_ascii()
}

struct SelParser<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
}

impl SelParser<'_> {
    fn spaces(&mut self) -> bool {
        let mut any = false;
        while self.chars.peek().is_some_and(|c| c.is_whitespace()) {
            self.chars.next();
            any = true;
        }
        any
    }

    fn ident(&mut self) -> String {
        let mut s = String::new();
        while let Some(&c) = self.chars.peek() {
            if c == '\\' {
                self.chars.next();
                if let Some(e) = self.chars.next() {
                    s.push(e);
                }
            } else if ident_char(c) {
                s.push(c);
                self.chars.next();
            } else {
                break;
            }
        }
        s
    }

    fn value(&mut self) -> Result<String, Error> {
        match self.chars.peek().copied() {
            Some(q @ ('"' | '\'')) => {
                self.chars.next();
                let mut s = String::new();
                loop {
                    match self.chars.next() {
                        Some(c) if c == q => return Ok(s),
                        Some('\\') => {
                            if let Some(e) = self.chars.next() {
                                s.push(e);
                            }
                        }
                        Some(c) => s.push(c),
                        None => return Err(Error::Selector("an unclosed string".into())),
                    }
                }
            }
            _ => Ok(self.ident()),
        }
    }

    /// `an+b`, `odd`, `even`, a number.
    fn nth(&mut self) -> Result<(i64, i64), Error> {
        let mut s = String::new();
        loop {
            match self.chars.next() {
                Some(')') => break,
                Some(c) if s.len() < 64 => s.push(c),
                _ => return Err(Error::Selector("an unclosed `(`".into())),
            }
        }
        let t: String = s
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
            .to_ascii_lowercase();
        let num = |x: &str| -> Result<i64, Error> {
            x.parse::<i64>()
                .ok()
                .filter(|n| n.unsigned_abs() < 1 << 31)
                .ok_or_else(|| Error::Selector(format!("`{s}` is not an+b")))
        };
        Ok(match t.as_str() {
            "odd" => (2, 1),
            "even" => (2, 0),
            _ => match t.split_once('n') {
                Some((a, b)) => {
                    let a = match a {
                        "" | "+" => 1,
                        "-" => -1,
                        a => num(a)?,
                    };
                    let b = if b.is_empty() { 0 } else { num(b)? };
                    (a, b)
                }
                None => (0, num(&t)?),
            },
        })
    }

    /// The compounds of `:not(…)`, after its `(`, to its `)`.
    fn compounds(&mut self) -> Result<Vec<Compound>, Error> {
        let mut out = Vec::new();
        loop {
            self.spaces();
            match self.compound(true)? {
                Some(c) => out.push(c),
                None => return Err(Error::Selector("nothing to match in `(…)`".into())),
            }
            self.spaces();
            match self.chars.next() {
                Some(',') => {}
                Some(')') => return Ok(out),
                _ => return Err(Error::Selector("a combinator or an unclosed `(` in `(…)`".into())),
            }
        }
    }

    /// One compound selector (`nested`: inside `:not(…)`, where another one is not read).
    fn compound(&mut self, nested: bool) -> Result<Option<Compound>, Error> {
        let mut c = Compound::default();
        let mut any = false;
        match self.chars.peek().copied() {
            Some('*') => {
                self.chars.next();
                any = true;
            }
            Some(ch) if ident_char(ch) || ch == '\\' => {
                c.tag = Some(self.ident().to_ascii_lowercase());
                any = true;
            }
            _ => {}
        }
        loop {
            match self.chars.peek().copied() {
                Some('#') => {
                    self.chars.next();
                    c.ids.push(self.ident());
                }
                Some('.') => {
                    self.chars.next();
                    c.classes.push(self.ident());
                }
                Some('[') => {
                    self.chars.next();
                    self.spaces();
                    let name = self.ident().to_ascii_lowercase();
                    self.spaces();
                    let op = match self.chars.next() {
                        Some(']') => {
                            c.attrs.push((name, AttrOp::Exists, false));
                            any = true;
                            continue;
                        }
                        Some('=') => '=',
                        Some(o @ ('~' | '^' | '$' | '*' | '|')) if self.chars.next() == Some('=') => o,
                        _ => return Err(Error::Selector("a malformed `[…]`".into())),
                    };
                    self.spaces();
                    let v = self.value()?;
                    self.spaces();
                    // the case-sensitivity flags `i` and `s`
                    let any_case = matches!(self.chars.peek(), Some('i' | 'I'));
                    if any_case || matches!(self.chars.peek(), Some('s' | 'S')) {
                        self.chars.next();
                        self.spaces();
                    }
                    if self.chars.next() != Some(']') {
                        return Err(Error::Selector("a malformed `[…]`".into()));
                    }
                    c.attrs.push((
                        name,
                        match op {
                            '=' => AttrOp::Equals(v),
                            '~' => AttrOp::Word(v),
                            '^' => AttrOp::Prefix(v),
                            '$' => AttrOp::Suffix(v),
                            '*' => AttrOp::Contains(v),
                            _ => AttrOp::Dash(v),
                        },
                        any_case,
                    ));
                }
                Some(':') => {
                    self.chars.next();
                    let name = self.ident().to_ascii_lowercase();
                    if matches!(name.as_str(), "not" | "is" | "where") {
                        if self.chars.next() != Some('(') || nested {
                            return Err(Error::Selector(format!("`:{name}` here")));
                        }
                        c.pseudos.push(Pseudo::Is(name != "not", self.compounds()?));
                        any = true;
                        continue;
                    }
                    let args = if self.chars.peek() == Some(&'(') {
                        self.chars.next();
                        Some(self.nth()?)
                    } else {
                        None
                    };
                    let p = match (name.as_str(), args) {
                        ("nth-child", Some((a, b))) => Pseudo::Child(a, b),
                        ("nth-last-child", Some((a, b))) => Pseudo::LastChild(a, b),
                        ("nth-of-type", Some((a, b))) => Pseudo::OfType(a, b),
                        ("nth-last-of-type", Some((a, b))) => Pseudo::LastOfType(a, b),
                        ("first-child", None) => Pseudo::Child(0, 1),
                        ("last-child", None) => Pseudo::LastChild(0, 1),
                        ("first-of-type", None) => Pseudo::OfType(0, 1),
                        ("last-of-type", None) => Pseudo::LastOfType(0, 1),
                        ("only-child", None) => {
                            c.pseudos.push(Pseudo::Child(0, 1));
                            Pseudo::LastChild(0, 1)
                        }
                        ("only-of-type", None) => {
                            c.pseudos.push(Pseudo::OfType(0, 1));
                            Pseudo::LastOfType(0, 1)
                        }
                        ("empty", None) => Pseudo::Empty,
                        _ => return Err(Error::Selector(format!("`:{name}`"))),
                    };
                    c.pseudos.push(p);
                }
                _ => break,
            }
            any = true;
        }
        Ok(any.then_some(c))
    }
}

impl Selector {
    /// Parses a selector list.
    pub fn parse(text: &str) -> Result<Self, Error> {
        if text.len() > MAX_SELECTOR {
            return Err(Error::Selector(format!("longer than {MAX_SELECTOR} bytes")));
        }
        let mut p = SelParser {
            chars: text.chars().peekable(),
        };
        let mut alts = Vec::new();
        let mut cur: Vec<(Comb, Compound)> = Vec::new();
        let mut comb = Comb::Descendant;
        loop {
            let spaced = p.spaces();
            match p.chars.peek().copied() {
                None | Some(',') => {
                    if cur.is_empty() {
                        return Err(Error::Selector(format!("`{text}` is empty somewhere")));
                    }
                    alts.push(std::mem::take(&mut cur));
                    if p.chars.next().is_none() {
                        break;
                    }
                    comb = Comb::Descendant;
                    continue;
                }
                Some(o @ ('>' | '+' | '~')) => {
                    p.chars.next();
                    if cur.is_empty() {
                        return Err(Error::Selector(format!("`{o}` with nothing on its left")));
                    }
                    comb = match o {
                        '>' => Comb::Child,
                        '+' => Comb::Next,
                        _ => Comb::Later,
                    };
                    p.spaces();
                }
                _ if spaced && !cur.is_empty() => comb = Comb::Descendant,
                _ => {}
            }
            match p.compound(false)? {
                Some(c) => {
                    if cur.len() >= MAX_COMPOUNDS {
                        return Err(Error::Selector(format!("more than {MAX_COMPOUNDS} parts")));
                    }
                    cur.push((comb, c));
                    comb = Comb::Descendant;
                }
                None => match p.chars.peek() {
                    None | Some(',') => {}
                    Some(c) => return Err(Error::Selector(format!("`{c}` in `{text}`"))),
                },
            }
        }
        Ok(Self { alts })
    }

    /// Whether the element `el` matches.
    pub fn matches(&self, doc: &Document, el: usize, budget: &mut u64) -> Result<bool, Error> {
        for alt in &self.alts {
            if matches_at(doc, el, alt, alt.len(), budget)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

fn nth_fits(a: i64, b: i64, pos: i64) -> bool {
    if a == 0 {
        return pos == b;
    }
    let d = pos - b;
    d % a == 0 && d / a >= 0
}

fn compound_matches(doc: &Document, el: usize, c: &Compound) -> bool {
    let name = doc.name(el);
    if name.is_empty() || c.tag.as_deref().is_some_and(|t| t != name) {
        return false;
    }
    if c.ids.iter().any(|i| doc.attr(el, "id") != Some(i.as_str())) {
        return false;
    }
    let class = doc.attr(el, "class").unwrap_or("");
    if c.classes
        .iter()
        .any(|k| !class.split_ascii_whitespace().any(|w| w == k))
    {
        return false;
    }
    for (n, op, any_case) in &c.attrs {
        let Some(v) = doc.attr(el, n) else { return false };
        let (lower, op) = if *any_case {
            (Some(v.to_ascii_lowercase()), &op.lower())
        } else {
            (None, op)
        };
        let v = lower.as_deref().unwrap_or(v);
        let ok = match op {
            AttrOp::Exists => true,
            AttrOp::Equals(x) => v == x,
            AttrOp::Word(x) => v.split_ascii_whitespace().any(|w| w == x),
            AttrOp::Prefix(x) => !x.is_empty() && v.starts_with(x.as_str()),
            AttrOp::Suffix(x) => !x.is_empty() && v.ends_with(x.as_str()),
            AttrOp::Contains(x) => !x.is_empty() && v.contains(x.as_str()),
            AttrOp::Dash(x) => v == x || v.strip_prefix(x.as_str()).is_some_and(|r| r.starts_with('-')),
        };
        if !ok {
            return false;
        }
    }
    if c.pseudos.is_empty() {
        return true;
    }
    let sibs = doc.sibling_elements(el);
    let at = sibs.iter().position(|&s| s == el).unwrap_or(0);
    let same: Vec<usize> = sibs.iter().copied().filter(|&s| doc.name(s) == name).collect();
    let at_type = same.iter().position(|&s| s == el).unwrap_or(0);
    let pos = |i: usize| i64::try_from(i).unwrap_or(i64::MAX - 1) + 1;
    c.pseudos.iter().all(|p| match p {
        Pseudo::Is(yes, list) => list.iter().any(|c| compound_matches(doc, el, c)) == *yes,
        Pseudo::Empty => doc.children(el).is_empty(),
        Pseudo::Child(a, b) => nth_fits(*a, *b, pos(at)),
        Pseudo::LastChild(a, b) => nth_fits(*a, *b, pos(sibs.len().saturating_sub(at + 1))),
        Pseudo::OfType(a, b) => nth_fits(*a, *b, pos(at_type)),
        Pseudo::LastOfType(a, b) => nth_fits(*a, *b, pos(same.len().saturating_sub(at_type + 1))),
    })
}

/// Whether `el` matches the first `n` compounds of `alt` (the last of them on `el` itself).
fn matches_at(
    doc: &Document,
    el: usize,
    alt: &[(Comb, Compound)],
    n: usize,
    budget: &mut u64,
) -> Result<bool, Error> {
    let Some((comb, c)) = n.checked_sub(1).and_then(|i| alt.get(i)) else {
        return Ok(true);
    };
    *budget = budget.checked_sub(1).ok_or(Error::Work)?;
    if !compound_matches(doc, el, c) {
        return Ok(false);
    }
    if n == 1 {
        return Ok(true);
    }
    match comb {
        Comb::Child => match doc.parent_element(el) {
            Some(p) => matches_at(doc, p, alt, n - 1, budget),
            None => Ok(false),
        },
        Comb::Descendant => {
            let mut a = doc.parent_element(el);
            while let Some(p) = a {
                if matches_at(doc, p, alt, n - 1, budget)? {
                    return Ok(true);
                }
                a = doc.parent_element(p);
            }
            Ok(false)
        }
        Comb::Next => match doc.previous_elements(el).first() {
            Some(&s) => matches_at(doc, s, alt, n - 1, budget),
            None => Ok(false),
        },
        Comb::Later => {
            for s in doc.previous_elements(el) {
                if matches_at(doc, s, alt, n - 1, budget)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(s: &str) -> Document {
        parse(s, &Limits::default()).unwrap()
    }

    fn table(d: &Document, node: usize, limits: &Limits) -> Result<Table, Error> {
        d.table(node, limits, &mut 1_000_000)
    }

    fn texts(d: &Document, sel: &str) -> Vec<String> {
        let s = Selector::parse(sel).unwrap();
        let mut budget = 1_000_000;
        d.select(0, &s, &mut budget)
            .unwrap()
            .into_iter()
            .map(|e| d.text(e, 1000, &mut budget).unwrap())
            .collect()
    }

    fn cells(v: &[Option<&str>]) -> Vec<Option<Rc<str>>> {
        v.iter().map(|x| x.map(Rc::from)).collect()
    }

    #[test]
    fn implied_end_tags_and_references() {
        let d = doc(
            "<!DOCTYPE html><html><body><p>one<p>two &amp; &eacute;&#233;&#xE9; &bogus; a&lt;b\
             <ul><li>a<li>b</ul><script>if (a < b) { x = '<td>' }</script>\
             <table><tr><td>1<td>2<tr><td>3</table></body></html>",
        );
        assert_eq!(texts(&d, "p"), ["one", "two & ééé &bogus; a<b"]);
        assert_eq!(texts(&d, "li"), ["a", "b"]);
        assert_eq!(texts(&d, "td"), ["1", "2", "3"]);
        assert_eq!(texts(&d, "tr"), ["12", "3"]);
        assert_eq!(texts(&d, "script"), [""]);
    }

    #[test]
    fn spans_and_headers() {
        let d = doc("<table id=t class='a b'><caption> Sales </caption>\
             <thead><tr><th rowspan=2>Name<th colspan=2>Q</tr><tr><th>1<th>2</thead>\
             <tbody><tr><td rowspan=2>Ann<td>3<td>4<tr><td>5<td>6\
             <tr><td colspan=0>x</tbody><tfoot><tr><td>F</tfoot></table>\
             <table><tr><td>a<td>b<tr><td>c</table>");
        let ts = d.table_nodes();
        let t = table(&d, ts[0], &Limits::default()).unwrap();
        assert_eq!(t.caption.as_deref(), Some("Sales"));
        assert_eq!(t.id.as_deref(), Some("t"));
        assert_eq!(t.class.as_deref(), Some("a b"));
        assert_eq!(t.columns, ["Name", "Q 1", "Q 2"]);
        assert_eq!(
            t.rows,
            [
                cells(&[Some("Ann"), Some("3"), Some("4")]),
                cells(&[Some("Ann"), Some("5"), Some("6")]),
                cells(&[Some("x"), None, None]),
                cells(&[Some("F"), None, None]),
            ]
        );
        let t = table(&d, ts[1], &Limits::default()).unwrap();
        assert!(!t.has_header);
        assert_eq!(t.columns, ["Column1", "Column2"]);
        assert_eq!(t.rows[1], cells(&[Some("c"), None]));
    }

    #[test]
    fn nested_tables_stay_apart() {
        let d = doc("<table><tr><td>a<table><tr><td>in</table><td>b</table>");
        let ts = d.table_nodes();
        assert_eq!(ts.len(), 2);
        let outer = table(&d, ts[0], &Limits::default()).unwrap();
        assert_eq!(outer.rows, [cells(&[Some("ain"), Some("b")])]);
    }

    #[test]
    fn selectors() {
        let d = doc(
            "<div id=main><a href='/x' class='k big'>X</a><span>s1</span><p><a href='/y'>Y</a></p>\
             <span title='t'>s2</span></div><ul><li>1<li>2<li>3<li>4</ul>",
        );
        assert_eq!(texts(&d, "#main > a"), ["X"]);
        assert_eq!(texts(&d, "div a"), ["X", "Y"]);
        assert_eq!(texts(&d, "a.k.big, [title]"), ["X", "s2"]);
        assert_eq!(texts(&d, "a + span"), ["s1"]);
        assert_eq!(texts(&d, "a ~ span"), ["s1", "s2"]);
        assert_eq!(texts(&d, "[href^='/y']"), ["Y"]);
        assert_eq!(texts(&d, "LI:nth-child(2n+1)"), ["1", "3"]);
        assert_eq!(texts(&d, "li:last-child"), ["4"]);
        assert_eq!(texts(&d, "ul > :nth-child(-n+2)"), ["1", "2"]);
        assert_eq!(texts(&d, "UL > * > :nth-child(1)"), Vec::<String>::new());
        for bad in ["", "a,", "> a", "a:hover", "[x", "a[x=1", "li:nth-child(n", "a!"] {
            assert!(Selector::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn caps_hold() {
        let d = doc(&"<div>".repeat(100_000));
        // elements beyond the depth cap are kept flat
        assert_eq!(d.nodes.len(), 100_001);
        let lim = Limits {
            max_nodes: 10,
            ..Limits::default()
        };
        assert_eq!(parse(&"<b>".repeat(20), &lim), Err(Error::TooManyNodes(10)));
        let lim = Limits {
            max_cells: 100,
            ..Limits::default()
        };
        let wide = doc("<table><tr><td colspan=1000>x</table>");
        assert!(table(&wide, 1, &lim).is_err());
        let tall = doc(&format!("<table>{}</table>", "<tr><td>x".repeat(200)));
        assert!(table(&tall, 1, &lim).is_err());
        // texts are cut and their work is bounded
        let long = doc(&format!("<p>{}</p>", "é".repeat(1000)));
        assert_eq!(long.text(1, 101, &mut 100).unwrap().len(), 100);
        assert_eq!(long.text(0, 10_000, &mut 1), Err(Error::Work));
        // a selector's work is bounded
        let d = doc(&"<div>".repeat(200));
        let s = Selector::parse("div div div div div div div span").unwrap();
        assert_eq!(d.select(0, &s, &mut 10_000), Ok(Vec::new()));
        let s = Selector::parse("section div div div div div div div").unwrap();
        assert_eq!(d.select(0, &s, &mut 10_000), Err(Error::Work));
    }
}
