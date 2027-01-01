//! The points of a mark that stands for many rows (G547): read from the rows its click names
//! (`bicraft_render::row_set`), and compared by key, so that a selection holds all of them.
//! Role: load row visual

use std::collections::{HashMap, HashSet};

use bicraft_vertipaq::system::{EquivalenceKey, TextStorage};
use serde_json::Value;

use super::{Interactions, Pv, find_visual, iso_serial};
use crate::Session;

/// `p` with its `points` as a list, when they are a set of rows of the visual as `view` shows it: the values
/// are read from the rows the snapshot gives the reader. `None`: as it is.
pub(crate) fn listed(s: &Session, view: &Interactions, p: &Value) -> Result<Option<Value>, String> {
    let Some(set) = p.get("points").filter(|x| x.is_object()) else {
        return Ok(None);
    };
    let base = crate::report::report_ref(s)?;
    // the reader's View as and its state, as the snapshot evaluates the visual
    let _view_as = crate::call_scope::view_as(view.view_as().cloned());
    let effective = super::effective_shown(s, view, base);
    let report = effective.as_ref().map_or(base, |e| &e.data);
    let (page, v) = find_visual(report, p)?;
    if s.conceals(v) {
        return Err(crate::snapshot::CONCEALED.into());
    }
    // (a part of a visual of many points: its rows are among those the data does not give)
    let part = crate::preview::scatter::part_rows(s, report, page, v, set);
    let (named, data) = match part {
        Some((named, d)) => (Some(named), std::sync::Arc::new(d)),
        None => (None, crate::preview::shown_data(s, report, page, v)),
    };
    if data.get("status").and_then(Value::as_str) != Some("ok") {
        let why = data.get("reason").and_then(Value::as_str).unwrap_or_default();
        return Err(format!("the rows of the mark could not be read again: {why}"));
    }
    let rows = data
        .get("rows")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let points = match &named {
        Some(_) => part_points(&data, v, rows),
        // (the renderer reads no more of them)
        None => {
            let rows = rows.get(..bicraft_render::cuts::MAX_ROWS).unwrap_or(rows);
            bicraft_render::row_set::points(set, rows)?
        }
    };
    if points.is_empty() {
        return Err("the mark stands for no row".into());
    }
    let mut out = p.clone();
    if let Some(o) = out.as_object_mut() {
        if let (Some(named), Some(first)) = (&named, points.first()) {
            o.insert("point".into(), first.clone());
            o.insert("part".into(), named.clone());
        }
        o.insert("points".into(), Value::Array(points));
    }
    Ok(Some(out))
}

/// The points of `rows`, the rows of a part of scatter chart or histogram `v`: their values in its grouping columns but X, Y
/// and Size, a point once.
fn part_points(data: &Value, v: &bicraft_report::Visual, rows: &[Value]) -> Vec<Value> {
    let columns = data.get("columns").and_then(Value::as_array);
    let groups: Vec<usize> = columns
        .into_iter()
        .flatten()
        .enumerate()
        .filter(|(_, c)| c.get("kind").and_then(Value::as_str) == Some("column"))
        .map(|(i, _)| i)
        .filter(|i| {
            let role = v
                .fields
                .get(*i)
                .map(|b| b.role.to_ascii_lowercase())
                .unwrap_or_default();
            !["x", "y", "size"].contains(&role.as_str())
        })
        .collect();
    let mut seen = HashSet::new();
    let point = |r: &Value| -> Value {
        let of = |c: &usize| serde_json::json!({"c": c, "v": r.get(*c).cloned().unwrap_or(Value::Null)});
        groups.iter().map(of).collect()
    };
    rows.iter()
        .filter(|_| !groups.is_empty())
        .map(point)
        .filter(|p| seen.insert(p.to_string()))
        .collect()
}

/// What tells a value of a point from another, as [`super::same_value`] compares them.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    Whole(i128),
    Number(u64),
    Moment(u64),
    Text(EquivalenceKey),
    Other(String),
}

fn key(v: &Value, keys: &TextStorage) -> Key {
    match v {
        Value::Number(n) => {
            let x = n.as_f64().unwrap_or(0.0);
            match n.as_i64().map(i128::from).or_else(|| n.as_u64().map(i128::from)) {
                Some(i) => Key::Whole(i),
                None if x.fract() == 0.0 && x.abs() < 1e30 => Key::Whole(x as i128),
                None => Key::Number(x.to_bits()),
            }
        }
        Value::String(s) => match iso_serial(s) {
            Some(d) => Key::Moment(d.to_bits()),
            None => Key::Text(keys.equivalence_key(s)),
        },
        v => Key::Other(v.to_string()),
    }
}

/// Points found by their values.
#[derive(Default)]
pub(super) struct Found(HashMap<Vec<usize>, HashSet<Vec<Key>>>);

impl Found {
    pub(super) fn of(points: &[Vec<Pv>], keys: &TextStorage) -> Found {
        let mut out = Found::default();
        for p in points {
            out.add(p, keys);
        }
        out
    }

    /// Adds a point; whether it was not there.
    pub(super) fn add(&mut self, p: &[Pv], keys: &TextStorage) -> bool {
        let (columns, values) = parts(p, keys);
        self.0.entry(columns).or_default().insert(values)
    }

    pub(super) fn has(&self, p: &[Pv], keys: &TextStorage) -> bool {
        let (columns, values) = parts(p, keys);
        self.0.get(&columns).is_some_and(|l| l.contains(&values))
    }

    /// Whether a data row has every value of one of the points.
    pub(super) fn matches(&self, row: &Value, keys: &TextStorage) -> bool {
        self.0.iter().any(|(columns, values)| {
            let of: Option<Vec<Key>> = columns
                .iter()
                .map(|c| row.get(*c).map(|x| key(x, keys)))
                .collect();
            of.is_some_and(|of| values.contains(&of))
        })
    }
}

/// The data columns of a point, in order, and its value in each.
fn parts(p: &[Pv], keys: &TextStorage) -> (Vec<usize>, Vec<Key>) {
    let mut of: Vec<&Pv> = p.iter().collect();
    of.sort_by_key(|x| x.c);
    of.into_iter().map(|x| (x.c, key(&x.value, keys))).unzip()
}
