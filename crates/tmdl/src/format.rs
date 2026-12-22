//! Formatting one TMDL document in place: its own entries, in its own order, laid out as the
//! writer lays a model out, with the expressions laid out by the caller's formatters.
//! Role: format tmdl
//!
//! The document is rebuilt from its lines, not from a model, so nothing a model would drop or
//! reorder is touched. What changes: indentation (one tab per level of the tree), the blank lines
//! between objects, the space around `:` and `=`, trailing spaces, and where an expression starts
//! (on its entry's line, on the lines below or between ``` fences; a fenced one stays fenced).
//! Names, values, `///` descriptions (also those no entry takes), property order, object order,
//! the byte-order mark and the line ending stay as written. The result is read back and must give
//! the same tree of entries as the input, so the same model: the only values allowed to differ are
//! the expressions the caller laid out anew.

use crate::Error;
use crate::parse::{
    Document, FENCE, Node, Rhs, ValueKind, expression_base, fenced, header, identifier, indent_level,
    indented, is_nameless_object, parse, space_unit,
};
use crate::schema::{Style, kind_by_keyword};
use crate::write::{closes_fence, needs_fence};

/// How an expression was written after its entry's `=`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    /// Between ``` lines.
    Fenced,
    /// ```` ```x``` ```` on the entry's line.
    InlineFence,
    /// On the entry's line, on the lines below it, or both.
    Plain,
}

/// What the layout needs to know of an entry's place among the others.
#[derive(Debug, Clone, Copy, Default)]
struct Place {
    depth: usize,
    /// Inside a property block (`source`, `translations`, …): no blank lines there.
    compact: bool,
    previous: Option<usize>,
    /// A sibling before it is an object.
    object_before: bool,
}

/// Whether an entry declares an object (the writer separates objects with blank lines) rather than
/// setting a property: a named entry, or a nameless object of the schema (`kpi`,
/// `formatStringDefinition = …`).
fn is_object(n: &Node) -> bool {
    n.name.is_some()
        || (matches!(n.value_kind, ValueKind::None | ValueKind::Expression)
            && (n.kind == "createorreplace"
                || kind_by_keyword(&n.kind).is_some_and(|k| k.name_key.is_none())))
}

/// Whether siblings of this entry's kind run without blank lines (`member`).
fn is_grouped(n: &Node) -> bool {
    kind_by_keyword(&n.kind).is_some_and(|k| k.style == Style::Grouped)
}

fn places(doc: &Document) -> Vec<Place> {
    let mut out = vec![Place::default(); doc.nodes.len()];
    let siblings = |ids: &[usize], depth: usize, compact: bool, out: &mut Vec<Place>| {
        let mut previous = None;
        let mut object_before = false;
        for &id in ids {
            if let Some(p) = out.get_mut(id) {
                *p = Place {
                    depth,
                    compact,
                    previous,
                    object_before,
                };
            }
            previous = Some(id);
            object_before |= doc.node(id).is_some_and(is_object);
        }
    };
    siblings(&doc.roots, 0, false, &mut out);
    // a parent comes before its children in the arena
    for (id, n) in doc.nodes.iter().enumerate() {
        let p = out.get(id).copied().unwrap_or_default();
        let compact = p.compact || (p.depth > 0 && !is_object(n));
        siblings(&n.children, p.depth.saturating_add(1), compact, &mut out);
    }
    out
}

/// Whether a blank line goes before entry `id`, as the writer puts them.
fn blank_before(doc: &Document, places: &[Place], parents: &[Option<usize>], id: usize) -> bool {
    let (Some(n), Some(p)) = (doc.node(id), places.get(id)) else {
        return false;
    };
    let previous = p.previous.and_then(|i| doc.node(i));
    if p.depth == 0 {
        // `ref` lines of one kind run together
        return previous.is_some_and(|x| !(n.is_ref && x.is_ref && x.kind == n.kind));
    }
    if p.compact {
        return false;
    }
    if !is_object(n) {
        return previous.is_some_and(is_object);
    }
    // a grouped object's first child object comes right below it
    let tight = parents
        .get(id)
        .copied()
        .flatten()
        .and_then(|i| doc.node(i))
        .is_some_and(is_grouped);
    if tight && !p.object_before {
        return false;
    }
    let grouped_run = is_grouped(n)
        && previous.is_some_and(|x| {
            x.kind == n.kind && !x.children.iter().any(|&c| doc.node(c).is_some_and(is_object))
        });
    !grouped_run
}

#[derive(Default)]
struct Out(Vec<String>);

impl Out {
    fn line(&mut self, level: usize, text: &str) {
        let mut l = "\t".repeat(level);
        l.push_str(text);
        self.0.push(l);
    }

    /// A blank line, unless one is already there or nothing is.
    fn blank(&mut self) {
        if self.0.last().is_some_and(|l| !l.is_empty()) {
            self.0.push(String::new());
        }
    }

    /// A `///` line at `level`, written as the writer writes a description's.
    fn description(&mut self, level: usize, line: &str) {
        let rest = line.trim_start().strip_prefix("///").unwrap_or_default();
        let text = rest.strip_prefix(' ').unwrap_or(rest);
        self.line(level, &format!("/// {text}"));
    }

    /// The `///` lines of a gap between entries that no entry takes: each run stays followed by a
    /// blank line, so that the next entry does not take it.
    fn orphans(&mut self, gap: &[&str], unit: usize) {
        let mut after_comment = false;
        for l in gap {
            if l.trim().is_empty() {
                if after_comment {
                    self.blank();
                }
                after_comment = false;
                continue;
            }
            if !after_comment {
                self.blank();
            }
            self.description(indent_level(l, unit).min(crate::parse::MAX_DEPTH), l);
            after_comment = true;
        }
    }

    /// `head = text`, as the writer's expressions are written, a fenced one staying fenced.
    /// `changed`: `text` is a new layout, which is fenced when the reader would otherwise trim it.
    fn expression(&mut self, level: usize, base: usize, head: &str, text: &str, form: Form, changed: bool) {
        let fenced_form = form != Form::Plain;
        if text.is_empty() {
            if fenced_form {
                self.line(level, &format!("{head} = {FENCE}"));
                self.line(base, FENCE);
            } else {
                self.line(level, &format!("{head} ="));
            }
            return;
        }
        let lines: Vec<&str> = text.split('\n').map(|l| l.trim_end_matches('\r')).collect();
        let needs = needs_fence(&lines);
        if let [one] = lines.as_slice() {
            if form == Form::InlineFence && !one.contains(FENCE) {
                self.line(level, &format!("{head} = {FENCE}{one}{FENCE}"));
                return;
            }
            if !fenced_form && !needs && !one.starts_with(FENCE) {
                self.line(level, &format!("{head} = {one}"));
                return;
            }
        }
        let fence = (fenced_form || (needs && changed)) && !closes_fence(&lines);
        if fence {
            self.line(level, &format!("{head} = {FENCE}"));
        } else {
            self.line(level, &format!("{head} ="));
        }
        for l in &lines {
            self.line(base, l);
        }
        if fence {
            self.line(base, FENCE);
        }
    }
}

/// Formats the TMDL document `text`; `file` names it in errors. `expression` is asked, for each
/// entry holding a non-empty expression, with the entry's 1-based line and the expression as read:
/// `Some` is its new layout, `None` keeps it. An error (the text does not parse, or the result
/// would not read back as the same entries) leaves nothing formatted.
pub fn format_document(
    file: &str,
    text: &str,
    expression: &mut dyn FnMut(usize, &str) -> Option<String>,
) -> Result<String, Error> {
    let original = parse(file, text)?;
    if original.nodes.is_empty() {
        return Ok(text.to_string());
    }
    let (bom, body) = match text.strip_prefix('\u{feff}') {
        Some(rest) => ("\u{feff}", rest),
        None => ("", text),
    };
    let lines: Vec<&str> = body.lines().collect();
    let unit = space_unit(&lines);
    let eol = if body.contains("\r\n") { "\r\n" } else { "\n" };
    let places = places(&original);
    let mut parents: Vec<Option<usize>> = vec![None; original.nodes.len()];
    for (id, n) in original.nodes.iter().enumerate() {
        for &c in &n.children {
            if let Some(p) = parents.get_mut(c) {
                *p = Some(id);
            }
        }
    }
    let fail = |line: usize, message: &str| Error::Syntax {
        file: file.to_string(),
        line,
        message: message.to_string(),
    };

    let mut out = Out::default();
    let mut replaced: Vec<Option<String>> = vec![None; original.nodes.len()];
    // the first line not written yet
    let mut at = 0usize;
    for (id, node) in original.nodes.iter().enumerate() {
        let entry = node.line.saturating_sub(1);
        let depth = places.get(id).map_or(0, |p| p.depth);
        // the gap above: blank lines, `///` lines no entry takes, then the entry's own
        let mut description = entry;
        while description > at
            && lines
                .get(description.saturating_sub(1))
                .is_some_and(|l| l.trim_start().starts_with("///"))
        {
            description = description.saturating_sub(1);
        }
        out.orphans(lines.get(at..description).unwrap_or_default(), unit);
        if blank_before(&original, &places, &parents, id) {
            out.blank();
        }
        for l in lines.get(description..entry).unwrap_or_default() {
            out.description(depth, l);
        }

        let Some(raw) = lines.get(entry) else {
            return Err(fail(node.line, "the entry's line was not found"));
        };
        let content = raw.trim_start().trim_end();
        let parsed = header(content).map_err(|m| fail(node.line, &m))?;
        let mut head = String::new();
        if parsed.is_ref
            && let Ok((word, _)) = identifier(content)
        {
            head.push_str(word);
            head.push(' ');
        }
        head.push_str(parsed.keyword);
        if let Some(name) = parsed.raw_name {
            head.push(' ');
            head.push_str(name);
        }
        at = entry.saturating_add(1);
        match parsed.rhs {
            Rhs::None => out.line(depth, &head),
            Rhs::Colon(v) => match v.trim() {
                "" => out.line(depth, &format!("{head}:")),
                v => out.line(depth, &format!("{head}: {v}")),
            },
            Rhs::Equals(v) => {
                let named = parsed.raw_name.is_some();
                let v = v.trim();
                let form = if v == FENCE {
                    let Some((_, next)) = fenced(&lines, at) else {
                        return Err(fail(node.line, "unterminated ``` expression"));
                    };
                    at = next;
                    Form::Fenced
                } else if v.strip_prefix(FENCE).is_some_and(|s| s.ends_with(FENCE)) {
                    Form::InlineFence
                } else {
                    let level = indent_level(raw, unit);
                    let base = expression_base(level, named, &node.kind);
                    let lenient = !named && is_nameless_object(&node.kind);
                    let (_, next) = indented(&lines, at, (level, base, lenient), unit, v);
                    at = next;
                    // the blank lines after the expression belong to the gap
                    while at > entry.saturating_add(1)
                        && lines
                            .get(at.saturating_sub(1))
                            .is_some_and(|l| l.trim().is_empty())
                    {
                        at = at.saturating_sub(1);
                    }
                    Form::Plain
                };
                let value = node.value.as_deref().unwrap_or_default();
                let new = (!value.is_empty())
                    .then(|| expression(node.line, value))
                    .flatten()
                    .filter(|n| n != value);
                out.expression(
                    depth,
                    expression_base(depth, named, &node.kind),
                    &head,
                    new.as_deref().unwrap_or(value),
                    form,
                    new.is_some(),
                );
                if let Some(slot) = replaced.get_mut(id) {
                    *slot = new;
                }
            }
        }
    }
    let rest = lines.get(at..).unwrap_or_default();
    if rest.iter().all(|l| l.trim().is_empty()) {
        // the writer ends a document with a blank line
        out.blank();
    } else {
        out.orphans(rest, unit);
    }
    let mut formatted = String::with_capacity(text.len().saturating_add(text.len() / 8));
    formatted.push_str(bom);
    formatted.push_str(&out.0.join(eol));
    formatted.push_str(eol);

    let read = parse(file, &formatted)?;
    if let Some(line) = first_difference(&original, &read, &replaced) {
        return Err(fail(
            line,
            "formatting would change what this entry says; nothing was formatted",
        ));
    }
    Ok(formatted)
}

/// The line of the first entry of `a` that `b` does not hold as it is (an expression may be its
/// new layout); `None` when both are the same tree.
fn first_difference(a: &Document, b: &Document, replaced: &[Option<String>]) -> Option<usize> {
    if a.nodes.len() != b.nodes.len() || a.roots != b.roots {
        return Some(1);
    }
    a.nodes
        .iter()
        .zip(&b.nodes)
        .zip(replaced)
        .find(|((x, y), new)| {
            let value = new.as_ref().or(x.value.as_ref());
            x.kind != y.kind
                || x.keyword != y.keyword
                || x.name != y.name
                || x.is_ref != y.is_ref
                || x.description != y.description
                || x.value_kind != y.value_kind
                || x.raw != y.raw
                || value != y.value.as_ref()
                || x.children != y.children
        })
        .map(|((x, _), _)| x.line)
}
