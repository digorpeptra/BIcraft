//! `query.check`: runs a Power Query (M) query, or the query up to one of its steps, as
//! `query.preview` does, and compares its output with an expected shape: the columns (names,
//! types, order), row-count bounds, the values of chosen cells and no error cells. It returns
//! every difference, so an agent can test the M it wrote and a test suite can keep a query from
//! drifting (docs/mcp.md "Query checks"). Nothing is loaded or changed.

use serde_json::{Map, Value, json};

use crate::Session;
use crate::params::{allow, opt_bool};

/// Rows read when neither `limit` nor the row bounds ask for more.
const DEFAULT_LIMIT: u64 = 10_000;
/// Most rows read.
const MAX_LIMIT: u64 = 100_000;
/// Most expected columns, expected rows, and cells of one expected row.
const MAX_COLUMNS: usize = 10_000;
const MAX_ROWS: usize = 1_000;
const MAX_CELLS: usize = 1_000;
/// Longest expected column name or type, in bytes.
const MAX_NAME: usize = 4_096;

/// One expected column: its name and, optionally, its type.
struct Col {
    name: String,
    ty: Option<String>,
}

/// One expected row: its 0-based index and the expected value of some of its cells.
struct Row {
    index: usize,
    values: Vec<(String, Value)>,
}

fn bound(p: &Value, key: &str) -> Result<Option<u64>, String> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .filter(|n| *n <= MAX_LIMIT)
            .map(Some)
            .ok_or_else(|| format!("`{key}` must be a whole number from 0 to {MAX_LIMIT}")),
    }
}

fn name_of(v: &Value, what: &str) -> Result<String, String> {
    match v.as_str() {
        Some(s) if !s.is_empty() && s.len() <= MAX_NAME => Ok(s.to_string()),
        _ => Err(format!(
            "{what} must be a non-empty string of at most {MAX_NAME} bytes"
        )),
    }
}

fn columns_param(p: &Value) -> Result<Option<Vec<Col>>, String> {
    let list = match p.get("columns") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Array(a)) if a.len() <= MAX_COLUMNS => a,
        Some(_) => {
            return Err(format!(
                "`columns` must be a list of at most {MAX_COLUMNS} names or {{name, type?}}"
            ));
        }
    };
    let mut out: Vec<Col> = Vec::with_capacity(list.len());
    for (i, c) in list.iter().enumerate() {
        let at = |e: String| format!("columns[{i}]: {e}");
        let col = match c {
            Value::String(_) => Col {
                name: name_of(c, "the name").map_err(at)?,
                ty: None,
            },
            Value::Object(o) => {
                allow(c, &["name", "type"]).map_err(at)?;
                let name = name_of(o.get("name").unwrap_or(&Value::Null), "`name`").map_err(at)?;
                let ty = match o.get("type") {
                    None | Some(Value::Null) => None,
                    Some(t) => Some(name_of(t, "`type`").map_err(at)?),
                };
                Col { name, ty }
            }
            _ => return Err(at("a column is a name or {name, type?}".into())),
        };
        if out.iter().any(|x| x.name == col.name) {
            return Err(at(format!("column `{}` is listed twice", col.name)));
        }
        out.push(col);
    }
    Ok(Some(out))
}

fn rows_param(p: &Value, limit: u64) -> Result<Vec<Row>, String> {
    let list = match p.get("rows") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(a)) if a.len() <= MAX_ROWS => a,
        Some(_) => {
            return Err(format!(
                "`rows` must be a list of at most {MAX_ROWS} {{index, values}}"
            ));
        }
    };
    let mut out = Vec::with_capacity(list.len());
    for (i, r) in list.iter().enumerate() {
        let at = |e: String| format!("rows[{i}]: {e}");
        if !r.is_object() {
            return Err(at("a row is {index, values: {column: value}}".into()));
        }
        allow(r, &["index", "values"]).map_err(at)?;
        let index = r
            .get("index")
            .and_then(Value::as_u64)
            .filter(|n| *n < limit)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| {
                at(format!(
                    "`index` must be a whole number below the rows read ({limit}; raise `limit`)"
                ))
            })?;
        let values = match r.get("values") {
            Some(Value::Object(o)) if !o.is_empty() && o.len() <= MAX_CELLS => o,
            _ => {
                return Err(at(format!(
                    "`values` must be an object of 1 to {MAX_CELLS} column: value"
                )));
            }
        };
        let mut cells = Vec::with_capacity(values.len());
        for (k, v) in values {
            if k.is_empty() || k.len() > MAX_NAME {
                return Err(at("a column name in `values` is empty or too long".into()));
            }
            cells.push((k.clone(), v.clone()));
        }
        out.push(Row { index, values: cells });
    }
    Ok(out)
}

/// The column type an expected `type` names, as `query.preview` gives `data_type` (M and
/// Desktop names accepted too).
fn type_key(t: &str) -> String {
    let t = t.trim().to_ascii_lowercase();
    match t.as_str() {
        "text" | "type text" => "string",
        "whole" | "whole number" | "integer" | "int64.type" => "int64",
        "number" | "decimal number" | "type number" => "double",
        "currency" | "fixed decimal number" | "currency.type" => "decimal",
        "logical" | "bool" | "true/false" | "type logical" => "boolean",
        other => return other.to_string(),
    }
    .to_string()
}

/// Whether a cell's value (as `query.preview` shows it) is the expected one: the same JSON, with
/// numbers equal within a relative 1e-9 (12 and 12.0 are equal).
fn same(expected: &Value, actual: &Value) -> bool {
    match (expected.as_f64(), actual.as_f64()) {
        (Some(e), Some(a)) => e == a || (e - a).abs() <= 1e-9 * e.abs().max(a.abs()),
        _ => expected == actual,
    }
}

fn diff(kind: &str, location: Value, expected: Value, actual: Value) -> Value {
    json!({"kind": kind, "location": location, "expected": expected, "actual": actual})
}

/// `query.check {explain: true}` of a query that fails with an M error: not ok, with one
/// difference `error` (actual: the error as the call would fail with it; context: where it
/// starts, `m_error_context`, or null) and no rows.
fn failed_answer(s: &Session, p: &Value, f: crate::query_preview::Failed) -> Result<Value, String> {
    let (kind, name, _) = crate::query_preview::source(s, p)?;
    let step = crate::params::opt_str(p, "step")?;
    let mut location = json!({"step": f.context.as_ref().and_then(|c| c.get("step")).cloned()});
    for key in ["row", "column"] {
        if let Some(v) = f.context.as_ref().and_then(|c| c.get(key)) {
            location[key] = v.clone();
        }
    }
    let mut d = diff("error", location, Value::Null, json!(f.message));
    d["context"] = f.context.unwrap_or(Value::Null);
    Ok(json!({
        "name": name,
        "step": step,
        "source": kind,
        "ok": false,
        "differences": [d],
        "columns": [],
        "rows_read": 0,
        "truncated": false,
        "connectors": crate::refresh::string_list(p, "allow_connectors")?.unwrap_or_default(),
    }))
}

/// `query.check`; see the module docs.
pub(crate) fn query_check(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "name",
            "partition",
            "expression",
            "step",
            "queries",
            "data_root",
            "allow_connectors",
            "timeout_ms",
            "limit",
            "columns",
            "ordered",
            "min_rows",
            "max_rows",
            "rows",
            "no_errors",
            "explain",
        ],
    )?;
    let min_rows = bound(p, "min_rows")?;
    let max_rows = bound(p, "max_rows")?;
    if let (Some(lo), Some(hi)) = (min_rows, max_rows)
        && lo > hi
    {
        return Err("`min_rows` is above `max_rows`".into());
    }
    let needed = min_rows.max(max_rows).unwrap_or(0);
    let limit = match p.get("limit") {
        None | Some(Value::Null) => DEFAULT_LIMIT.max(needed),
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=MAX_LIMIT).contains(n))
            .ok_or_else(|| format!("`limit` must be a whole number from 1 to {MAX_LIMIT}"))?,
    };
    // the bounds are decided from the rows read and one more: never above them
    if needed > limit {
        return Err(format!(
            "`min_rows` and `max_rows` must be at most the rows read ({limit}; raise `limit`)"
        ));
    }
    let expected_columns = columns_param(p)?;
    let ordered = opt_bool(p, "ordered")?.unwrap_or(true);
    let expected_rows = rows_param(p, limit)?;
    let no_errors = opt_bool(p, "no_errors")?.unwrap_or(true);
    let limit = usize::try_from(limit).map_err(|_| "`limit` is too large".to_string())?;

    // the query's parameters (name, expression, step, …) are read by the preview's evaluation
    let explain = opt_bool(p, "explain")?.unwrap_or(false);
    let ev = match crate::query_preview::evaluate_explained(s, p, Some(limit), true) {
        Ok(ev) => ev,
        Err(f) if explain && f.m_error => return failed_answer(s, p, f),
        Err(f) => return Err(f.text()),
    };
    let cols = ev.data.columns();
    let total = cols.first().map_or(0, |c| c.values.len());
    let read = total.min(limit);
    let truncated = total > limit;
    let actual: Vec<(String, String, Option<&'static str>)> = cols
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let ty = c.data_type.as_tmsl().unwrap_or("unknown").to_string();
            let kind = ev.data.date_kind(i).map(|k| match k {
                bicraft_data::DateKind::Date => "date",
                bicraft_data::DateKind::Time => "time",
                bicraft_data::DateKind::DateTime => "datetime",
                bicraft_data::DateKind::DateTimeZone => "datetimezone",
            });
            (c.name.clone(), ty, kind)
        })
        .collect();
    let position = |name: &str| actual.iter().position(|(n, _, _)| n == name);
    let mut differences = Vec::new();

    if let Some(expected) = &expected_columns {
        for (i, c) in expected.iter().enumerate() {
            let Some(at) = position(&c.name) else {
                differences.push(diff(
                    "column_missing",
                    json!({"column": c.name, "position": i}),
                    json!(c.name),
                    Value::Null,
                ));
                continue;
            };
            if let (Some(want), Some((_, ty, kind))) = (&c.ty, actual.get(at)) {
                let want = type_key(want);
                let matches = want == ty.to_ascii_lowercase() || kind.is_some_and(|k| want == k);
                if !matches {
                    differences.push(diff(
                        "column_type",
                        json!({"column": c.name}),
                        json!(c.ty),
                        json!(kind.unwrap_or(ty)),
                    ));
                }
            }
        }
        for (i, (n, _, _)) in actual.iter().enumerate() {
            if !expected.iter().any(|c| &c.name == n) {
                differences.push(diff(
                    "column_unexpected",
                    json!({"column": n, "position": i}),
                    Value::Null,
                    json!(n),
                ));
            }
        }
        if ordered {
            // the columns both lists have, each in its own order
            let want: Vec<&str> = expected
                .iter()
                .map(|c| c.name.as_str())
                .filter(|n| position(n).is_some())
                .collect();
            let have: Vec<&str> = actual
                .iter()
                .map(|(n, _, _)| n.as_str())
                .filter(|n| expected.iter().any(|c| c.name == *n))
                .collect();
            for (i, (w, h)) in want.iter().zip(&have).enumerate() {
                if w != h {
                    differences.push(diff("column_order", json!({"position": i}), json!(w), json!(h)));
                }
            }
        }
    }

    // more rows than read: at least one more than `limit`, at most what the evaluator holds
    let count = if truncated {
        json!({"more_than": limit})
    } else {
        json!(read)
    };
    if let Some(lo) = min_rows
        && !truncated
        && (read as u64) < lo
    {
        differences.push(diff("row_count", json!({}), json!({"min": lo}), count.clone()));
    }
    if let Some(hi) = max_rows
        && (truncated || (read as u64) > hi)
    {
        differences.push(diff("row_count", json!({}), json!({"max": hi}), count.clone()));
    }

    for r in &expected_rows {
        if r.index >= read {
            differences.push(diff(
                "row_missing",
                json!({"row": r.index}),
                json!(r.index),
                count.clone(),
            ));
            continue;
        }
        for (name, want) in &r.values {
            let Some(c) = position(name).and_then(|i| cols.get(i)) else {
                differences.push(diff(
                    "column_missing",
                    json!({"row": r.index, "column": name}),
                    json!(name),
                    Value::Null,
                ));
                continue;
            };
            let got = c
                .values
                .get(r.index)
                .map_or(Value::Null, crate::preview::cell_json);
            if !same(want, &got) {
                differences.push(diff(
                    "value",
                    json!({"row": r.index, "column": name}),
                    want.clone(),
                    got,
                ));
            }
        }
    }

    if no_errors {
        let with: Vec<(&str, usize)> = actual
            .iter()
            .zip(&ev.errors)
            .filter(|(_, e)| **e > 0)
            .map(|((n, _, _), e)| (n.as_str(), *e))
            .collect();
        // where each column's first error value starts (G124), for the first columns
        let names: Vec<&str> = with.iter().map(|(n, _)| *n).collect();
        let contexts = crate::query_preview::explain_errors(s, p, limit.saturating_add(1), &names);
        for ((n, errors), context) in with.iter().zip(contexts) {
            let mut d = diff("errors", json!({"column": n}), json!(0), json!(errors));
            d["context"] = context.unwrap_or(Value::Null);
            differences.push(d);
        }
    }

    let columns: Vec<Value> = actual
        .iter()
        .map(|(n, ty, kind)| {
            let mut m = Map::new();
            m.insert("name".into(), json!(n));
            m.insert("data_type".into(), json!(ty));
            if let Some(k) = kind {
                m.insert("date_kind".into(), json!(k));
            }
            Value::Object(m)
        })
        .collect();
    Ok(json!({
        "name": ev.name,
        "step": ev.step,
        "source": ev.kind,
        "ok": differences.is_empty(),
        "differences": differences,
        "columns": columns,
        "rows_read": read,
        "truncated": truncated,
        "connectors": ev.connectors,
        "elapsed_ms": u64::try_from(ev.started.elapsed().as_millis()).unwrap_or(u64::MAX),
    }))
}
