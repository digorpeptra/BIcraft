//! A data-point selection in a bookmark: the container's `highlight` (public PBIR schema
//! `bookmark` 2.1.0, `VisualContainerState.highlight`, "Cross-highlights captured in the
//! bookmark"): `{selection: [SelectorsByColumn], filterExpressionMetadata}`, one entry per
//! selected point whose `dataMap` gives `DataRepetitionSelector`s `{scopeId: <expression>}` and
//! whose `metadata` lists the visual's measures (`Table.Measure`).
//!
//! The shape is the one Power BI Desktop 2.161.851.0 (Store) wrote on 2026-12-18 for our
//! synthetic report (docs/dev/interaction-oracle.md, "Selections over several tables", point 4;
//! `tests/desktop/interactions_g29.json`): a chart's point has one key per grouping column
//! (`Table.Column`), each scope that column's `Comparison`; a table row has one key, its first
//! column, whose scope is the left-nested `And` of every column's `Comparison`;
//! `filterExpressionMetadata` lists the columns (`expressions`) and, per point, its scopes and
//! values (`cachedValueItems`).
//!
//! A matrix's value cell and a scatter chart's point (Desktop 2.161.851.0, 2026-12-18,
//! docs/dev/interaction-oracle.md "Matrix cells, scatter points, bookmark options", corpus
//! `tests/desktop/highlights_g29.json`) take the chart's shape: one key per grouping column (a
//! cell's row and column members, a point's details and legend). A matrix cell's `metadata` names
//! only the measure of the cell clicked; a scatter point's every measure (X and Y). `valueMap`
//! holds each value as text: a number as its digits (`"1"`), a date in the general date pattern
//! (`"20/01/2024 00:00:00"` under Desktop's French UI; BIcraft writes the model's culture's).
//!
//! `bookmark.capture` writes the selection the session shows (the source visual's container);
//! applying a bookmark (`bookmark.apply`, a reader's bookmark) selects those points again in
//! that visual, from either form of scope. A selection BIcraft cannot read back (another
//! selector form, a column the visual no longer has) is left out.

use bicraft_locale::Locale;
use bicraft_model::DataType;
use bicraft_report::{FieldRef, Page, Visual};
use serde_json::{Map, Value, json};

use super::{Interactions, MAX_POINT_COLUMNS, MAX_POINTS, Pv, Selection, value_literal};

/// The `Comparison` scope of one grouping value.
fn comparison(x: &Pv) -> Value {
    json!({"Comparison": {
        "ComparisonKind": 0,
        "Left": {"Column": {"Expression": {"SourceRef": {"Entity": x.table}}, "Property": x.column}},
        "Right": {"Literal": {"Value": value_literal(&x.value, x.ty)}},
    }})
}

/// A grouping value as `valueMap` shows it: text, a number as its digits, a date in the general
/// date pattern of `loc` (Desktop wrote `1` as `"1"` and 2024-01-20 as `"20/01/2024 00:00:00"`
/// under its French UI).
fn value_text(x: &Pv, loc: &Locale) -> Value {
    match &x.value {
        Value::Number(n) => {
            let t = match n.as_i64() {
                Some(i) => i.to_string(),
                None => bicraft_locale::number::general(n.as_f64().unwrap_or(0.0), loc.decimal),
            };
            json!(t)
        }
        Value::String(s) if x.ty == DataType::DateTime => {
            match crate::preview::filters::parse_as_of(s)
                .ok()
                .and_then(bicraft_locale::datefmt::DateParts::from_serial)
            {
                Some(d) => json!(bicraft_locale::datefmt::format(&d, "G", loc)),
                None => json!(s),
            }
        }
        other => other.clone(),
    }
}

/// The `highlight` of visual `v` on page `page`: the session's data-point selection there,
/// `None` when the visual is not its source. `loc` formats the cached values.
pub(crate) fn capture(view: &Interactions, page: &str, v: &Visual, loc: &Locale) -> Option<Value> {
    // (a measure alone has no scope a bookmark could hold)
    let sel = view
        .selections
        .get(page)
        .filter(|s| s.visual == v.name && !s.points.is_empty())?;
    let is = |t: &str| {
        v.visual_type
            .as_deref()
            .is_some_and(|x| x.eq_ignore_ascii_case(t))
    };
    // a table's row is one scope over all its columns (Desktop's table rows)
    let one_scope = is("tableEx");
    // a matrix cell names the measure clicked, other points every measure of the visual
    let metadata: Vec<Value> = match sel.measure.as_ref().filter(|_| is("pivotTable")) {
        Some(m) => vec![json!(m)],
        None => v
            .fields
            .iter()
            .filter(|b| matches!(b.field, FieldRef::Measure { .. } | FieldRef::Aggregation { .. }))
            .filter_map(|b| bicraft_report::query::default_query_ref(&b.field))
            .map(Value::String)
            .collect(),
    };
    let mut expressions: Vec<Value> = Vec::new();
    let mut seen: Vec<usize> = Vec::new();
    let mut selection = Vec::new();
    let mut cached = Vec::new();
    for p in sel.points.iter().take(MAX_POINTS) {
        let mut cols: Vec<&Pv> = p.iter().collect();
        cols.sort_by_key(|x| x.c);
        for x in &cols {
            if !seen.contains(&x.c) {
                seen.push(x.c);
                expressions.push(json!({"Column": {"Expression": {"SourceRef": {"Entity": x.table}}, "Property": x.column}}));
            }
        }
        let mut map = Map::new();
        let mut identities = Vec::new();
        if one_scope {
            let mut scope: Option<Value> = None;
            for x in &cols {
                let c = comparison(x);
                scope = Some(match scope {
                    None => c,
                    Some(left) => json!({"And": {"Left": left, "Right": c}}),
                });
            }
            if let (Some(first), Some(scope)) = (cols.first(), scope) {
                identities.push(json!({"scopeId": scope}));
                map.insert(
                    format!("{}.{}", first.table, first.column),
                    json!([{"scopeId": scope}]),
                );
            }
        } else {
            for x in &cols {
                let scope = json!({"scopeId": comparison(x)});
                identities.push(scope.clone());
                map.insert(format!("{}.{}", x.table, x.column), json!([scope]));
            }
        }
        let values: Map<String, Value> = cols
            .iter()
            .enumerate()
            .map(|(i, x)| (i.to_string(), value_text(x, loc)))
            .collect();
        cached.push(json!({"identities": identities, "valueMap": values}));
        selection.push(json!({"dataMap": map, "metadata": metadata}));
    }
    (!selection.is_empty()).then(|| {
        json!({"selection": selection, "filterExpressionMetadata": {
            "expressions": expressions, "cachedValueItems": cached}})
    })
}

/// The `Comparison`s of a scope: itself, or every leaf of an `And` of them (a table row's
/// scope), at most [`MAX_POINT_COLUMNS`].
fn comparisons(scope: &Value) -> Vec<&Value> {
    let mut out = Vec::new();
    let mut stack = vec![scope];
    while let Some(s) = stack.pop() {
        if out.len() >= MAX_POINT_COLUMNS || stack.len() > MAX_POINT_COLUMNS {
            break;
        }
        if let Some(c) = s.get("Comparison") {
            out.push(c);
        } else if let Some(and) = s.get("And") {
            // right first, so the left (first) column comes out first
            stack.extend(and.get("Right"));
            stack.extend(and.get("Left"));
        }
    }
    out
}

/// A literal's value and the type it is written in (`'text'`, `12L`, `1.5D`, `2M`,
/// `datetime'2024-01-31T00:00:00'`, `true`, `null`).
fn read_literal(s: &str) -> Option<(Value, DataType)> {
    let s = s.trim();
    if s == "null" {
        return Some((Value::Null, DataType::Unknown));
    }
    if s == "true" || s == "false" {
        return Some((Value::Bool(s == "true"), DataType::Boolean));
    }
    if let Some(d) = s.strip_prefix("datetime'").and_then(|x| x.strip_suffix('\'')) {
        return Some((json!(d), DataType::DateTime));
    }
    if let Some(t) = s.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')) {
        return Some((json!(t.replace("''", "'")), DataType::String));
    }
    let (num, ty) = match s.chars().last()? {
        'L' => (s.get(..s.len() - 1)?, DataType::Int64),
        'D' => (s.get(..s.len() - 1)?, DataType::Double),
        'M' => (s.get(..s.len() - 1)?, DataType::Decimal),
        _ => (s, DataType::Double),
    };
    if ty == DataType::Int64
        && let Ok(i) = num.parse::<i64>()
    {
        return Some((json!(i), ty));
    }
    let x: f64 = num.parse().ok().filter(|x: &f64| x.is_finite())?;
    // a whole number keeps its integer form, as the data rows hold it
    let v = if x.fract() == 0.0 && x.abs() < 9.0e15 {
        json!(x as i64)
    } else {
        json!(x)
    };
    Some((v, ty))
}

/// The points a container's `highlight` selects in visual `v` (by its fields' columns).
fn points_of(v: &Visual, highlight: &Value) -> Vec<Vec<Pv>> {
    let mut out: Vec<Vec<Pv>> = Vec::new();
    let Some(list) = highlight.get("selection").and_then(Value::as_array) else {
        return out;
    };
    for entry in list.iter().take(MAX_POINTS) {
        let Some(map) = entry.get("dataMap").and_then(Value::as_object) else {
            continue;
        };
        let mut point: Vec<Pv> = Vec::new();
        let scopes = map.values().take(MAX_POINT_COLUMNS).filter_map(|sel| {
            sel.as_array()
                .and_then(|l| l.first())
                .and_then(|x| x.get("scopeId"))
        });
        for cmp in scopes.flat_map(comparisons) {
            let col = cmp.pointer("/Left/Column");
            let table = col
                .and_then(|c| c.pointer("/Expression/SourceRef/Entity"))
                .and_then(Value::as_str);
            let column = col.and_then(|c| c.get("Property")).and_then(Value::as_str);
            let lit = cmp.pointer("/Right/Literal/Value").and_then(Value::as_str);
            let (Some(table), Some(column), Some((value, ty))) = (table, column, lit.and_then(read_literal))
            else {
                continue;
            };
            let Some(c) = v.fields.iter().position(|b| {
                matches!(&b.field, FieldRef::Column { table: t, column: k }
                    if t.eq_ignore_ascii_case(table) && k.eq_ignore_ascii_case(column))
            }) else {
                continue;
            };
            if point.iter().any(|x| x.c == c) {
                continue;
            }
            point.push(Pv {
                c,
                table: table.to_string(),
                column: column.to_string(),
                ty,
                value,
            });
        }
        if !point.is_empty() {
            out.push(point);
        }
    }
    out
}

/// The measure a matrix cell's selection names: its entries' one `metadata` measure when it is
/// one of the matrix's (a chart's or a table's `metadata` lists all of them).
fn cell_measure(v: &Visual, highlight: &Value) -> Option<String> {
    if !v
        .visual_type
        .as_deref()
        .is_some_and(|t| t.eq_ignore_ascii_case("pivotTable"))
    {
        return None;
    }
    let m = highlight
        .pointer("/selection/0/metadata")
        .and_then(Value::as_array)
        .filter(|a| a.len() == 1)
        .and_then(|a| a.first())
        .and_then(Value::as_str)?;
    v.fields
        .iter()
        .filter(|b| matches!(b.field, FieldRef::Measure { .. } | FieldRef::Aggregation { .. }))
        .filter_map(|b| bicraft_report::query::default_query_ref(&b.field))
        .find(|q| q.eq_ignore_ascii_case(m))
}

/// Restores the data-point selection a bookmark's section holds for `page` (the first container
/// of `visuals` with a readable `highlight`); without one the page has no selection. True when
/// a selection was restored.
pub(crate) fn restore<'a>(
    view: &mut Interactions,
    page: &Page,
    containers: Option<&Map<String, Value>>,
    visuals: impl Iterator<Item = &'a Visual>,
) -> bool {
    view.selections.remove(&page.name);
    let Some(containers) = containers else {
        return false;
    };
    for v in visuals {
        let Some(h) = containers.get(&v.name).and_then(|c| c.get("highlight")) else {
            continue;
        };
        let points = points_of(v, h);
        if !points.is_empty() {
            view.selections.insert(
                page.name.clone(),
                Selection {
                    visual: v.name.clone(),
                    points,
                    measure: cell_measure(v, h),
                    marks: Vec::new(),
                    parts: Vec::new(),
                },
            );
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals_read_back() {
        assert_eq!(
            read_literal("'O''Brien'"),
            Some((json!("O'Brien"), DataType::String))
        );
        assert_eq!(read_literal("12L"), Some((json!(12), DataType::Int64)));
        assert_eq!(read_literal("1.5D"), Some((json!(1.5), DataType::Double)));
        assert_eq!(read_literal("3D"), Some((json!(3), DataType::Double)));
        assert_eq!(
            read_literal("datetime'2024-01-31T00:00:00'"),
            Some((json!("2024-01-31T00:00:00"), DataType::DateTime))
        );
        assert_eq!(read_literal("true"), Some((json!(true), DataType::Boolean)));
        assert_eq!(read_literal("x"), None);
        assert_eq!(read_literal(""), None);
    }
}
