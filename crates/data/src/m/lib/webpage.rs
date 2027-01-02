//! Web pages of G69 (2026-12-01): `Web.Page` and `Html.Table`, over BIcraft's HTML reader
//! ([`crate::html`]). The shapes are BIcraft's reading of the public Power Query M reference,
//! written in our words in `docs/formats/data-sources.md`, row "Web pages"; none was compared with
//! Desktop.

use std::rc::Rc;

use super::misc::binary;
use super::source::source_text;
use super::table::{col, make};
use super::{Builtin, arg, conv_err, items, record, text};
use crate::html::{self, Document, Kind as NodeKind, Selector};
use crate::m::eval::Interp;
use crate::m::value::{Column, Kind, MType, Res, Value, expr_err, fatal};

pub(crate) static FUNCS: &[Builtin] = &[
    super::b("Web.Page", 1, 1, web_page),
    super::b("Html.Table", 2, 3, html_table),
];

/// Most work units one call may spend reading a page (texts, tables, selector matches); each
/// is also an evaluation step.
const WORK: u64 = 200_000_000;

fn limits(interp: &Interp) -> html::Limits {
    let d = html::Limits::default();
    html::Limits {
        max_nodes: d
            .max_nodes
            .min(interp.limits.max_rows.saturating_mul(16))
            .max(1024),
        max_depth: d.max_depth,
        max_cells: d.max_cells,
        max_columns: interp.limits.max_columns,
        max_text: interp.limits.max_cell_bytes,
    }
}

fn failed<T>(e: html::Error) -> Res<T> {
    match e {
        html::Error::Selector(m) => expr_err(format!("Html.Table: {m}")),
        other => fatal(crate::Error::LimitExceeded(other.to_string())),
    }
}

/// The code page of a page's bytes, when they are not UTF-8: the one a `<meta>` element near the
/// start names (`charset=…`, the HTML standard's first 1024 bytes), else Windows-1252, the
/// standard's fallback for most languages. A byte order mark wins over it ([`source_text`]).
fn charset(bytes: &[u8]) -> Option<f64> {
    let head = bytes.get(..bytes.len().min(1024)).unwrap_or(bytes);
    let head = String::from_utf8_lossy(head).to_ascii_lowercase();
    let named = head.split("<meta").skip(1).find_map(|tag| {
        let tag = tag.split('>').next().unwrap_or(tag);
        let (_, v) = tag.split_once("charset")?;
        let v = v.trim_start().strip_prefix('=')?.trim_start();
        let v = v.trim_start_matches(['"', '\'']);
        let end = v
            .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.')))
            .unwrap_or(v.len());
        crate::codepage::of_charset(v.get(..end)?)
    });
    match named {
        Some(65001) => None,
        Some(page) => Some(page as f64),
        None => std::str::from_utf8(bytes).is_err().then_some(1252.0),
    }
}

/// Parses the page and runs `read` with a work budget, charged to the evaluation afterwards.
fn with_page(
    interp: &mut Interp,
    source: &Value,
    read: impl FnOnce(&mut Interp, &Document, &html::Limits, &mut u64) -> Res<Value>,
) -> Res<Value> {
    let encoding = match source {
        Value::Binary(_) => charset(&binary(source)?),
        _ => None,
    };
    let page = source_text(interp, source, encoding)?;
    interp.tick((page.len() / 16) as u64)?;
    let lim = limits(interp);
    let doc = match html::parse(&page, &lim) {
        Ok(d) => d,
        Err(e) => return failed(e),
    };
    drop(page);
    interp.tick(doc.nodes.len() as u64)?;
    let mut budget = WORK;
    let out = read(interp, &doc, &lim, &mut budget);
    interp.tick(WORK.saturating_sub(budget))?;
    out
}

fn opt(v: Option<impl Into<Rc<str>>>) -> Value {
    v.map_or(Value::Null, |s| Value::text(s))
}

// ---------------------------------------------------------------------------------------------
// Web.Page
// ---------------------------------------------------------------------------------------------

/// `Web.Page(html)`: one row per table of the page (`Caption`, `Source` "Table", `ClassName`,
/// `Id`, `Data`), then a row `Document` whose `Data` is the whole page as a tree.
fn web_page(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    if arg(a, 0).is_null() {
        return Ok(Value::Null);
    }
    with_page(interp, arg(a, 0), |interp, doc, lim, budget| {
        let mut rows = Vec::new();
        for node in doc.table_nodes() {
            interp.tick(1)?;
            let t = match doc.table(node, lim, budget) {
                Ok(t) => t,
                Err(e) => return failed(e),
            };
            let columns: Vec<Column> = t.columns.iter().map(|n| col(n.as_str(), MType::any())).collect();
            let data: Vec<Vec<Value>> = t
                .rows
                .into_iter()
                .map(|r| {
                    r.into_iter()
                        .map(|c| c.map_or(Value::Null, Value::Text))
                        .collect()
                })
                .collect();
            interp.tick(data.len() as u64)?;
            let data = make(interp, columns, data)?;
            rows.push(vec![
                opt(t.caption),
                Value::text("Table"),
                opt(t.class),
                opt(t.id),
                data,
            ]);
            interp.check_rows(rows.len())?;
        }
        rows.push(vec![
            Value::text("Document"),
            Value::text("Document"),
            Value::Null,
            Value::Null,
            tree(interp, doc, 0, 0)?,
        ]);
        let text_col = |n: &str| col(n, MType::prim(Kind::Text).nullable());
        make(
            interp,
            vec![
                text_col("Caption"),
                text_col("Source"),
                text_col("ClassName"),
                text_col("Id"),
                col("Data", MType::prim(Kind::Table)),
            ],
            rows,
        )
    })
}

/// The children of a node as rows `Kind`, `Name`, `Children`, `Text`: an element's attributes
/// (`Attribute`, its name, its value), then its elements (`Element`, the upper-case name, their
/// own children) and texts (`Text`, the text; text that is only white space is left out).
fn tree(interp: &mut Interp, doc: &Document, node: usize, depth: usize) -> Res<Value> {
    if depth > html::Limits::default().max_depth + 1 {
        return fatal(crate::Error::LimitExceeded("HTML elements nest too deep".into()));
    }
    let mut rows = Vec::new();
    let Some(n) = doc.nodes.get(node) else {
        return expr_err("Web.Page: a node of the page is missing");
    };
    if let NodeKind::Element { attrs, .. } = &n.kind {
        for (name, value) in attrs {
            rows.push(vec![
                Value::text("Attribute"),
                Value::text(name.as_str()),
                Value::Null,
                Value::text(value.as_str()),
            ]);
        }
    }
    for &c in &n.children {
        interp.tick(1)?;
        match doc.nodes.get(c).map(|x| &x.kind) {
            Some(NodeKind::Element { name, .. }) => rows.push(vec![
                Value::text("Element"),
                Value::text(name.to_ascii_uppercase()),
                tree(interp, doc, c, depth + 1)?,
                Value::Null,
            ]),
            Some(NodeKind::Text(t)) if !t.trim().is_empty() => rows.push(vec![
                Value::text("Text"),
                Value::Null,
                Value::Null,
                Value::text(t.as_str()),
            ]),
            _ => {}
        }
        interp.check_rows(rows.len())?;
    }
    let text_col = |n: &str| col(n, MType::prim(Kind::Text).nullable());
    make(
        interp,
        vec![
            text_col("Kind"),
            text_col("Name"),
            col("Children", MType::prim(Kind::Table).nullable()),
            text_col("Text"),
        ],
        rows,
    )
}

// ---------------------------------------------------------------------------------------------
// Html.Table
// ---------------------------------------------------------------------------------------------

/// One column of `Html.Table`: its name, selector and optional transform.
struct Pick {
    name: Rc<str>,
    selector: Selector,
    transform: Option<Value>,
}

fn picks(v: &Value) -> Res<Vec<Pick>> {
    let mut out = Vec::new();
    for p in items(v)? {
        let parts = items(&p)?;
        let (Some(name), Some(sel)) = (parts.first(), parts.get(1)) else {
            return expr_err(
                "Html.Table: each column is a list {name, selector} or {name, selector, transform}",
            );
        };
        if parts.len() > 3 {
            return expr_err(
                "Html.Table: each column is a list {name, selector} or {name, selector, transform}",
            );
        }
        let selector = match Selector::parse(text(sel)?) {
            Ok(s) => s,
            Err(e) => return failed(e),
        };
        let transform = match parts.get(2) {
            None | Some(Value::Null) => None,
            Some(f @ Value::Function(_)) => Some(f.clone()),
            Some(other) => return conv_err(other, "Function"),
        };
        out.push(Pick {
            name: Rc::from(text(name)?),
            selector,
            transform,
        });
    }
    Ok(out)
}

/// The value of a matched element: its text, or what the column's transform makes of the
/// record `[TextContent, Attributes]`.
fn cell(
    interp: &mut Interp,
    doc: &Document,
    el: usize,
    p: &Pick,
    lim: &html::Limits,
    budget: &mut u64,
) -> Res<Value> {
    let content = match doc.text(el, lim.max_text, budget) {
        Ok(t) => t,
        Err(e) => return failed(e),
    };
    let Some(f) = &p.transform else {
        return Ok(Value::text(content));
    };
    let attrs: Vec<(&str, Value)> = match doc.nodes.get(el).map(|n| &n.kind) {
        Some(NodeKind::Element { attrs, .. }) => attrs
            .iter()
            .map(|(n, v)| (n.as_str(), Value::text(v.as_str())))
            .collect(),
        _ => Vec::new(),
    };
    let element = Value::record(vec![
        ("TextContent", Value::text(content)),
        ("Attributes", Value::record(attrs)),
    ]);
    Value::store(interp.call(f, vec![element]))
}

/// `Html.Table(html, columnNameSelectorPairs, options)`: a column per pair. With the option
/// `RowSelector`, a row per element it matches, each column holding its first match from that
/// element up to the next row's; without it, a column's matches over the page fill its rows in
/// order (shorter columns end with nulls).
fn html_table(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let picks = picks(arg(a, 1))?;
    let row_selector = match arg(a, 2) {
        Value::Null => None,
        v => match record(v)?.get("RowSelector") {
            None | Some(Value::Null) => None,
            Some(s) => match Selector::parse(text(s)?) {
                Ok(s) => Some(s),
                Err(e) => return failed(e),
            },
        },
    };
    if arg(a, 0).is_null() {
        return Ok(Value::Null);
    }
    with_page(interp, arg(a, 0), |interp, doc, lim, budget| {
        let mut matches = Vec::with_capacity(picks.len());
        for p in &picks {
            match doc.select(0, &p.selector, budget) {
                Ok(m) => matches.push(m),
                Err(e) => return failed(e),
            }
        }
        let mut rows: Vec<Vec<Value>> = Vec::new();
        match &row_selector {
            Some(rs) => {
                let starts = match doc.select(0, rs, budget) {
                    Ok(m) => m,
                    Err(e) => return failed(e),
                };
                for (k, &start) in starts.iter().enumerate() {
                    interp.check_rows(k + 1)?;
                    let end = starts.get(k + 1).copied().unwrap_or(usize::MAX);
                    let mut row = Vec::with_capacity(picks.len());
                    for (p, m) in picks.iter().zip(&matches) {
                        let at = m.partition_point(|&e| e < start);
                        row.push(match m.get(at) {
                            Some(&e) if e < end => cell(interp, doc, e, p, lim, budget)?,
                            _ => Value::Null,
                        });
                    }
                    rows.push(row);
                }
            }
            None => {
                let n = matches.iter().map(Vec::len).max().unwrap_or(0);
                interp.check_rows(n)?;
                for k in 0..n {
                    let mut row = Vec::with_capacity(picks.len());
                    for (p, m) in picks.iter().zip(&matches) {
                        row.push(match m.get(k) {
                            Some(&e) => cell(interp, doc, e, p, lim, budget)?,
                            None => Value::Null,
                        });
                    }
                    rows.push(row);
                }
            }
        }
        let columns = picks
            .iter()
            .map(|p| col(Rc::clone(&p.name), MType::any()))
            .collect();
        make(interp, columns, rows)
    })
}
