//! The text of a merged JSON file ([`crate::merge`]): each value as its version wrote it, a conflict
//! as one side's value or as both between git's markers.
//! Role: write json

use crate::tree::{Kind, Tree};

/// The first line of git's conflict markers, for ours' version.
pub const MARKER_OURS: &str = "<<<<<<< ours";
/// The line between ours' and theirs' versions.
pub const MARKER_SPLIT: &str = "=======";
/// The last line of git's conflict markers, after theirs' version.
pub const MARKER_THEIRS: &str = ">>>>>>> theirs";

/// What the text holds where both sides changed one value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Take {
    Ours,
    Theirs,
    /// Both, between git's markers.
    Markers,
}

/// A merged value.
#[derive(Debug, Clone)]
pub(crate) enum Out<'a> {
    /// As one version has it.
    Is(&'a Tree<'a>),
    /// A scalar written anew.
    Text(String),
    /// Members by their key as written.
    Object(Vec<(&'a str, Out<'a>)>),
    Array(Vec<Out<'a>>),
    /// `None`: the side does not have it.
    Conflict {
        ours: Option<Box<Out<'a>>>,
        theirs: Option<Box<Out<'a>>>,
    },
}

impl Out<'_> {
    /// Whether a list or an object has something in it under `take`.
    pub(crate) fn holds(&self, take: Take) -> bool {
        match self {
            Out::Array(a) => a.iter().any(|v| v.sure(take)),
            Out::Object(m) => m.iter().any(|(_, v)| v.sure(take)),
            Out::Conflict { ours, theirs } => {
                let side = if take == Take::Theirs { theirs } else { ours };
                side.as_ref().is_some_and(|v| v.holds(take))
            }
            Out::Is(_) | Out::Text(_) => true,
        }
    }

    /// Whether the value is there under `take` whatever the reader of the markers picks.
    fn sure(&self, take: Take) -> bool {
        match (self, take) {
            (Out::Conflict { ours, .. }, Take::Ours) => ours.is_some(),
            (Out::Conflict { theirs, .. }, Take::Theirs) => theirs.is_some(),
            (Out::Conflict { ours, theirs }, Take::Markers) => ours.is_some() && theirs.is_some(),
            _ => true,
        }
    }
}

/// Lines looked at for a file's indentation.
const SAMPLE: usize = 2000;

fn gcd(a: usize, b: usize) -> usize {
    match a.checked_rem(b) {
        Some(rest) => gcd(b, rest),
        None => a,
    }
}

/// How a version is laid out.
#[derive(Debug, Clone)]
pub(crate) struct Style {
    indent: String,
    /// All on one line, without spaces.
    compact: bool,
    crlf: bool,
    bom: bool,
    end_newline: bool,
}

impl Style {
    /// The layout of `text`: its indentation, line endings, final newline and byte order mark.
    pub(crate) fn of(text: &str) -> Style {
        let body = text.strip_prefix('\u{feff}').unwrap_or(text);
        // the step common to the lines: the first one may be several levels deep
        let mut spaces = 0;
        let mut tabs = false;
        for l in body.lines().skip(1).filter(|l| !l.trim().is_empty()).take(SAMPLE) {
            tabs |= l.starts_with('\t');
            spaces = gcd(spaces, l.len().saturating_sub(l.trim_start_matches(' ').len()));
        }
        let indent = match (tabs, spaces) {
            (true, _) => "\t".to_string(),
            (_, 0) => "  ".to_string(),
            (_, n) => " ".repeat(n.min(8)),
        };
        Style {
            indent,
            compact: !body.trim().contains('\n'),
            crlf: text.contains("\r\n"),
            bom: text.starts_with('\u{feff}'),
            end_newline: body.ends_with('\n'),
        }
    }
}

/// `root` as text, laid out in `style`.
pub(crate) fn write(root: &Out<'_>, take: Take, style: &Style) -> String {
    let mut w = Writer {
        text: String::new(),
        take,
        indent: &style.indent,
        // markers take lines of their own
        compact: style.compact && take != Take::Markers,
    };
    match (root, take) {
        (Out::Conflict { ours, theirs }, Take::Markers) => {
            w.text.push_str(MARKER_OURS);
            w.side(ours.as_deref(), Take::Ours);
            w.marker(MARKER_SPLIT);
            w.side(theirs.as_deref(), Take::Theirs);
            w.marker(MARKER_THEIRS);
        }
        _ => w.node(root, 0),
    }
    let mut text = w.text;
    if style.end_newline {
        text.push('\n');
    }
    if style.crlf {
        text = text.replace('\n', "\r\n");
    }
    if style.bom {
        text.insert(0, '\u{feff}');
    }
    text
}

struct Writer<'s> {
    text: String,
    take: Take,
    indent: &'s str,
    compact: bool,
}

impl Writer<'_> {
    fn line(&mut self, level: usize) {
        if self.compact {
            return;
        }
        self.text.push('\n');
        for _ in 0..level {
            self.text.push_str(self.indent);
        }
    }

    fn marker(&mut self, marker: &str) {
        self.text.push('\n');
        self.text.push_str(marker);
    }

    /// One side of a conflict on the whole document.
    fn side(&mut self, node: Option<&Out<'_>>, take: Take) {
        if let Some(n) = node {
            self.text.push('\n');
            self.take = take;
            self.node(n, 0);
        }
    }

    fn key(&mut self, key: Option<&str>) {
        if let Some(k) = key {
            self.text.push_str(k);
            self.text.push_str(if self.compact { ":" } else { ": " });
        }
    }

    fn node(&mut self, node: &Out<'_>, level: usize) {
        match node {
            Out::Is(t) => self.tree(t, level),
            Out::Text(s) => self.text.push_str(s),
            Out::Object(m) => {
                let items: Vec<(Option<&str>, &Out<'_>)> = m.iter().map(|(k, v)| (Some(*k), v)).collect();
                self.list(['{', '}'], &items, level);
            }
            Out::Array(a) => {
                let items: Vec<(Option<&str>, &Out<'_>)> = a.iter().map(|v| (None, v)).collect();
                self.list(['[', ']'], &items, level);
            }
            Out::Conflict { ours, theirs } => {
                let side = if self.take == Take::Theirs { theirs } else { ours };
                match side {
                    Some(n) => self.node(n, level),
                    None => self.text.push_str("null"),
                }
            }
        }
    }

    fn tree(&mut self, tree: &Tree<'_>, level: usize) {
        let down = level.saturating_add(1);
        match &tree.kind {
            Kind::Scalar => self.text.push_str(tree.raw),
            Kind::Array(a) if a.is_empty() => self.text.push_str("[]"),
            Kind::Object(m) if m.is_empty() => self.text.push_str("{}"),
            Kind::Array(a) => {
                self.text.push('[');
                for (i, v) in a.iter().enumerate() {
                    if i > 0 {
                        self.text.push(',');
                    }
                    self.line(down);
                    self.tree(v, down);
                }
                self.line(level);
                self.text.push(']');
            }
            Kind::Object(members) => {
                self.text.push('{');
                for (i, m) in members.iter().enumerate() {
                    if i > 0 {
                        self.text.push(',');
                    }
                    self.line(down);
                    self.key(Some(m.raw));
                    self.tree(&m.value, down);
                }
                self.line(level);
                self.text.push('}');
            }
        }
    }

    /// The items of an object or an array. The commas are placed so that keeping ours' part of
    /// every conflict, or theirs' part, leaves a valid document: an item only one side has takes
    /// its comma with it, before it when nothing certain follows.
    fn list(&mut self, brackets: [char; 2], items: &[(Option<&str>, &Out<'_>)], level: usize) {
        let [open, close] = brackets;
        self.text.push(open);
        let down = level.saturating_add(1);
        let marked = self.take == Take::Markers;
        let shown: Vec<_> = items
            .iter()
            .filter(|(_, n)| marked || n.sure(self.take))
            .collect();
        let last_sure = shown.iter().rposition(|(_, n)| n.sure(self.take));
        // whether something is written already, for who keeps ours and who keeps theirs
        let (mut before_ours, mut before_theirs) = (false, false);
        for (i, (key, node)) in shown.iter().enumerate() {
            let comma = last_sure.is_some_and(|l| i < l);
            if let (true, Out::Conflict { ours, theirs }) = (marked, node) {
                let one_sided = ours.is_none() || theirs.is_none();
                for (side, take, before, marker) in [
                    (ours, Take::Ours, &mut before_ours, MARKER_OURS),
                    (theirs, Take::Theirs, &mut before_theirs, MARKER_SPLIT),
                ] {
                    self.marker(marker);
                    let Some(n) = side else {
                        continue;
                    };
                    self.line(down);
                    if one_sided && !comma && *before {
                        self.text.push(',');
                    }
                    self.key(*key);
                    self.take = take;
                    self.node(n, down);
                    self.take = Take::Markers;
                    if comma {
                        self.text.push(',');
                    }
                    *before = true;
                }
                self.marker(MARKER_THEIRS);
            } else {
                self.line(down);
                self.key(*key);
                self.node(node, down);
                if comma {
                    self.text.push(',');
                }
                (before_ours, before_theirs) = (true, true);
            }
        }
        if !shown.is_empty() {
            self.line(level);
        }
        self.text.push(close);
    }
}
