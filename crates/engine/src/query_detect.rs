//! `query.detect_types`: the data types the Power Query editor's Detect data type gives the columns
//! of a query, read from their first values (Microsoft Learn, "Data types in Power Query": the
//! first 200 rows are inspected). Nothing is loaded or changed; the answer holds the Change type
//! step to add.
//!
//! Role: infer column m-expression

use bicraft_data::m::entered::{DETECT_ROWS, EnteredType, infer_column};
use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use crate::Session;
use crate::params::allow;

/// The type's name in `change_type`.
fn change_type_name(t: EnteredType) -> &'static str {
    match t {
        EnteredType::Number => "decimal",
        EnteredType::Fixed => "currency",
        EnteredType::Percent => "percentage",
        other => other.name(),
    }
}

/// Whether a column holds nested values: the evaluation shows a table, a record, a list, a
/// function or a binary as its marker (`[Table]`…), and no type reads one.
fn nested(values: &[CellValue]) -> bool {
    values.iter().any(|v| {
        matches!(v, CellValue::Text(t)
            if matches!(t.as_str(), "[Table]" | "[Record]" | "[List]" | "[Function]" | "[Binary]"))
    })
}

/// `query.detect_types`; see the module docs.
pub(crate) fn query_detect_types(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "name",
            "partition",
            "expression",
            "step",
            "columns",
            "queries",
            "data_root",
            "allow_connectors",
            "timeout_ms",
        ],
    )?;
    let wanted = match p.get("columns") {
        None | Some(Value::Null) => None,
        Some(_) => Some(crate::query_steps::list(p, "columns")?),
    };
    if wanted.as_ref().is_some_and(Vec::is_empty) {
        return Err("`columns` names no column (leave it out for every column)".into());
    }
    let ev = crate::query_preview::evaluate(s, p, Some(DETECT_ROWS), false)?;
    if ev.scalar {
        return Err("the query is a value at this step, not a table".into());
    }
    let cols = ev.data.columns();
    if let Some(n) = wanted
        .iter()
        .flatten()
        .find(|n| !cols.iter().any(|c| c.name == **n))
    {
        return Err(format!("the query has no column `{n}` at this step"));
    }
    let culture = s
        .model
        .as_ref()
        .and_then(crate::datasrc::query_culture)
        .unwrap_or_else(|| "en-US".to_string());
    let mut found: Vec<Value> = Vec::new();
    let mut left_out: Vec<&str> = Vec::new();
    let mut types = Vec::with_capacity(cols.len());
    for (i, c) in cols.iter().enumerate() {
        if wanted.as_ref().is_some_and(|w| !w.contains(&c.name)) {
            types.push((c.name.clone(), EnteredType::Text));
            continue;
        }
        let ty = if ev.data.left_out().contains(&c.name) || nested(&c.values) {
            None
        } else {
            infer_column(c.data_type, ev.data.date_kind(i), &c.values, &culture)
        };
        types.push((c.name.clone(), ty.unwrap_or(EnteredType::Text)));
        match ty {
            Some(t) => found.push(json!({"column": c.name, "type": change_type_name(t)})),
            None => left_out.push(&c.name),
        }
    }
    let warnings: Vec<Value> = bicraft_data::m::navigate::remarks(&ev.data, &types, &culture)
        .iter()
        .map(crate::get_data::doubt_json)
        .collect();
    let step = if found.is_empty() {
        Value::Null
    } else {
        json!({"kind": "change_type", "columns": found})
    };
    Ok(json!({
        "name": ev.name,
        "step": ev.step,
        "columns": found,
        "left_out": left_out,
        "rows_read": cols.first().map_or(0, |c| c.values.len().min(DETECT_ROWS)),
        "change_type": step,
        "warnings": warnings,
    }))
}
