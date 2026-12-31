//! Three-way merge of one TMDL document by object (`docs/dev/diff.md`, "Merging branches"): entries
//! are matched by kind and name, then by `lineageTag`, and merged one property at a time; ours'
//! text and order are kept for everything theirs did not change.
//! Role: merge tmdl
//!
//! Each version is parsed into its tree of entries ([`parse`]), and every entry keeps the lines it
//! was written on: its `///` description, its header and expression, and the blank lines after it.
//! The merged document is assembled from those lines, so an entry nobody changed comes out byte
//! for byte as ours wrote it, and a change of theirs comes out as theirs wrote it.
//!
//! - A value (an expression, a property, a description, a name) changed on one side takes that
//!   side's; changed on both to different values is a [`Conflict`], and the written file holds both
//!   versions between git's usual conflict markers, around that entry's own lines only
//!   ([`Merged::ours`] and [`Merged::theirs`] hold one of them).
//! - An entry added on one side is kept; added on both under the same name, the two are merged
//!   with no base. Deleted on one side and unchanged on the other, it is deleted; deleted on one
//!   side and changed on the other, it is a conflict.
//! - Order changes alone are not changes: entries come in ours' order, and an entry theirs added
//!   follows the entry it follows in theirs. The levels of a hierarchy and the items of a
//!   calculation group are numbered by their order ([`ORDERED`]), which merges like a value.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use bicraft_model::order::merge_order;

use crate::Error;
use crate::parse::{Document, Node, ValueKind, identifier, object_name, parse};

/// The first line of git's conflict markers, for ours' version.
pub const MARKER_OURS: &str = "<<<<<<< ours";
/// The line between ours' and theirs' versions.
pub const MARKER_SPLIT: &str = "=======";
/// The last line of git's conflict markers, after theirs' version.
pub const MARKER_THEIRS: &str = ">>>>>>> theirs";

/// Annotations Desktop rewrites on every save: changed on both sides, ours' value is kept and no
/// conflict is reported.
const NOISE_ANNOTATIONS: &[&str] = &["PBIDesktopVersion", "PBI_ProTooling"];
/// Entries whose place among their siblings is their number: TMDL writes no `ordinal`.
const ORDERED: &[&str] = &["level", "calculationitem"];

/// One value both sides changed in different ways.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    /// The object, e.g. `table Sales / measure Total`; empty at the document's top level.
    pub path: String,
    /// `expression`, `description`, `name`, `object` (deleted on one side, changed on the
    /// other), or a property keyword such as `formatString`.
    pub property: String,
    pub base: Option<String>,
    pub ours: Option<String>,
    pub theirs: Option<String>,
}

/// A merged document and the conflicts left in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merged {
    /// The merge, with both versions of each conflict between git's markers.
    pub text: String,
    pub conflicts: Vec<Conflict>,
    /// The merge with ours' version of each conflict, and with theirs'; `None` without a conflict.
    sides: Option<Box<(String, String)>>,
}

impl Merged {
    /// The merge with ours' version of each conflict.
    pub fn ours(&self) -> &str {
        self.sides.as_ref().map_or(&self.text, |s| &s.0)
    }

    /// The merge with theirs' version of each conflict.
    pub fn theirs(&self) -> &str {
        self.sides.as_ref().map_or(&self.text, |s| &s.1)
    }

    fn clean(text: &str) -> Merged {
        Merged {
            text: text.to_string(),
            conflicts: Vec::new(),
            sides: None,
        }
    }
}

/// Merges a text that holds JSON: its name, then base's, ours' and theirs' text; `None` leaves the
/// three to be compared whole.
pub type JsonMerge<'r> = &'r dyn Fn(&str, &str, &str, &str) -> Option<String>;

/// Whether an object (its kind and its name) is still in the merged model.
pub type Keep<'r> = &'r dyn Fn(&str, &str) -> bool;

/// What the caller of [`merge_with`] knows and one document does not say.
#[derive(Default, Clone, Copy)]
pub struct Rules<'r> {
    /// Whether the `ref` of an object (its kind and its name) stays although one side deleted it:
    /// the object is in another document, and a conflict keeps it.
    pub keep: Option<Keep<'r>>,
    /// The merge of the list of the editor's queries (`PBI_QueryOrder`) and of a culture's
    /// `linguisticMetadata`.
    pub json: Option<JsonMerge<'r>>,
}

/// Merges `ours` and `theirs`, two versions of one TMDL document derived from `base` (empty: the
/// document was added on both sides). `file` names the document in errors. A version that does
/// not parse is an error, so is a merge that would not parse back.
pub fn merge(file: &str, base: &str, ours: &str, theirs: &str) -> Result<Merged, Error> {
    merge_with(file, base, ours, theirs, &Rules::default())
}

/// [`merge`] under the caller's [`Rules`].
pub fn merge_with(
    file: &str,
    base: &str,
    ours: &str,
    theirs: &str,
    rules: &Rules<'_>,
) -> Result<Merged, Error> {
    for text in [base, ours, theirs] {
        if u64::try_from(text.len()).map_or(true, |n| n > crate::MAX_FILE_BYTES) {
            return Err(Error::TooLarge(PathBuf::from(file)));
        }
    }
    // git's own shortcuts: one side unchanged takes the other whole
    if ours == theirs || (base == theirs && rules.keep.is_none()) {
        return Ok(Merged::clean(ours));
    }
    if base == ours && rules.keep.is_none() {
        return Ok(Merged::clean(theirs));
    }
    let sides = Sides {
        base: Side::read(file, base)?,
        ours: Side::read(file, ours)?,
        theirs: Side::read(file, theirs)?,
        rules: *rules,
    };
    let mut conflicts = Vec::new();
    let mut out = Vec::new();
    push(
        &mut out,
        sides.ours.lines.get(..sides.ours.prefix_end).unwrap_or_default(),
    );
    merge_list(
        &sides,
        &mut out,
        &mut conflicts,
        "",
        &sides.base.doc.roots,
        &sides.ours.doc.roots,
        &sides.theirs.doc.roots,
    );
    let text = |take: Take| -> String {
        // laid out as ours, or as theirs when ours has nothing left
        let like = if ours.trim().is_empty() { theirs } else { ours };
        let eol = if like.contains("\r\n") { "\r\n" } else { "\n" };
        let lines = lines(&out, take);
        let mut text = String::new();
        if like.starts_with('\u{feff}') {
            text.push('\u{feff}');
        }
        text.push_str(&lines.join(eol));
        if like.ends_with('\n') && !lines.is_empty() {
            text.push_str(eol);
        }
        text
    };
    let reads = |text: String| -> Result<String, Error> {
        parse(file, &text).map_err(|e| Error::Syntax {
            file: file.to_string(),
            line: 0,
            message: format!("the merged document would not read back ({e})"),
        })?;
        Ok(text)
    };
    Ok(if conflicts.is_empty() {
        Merged {
            text: reads(text(Take::Ours))?,
            conflicts,
            sides: None,
        }
    } else {
        Merged {
            sides: Some(Box::new((reads(text(Take::Ours))?, reads(text(Take::Theirs))?))),
            text: text(Take::Markers),
            conflicts,
        }
    })
}

/// An object a document declares at its top level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declared {
    /// The object type, in lower case.
    pub kind: String,
    pub name: String,
    pub lineage_tag: Option<String>,
}

/// The objects `text` declares at its top level (not its `ref`s); none when it does not parse.
/// A table keeps its `lineageTag` under another name, and in another file.
pub fn declared(text: &str) -> Vec<Declared> {
    let Ok(doc) = parse("", text) else {
        return Vec::new();
    };
    doc.roots
        .iter()
        .filter_map(|&id| doc.node(id))
        .filter(|n| !n.is_ref)
        .filter_map(|n| {
            Some(Declared {
                kind: n.kind.clone(),
                name: n.name.clone()?,
                lineage_tag: doc.prop(n, "lineagetag").map(str::to_string),
            })
        })
        .collect()
}

/// Whether two documents say the same, whatever the order of their entries and the stamps the
/// tools leave.
pub fn same_document(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let (Ok(a), Ok(b)) = (Side::read("", a), Side::read("", b)) else {
        return false;
    };
    same_list(&a, &a.doc.roots, &b, &b.doc.roots)
}

/// Where one entry sits in its version's lines.
#[derive(Debug, Clone, Copy, Default)]
struct Span {
    /// First line of its `///` description, or its header.
    start: usize,
    header: usize,
    /// One past its header and expression lines.
    own_end: usize,
    /// One past the blank lines after it (the next entry's start).
    end: usize,
    /// One past the last line of its children.
    subtree_end: usize,
}

/// One version of the document: its lines and its tree of entries.
struct Side<'a> {
    lines: Vec<&'a str>,
    doc: Document,
    spans: Vec<Span>,
    /// Lines before the first entry.
    prefix_end: usize,
}

impl<'a> Side<'a> {
    fn read(file: &str, text: &'a str) -> Result<Side<'a>, Error> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let doc = parse(file, text)?;
        let lines: Vec<&str> = text.lines().collect();
        let total = lines.len();
        let starts: Vec<(usize, usize)> = doc
            .nodes
            .iter()
            .map(|n| {
                let header = n.line.saturating_sub(1).min(total);
                let desc = n.description.as_deref().map_or(0, |d| d.split('\n').count());
                (header.saturating_sub(desc), header)
            })
            .collect();
        let mut spans: Vec<Span> = Vec::with_capacity(starts.len());
        for (i, &(start, header)) in starts.iter().enumerate() {
            let next = starts.get(i.saturating_add(1)).map_or(total, |s| s.0);
            let end = next.clamp(header.saturating_add(1).min(total), total);
            let mut own_end = end;
            while own_end > header.saturating_add(1)
                && lines
                    .get(own_end.saturating_sub(1))
                    .is_some_and(|l| l.trim().is_empty())
            {
                own_end = own_end.saturating_sub(1);
            }
            spans.push(Span {
                start,
                header,
                own_end,
                end,
                subtree_end: end,
            });
        }
        // children come after their parent in the arena: fold the subtree ends backwards
        for i in (0..doc.nodes.len()).rev() {
            let last = doc
                .nodes
                .get(i)
                .map(|n| {
                    n.children
                        .iter()
                        .filter_map(|&c| spans.get(c).map(|s| s.subtree_end))
                        .max()
                        .unwrap_or(0)
                })
                .unwrap_or(0);
            if let Some(s) = spans.get_mut(i) {
                s.subtree_end = s.subtree_end.max(last);
            }
        }
        let prefix_end = starts.first().map_or(total, |s| s.0);
        Ok(Side {
            lines,
            doc,
            spans,
            prefix_end,
        })
    }

    fn node(&self, id: usize) -> Option<&Node> {
        self.doc.nodes.get(id)
    }

    fn span(&self, id: usize) -> Span {
        self.spans.get(id).copied().unwrap_or_default()
    }

    fn range(&self, from: usize, to: usize) -> &[&'a str] {
        self.lines.get(from..to).unwrap_or_default()
    }

    /// The lines of an entry and of what it holds, and the blank lines after them.
    fn subtree(&self, id: usize) -> &[&'a str] {
        let sp = self.span(id);
        self.range(sp.start, sp.subtree_end)
    }

    /// The `lineageTag` of an entry, if it has one.
    fn lineage(&self, id: usize) -> Option<&str> {
        self.node(id).and_then(|n| self.doc.prop(n, "lineagetag"))
    }
}

struct Sides<'a, 'r> {
    base: Side<'a>,
    ours: Side<'a>,
    theirs: Side<'a>,
    rules: Rules<'r>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Who {
    Ours,
    Theirs,
}

/// What is written where both sides changed one value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Take {
    Ours,
    Theirs,
    /// Both, between git's markers.
    Markers,
}

/// A part of the merged document.
#[derive(Debug, Clone)]
enum Piece {
    Line(String),
    Conflict { ours: Vec<String>, theirs: Vec<String> },
}

fn push(out: &mut Vec<Piece>, lines: &[&str]) {
    out.extend(lines.iter().map(|l| Piece::Line((*l).to_string())));
}

fn owned(lines: &[&str]) -> Vec<String> {
    lines.iter().map(|l| (*l).to_string()).collect()
}

/// The lines of `pieces` as `take` writes them.
fn lines(pieces: &[Piece], take: Take) -> Vec<String> {
    let mut out = Vec::with_capacity(pieces.len());
    for p in pieces {
        match (p, take) {
            (Piece::Line(l), _) => out.push(l.clone()),
            (Piece::Conflict { ours, .. }, Take::Ours) => out.extend(ours.iter().cloned()),
            (Piece::Conflict { theirs, .. }, Take::Theirs) => out.extend(theirs.iter().cloned()),
            (Piece::Conflict { ours, theirs }, Take::Markers) => {
                out.push(MARKER_OURS.to_string());
                out.extend(ours.iter().cloned());
                out.push(MARKER_SPLIT.to_string());
                out.extend(theirs.iter().cloned());
                out.push(MARKER_THEIRS.to_string());
            }
        }
    }
    out
}

/// Whether what is written so far ends with a blank line (or is empty).
fn ends_blank(out: &[Piece]) -> bool {
    let blank = |l: &String| l.trim().is_empty();
    match out.last() {
        None => true,
        Some(Piece::Line(l)) => blank(l),
        Some(Piece::Conflict { ours, theirs }) => {
            ours.last().is_some_and(blank) || theirs.last().is_some_and(blank)
        }
    }
}

/// An entry's identity among its siblings: `ref`, kind, name, and its rank among siblings with
/// the same three.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    is_ref: bool,
    kind: String,
    name: Option<String>,
    nth: usize,
}

fn keys(side: &Side, ids: &[usize]) -> Vec<Key> {
    let mut seen: HashMap<(bool, String, Option<String>), usize> = HashMap::new();
    ids.iter()
        .map(|&id| {
            let (is_ref, kind, name) = side
                .node(id)
                .map(|n| (n.is_ref, n.kind.clone(), n.name.clone()))
                .unwrap_or_default();
            let count = seen.entry((is_ref, kind.clone(), name.clone())).or_insert(0);
            let nth = *count;
            *count = count.saturating_add(1);
            Key {
                is_ref,
                kind,
                name,
                nth,
            }
        })
        .collect()
}

/// Pairs each entry of `al` with one of `bl`: same key under one `lineageTag`, then the same tag
/// where it is unique among the unpaired entries of that kind on both sides (a rename), then the
/// same key under two tags (an object made again).
fn pair(a: &Side, al: &[usize], ak: &[Key], b: &Side, bl: &[usize], bk: &[Key]) -> Vec<Option<usize>> {
    let by_key: HashMap<&Key, usize> = bk.iter().enumerate().map(|(i, k)| (k, i)).collect();
    let tag_a = |i: usize| al.get(i).and_then(|&id| a.lineage(id));
    let tag_b = |j: usize| bl.get(j).and_then(|&id| b.lineage(id));
    let mut res: Vec<Option<usize>> = ak
        .iter()
        .enumerate()
        .map(|(i, k)| {
            by_key.get(k).copied().filter(|&j| match (tag_a(i), tag_b(j)) {
                (Some(x), Some(y)) => x == y,
                _ => true,
            })
        })
        .collect();
    let mut used: HashSet<usize> = res.iter().flatten().copied().collect();
    // tag -> the one unpaired entry carrying it (None: several do)
    fn alone<'s>(
        keys: &'s [Key],
        tag: &dyn Fn(usize) -> Option<&'s str>,
        skip: &dyn Fn(usize) -> bool,
    ) -> HashMap<(bool, &'s str, &'s str), Option<usize>> {
        let mut m: HashMap<(bool, &str, &str), Option<usize>> = HashMap::new();
        for (i, k) in keys.iter().enumerate().filter(|(i, _)| !skip(*i)) {
            if let Some(tag) = tag(i) {
                m.entry((k.is_ref, k.kind.as_str(), tag))
                    .and_modify(|v| *v = None)
                    .or_insert(Some(i));
            }
        }
        m
    }
    let left = alone(ak, &tag_a, &|i| res.get(i).copied().flatten().is_some());
    let right = alone(bk, &tag_b, &|j| used.contains(&j));
    for (tag, i) in left {
        if let (Some(i), Some(Some(j))) = (i, right.get(&tag))
            && let Some(slot) = res.get_mut(i)
        {
            *slot = Some(*j);
            used.insert(*j);
        }
    }
    for (slot, k) in res.iter_mut().zip(ak) {
        if slot.is_none()
            && let Some(&j) = by_key.get(k)
            && used.insert(j)
        {
            *slot = Some(j);
        }
    }
    res
}

/// The entries both sides added: under one key, or relationships between the same columns (their
/// names are drawn at random).
fn both_added(s: &Sides, (ol, ok): (&[usize], &[Key]), (tl, tk): (&[usize], &[Key])) -> Vec<(usize, usize)> {
    let mut left: HashMap<&Key, usize> = tk.iter().enumerate().map(|(i, k)| (k, i)).collect();
    let mut out = Vec::new();
    let mut alone = Vec::new();
    for (oi, k) in ok.iter().enumerate() {
        match left.remove(k) {
            Some(ti) => out.push((oi, ti)),
            None if k.kind == "relationship" && !k.is_ref => alone.push(oi),
            None => {}
        }
    }
    let ends = |side: &Side, id: Option<&usize>| -> Option<(String, String)> {
        let n = side.node(*id?)?;
        let end = |p: &str| side.doc.prop(n, p).map(|v| v.trim().to_lowercase());
        Some((end("fromcolumn")?, end("tocolumn")?))
    };
    let mut by_ends: HashMap<(String, String), usize> = left
        .into_iter()
        .filter(|(k, _)| k.kind == "relationship" && !k.is_ref)
        .filter_map(|(_, ti)| Some((ends(&s.theirs, tl.get(ti))?, ti)))
        .collect();
    for oi in alone {
        if let Some(ti) = ends(&s.ours, ol.get(oi)).and_then(|e| by_ends.remove(&e)) {
            out.push((oi, ti));
        }
    }
    out
}

/// What an entry holds apart from its name, description and children.
fn own_value(n: &Node) -> (bool, &str, ValueKind, Option<&str>) {
    (n.is_ref, n.kind.as_str(), n.value_kind, n.value.as_deref())
}

/// An annotation the tools rewrite on every save.
fn is_stamp(n: &Node) -> bool {
    n.kind == "annotation" && n.name.as_deref().is_some_and(|n| NOISE_ANNOTATIONS.contains(&n))
}

/// Whether two entries hold the same thing, children compared by key whatever their order.
fn same_tree(a: &Side, ai: usize, b: &Side, bi: usize) -> bool {
    let (Some(na), Some(nb)) = (a.node(ai), b.node(bi)) else {
        return false;
    };
    (own_value(na) == own_value(nb) || is_stamp(na))
        && na.name == nb.name
        && na.description == nb.description
        && same_list(a, &na.children, b, &nb.children)
}

/// Whether two lists of entries hold the same ones, in any order but for [`ORDERED`] kinds.
fn same_list(a: &Side, al: &[usize], b: &Side, bl: &[usize]) -> bool {
    if al.len() != bl.len() {
        return false;
    }
    let (ka, kb) = (keys(a, al), keys(b, bl));
    let numbered = |k: &&Key| ORDERED.contains(&k.kind.as_str());
    if !ka.iter().filter(numbered).eq(kb.iter().filter(numbered)) {
        return false;
    }
    let by_key: HashMap<&Key, usize> = kb.iter().zip(bl).map(|(k, &id)| (k, id)).collect();
    ka.iter()
        .zip(al)
        .all(|(k, &ca)| by_key.get(k).is_some_and(|&cb| same_tree(a, ca, b, cb)))
}

/// `measure 'Sales Amount'`, `formatString`.
fn label(n: &Node) -> String {
    match &n.name {
        Some(name) if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_') => {
            format!("{} {name}", n.keyword)
        }
        Some(name) => format!("{} '{}'", n.keyword, name.replace('\'', "''")),
        None => n.keyword.clone(),
    }
}

fn join(path: &str, part: &str) -> String {
    if path.is_empty() {
        part.to_string()
    } else {
        format!("{path} / {part}")
    }
}

/// Where a conflict on entry `n` is reported: a named object is its own path; a property is
/// reported on its parent under its keyword.
fn locate(path: &str, n: &Node, property: &str) -> (String, String) {
    if n.name.is_some() {
        (join(path, &label(n)), property.to_string())
    } else {
        (path.to_string(), n.keyword.clone())
    }
}

/// An entry's value as a conflict reports it.
fn shown(n: &Node) -> Option<String> {
    match n.value_kind {
        ValueKind::None if n.name.is_none() => Some("true".to_string()),
        ValueKind::None => Some(label(n)),
        _ => n.value.clone(),
    }
}

/// The 3-way choice for one value: ours, theirs, or a conflict.
fn pick<T: PartialEq>(base: Option<T>, ours: T, theirs: T) -> Option<Who> {
    if ours == theirs {
        Some(Who::Ours)
    } else if base.as_ref() == Some(&ours) {
        Some(Who::Theirs)
    } else if base.as_ref() == Some(&theirs) {
        Some(Who::Ours)
    } else {
        None
    }
}

/// Merges one list of siblings into `out`.
fn merge_list(
    s: &Sides,
    out: &mut Vec<Piece>,
    conflicts: &mut Vec<Conflict>,
    path: &str,
    bl: &[usize],
    ol: &[usize],
    tl: &[usize],
) {
    let (bk, ok, tk) = (keys(&s.base, bl), keys(&s.ours, ol), keys(&s.theirs, tl));
    let b2o = pair(&s.base, bl, &bk, &s.ours, ol, &ok);
    let b2t = pair(&s.base, bl, &bk, &s.theirs, tl, &tk);
    let invert = |list: &[Option<usize>], len: usize| -> Vec<Option<usize>> {
        let mut inv = vec![None; len];
        for (i, to) in list.iter().enumerate() {
            if let Some(slot) = to.and_then(|to| inv.get_mut(to)) {
                *slot = Some(i);
            }
        }
        inv
    };
    let (o2b, t2b) = (invert(&b2o, ol.len()), invert(&b2t, tl.len()));
    // entries both sides added under the same key are the same entry
    let added =
        |ids: &[usize], keys: &[Key], to_base: &[Option<usize>]| -> (Vec<usize>, Vec<Key>, Vec<usize>) {
            let mut out = (Vec::new(), Vec::new(), Vec::new());
            for (i, ((&id, k), b)) in ids.iter().zip(keys).zip(to_base).enumerate() {
                if b.is_none() {
                    out.0.push(id);
                    out.1.push(k.clone());
                    out.2.push(i);
                }
            }
            out
        };
    let mut o2t: Vec<Option<usize>> = o2b
        .iter()
        .map(|b| b.and_then(|bi| b2t.get(bi).copied().flatten()))
        .collect();
    let (oa, ta) = (added(ol, &ok, &o2b), added(tl, &tk, &t2b));
    for (oi, ti) in both_added(s, (&oa.0, &oa.1), (&ta.0, &ta.1)) {
        if let (Some(&oi), Some(&ti)) = (oa.2.get(oi), ta.2.get(ti))
            && let Some(slot) = o2t.get_mut(oi)
        {
            *slot = Some(ti);
        }
    }
    let t2o = invert(&o2t, tl.len());
    // ours' entries are numbered by their place, theirs' own after them
    let number = |ti: usize| {
        t2o.get(ti)
            .copied()
            .flatten()
            .unwrap_or(ol.len().saturating_add(ti))
    };
    let kept = |side: &Side, id: usize| {
        s.rules.keep.is_some_and(|keep| {
            side.node(id)
                .is_some_and(|n| n.is_ref && keep(&n.kind, n.name.as_deref().unwrap_or_default()))
        })
    };
    let mut blocks: HashMap<usize, Block> = HashMap::new();
    for (oi, &o) in ol.iter().enumerate() {
        let b = o2b.get(oi).copied().flatten().and_then(|bi| bl.get(bi).copied());
        let t = o2t.get(oi).copied().flatten().and_then(|ti| tl.get(ti).copied());
        let mut block = Block::of(&s.ours, o);
        match (b, t) {
            (None, None) => block.copy(&s.ours, o),
            // theirs deleted it: gone, unless ours changed it
            (Some(_), None) if kept(&s.ours, o) => block.copy(&s.ours, o),
            (Some(b), None) if same_tree(&s.base, b, &s.ours, o) => continue,
            (Some(b), None) => deleted_conflict(s, &mut block.pieces, conflicts, path, b, Some(o), None),
            (Some(b), Some(t)) if same_tree(&s.base, b, &s.theirs, t) => block.copy(&s.ours, o),
            (b, Some(t)) => merge_node(s, &mut block.pieces, conflicts, path, b, o, t),
        }
        blocks.insert(oi, block);
    }
    for (ti, &t) in tl.iter().enumerate() {
        if t2o.get(ti).copied().flatten().is_some() {
            continue;
        }
        let mut block = Block::of(&s.theirs, t);
        match t2b.get(ti).copied().flatten().and_then(|bi| bl.get(bi)) {
            None => block.copy(&s.theirs, t),
            // ours deleted it: gone, unless theirs changed it
            Some(_) if kept(&s.theirs, t) => block.copy(&s.theirs, t),
            Some(&b) if same_tree(&s.base, b, &s.theirs, t) => continue,
            Some(&b) => deleted_conflict(s, &mut block.pieces, conflicts, path, b, None, Some(t)),
        }
        blocks.insert(number(ti), block);
    }
    let there = |i: &usize| blocks.contains_key(i);
    let base_order: Vec<usize> = (0..bl.len())
        .filter_map(|bi| {
            let place = |m: &[Option<usize>]| m.get(bi).copied().flatten();
            place(&b2o).or_else(|| place(&b2t).map(number))
        })
        .filter(there)
        .collect();
    let ours_order: Vec<usize> = (0..ol.len()).filter(there).collect();
    let theirs_order: Vec<usize> = (0..tl.len()).map(number).filter(there).collect();
    let key = |i: usize| {
        ok.get(i)
            .or_else(|| i.checked_sub(ol.len()).and_then(|i| tk.get(i)))
    };
    let name = |i: usize| -> String {
        key(i)
            .map(|k| format!("{} {}", k.kind, k.name.as_deref().unwrap_or_default()))
            .unwrap_or_default()
    };
    let mut order = merge_order(&base_order, &ours_order, &theirs_order, false, &name).items;
    let mut theirs_way = None;
    for kind in ORDERED {
        let numbered = |i: &usize| key(*i).is_some_and(|k| k.kind == *kind && !k.is_ref);
        let only = |list: &[usize]| -> Vec<usize> { list.iter().copied().filter(numbered).collect() };
        let theirs_only = only(&theirs_order);
        if theirs_only.is_empty() {
            continue;
        }
        let (bo, oo) = (only(&base_order), only(&ours_order));
        let of_kind = merge_order(&bo, &oo, &theirs_only, true, &name);
        // in the places the entries of that kind have among the others
        let place = |list: &[usize]| -> Vec<usize> {
            let mut next = list.iter().copied();
            order
                .iter()
                .map(|i| {
                    if numbered(i) {
                        next.next().unwrap_or(*i)
                    } else {
                        *i
                    }
                })
                .collect()
        };
        let ours_way = place(&of_kind.items);
        if let Some(theirs) = &of_kind.theirs {
            let names = |list: &[usize]| {
                let names: Vec<&str> = list
                    .iter()
                    .filter_map(|&i| key(i).and_then(|k| k.name.as_deref()))
                    .collect();
                Some(names.join(", "))
            };
            conflicts.push(Conflict {
                path: path.to_string(),
                property: "order".to_string(),
                base: names(&bo),
                ours: names(&oo),
                theirs: names(&theirs_only),
            });
            theirs_way = Some(place(theirs));
        }
        order = ours_way;
    }
    let Some(theirs_way) = theirs_way else {
        for block in order.iter().filter_map(|i| blocks.get(i)) {
            block.write(out);
        }
        return;
    };
    // two orders: the entries they place differently, once in each
    let differ = |(a, b): (&usize, &usize)| a != b;
    let first = order.iter().zip(&theirs_way).position(differ).unwrap_or(0);
    let last = order
        .iter()
        .zip(&theirs_way)
        .rposition(differ)
        .map_or(0, |i| i.saturating_add(1));
    let run = |out: &mut Vec<Piece>, order: &[usize], from: usize, to: usize| {
        let part = order.get(from..to).unwrap_or_default();
        for block in part.iter().filter_map(|i| blocks.get(i)) {
            block.write(out);
        }
    };
    run(out, &order, 0, first);
    let side = |order: &[usize], take: Take| -> Vec<String> {
        let mut pieces = Vec::new();
        run(&mut pieces, order, first, last);
        lines(&pieces, take)
    };
    out.push(Piece::Conflict {
        ours: side(&order, Take::Ours),
        theirs: side(&theirs_way, Take::Theirs),
    });
    run(out, &order, last, order.len());
}

/// One entry of the result, with what it holds.
struct Block {
    pieces: Vec<Piece>,
    /// A blank line comes before it in its version.
    apart: bool,
}

impl Block {
    fn of(side: &Side, id: usize) -> Block {
        let start = side.span(id).start;
        Block {
            pieces: Vec::new(),
            apart: start
                .checked_sub(1)
                .and_then(|i| side.lines.get(i))
                .is_some_and(|l| l.trim().is_empty()),
        }
    }

    fn copy(&mut self, side: &Side, id: usize) {
        push(&mut self.pieces, side.subtree(id));
    }

    fn write(&self, out: &mut Vec<Piece>) {
        if self.apart && !ends_blank(out) {
            out.push(Piece::Line(String::new()));
        }
        out.extend(self.pieces.iter().cloned());
    }
}

/// An entry one side deleted and the other changed.
fn deleted_conflict(
    s: &Sides,
    out: &mut Vec<Piece>,
    conflicts: &mut Vec<Conflict>,
    path: &str,
    b: usize,
    o: Option<usize>,
    t: Option<usize>,
) {
    let Some(bn) = s.base.node(b) else {
        return;
    };
    let (path, property) = locate(path, bn, "object");
    conflicts.push(Conflict {
        path,
        property,
        base: shown(bn),
        ours: o.and_then(|o| s.ours.node(o)).and_then(shown),
        theirs: t.and_then(|t| s.theirs.node(t)).and_then(shown),
    });
    out.push(Piece::Conflict {
        ours: o.map(|o| owned(s.ours.subtree(o))).unwrap_or_default(),
        theirs: t.map(|t| owned(s.theirs.subtree(t))).unwrap_or_default(),
    });
}

/// The span of the name on an entry's header line.
fn name_span(line: &str) -> Option<(usize, usize)> {
    let content = line.trim_start();
    let (word, mut rest) = identifier(content).ok()?;
    if word.eq_ignore_ascii_case("ref") && rest.starts_with(char::is_whitespace) {
        rest = identifier(rest.trim_start()).ok()?.1;
    }
    let name = rest.trim_start();
    if name.is_empty() || name.starts_with([':', '=']) {
        return None;
    }
    let (_, after) = object_name(name).ok()?;
    let start = line.len().checked_sub(name.len())?;
    let end = line.len().checked_sub(after.len())?;
    Some((start, end))
}

/// An entry's header and expression lines, its name written as `name_from` wrote it.
fn own_lines(s: &Sides, who: Who, id: usize, name_from: (Who, usize)) -> Vec<String> {
    let side = match who {
        Who::Ours => &s.ours,
        Who::Theirs => &s.theirs,
    };
    let sp = side.span(id);
    let mut lines: Vec<String> = side
        .range(sp.header, sp.own_end)
        .iter()
        .map(|l| (*l).to_string())
        .collect();
    if name_from.0 != who {
        let other = match name_from.0 {
            Who::Ours => &s.ours,
            Who::Theirs => &s.theirs,
        };
        let other_line = other
            .lines
            .get(other.span(name_from.1).header)
            .copied()
            .unwrap_or_default();
        if let (Some(first), Some((os, oe))) = (lines.first_mut(), name_span(other_line))
            && let Some((s0, e0)) = name_span(first)
            && let (Some(head), Some(tail), Some(name)) =
                (first.get(..s0), first.get(e0..), other_line.get(os..oe))
        {
            *first = format!("{head}{name}{tail}");
        }
    }
    lines
}

/// The value of an entry whose two changes are no conflict: whose is kept.
fn settled(bn: Option<&Node>, on: &Node, tn: &Node) -> Option<Who> {
    if is_stamp(on) || (on.kind == "lineagetag" && bn.is_none()) {
        return Some(Who::Ours);
    }
    if on.kind == "compatibilitylevel" {
        let level = |n: &Node| n.value.as_deref().and_then(|v| v.trim().parse::<u64>().ok());
        return match (level(on)?, level(tn)?) {
            (o, t) if t > o => Some(Who::Theirs),
            _ => Some(Who::Ours),
        };
    }
    None
}

/// The lines of ours' entry with the JSON its expression holds merged, by the caller's merge.
fn json_lines(s: &Sides, bn: Option<&Node>, o: usize, tn: &Node) -> Option<Vec<String>> {
    let on = s.ours.node(o)?;
    let name = match (on.kind.as_str(), on.name.as_deref()) {
        ("annotation", Some("PBI_QueryOrder")) => "PBI_QueryOrder",
        ("linguisticmetadata", None) => "linguisticMetadata",
        _ => return None,
    };
    let text = |n: &Node| n.value.clone().unwrap_or_default();
    let ours = text(on);
    let merged = (s.rules.json?)(name, &bn.map(text).unwrap_or_default(), &ours, &text(tn))?;
    let sp = s.ours.span(o);
    let lines = s.ours.range(sp.header, sp.own_end);
    let first = ours.lines().next()?;
    // the value on the header's line, or on lines of its own under one indentation
    if let [header] = lines {
        let head = header.trim_end().strip_suffix(first)?;
        return (!merged.contains('\n')).then(|| vec![format!("{head}{merged}")]);
    }
    let at = lines
        .iter()
        .position(|l| l.trim_end().ends_with(first.trim_end()))?;
    let indent = lines.get(at)?.trim_end().strip_suffix(first.trim_end())?;
    if !indent.trim().is_empty() {
        return None;
    }
    let count = ours.lines().count();
    let mut out = owned(lines.get(..at)?);
    out.extend(merged.lines().map(|l| format!("{indent}{l}")));
    out.extend(owned(lines.get(at.saturating_add(count)..)?));
    Some(out)
}

fn merge_node(
    s: &Sides,
    out: &mut Vec<Piece>,
    conflicts: &mut Vec<Conflict>,
    path: &str,
    b: Option<usize>,
    o: usize,
    t: usize,
) {
    let (Some(on), Some(tn)) = (s.ours.node(o), s.theirs.node(t)) else {
        return;
    };
    let bn = b.and_then(|b| s.base.node(b));
    let node_path = join(path, &label(on));
    let mut conflict =
        |property: &str, base: Option<String>, ours: Option<String>, theirs: Option<String>| {
            let (path, property) = locate(path, on, property);
            conflicts.push(Conflict {
                path,
                property,
                base,
                ours,
                theirs,
            });
        };
    // the name ours' version of the entry takes, and theirs'
    let (mut name_ours, mut name_theirs) = ((Who::Ours, o), (Who::Theirs, t));
    match pick(bn.map(|n| &n.name), &on.name, &tn.name) {
        Some(Who::Theirs) => name_ours = name_theirs,
        // one relationship both sides added, under two names drawn at random
        Some(Who::Ours) => name_theirs = name_ours,
        None if bn.is_none() => name_theirs = name_ours,
        None => {
            let name = |n: &Node| n.name.clone();
            conflict("name", bn.and_then(name), name(on), name(tn));
        }
    }
    // the description
    let (so, st) = (s.ours.span(o), s.theirs.span(t));
    let mine = s.ours.range(so.start, so.header);
    let other = s.theirs.range(st.start, st.header);
    match pick(bn.map(|n| &n.description), &on.description, &tn.description) {
        Some(Who::Ours) => push(out, mine),
        Some(Who::Theirs) => push(out, other),
        None => {
            conflict(
                "description",
                bn.and_then(|n| n.description.clone()),
                on.description.clone(),
                tn.description.clone(),
            );
            out.push(Piece::Conflict {
                ours: owned(mine),
                theirs: owned(other),
            });
        }
    }
    // the header and expression
    let picked = pick(bn.map(own_value), own_value(on), own_value(tn)).or_else(|| settled(bn, on, tn));
    let id = |who: Who| if who == Who::Ours { o } else { t };
    if picked.is_none()
        && let Some(merged) = json_lines(s, bn, o, tn)
    {
        out.extend(merged.into_iter().map(Piece::Line));
    } else {
        if picked.is_none() {
            let text = [on.value_kind, tn.value_kind].contains(&ValueKind::Expression);
            let property = if text { "expression" } else { "value" };
            conflict(property, bn.and_then(shown), shown(on), shown(tn));
        }
        let (a, b) = (picked.unwrap_or(Who::Ours), picked.unwrap_or(Who::Theirs));
        let ours = own_lines(s, a, id(a), name_ours);
        let theirs = own_lines(s, b, id(b), name_theirs);
        if ours == theirs {
            out.extend(ours.into_iter().map(Piece::Line));
        } else {
            out.push(Piece::Conflict { ours, theirs });
        }
    }
    push(out, s.ours.range(so.own_end, so.end));
    let none: &[usize] = &[];
    let bc = bn.map_or(none, |n| n.children.as_slice());
    merge_list(s, out, conflicts, &node_path, bc, &on.children, &tn.children);
}

#[cfg(test)]
#[path = "merge_tests.rs"]
mod tests;
