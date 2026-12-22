//! Three-way merge of one TMDL document by object (`docs/diff.md`, "Merging branches"): entries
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
//!   side's; changed on both to different values is a [`Conflict`]. The written file keeps ours'
//!   value, except an expression or a description, whose two versions are wrapped in git's usual
//!   conflict markers around that entry's own lines only.
//! - An entry added on one side is kept; added on both under the same name, the two are merged
//!   with no base. Deleted on one side and unchanged on the other, it is deleted; deleted on one
//!   side and changed on the other, it is a conflict and ours' choice stands.
//! - Order changes alone are not changes: entries come in ours' order, and an entry theirs added
//!   follows the entry it follows in theirs.

use std::collections::HashMap;
use std::path::PathBuf;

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
    pub text: String,
    pub conflicts: Vec<Conflict>,
}

/// Merges `ours` and `theirs`, two versions of one TMDL document derived from `base`. `file`
/// names the document in errors. A version that does not parse is an error, so is a merge that
/// would not parse back (it then has no conflict markers).
pub fn merge(file: &str, base: &str, ours: &str, theirs: &str) -> Result<Merged, Error> {
    for text in [base, ours, theirs] {
        if u64::try_from(text.len()).map_or(true, |n| n > crate::MAX_FILE_BYTES) {
            return Err(Error::TooLarge(PathBuf::from(file)));
        }
    }
    // git's own shortcuts: one side unchanged takes the other whole
    if ours == theirs || base == theirs {
        return Ok(clean(ours));
    }
    if base == ours {
        return Ok(clean(theirs));
    }
    let sides = Sides {
        base: Side::read(file, base)?,
        ours: Side::read(file, ours)?,
        theirs: Side::read(file, theirs)?,
    };
    let mut out = Out::default();
    let prefix = sides.ours.lines.get(..sides.ours.prefix_end).unwrap_or_default();
    out.lines.extend(prefix.iter().map(|l| (*l).to_string()));
    merge_list(
        &sides,
        &mut out,
        "",
        &sides.base.doc.roots,
        &sides.ours.doc.roots,
        &sides.theirs.doc.roots,
    );
    let eol = if ours.contains("\r\n") { "\r\n" } else { "\n" };
    let mut text = String::new();
    if ours.starts_with('\u{feff}') {
        text.push('\u{feff}');
    }
    text.push_str(&out.lines.join(eol));
    if ours.ends_with('\n') && !out.lines.is_empty() {
        text.push_str(eol);
    }
    if out.conflicts.is_empty()
        && let Err(e) = parse(file, &text)
    {
        return Err(Error::Syntax {
            file: file.to_string(),
            line: 0,
            message: format!("the merged document would not read back ({e})"),
        });
    }
    Ok(Merged {
        text,
        conflicts: out.conflicts,
    })
}

fn clean(text: &str) -> Merged {
    Merged {
        text: text.to_string(),
        conflicts: Vec::new(),
    }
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

    /// The `lineageTag` of an entry, if it has one.
    fn lineage(&self, id: usize) -> Option<&str> {
        self.node(id).and_then(|n| self.doc.prop(n, "lineagetag"))
    }
}

struct Sides<'a> {
    base: Side<'a>,
    ours: Side<'a>,
    theirs: Side<'a>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Who {
    Ours,
    Theirs,
}

#[derive(Default)]
struct Out {
    lines: Vec<String>,
    conflicts: Vec<Conflict>,
}

impl Out {
    fn push(&mut self, lines: &[&str]) {
        self.lines.extend(lines.iter().map(|l| (*l).to_string()));
    }

    fn markers(&mut self, ours: Vec<String>, theirs: Vec<String>) {
        self.lines.push(MARKER_OURS.to_string());
        self.lines.extend(ours);
        self.lines.push(MARKER_SPLIT.to_string());
        self.lines.extend(theirs);
        self.lines.push(MARKER_THEIRS.to_string());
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

/// Pairs each entry of `al` with one of `bl`: same key first, then the same `lineageTag` when it
/// is unique among the unpaired entries of that kind on both sides (a rename).
fn pair(a: &Side, al: &[usize], ak: &[Key], b: &Side, bl: &[usize], bk: &[Key]) -> Vec<Option<usize>> {
    let by_key: HashMap<&Key, usize> = bk.iter().enumerate().map(|(i, k)| (k, i)).collect();
    let mut res: Vec<Option<usize>> = ak.iter().map(|k| by_key.get(k).copied()).collect();
    let mut used = vec![false; bl.len()];
    for j in res.iter().flatten() {
        if let Some(u) = used.get_mut(*j) {
            *u = true;
        }
    }
    // tag -> the one unpaired entry carrying it (None: several do)
    fn tags<'s>(
        side: &'s Side,
        ids: &[usize],
        keys: &'s [Key],
        skip: &dyn Fn(usize) -> bool,
    ) -> HashMap<(bool, &'s str, &'s str), Option<usize>> {
        let mut m: HashMap<(bool, &str, &str), Option<usize>> = HashMap::new();
        for (i, (&id, k)) in ids.iter().zip(keys).enumerate() {
            if skip(i) {
                continue;
            }
            if let Some(tag) = side.lineage(id) {
                m.entry((k.is_ref, k.kind.as_str(), tag))
                    .and_modify(|v| *v = None)
                    .or_insert(Some(i));
            }
        }
        m
    }
    let unpaired_a: Vec<bool> = res.iter().map(Option::is_none).collect();
    let ta = tags(a, al, ak, &|i| !unpaired_a.get(i).copied().unwrap_or(false));
    let tb = tags(b, bl, bk, &|j| used.get(j).copied().unwrap_or(true));
    for (tag, i) in ta {
        if let (Some(i), Some(Some(j))) = (i, tb.get(&tag))
            && let Some(slot) = res.get_mut(i)
        {
            *slot = Some(*j);
        }
    }
    res
}

/// What an entry holds apart from its name, description and children.
fn own_value(n: &Node) -> (bool, &str, ValueKind, Option<&str>) {
    (n.is_ref, n.kind.as_str(), n.value_kind, n.value.as_deref())
}

/// Whether two entries hold the same thing, children compared by key whatever their order.
fn same_tree(a: &Side, ai: usize, b: &Side, bi: usize) -> bool {
    let (Some(na), Some(nb)) = (a.node(ai), b.node(bi)) else {
        return false;
    };
    if own_value(na) != own_value(nb)
        || na.name != nb.name
        || na.description != nb.description
        || na.children.len() != nb.children.len()
    {
        return false;
    }
    let kb = keys(b, &nb.children);
    let by_key: HashMap<&Key, usize> = kb.iter().zip(&nb.children).map(|(k, &id)| (k, id)).collect();
    keys(a, &na.children)
        .iter()
        .zip(&na.children)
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

fn merge_list(s: &Sides, out: &mut Out, path: &str, bl: &[usize], ol: &[usize], tl: &[usize]) {
    let (bk, ok, tk) = (keys(&s.base, bl), keys(&s.ours, ol), keys(&s.theirs, tl));
    let b2o = pair(&s.base, bl, &bk, &s.ours, ol, &ok);
    let b2t = pair(&s.base, bl, &bk, &s.theirs, tl, &tk);
    let mut o2b: Vec<Option<usize>> = vec![None; ol.len()];
    for (bi, oi) in b2o.iter().enumerate() {
        if let Some(slot) = oi.and_then(|oi| o2b.get_mut(oi)) {
            *slot = Some(bi);
        }
    }
    let mut t2b: Vec<Option<usize>> = vec![None; tl.len()];
    for (bi, ti) in b2t.iter().enumerate() {
        if let Some(slot) = ti.and_then(|ti| t2b.get_mut(ti)) {
            *slot = Some(bi);
        }
    }
    // entries both sides added under the same key are the same entry
    let added_theirs: HashMap<&Key, usize> = tk
        .iter()
        .enumerate()
        .filter(|(ti, _)| t2b.get(*ti).is_some_and(Option::is_none))
        .map(|(ti, k)| (k, ti))
        .collect();
    let mut o2t: Vec<Option<usize>> = Vec::with_capacity(ol.len());
    for (oi, k) in ok.iter().enumerate() {
        let t = match o2b.get(oi).copied().flatten() {
            Some(bi) => b2t.get(bi).copied().flatten(),
            None => added_theirs.get(k).copied(),
        };
        o2t.push(t);
    }
    let mut t2o: Vec<Option<usize>> = vec![None; tl.len()];
    for (oi, ti) in o2t.iter().enumerate() {
        if let Some(slot) = ti.and_then(|ti| t2o.get_mut(ti)) {
            *slot = Some(oi);
        }
    }
    // theirs' additions, grouped by the ours entry they follow (0: before all)
    let mut after: Vec<Vec<usize>> = vec![Vec::new(); ol.len().saturating_add(1)];
    let mut anchor = 0usize;
    for (ti, &t) in tl.iter().enumerate() {
        if let Some(oi) = t2o.get(ti).copied().flatten() {
            anchor = oi.saturating_add(1);
            continue;
        }
        match t2b.get(ti).copied().flatten().and_then(|bi| bl.get(bi)) {
            // ours deleted it: gone, unless theirs changed it
            Some(&b) => {
                if !same_tree(&s.base, b, &s.theirs, t) {
                    deleted_conflict(s, out, path, b, None, Some(t));
                }
            }
            None => {
                if let Some(group) = after.get_mut(anchor) {
                    group.push(t);
                }
            }
        }
    }
    let copy_theirs = |out: &mut Out, group: Option<&Vec<usize>>| {
        for &t in group.into_iter().flatten() {
            let sp = s.theirs.span(t);
            out.push(s.theirs.range(sp.start, sp.subtree_end));
        }
    };
    copy_theirs(out, after.first());
    for (oi, &o) in ol.iter().enumerate() {
        let b = o2b.get(oi).copied().flatten().and_then(|bi| bl.get(bi).copied());
        let t = o2t.get(oi).copied().flatten().and_then(|ti| tl.get(ti).copied());
        let copy_ours = |out: &mut Out| {
            let sp = s.ours.span(o);
            out.push(s.ours.range(sp.start, sp.subtree_end));
        };
        match (b, t) {
            (None, None) => copy_ours(out),
            (Some(b), None) => {
                // theirs deleted it: gone, unless ours changed it
                if !same_tree(&s.base, b, &s.ours, o) {
                    deleted_conflict(s, out, path, b, Some(o), None);
                    copy_ours(out);
                }
            }
            (Some(b), Some(t)) if same_tree(&s.base, b, &s.theirs, t) => copy_ours(out),
            (b, Some(t)) => merge_node(s, out, path, b, o, t),
        }
        copy_theirs(out, after.get(oi.saturating_add(1)));
    }
}

fn deleted_conflict(s: &Sides, out: &mut Out, path: &str, b: usize, o: Option<usize>, t: Option<usize>) {
    let Some(bn) = s.base.node(b) else {
        return;
    };
    let (path, property) = locate(path, bn, "object");
    out.conflicts.push(Conflict {
        path,
        property,
        base: shown(bn),
        ours: o.and_then(|o| s.ours.node(o)).and_then(shown),
        theirs: t.and_then(|t| s.theirs.node(t)).and_then(shown),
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

fn merge_node(s: &Sides, out: &mut Out, path: &str, b: Option<usize>, o: usize, t: usize) {
    let (Some(on), Some(tn)) = (s.ours.node(o), s.theirs.node(t)) else {
        return;
    };
    let bn = b.and_then(|b| s.base.node(b));
    let node_path = join(path, &label(on));
    let conflict = |out: &mut Out,
                    property: &str,
                    base: Option<String>,
                    ours: Option<String>,
                    theirs: Option<String>| {
        let (path, property) = locate(path, on, property);
        out.conflicts.push(Conflict {
            path,
            property,
            base,
            ours,
            theirs,
        });
    };
    let name_from = match pick(bn.map(|n| &n.name), &on.name, &tn.name) {
        Some(Who::Theirs) => (Who::Theirs, t),
        Some(Who::Ours) => (Who::Ours, o),
        None => {
            let name = |n: &Node| n.name.clone();
            conflict(out, "name", bn.and_then(name), name(on), name(tn));
            (Who::Ours, o)
        }
    };
    // the description
    let (so, st) = (s.ours.span(o), s.theirs.span(t));
    match pick(bn.map(|n| &n.description), &on.description, &tn.description) {
        Some(Who::Ours) => out.push(s.ours.range(so.start, so.header)),
        Some(Who::Theirs) => out.push(s.theirs.range(st.start, st.header)),
        None => {
            conflict(
                out,
                "description",
                bn.and_then(|n| n.description.clone()),
                on.description.clone(),
                tn.description.clone(),
            );
            let lines = |side: &Side, sp: Span| {
                side.range(sp.start, sp.header)
                    .iter()
                    .map(|l| (*l).to_string())
                    .collect()
            };
            out.markers(lines(&s.ours, so), lines(&s.theirs, st));
        }
    }
    // the header and expression
    match pick(bn.map(own_value), own_value(on), own_value(tn)) {
        Some(who) => {
            let id = if who == Who::Ours { o } else { t };
            out.lines.extend(own_lines(s, who, id, name_from));
        }
        None => {
            let noise =
                on.kind == "annotation" && on.name.as_deref().is_some_and(|n| NOISE_ANNOTATIONS.contains(&n));
            let text = [on.value_kind, tn.value_kind].contains(&ValueKind::Expression);
            if !noise {
                let property = if text { "expression" } else { "value" };
                conflict(out, property, bn.and_then(shown), shown(on), shown(tn));
            }
            let mine = own_lines(s, Who::Ours, o, name_from);
            if text && !noise {
                out.markers(mine, own_lines(s, Who::Theirs, t, name_from));
            } else {
                out.lines.extend(mine);
            }
        }
    }
    out.push(s.ours.range(so.own_end, so.end));
    let none: &[usize] = &[];
    let bc = bn.map_or(none, |n| n.children.as_slice());
    merge_list(s, out, &node_path, bc, &on.children, &tn.children);
}

#[cfg(test)]
#[path = "merge_tests.rs"]
mod tests;
