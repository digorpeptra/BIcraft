//! XML documents of G108 (2026-11-30): `Xml.Tables` and `Xml.Document`. The text is parsed by
//! `roxmltree` with no DTD (a document that declares one is refused, so no entity but the five
//! predefined ones and character references is ever expanded, and nothing external is read), a
//! cap on the number of nodes and, while the values are built, a cap on the nesting depth. The
//! shapes are BIcraft's reading of the public Power Query M reference, written in our words in
//! `docs/formats/data-sources.md` ("Added in G108"); none was compared with Desktop.

use std::collections::HashMap;

use roxmltree::{Node, NodeType, ParsingOptions};

use super::source::source_text;
use super::table::{col, make};
use super::{Builtin, arg, b, conv_err, opt_number};
use crate::m::eval::Interp;
use crate::m::value::{Column, Kind, MType, Res, Value, err, fatal};

pub(crate) static FUNCS: &[Builtin] = &[
    b("Xml.Tables", 1, 3, xml_tables),
    b("Xml.Document", 1, 2, xml_document),
];

/// How deeply elements may nest in the values built from a document.
pub(crate) const MAX_DEPTH: usize = 256;

/// The column of an element's own text in `Xml.Tables`.
const TEXT_COLUMN: &str = "Element:Text";

/// The prefix of attribute columns in `Xml.Tables`.
const ATTRIBUTE_PREFIX: &str = "Attribute:";

/// Parses the source and hands its root element to `build`.
fn with_document(
    interp: &mut Interp,
    source: &Value,
    encoding: Option<f64>,
    build: impl FnOnce(&mut Interp, Node) -> Res<Value>,
) -> Res<Value> {
    let text = source_text(interp, source, encoding)?;
    interp.tick((text.len() / 16) as u64)?;
    let nodes_limit = u32::try_from(interp.limits.max_rows.saturating_mul(16)).unwrap_or(u32::MAX);
    let opts = ParsingOptions {
        allow_dtd: false,
        nodes_limit,
        ..ParsingOptions::default()
    };
    let text = text.trim_start_matches('\u{feff}');
    if !bicraft_opc::xml_fits(text) {
        return fatal(crate::Error::LimitExceeded(
            "the XML document has too many attributes or namespaces".into(),
        ));
    }
    let doc = match roxmltree::Document::parse_with_options(text, opts) {
        Ok(d) => d,
        Err(roxmltree::Error::NodesLimitReached) => {
            return fatal(crate::Error::LimitExceeded(format!(
                "the XML document has more than {nodes_limit} nodes"
            )));
        }
        Err(e) => {
            return err(
                "DataFormat.Error",
                format!("We found an error while parsing the XML: {e}"),
            );
        }
    };
    build(interp, doc.root_element())
}

fn too_deep<T>() -> Res<T> {
    fatal(crate::Error::LimitExceeded(format!(
        "XML elements nest more than {MAX_DEPTH} deep"
    )))
}

/// An element's direct text (text and CDATA children joined); `None` when it is only whitespace.
fn own_text(n: Node) -> Option<String> {
    let s: String = n
        .children()
        .filter(|c| c.node_type() == NodeType::Text)
        .filter_map(|c| c.text())
        .collect();
    (!s.trim().is_empty()).then_some(s)
}

fn elements<'a, 'i>(n: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    n.children().filter(|c| c.is_element())
}

/// An element with neither attributes nor child elements.
fn is_leaf(n: Node) -> bool {
    n.attributes().len() == 0 && elements(n).next().is_none()
}

// ---------------------------------------------------------------------------------------------
// Xml.Tables
// ---------------------------------------------------------------------------------------------

/// `Xml.Tables(contents, options, encoding)`: a table of the root element (one row), as built by
/// [`elements_table`]. The options record is accepted; none of its fields changes the result.
fn xml_tables(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    match arg(a, 1) {
        Value::Null | Value::Record(_) => {}
        other => return conv_err(other, "Record"),
    }
    let encoding = opt_number(arg(a, 2))?;
    if arg(a, 0).is_null() {
        return Ok(Value::Null);
    }
    with_document(interp, arg(a, 0), encoding, |interp, root| {
        elements_table(interp, &[root], 0)
    })
}

/// Sibling elements of one name as a table, one row each: a column per child element name (in
/// the order the names first appear), then `Attribute:name` per attribute, then `Element:Text`
/// when an element has text of its own (or when all of them are plain text elements).
fn elements_table(interp: &mut Interp, els: &[Node], depth: usize) -> Res<Value> {
    if depth >= MAX_DEPTH {
        return too_deep();
    }
    let mut children: Vec<&str> = Vec::new();
    let mut attributes: Vec<&str> = Vec::new();
    let mut has_text = false;
    // the place of each name in `children` and in `attributes`
    let mut child_at: HashMap<&str, usize> = HashMap::new();
    let mut attribute_at: HashMap<&str, usize> = HashMap::new();
    for e in els {
        interp.tick(1)?;
        for c in elements(*e) {
            let name = c.tag_name().name();
            child_at.entry(name).or_insert_with(|| {
                children.push(name);
                children.len() - 1
            });
        }
        for at in e.attributes() {
            attribute_at.entry(at.name()).or_insert_with(|| {
                attributes.push(at.name());
                attributes.len() - 1
            });
        }
        has_text |= own_text(*e).is_some();
    }
    let text_column = has_text || els.iter().all(|e| is_leaf(*e));
    let mut columns: Vec<Column> = children.iter().map(|n| col(*n, MType::any())).collect();
    columns.extend(attributes.iter().map(|n| {
        col(
            format!("{ATTRIBUTE_PREFIX}{n}"),
            MType::prim(Kind::Text).nullable(),
        )
    }));
    if text_column {
        columns.push(col(TEXT_COLUMN, MType::prim(Kind::Text).nullable()));
    }
    let mut rows = Vec::with_capacity(els.len());
    for e in els {
        interp.tick(columns.len() as u64)?;
        let mut row = Vec::with_capacity(columns.len());
        let mut same: Vec<Vec<Node>> = vec![Vec::new(); children.len()];
        for c in elements(*e) {
            if let Some(group) = child_at.get(c.tag_name().name()).and_then(|i| same.get_mut(*i)) {
                group.push(c);
            }
        }
        for group in &same {
            row.push(cell(interp, group, depth)?);
        }
        let mut texts = vec![Value::Null; attributes.len()];
        // the first of two attributes of one local name
        for at in e.attributes().rev() {
            if let Some(slot) = attribute_at.get(at.name()).and_then(|i| texts.get_mut(*i)) {
                *slot = Value::text(at.value());
            }
        }
        row.append(&mut texts);
        if text_column {
            row.push(own_text(*e).map_or(Value::Null, Value::text));
        }
        rows.push(row);
        interp.check_rows(rows.len())?;
    }
    make(interp, columns, rows)
}

/// The cell of a child element name: null when absent, the text of one plain text element (null
/// when empty), else a table of the elements.
fn cell(interp: &mut Interp, same: &[Node], depth: usize) -> Res<Value> {
    match same {
        [] => Ok(Value::Null),
        [one] if is_leaf(*one) => Ok(own_text_or_blank(*one)),
        _ => elements_table(interp, same, depth + 1),
    }
}

/// A plain text element's text as written (whitespace kept), null when it has none.
fn own_text_or_blank(n: Node) -> Value {
    let s: String = n
        .children()
        .filter(|c| c.node_type() == NodeType::Text)
        .filter_map(|c| c.text())
        .collect();
    if s.is_empty() { Value::Null } else { Value::text(s) }
}

// ---------------------------------------------------------------------------------------------
// Xml.Document
// ---------------------------------------------------------------------------------------------

/// `Xml.Document(contents, encoding)`: the root element as a one-row table of
/// [`document_rows`]'s shape.
fn xml_document(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let encoding = opt_number(arg(a, 1))?;
    if arg(a, 0).is_null() {
        return Ok(Value::Null);
    }
    with_document(interp, arg(a, 0), encoding, |interp, root| {
        document_table(interp, &[root], 0)
    })
}

fn document_columns() -> Vec<Column> {
    vec![
        col("Name", MType::prim(Kind::Text).nullable()),
        col("Namespace", MType::prim(Kind::Text).nullable()),
        col("Value", MType::any()),
        col("Attributes", MType::any()),
    ]
}

/// Nodes as rows `Name`, `Namespace`, `Value`, `Attributes`. An element's `Value` is a table of
/// its child nodes when it has child elements, else its text; its `Attributes` a table `Name`,
/// `Namespace`, `Value`. Text between child elements (mixed content) is a row with only a
/// `Value`; text that is only whitespace there is left out.
fn document_table(interp: &mut Interp, nodes: &[Node], depth: usize) -> Res<Value> {
    if depth >= MAX_DEPTH {
        return too_deep();
    }
    let mut rows = Vec::with_capacity(nodes.len());
    for n in nodes {
        interp.tick(1)?;
        if n.is_element() {
            let value = if elements(*n).next().is_some() {
                let kids: Vec<Node> = n
                    .children()
                    .filter(|c| {
                        c.is_element()
                            || (c.node_type() == NodeType::Text
                                && c.text().is_some_and(|t| !t.trim().is_empty()))
                    })
                    .collect();
                document_table(interp, &kids, depth + 1)?
            } else {
                match own_text_or_blank(*n) {
                    Value::Null => Value::text(""),
                    v => v,
                }
            };
            let mut attrs = Vec::new();
            for at in n.attributes() {
                attrs.push(vec![
                    Value::text(at.name()),
                    Value::text(at.namespace().unwrap_or("")),
                    Value::text(at.value()),
                ]);
            }
            let attr_cols = vec![
                col("Name", MType::prim(Kind::Text)),
                col("Namespace", MType::prim(Kind::Text)),
                col("Value", MType::prim(Kind::Text)),
            ];
            rows.push(vec![
                Value::text(n.tag_name().name()),
                Value::text(n.tag_name().namespace().unwrap_or("")),
                value,
                make(interp, attr_cols, attrs)?,
            ]);
        } else if let Some(t) = n.text() {
            rows.push(vec![Value::Null, Value::Null, Value::text(t), Value::Null]);
        }
        interp.check_rows(rows.len())?;
    }
    make(interp, document_columns(), rows)
}
