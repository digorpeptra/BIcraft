//! `query.expand_columns`: the columns an Expand step can offer for a column of nested values
//! (a merge's table column, a JSON column of records), read from the data as the Power Query
//! editor's Expand menu lists them (Microsoft Learn, "Work with a Structured column": the column
//! names of the nested tables, the field names of the records, "List may be incomplete" when
//! only the first rows were read).
//!
//! The query, at one of its steps, is evaluated by BIcraft's M evaluator as `query.preview`
//! evaluates it (the same sources, drafts, connectors and roles); the column's first `limit`
//! values are read and their names gathered in the order first seen. Nothing is loaded or changed.

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_str, str_param};
use crate::query_preview::m_text;

/// Values read by default (the first thousand rows, as the editor's preview).
const DEFAULT_LIMIT: u64 = 1_000;
/// Most values read.
const MAX_LIMIT: u64 = 100_000;
/// Most names listed.
const MAX_NAMES: usize = 10_000;
/// The wrapped query's step.
const STEP: &str = "__bicraft_expand_source";

/// `query.expand_columns`; see the module docs.
pub(crate) fn query_expand_columns(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "name",
            "partition",
            "expression",
            "step",
            "column",
            "limit",
            "queries",
            "data_root",
            "allow_connectors",
            "timeout_ms",
        ],
    )?;
    let column = str_param(p, "column")?;
    if column.is_empty() {
        return Err("`column` names the column to expand".into());
    }
    let limit = match p.get("limit") {
        None | Some(Value::Null) => DEFAULT_LIMIT,
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=MAX_LIMIT).contains(n))
            .ok_or_else(|| format!("`limit` must be a whole number from 1 to {MAX_LIMIT}"))?,
    };
    let (_, name, text) = crate::query_preview::source(s, p)?;
    let step = opt_str(p, "step")?;
    let text = match step {
        Some(st) => crate::query_steps::at_step(&text, st)?,
        None => text,
    };
    let col = m_text(column);
    // each value's kind and names; an error value counts as `error` and offers no name
    let wrapped = format!(
        "let\n    {STEP} =\n{text},\n    __rows = Table.FirstN({STEP}, {more}),\n    \
         __all = if Table.HasColumns(__rows, {col}) then Table.Column(__rows, {col}) else \
         error \"no column\",\n    __values = List.FirstN(__all, {limit}),\n    \
         __kinds = List.Distinct(List.Transform(__values, each try (if _ is table then \"table\" \
         else if _ is record then \"record\" else if _ is list then \"list\" else if _ = null then \
         \"null\" else \"value\") otherwise \"error\")),\n    \
         __names = List.Distinct(List.Combine(List.Transform(__values, each try (if _ is table \
         then Table.ColumnNames(_) else if _ is record then Record.FieldNames(_) else {{}}) \
         otherwise {{}})))\nin\n    #table(type table [What = text, Name = text], \
         List.Transform(__kinds, each {{\"kind\", _}}) & List.Transform(List.FirstN(__names, \
         {MAX_NAMES}), each {{\"column\", _}}) & {{{{\"rows\", Text.From(List.Count(__all))}}}})",
        more = limit.saturating_add(1),
    );
    let mut call = json!({"expression": wrapped});
    for k in ["queries", "data_root", "allow_connectors", "timeout_ms"] {
        if let Some(v) = p.get(k) {
            call[k] = v.clone();
        }
    }
    let ev = crate::query_preview::evaluate(s, &call, None, false).map_err(|e| {
        if e.contains("no column") {
            format!("the query has no column `{column}` at this step")
        } else {
            e
        }
    })?;
    let cols = ev.data.columns();
    let (Some(what), Some(names)) = (cols.first(), cols.get(1)) else {
        return Err("internal: the column's names were not read".into());
    };
    let mut kinds: Vec<String> = Vec::new();
    let mut columns: Vec<String> = Vec::new();
    let mut rows = 0u64;
    for (w, n) in what.values.iter().zip(&names.values) {
        let (CellValue::Text(w), CellValue::Text(n)) = (w, n) else {
            continue;
        };
        match w.as_str() {
            "kind" => kinds.push(n.clone()),
            "column" => columns.push(n.clone()),
            "rows" => rows = n.parse().unwrap_or(0),
            _ => {}
        }
    }
    let nested: Vec<&str> = kinds
        .iter()
        .map(String::as_str)
        .filter(|k| matches!(*k, "table" | "record"))
        .collect();
    let kind = match nested.as_slice() {
        [] => "none",
        [one] => one,
        _ => "mixed",
    };
    Ok(json!({
        "name": name,
        "step": step,
        "column": column,
        "kind": kind,
        "kinds": kinds,
        "columns": columns,
        "rows_read": rows.min(limit),
        "complete": rows <= limit,
    }))
}
