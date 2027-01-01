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

/// How deep records inside records are expanded by [`records_expanded`], and the most columns made.
const RECORD_LEVELS: usize = 3;
const RECORD_COLUMNS: usize = 2_000;

/// The query `call.m` with an Expand step for each column that holds records (and nulls, nothing else) in its first
/// rows, then for the records inside them: a column `Column.field` for each field. Each level is one evaluation
/// of the query's first rows, and the last says that no record is left.
pub(crate) fn records_expanded(s: &Session, call: &Value) -> Result<String, String> {
    let mut text = str_param(call, "m")?.to_string();
    // (a query that is one expression gets a step to expand)
    if crate::query_steps::last_step(&text).is_err() {
        text = format!("let\n    Source = {text}\nin\n    Source");
    }
    let mut made = 0usize;
    for _ in 0..RECORD_LEVELS {
        let wrapped = format!(
            "let\n    {STEP} =\n{text},\n    __rows = Table.FirstN({STEP}, {DEFAULT_LIMIT}),\n    \
             __of = (c) => let v = List.RemoveNulls(List.Transform(Table.Column(__rows, c), each try _ otherwise null)) in \
             if List.IsEmpty(v) or List.AnyTrue(List.Transform(v, each not (_ is record))) then {{}} else \
             List.Transform(List.FirstN(List.Distinct(List.Combine(List.Transform(v, Record.FieldNames))), \
             {MAX_NAMES}), each {{c, _}})\nin\n    #table(type table [Column = text, Field = text], \
             List.Combine(List.Transform(Table.ColumnNames(__rows), __of)))"
        );
        let mut c = json!({"expression": wrapped});
        for k in ["data_root", "allow_connectors", "external_links"] {
            if let Some(v) = call.get(k) {
                c[k] = v.clone();
            }
        }
        let ev = crate::query_preview::evaluate(s, &c, None, false)?;
        let [columns, fields] = ev.data.columns() else {
            return Err("internal: the records' fields were not read".into());
        };
        let mut found: Vec<(String, Vec<String>)> = Vec::new();
        for pair in columns.values.iter().zip(&fields.values) {
            let (CellValue::Text(c), CellValue::Text(f)) = pair else {
                continue;
            };
            match found.last_mut() {
                Some((last, fields)) if last == c => fields.push(f.clone()),
                _ => found.push((c.clone(), vec![f.clone()])),
            }
        }
        if found.is_empty() {
            break;
        }
        for (column, fields) in found {
            made = made.saturating_add(fields.len());
            if made > RECORD_COLUMNS {
                return Err(format!(
                    "they have more than {RECORD_COLUMNS} fields: expand those you need in the Power Query editor"
                ));
            }
            let st = crate::query_steps::last_step(&text)?;
            let step = json!({"kind": "expand", "column": column, "columns": fields, "prefix": true, "record": true});
            text = crate::query_steps::with_step(&text, &st, &step, None)?.0;
        }
    }
    Ok(text)
}
