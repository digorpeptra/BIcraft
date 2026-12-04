//! `query.step_diff` (G121): a step of a Power Query (M) query compared with the step before
//! it, both read as `query.preview` reads them (the first `limit` rows). BIcraft's own view;
//! Desktop's editor has none.
//!
//! Role: compare step row column
//!
//! - Columns are matched by name: a column of both steps whose type changed is retyped; a
//!   column only before and one only after at the same position, holding the same values, is
//!   renamed; the others are removed or added.
//! - Rows are matched by their whole value over the columns both steps have (renamed ones
//!   included; retyped ones left out, their values change with the type): the rows before that
//!   no row after matches are removed, the rows after that none before matches are added.
//! - When both steps have as many rows and the matched rows kept their places, the rows that
//!   differ are the same rows changed in place: their changed cells are listed instead.
//!
//! The rows compared are the preview's, bounded: `bounded` says when a step had more.
//! Nothing is loaded or changed.

use std::collections::HashMap;

use bicraft_data::m::steps;
use bicraft_data::{Limits, TableData};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_str};
use crate::query_preview::uint;

/// Rows read of each step by default, and at most.
const DEFAULT_LIMIT: u64 = 1_000;
const MAX_LIMIT: u64 = 10_000;
/// Rows and cells listed in each part of the answer.
const FIRST: usize = 5;
const FIRST_CELLS: usize = 20;

/// One step as read: its columns (name, type) and rows.
struct Read {
    columns: Vec<(String, String)>,
    data: TableData,
    rows: usize,
    truncated: bool,
}

fn read(s: &Session, p: &Value, step: &str, limit: usize) -> Result<Read, String> {
    let mut q = p.clone();
    q["step"] = json!(step);
    let ev = crate::query_preview::evaluate(s, &q, Some(limit), true)?;
    let total = ev.data.columns().first().map_or(0, |c| c.values.len());
    let columns = ev
        .data
        .columns()
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let ty = match ev.data.date_kind(i) {
                Some(bicraft_data::DateKind::Date) => "date",
                Some(bicraft_data::DateKind::Time) => "time",
                Some(bicraft_data::DateKind::DateTime) => "datetime",
                Some(bicraft_data::DateKind::DateTimeZone) => "datetimezone",
                None => c.data_type.as_tmsl().unwrap_or("unknown"),
            };
            (c.name.clone(), ty.to_string())
        })
        .collect();
    Ok(Read {
        columns,
        rows: total.min(limit),
        truncated: total > limit,
        data: ev.data,
    })
}

impl Read {
    fn cell(&self, column: usize, row: usize) -> Value {
        self.data
            .columns()
            .get(column)
            .and_then(|c| c.values.get(row))
            .map_or(Value::Null, crate::preview::cell_json)
    }

    /// Row `row`'s values over `columns`, as one comparable text.
    fn key(&self, columns: &[usize], row: usize) -> String {
        let cells: Vec<Value> = columns.iter().map(|c| self.cell(*c, row)).collect();
        Value::Array(cells).to_string()
    }

    fn row_json(&self, row: usize) -> Value {
        json!({"row": row, "values": (0..self.columns.len()).map(|c| self.cell(c, row)).collect::<Vec<_>>()})
    }
}

/// `query.step_diff`; see the module docs.
pub(crate) fn query_step_diff(s: &Session, p: &Value) -> Result<Value, String> {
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
        ],
    )?;
    let limit = usize::try_from(uint(p, "limit", DEFAULT_LIMIT, 1, MAX_LIMIT)?)
        .map_err(|_| "`limit` is too large".to_string())?;
    let (kind, name, text) = crate::query_preview::source(s, p)?;
    let st = steps::steps(&text, &Limits::default())?;
    if !st.is_let {
        return Err("the query is one expression: it has no step before another".into());
    }
    let at = match opt_str(p, "step")? {
        Some(n) => st.find(n).ok_or_else(|| format!("the query has no step `{n}`"))?,
        None => st
            .result_step
            .or_else(|| st.steps.len().checked_sub(1))
            .ok_or("the query has no step")?,
    };
    let step = st
        .steps
        .get(at)
        .map(|x| x.name.clone())
        .ok_or("the query has no step")?;
    let previous = at
        .checked_sub(1)
        .and_then(|i| st.steps.get(i))
        .map(|x| x.name.clone())
        .ok_or_else(|| format!("`{step}` is the query's first step: there is no step before it"))?;
    let started = std::time::Instant::now();
    let before = read(s, p, &previous, limit)?;
    let after = read(s, p, &step, limit)?;

    let columns = compare_columns(&before, &after);
    let rows = compare_rows(&before, &after, &columns.shared);
    let bounded = before.truncated || after.truncated;
    Ok(json!({
        "name": name,
        "source": kind,
        "step": step,
        "previous": previous,
        "columns": columns.json,
        "rows": rows,
        "before": {"columns": names(&before), "rows": before.rows, "truncated": before.truncated},
        "after": {"columns": names(&after), "rows": after.rows, "truncated": after.truncated},
        "limit": limit,
        "bounded": bounded,
        "note": if bounded {
            json!(format!("compared over the first {limit} rows of each step: a step has more"))
        } else {
            Value::Null
        },
        "elapsed_ms": u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    }))
}

fn names(r: &Read) -> Value {
    json!(r.columns.iter().map(|(n, _)| n).collect::<Vec<_>>())
}

struct Columns {
    json: Value,
    /// (before, after) indexes of the columns whose values are compared.
    shared: Vec<(usize, usize)>,
}

fn compare_columns(before: &Read, after: &Read) -> Columns {
    let find = |r: &Read, n: &str| r.columns.iter().position(|(c, _)| c == n);
    let mut shared = Vec::new();
    let mut retyped = Vec::new();
    for (i, (n, ty)) in before.columns.iter().enumerate() {
        if let Some(j) = find(after, n) {
            match after.columns.get(j) {
                Some((_, t)) if t != ty => {
                    retyped.push(json!({"column": n, "before": ty, "after": t}));
                }
                _ => shared.push((i, j)),
            }
        }
    }
    let gone: Vec<usize> = (0..before.columns.len())
        .filter(|i| {
            before
                .columns
                .get(*i)
                .is_some_and(|(n, _)| find(after, n).is_none())
        })
        .collect();
    let new: Vec<usize> = (0..after.columns.len())
        .filter(|j| {
            after
                .columns
                .get(*j)
                .is_some_and(|(n, _)| find(before, n).is_none())
        })
        .collect();
    // renamed: gone and new at the same position, of the same type, with the same values
    let same_rows = before.rows == after.rows;
    let renamed: Vec<usize> = gone
        .iter()
        .copied()
        .filter(|i| {
            new.contains(i)
                && same_rows
                && before.columns.get(*i).map(|c| &c.1) == after.columns.get(*i).map(|c| &c.1)
                && (0..before.rows).all(|r| before.cell(*i, r) == after.cell(*i, r))
        })
        .collect();
    shared.extend(renamed.iter().map(|i| (*i, *i)));
    let col = |r: &Read, i: usize| r.columns.get(i).cloned().unwrap_or_default();
    let json = json!({
        "added": new.iter().filter(|j| !renamed.contains(j)).map(|j| {
            let (n, t) = col(after, *j);
            json!({"column": n, "type": t, "position": j})
        }).collect::<Vec<_>>(),
        "removed": gone.iter().filter(|i| !renamed.contains(i)).map(|i| {
            let (n, t) = col(before, *i);
            json!({"column": n, "type": t, "position": i})
        }).collect::<Vec<_>>(),
        "renamed": renamed.iter().map(|i| {
            json!({"before": col(before, *i).0, "after": col(after, *i).0, "position": i})
        }).collect::<Vec<_>>(),
        "retyped": retyped,
    });
    Columns { json, shared }
}

fn compare_rows(before: &Read, after: &Read, shared: &[(usize, usize)]) -> Value {
    let bcols: Vec<usize> = shared.iter().map(|x| x.0).collect();
    let acols: Vec<usize> = shared.iter().map(|x| x.1).collect();
    let bkeys: Vec<String> = (0..before.rows).map(|r| before.key(&bcols, r)).collect();
    let akeys: Vec<String> = (0..after.rows).map(|r| after.key(&acols, r)).collect();
    // each value after: the rows that hold it, matched to the rows before in order
    let mut pool: HashMap<&str, Vec<usize>> = HashMap::new();
    for (r, k) in akeys.iter().enumerate().rev() {
        pool.entry(k.as_str()).or_default().push(r);
    }
    let mut matched_after = vec![false; after.rows];
    let mut removed = Vec::new();
    let mut place_kept = true;
    // the matched rows in the same order on both sides
    let mut order_kept = true;
    let mut last: Option<usize> = None;
    for (r, k) in bkeys.iter().enumerate() {
        match pool.get_mut(k.as_str()).and_then(Vec::pop) {
            Some(a) => {
                if let Some(m) = matched_after.get_mut(a) {
                    *m = true;
                }
                place_kept &= a == r;
                order_kept &= last.is_none_or(|l| a > l);
                last = Some(a);
            }
            None => removed.push(r),
        }
    }
    let added: Vec<usize> = (0..after.rows)
        .filter(|r| !matched_after.get(*r).copied().unwrap_or(true))
        .collect();
    // the same rows changed in place: as many rows, the matched ones where they were, and the
    // rows that differ at the same places
    let in_place = before.rows == after.rows
        && place_kept
        && removed == added
        && !removed.is_empty()
        && !shared.is_empty();
    if in_place {
        let mut cells = Vec::new();
        let mut per_column: Vec<usize> = vec![0; shared.len()];
        let mut total = 0usize;
        for r in &removed {
            for (k, (i, j)) in shared.iter().enumerate() {
                let (b, a) = (before.cell(*i, *r), after.cell(*j, *r));
                if b != a {
                    total += 1;
                    if let Some(n) = per_column.get_mut(k) {
                        *n += 1;
                    }
                    if cells.len() < FIRST_CELLS {
                        let column = after.columns.get(*j).map(|c| c.0.clone()).unwrap_or_default();
                        cells.push(json!({"row": r, "column": column, "before": b, "after": a}));
                    }
                }
            }
        }
        let columns: Vec<Value> = shared
            .iter()
            .zip(&per_column)
            .filter(|(_, n)| **n > 0)
            .map(|((_, j), n)| json!({"column": after.columns.get(*j).map(|c| c.0.clone()), "count": n}))
            .collect();
        return json!({
            "removed": {"count": 0, "first": []},
            "added": {"count": 0, "first": []},
            "order_kept": true,
            "changed": {"rows": removed.len(), "cells": total, "columns": columns, "first": cells},
        });
    }
    json!({
        "removed": {"count": removed.len(),
            "first": removed.iter().take(FIRST).map(|r| before.row_json(*r)).collect::<Vec<_>>()},
        "added": {"count": added.len(),
            "first": added.iter().take(FIRST).map(|r| after.row_json(*r)).collect::<Vec<_>>()},
        "order_kept": order_kept,
        "changed": Value::Null,
    })
}
