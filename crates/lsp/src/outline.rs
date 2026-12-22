//! The outline of a document (the protocol's document symbols): the tables with their columns,
//! measures, hierarchies and partitions, the shared expressions, functions and roles of a TMDL
//! file, as the TMDL reader reads its entries; the queries of a `.m` section document and the
//! steps of its `let`s; the `DEFINE` items of a `.dax` query. Each has the range of its whole
//! definition and the range of its name or declaration line.
//! Role: describe dax-expression m-expression tmdl (cli)

use bicraft_dax::ast::Define;
use serde_json::{Value, json};

use crate::features::{Doc, Lang, is_query};
use crate::position::{self, Pos, range};

/// The protocol's symbol kinds used here.
const MODULE: u32 = 2;
const NAMESPACE: u32 = 3;
const CLASS: u32 = 5;
const FIELD: u32 = 8;
const FUNCTION: u32 = 12;
const VARIABLE: u32 = 13;
const OBJECT: u32 = 19;

/// The kinds of TMDL entry listed, with their symbol kind.
const TMDL_KINDS: &[(&str, u32)] = &[
    ("table", CLASS),
    ("column", FIELD),
    ("measure", FUNCTION),
    ("hierarchy", NAMESPACE),
    ("partition", MODULE),
    ("expression", VARIABLE),
    ("function", FUNCTION),
    ("role", OBJECT),
];

fn symbol(
    name: &str,
    detail: &str,
    kind: u32,
    whole: (Pos, Pos),
    name_at: (Pos, Pos),
    children: Vec<Value>,
) -> Value {
    let mut s = json!({
        "name": if name.is_empty() { "(unnamed)" } else { name },
        "detail": detail,
        "kind": kind,
        "range": range(whole.0, whole.1),
        "selectionRange": range(name_at.0, name_at.1),
    });
    if let (false, Some(o)) = (children.is_empty(), s.as_object_mut()) {
        o.insert("children".into(), Value::Array(children));
    }
    s
}

/// The document symbols of a document.
pub fn symbols(doc: &Doc) -> Vec<Value> {
    match doc.lang {
        Lang::Tmdl => tmdl(doc.text, doc.file.unwrap_or("document.tmdl")),
        Lang::M => bicraft_mlang::outline(doc.text)
            .into_iter()
            .map(|n| {
                let at = (
                    position::position(doc.text, n.range.start),
                    position::position(doc.text, n.range.end),
                );
                let (detail, kind) = if n.member {
                    ("query", MODULE)
                } else {
                    ("step", VARIABLE)
                };
                symbol(&n.name, detail, kind, at, at, Vec::new())
            })
            .collect(),
        Lang::Dax => dax(doc.text),
        Lang::Bim => Vec::new(),
    }
}

/// The `DEFINE` items of a DAX query.
fn dax(text: &str) -> Vec<Value> {
    if !is_query(text) {
        return Vec::new();
    }
    let (Some(q), _) = bicraft_dax::parse_query(text) else {
        return Vec::new();
    };
    let at = |s: bicraft_dax::Span| (position::position(text, s.start), position::position(text, s.end));
    q.defines
        .iter()
        .map(|d| {
            let (name, name_span, kind) = match d {
                Define::Measure {
                    table,
                    name,
                    name_span,
                    ..
                } => (
                    format!(
                        "{}{}",
                        bicraft_daxlang::quote_table(table),
                        bicraft_daxlang::bracket(name)
                    ),
                    *name_span,
                    FUNCTION,
                ),
                Define::Column {
                    table,
                    name,
                    name_span,
                    ..
                } => (
                    format!(
                        "{}{}",
                        bicraft_daxlang::quote_table(table),
                        bicraft_daxlang::bracket(name)
                    ),
                    *name_span,
                    FIELD,
                ),
                Define::Var { name, name_span, .. } => (name.clone(), *name_span, VARIABLE),
                Define::Table { name, name_span, .. } => (name.clone(), *name_span, CLASS),
                Define::Function { name, name_span, .. } => (name.clone(), *name_span, FUNCTION),
            };
            symbol(&name, d.kind(), kind, at(d.span()), at(name_span), Vec::new())
        })
        .collect()
}

/// The entries of a TMDL file, nested as in the file; none when it does not parse.
fn tmdl(text: &str, file: &str) -> Vec<Value> {
    let Ok(doc) = bicraft_tmdl::parse(file, text) else {
        return Vec::new();
    };
    let end_of = |id: usize| last_line(&doc, text, id);
    fn walk(
        doc: &bicraft_tmdl::Document,
        ids: &[usize],
        text: &str,
        end_of: &dyn Fn(usize) -> usize,
        depth: usize,
    ) -> Vec<Value> {
        let mut out = Vec::new();
        if depth > 16 {
            return out;
        }
        for &id in ids {
            let Some(n) = doc.node(id) else { continue };
            let Some(&(_, kind)) = TMDL_KINDS.iter().find(|(k, _)| *k == n.kind) else {
                continue;
            };
            if n.is_ref {
                continue;
            }
            let line = n.line.saturating_sub(1);
            let lead = position::line_text(text, line)
                .chars()
                .take_while(|c| c.is_whitespace())
                .count();
            let decl = (
                position::char_in_line(text, line, lead),
                position::line_end(text, line),
            );
            let last = end_of(id).saturating_sub(1).max(line);
            let whole = (Pos { line, character: 0 }, position::line_end(text, last));
            let children = walk(doc, &n.children, text, end_of, depth.saturating_add(1));
            let name = n.name.as_deref().unwrap_or(&n.keyword);
            out.push(symbol(name, &n.keyword, kind, whole, decl, children));
        }
        out
    }
    walk(&doc, &doc.roots, text, &end_of, 0)
}

/// The 1-based last line of TMDL entry `id` of `doc` (parsed from `text`): the line before the
/// next entry that is not inside it, blank and description lines left out.
pub fn last_line(doc: &bicraft_tmdl::Document, text: &str, id: usize) -> usize {
    let mut last = id;
    while let Some(&c) = doc.node(last).and_then(|n| n.children.last()) {
        last = c;
    }
    let mut end = doc
        .node(last.saturating_add(1))
        .map_or(text.split('\n').count(), |n| n.line.saturating_sub(1));
    let start = doc.node(id).map_or(1, |n| n.line);
    while end > start {
        let l = position::line_text(text, end.saturating_sub(1)).trim();
        if l.is_empty() || l.starts_with("///") {
            end = end.saturating_sub(1);
        } else {
            break;
        }
    }
    end
}
