//! `Table.Profile` (G108, 2026-12-01): one row of statistics per column, after the public Power
//! Query M reference, which names the statistics but not their rules; the rules below are
//! BIcraft's reading (`docs/formats/data-sources.md`, "Added in G108").

use super::table::{col, group_rows, make};
use super::{Builtin, arg, b, func, items, list, tbl, text};
use crate::m::eval::{Interp, compare_values};
use crate::m::value::{Kind, MType, Res, Value, expr_err};

pub(crate) static FUNCS: &[Builtin] = &[b("Table.Profile", 1, 2, profile)];

/// The kinds whose values `Min` and `Max` order.
const ORDERED: &[Kind] = &[
    Kind::Number,
    Kind::Text,
    Kind::Date,
    Kind::DateTime,
    Kind::DateTimeZone,
    Kind::Time,
    Kind::Duration,
    Kind::Logical,
];

/// `Table.Profile(table, additionalAggregates)`: per column, `Column` (its name), `Min` and `Max`
/// (when its non-null values are all of one ordered kind), `Average` and `StandardDeviation`
/// (when they are all numbers; the sample deviation, null under two values), `Count` (rows),
/// `NullCount` and `DistinctCount` (null counted as one value). Each additional aggregate
/// `{name, typeCheck, aggregate}` adds a column: `aggregate` of the column's values when
/// `typeCheck` of the column's type is true, else null. A cell holding an error raises it.
fn profile(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let extra = match arg(a, 1) {
        Value::Null => Vec::new(),
        v => {
            list(v)?;
            let mut out = Vec::new();
            for x in items(v)? {
                let parts = items(&x)?;
                let (Some(name), Some(check), Some(agg), 3) =
                    (parts.first(), parts.get(1), parts.get(2), parts.len())
                else {
                    return expr_err(
                        "Each additional aggregate must be a list {name, type check, aggregate}.",
                    );
                };
                out.push((text(name)?.to_string(), func(check)?.clone(), func(agg)?.clone()));
            }
            out
        }
    };
    let num = || MType::prim(Kind::Number);
    let mut columns = vec![
        col("Column", MType::prim(Kind::Text)),
        col("Min", MType::any()),
        col("Max", MType::any()),
        col("Average", num().nullable()),
        col("StandardDeviation", num().nullable()),
        col("Count", num()),
        col("NullCount", num()),
        col("DistinctCount", num()),
    ];
    for (name, ..) in &extra {
        columns.push(col(name.as_str(), MType::any()));
    }
    let mut rows = Vec::with_capacity(t.columns.len());
    for (ci, c) in t.columns.iter().enumerate() {
        let values: Vec<Value> = t
            .rows
            .iter()
            .map(|r| r.get(ci).cloned().unwrap_or(Value::Null).check())
            .collect::<Res<_>>()?;
        interp.tick(values.len() as u64)?;
        let present: Vec<&Value> = values.iter().filter(|v| !v.is_null()).collect();
        let kind = present.first().map(|v| v.kind());
        let one_kind = kind.filter(|k| present.iter().all(|v| v.kind() == *k));
        let (min, max) = match one_kind {
            Some(k) if ORDERED.contains(&k) => (extreme(&present, false), extreme(&present, true)),
            _ => (Value::Null, Value::Null),
        };
        let numbers: Option<Vec<f64>> = (one_kind == Some(Kind::Number)).then(|| {
            present
                .iter()
                .filter_map(|v| match v {
                    Value::Number(n) => Some(n.f()),
                    _ => None,
                })
                .collect()
        });
        let (average, deviation) = match numbers {
            Some(xs) => stats(&xs),
            None => (Value::Null, Value::Null),
        };
        let keys: Vec<Vec<&Value>> = values.iter().map(|v| vec![v]).collect();
        let distinct = group_rows(interp, &keys, false)?.len();
        let mut row = vec![
            Value::Text(c.name.clone()),
            min,
            max,
            average,
            deviation,
            Value::num(values.len() as f64),
            Value::num((values.len() - present.len()) as f64),
            Value::num(distinct as f64),
        ];
        for (_, check, agg) in &extra {
            let applies = interp.call(check, vec![Value::ty(c.ty.clone())])?.check()?;
            row.push(match applies {
                Value::Logical(true) => interp.call(agg, vec![Value::list(values.clone())])?,
                Value::Logical(false) | Value::Null => Value::Null,
                other => return super::conv_err(&other, "Logical"),
            });
        }
        rows.push(row);
    }
    make(interp, columns, rows)
}

/// The smallest or largest of values of one ordered kind.
fn extreme(values: &[&Value], max: bool) -> Value {
    let mut best: Option<&Value> = None;
    for v in values {
        best = match best {
            None => Some(*v),
            Some(b) => {
                let o = compare_values(v, b, false);
                if (max && o.is_gt()) || (!max && o.is_lt()) {
                    Some(*v)
                } else {
                    Some(b)
                }
            }
        };
    }
    best.cloned().unwrap_or(Value::Null)
}

/// The mean and the sample standard deviation (null under two values) of numbers.
fn stats(xs: &[f64]) -> (Value, Value) {
    if xs.is_empty() {
        return (Value::Null, Value::Null);
    }
    let n = xs.len() as f64;
    let mean = xs.iter().sum::<f64>() / n;
    let deviation = if xs.len() < 2 {
        Value::Null
    } else {
        let var = xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1.0);
        Value::num(var.sqrt())
    };
    (Value::num(mean), deviation)
}
