//! `query.profile`: the Power Query editor's data profiling (View › Column quality, Column
//! distribution, Column profile; docs/agents/mcp.md "Power Query editor"), as Microsoft Learn's "Using
//! the data profiling tools" describes it:
//!
//! - column quality: the share of valid, error and empty values of each column;
//! - column distribution: each column's distinct and unique counts and its most frequent values
//!   (the editor's small histogram);
//! - column profile: one column's statistics and value distribution.
//!
//! Profiling reads the query's first 1000 rows, or the whole result with `full` ("Column
//! profiling based on the entire data set"). The query is evaluated by BIcraft's M evaluator as
//! `query.preview` evaluates it (the same sources, connectors and roles); nothing is loaded or
//! changed. Error values are counted per column and profiled as errors, not as blanks.
//!
//! The counts are kept column by column as the rows come ([`Acc`]): with `full`, a query the CSV
//! or Parquet fast path reads is streamed in chunks and never held whole, whatever its rows
//! (`query_preview::stream`); what is kept is each column's distinct values and their counts.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use bicraft_data::{DataType, DateKind, TableData};
use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str};
use crate::query_histogram as hist;

/// Rows profiled by default (the editor's "top 1000 rows").
pub const TOP_ROWS: usize = 1_000;
/// Values listed in each column's distribution.
const DISTRIBUTION: usize = 30;
/// Values listed in a column profile's value distribution.
const PROFILE_VALUES: usize = 100;

/// `query.profile`; see the module docs.
pub(crate) fn query_profile(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "name",
            "partition",
            "expression",
            "step",
            "column",
            "full",
            "data_root",
            "allow_connectors",
            "timeout_ms",
            "queries",
        ],
    )?;
    let full = opt_bool(p, "full")?.unwrap_or(false);
    let column = opt_str(p, "column")?;
    let (head, accs) = if full { entire(s, p)? } else { top(s, p)? };
    // the column profiled in full (exact name first): its histogram is counted
    let wanted = column.and_then(|n| {
        let names = || head.columns.iter().map(|(c, _)| c.as_str());
        names()
            .position(|c| c == n)
            .or_else(|| names().position(|c| c.eq_ignore_ascii_case(n)))
    });
    let profiled: Vec<Profiled> = head
        .columns
        .iter()
        .zip(accs)
        .enumerate()
        .map(|(i, ((name, ty), a))| {
            let date_kind = head.kinds.get(i).copied().flatten();
            let kind = (wanted == Some(i))
                .then(|| histogram_kind(*ty, date_kind))
                .flatten();
            a.finish(name.clone(), *ty, date_kind, kind)
        })
        .collect();
    let columns: Vec<Value> = profiled.iter().map(Profiled::summary).collect();
    let one = match column {
        None => Value::Null,
        Some(n) => {
            let at = wanted.ok_or_else(|| format!("the query has no column `{n}` at this step"))?;
            profiled
                .get(at)
                .map(Profiled::profile)
                .ok_or_else(|| format!("the query has no column `{n}` at this step"))?
        }
    };
    Ok(json!({
        "name": head.name,
        "step": head.step,
        "source": head.kind,
        "full": full,
        "rows": head.rows,
        "truncated": head.truncated,
        "columns": columns,
        "column": one,
        "connectors": head.connectors,
        "elapsed_ms": u64::try_from(head.started.elapsed().as_millis()).unwrap_or(u64::MAX),
    }))
}

/// What was profiled, beside the counts.
struct Head {
    kind: &'static str,
    name: String,
    step: Option<String>,
    columns: Vec<(String, DataType)>,
    /// Each column's M date/time or duration type, when the load kept it.
    kinds: Vec<Option<DateKind>>,
    rows: usize,
    truncated: bool,
    connectors: Vec<String>,
    started: std::time::Instant,
}

fn kinds_of(d: &TableData) -> Vec<Option<DateKind>> {
    (0..d.columns().len()).map(|i| d.date_kind(i)).collect()
}

/// The histogram a column of type `ty` (M date/time or duration type `kind`) gets: numbers,
/// dates and datetimes (times and datetimezones have none; a duration is a number of days).
fn histogram_kind(ty: DataType, kind: Option<DateKind>) -> Option<hist::Kind> {
    match ty {
        DataType::Int64 => Some(hist::Kind::Number { whole: true }),
        DataType::Double | DataType::Decimal => Some(hist::Kind::Number { whole: false }),
        DataType::DateTime => match kind {
            Some(DateKind::Date) => Some(hist::Kind::Date),
            None | Some(DateKind::DateTime) => Some(hist::Kind::DateTime),
            Some(DateKind::Time | DateKind::DateTimeZone | DateKind::Duration | DateKind::Percentage) => None,
        },
        _ => None,
    }
}

fn columns_of(d: &TableData) -> Vec<(String, DataType)> {
    d.columns()
        .iter()
        .map(|c| (c.name.clone(), c.data_type))
        .collect()
}

/// The first [`TOP_ROWS`] rows.
fn top(s: &Session, p: &Value) -> Result<(Head, Vec<Acc>), String> {
    let ev = crate::query_preview::evaluate(s, p, Some(TOP_ROWS), true)?;
    let cols = ev.data.columns();
    let total = cols.first().map_or(0, |c| c.values.len());
    let rows = total.min(TOP_ROWS);
    let accs = cols
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut a = Acc::default();
            a.add(
                c.values.get(..rows).unwrap_or_default(),
                ev.errors.get(i).copied().unwrap_or(0),
            );
            a
        })
        .collect();
    let head = Head {
        kind: ev.kind,
        name: ev.name,
        step: ev.step,
        columns: columns_of(&ev.data),
        kinds: kinds_of(&ev.data),
        rows,
        truncated: total > TOP_ROWS,
        connectors: ev.connectors,
        started: ev.started,
    };
    Ok((head, accs))
}

/// Every row, streamed when the query allows it.
fn entire(s: &Session, p: &Value) -> Result<(Head, Vec<Acc>), String> {
    let mut accs: Vec<Acc> = Vec::new();
    let streamed = {
        let mut sink = |t: TableData, errors: &[usize], restart: bool| -> Result<(), bicraft_data::Error> {
            if restart || accs.len() != t.columns().len() {
                accs = t.columns().iter().map(|_| Acc::default()).collect();
            }
            for (i, (c, a)) in t.columns().iter().zip(accs.iter_mut()).enumerate() {
                a.add(&c.values, errors.get(i).copied().unwrap_or(0));
            }
            Ok(())
        };
        crate::query_preview::stream(s, p, &mut sink)?
    };
    if let Some(st) = streamed {
        let columns = columns_of(&st.columns);
        let kinds = kinds_of(&st.columns);
        accs.resize_with(columns.len(), Acc::default);
        let head = Head {
            kind: st.kind,
            name: st.name,
            step: st.step,
            columns,
            kinds,
            rows: st.rows,
            truncated: false,
            connectors: st.connectors,
            started: st.started,
        };
        return Ok((head, accs));
    }
    // values that do not load as they are: evaluated whole as the preview shows them
    let ev = crate::query_preview::evaluate(s, p, None, true)?;
    let accs = ev
        .data
        .columns()
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut a = Acc::default();
            a.add(&c.values, ev.errors.get(i).copied().unwrap_or(0));
            a
        })
        .collect();
    let head = Head {
        kind: ev.kind,
        name: ev.name,
        step: ev.step,
        columns: columns_of(&ev.data),
        kinds: kinds_of(&ev.data),
        rows: ev.data.columns().first().map_or(0, |c| c.values.len()),
        truncated: false,
        connectors: ev.connectors,
        started: ev.started,
    };
    Ok((head, accs))
}

/// A cell as a key of the distinct values (doubles by their bits).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    Null,
    Int(i64),
    Real(u64),
    Text(Box<str>),
    Bool(bool),
    DateTime(u64),
    Decimal(i64),
}

impl Key {
    fn of(v: &CellValue) -> Self {
        match v {
            CellValue::Null => Key::Null,
            CellValue::Int(n) => Key::Int(*n),
            CellValue::Real(x) => Key::Real(x.to_bits()),
            CellValue::Text(t) => Key::Text(t.as_str().into()),
            CellValue::Bool(b) => Key::Bool(*b),
            CellValue::DateTime(x) => Key::DateTime(x.to_bits()),
            CellValue::Decimal(n) => Key::Decimal(*n),
        }
    }

    fn json(&self) -> Value {
        let cell = match self {
            Key::Null => CellValue::Null,
            Key::Int(n) => CellValue::Int(*n),
            Key::Real(b) => CellValue::Real(f64::from_bits(*b)),
            Key::Text(t) => CellValue::Text(t.to_string()),
            Key::Bool(b) => CellValue::Bool(*b),
            Key::DateTime(b) => CellValue::DateTime(f64::from_bits(*b)),
            Key::Decimal(n) => CellValue::Decimal(*n),
        };
        crate::preview::cell_json(&cell)
    }
}

/// A column's numbers: their count, bounds, sum and spread (Welford's running variance).
#[derive(Default)]
struct Numbers {
    n: usize,
    min: f64,
    max: f64,
    sum: f64,
    mean: f64,
    m2: f64,
    zero: usize,
    even: usize,
    odd: usize,
}

impl Numbers {
    fn add(&mut self, x: f64) {
        if self.n == 0 {
            self.min = x;
            self.max = x;
        }
        self.n += 1;
        self.min = self.min.min(x);
        self.max = self.max.max(x);
        self.sum += x;
        let d = x - self.mean;
        self.mean += d / self.n as f64;
        self.m2 += d * (x - self.mean);
        if x == 0.0 {
            self.zero += 1;
        }
        if x.fract() == 0.0 {
            if x % 2.0 == 0.0 {
                self.even += 1;
            } else {
                self.odd += 1;
            }
        }
    }
}

/// One column's counts as rows come: what [`Profiled`] needs and no row.
#[derive(Default)]
struct Acc {
    count: usize,
    errors: usize,
    empty: usize,
    empty_string: usize,
    /// Each distinct value: how often it was seen, and in which order it was first seen.
    seen: HashMap<Key, (usize, usize)>,
    numbers: Numbers,
}

fn is_empty(v: &CellValue) -> bool {
    match v {
        CellValue::Null => true,
        CellValue::Text(t) => t.is_empty(),
        _ => false,
    }
}

impl Acc {
    /// Counts `cells`, of which `errors` were error values loaded as blanks.
    fn add(&mut self, cells: &[CellValue], errors: usize) {
        let errors = errors.min(cells.len());
        self.count = self.count.saturating_add(cells.len());
        self.errors = self.errors.saturating_add(errors);
        // errors were loaded as blanks: they are not empty values
        let nulls = cells.iter().filter(|v| is_empty(v)).count();
        self.empty = self.empty.saturating_add(nulls.saturating_sub(errors));
        let mut blanks_left = errors;
        for v in cells {
            match v {
                CellValue::Int(n) => self.numbers.add(*n as f64),
                CellValue::Real(x) if x.is_finite() => self.numbers.add(*x),
                CellValue::Decimal(n) => self.numbers.add(*n as f64 / 10_000.0),
                CellValue::Text(t) if t.is_empty() => self.empty_string += 1,
                _ => {}
            }
            // the blanks the errors became are left out of the values (the first ones: the
            // evaluator does not say which)
            if matches!(v, CellValue::Null) && blanks_left > 0 {
                blanks_left -= 1;
                continue;
            }
            let order = self.seen.len();
            self.seen
                .entry(Key::of(v))
                .and_modify(|e| e.0 = e.0.saturating_add(1))
                .or_insert((1, order));
        }
    }

    /// The column's values counted by range ([`hist`]), nulls and errors apart.
    fn histogram(&self, kind: hist::Kind) -> Option<Value> {
        let values: Vec<(f64, usize)> = self
            .seen
            .iter()
            .filter_map(|(k, (c, _))| {
                let x = match (k, kind) {
                    (Key::Int(n), hist::Kind::Number { .. }) => *n as f64,
                    (Key::Real(b), hist::Kind::Number { .. }) => f64::from_bits(*b),
                    (Key::Decimal(n), hist::Kind::Number { .. }) => *n as f64 / 10_000.0,
                    (Key::DateTime(b), hist::Kind::Date | hist::Kind::DateTime) => f64::from_bits(*b),
                    _ => return None,
                };
                Some((x, *c))
            })
            .collect();
        let nulls = self.seen.get(&Key::Null).map_or(0, |e| e.0);
        hist::histogram(kind, &values, nulls, self.errors)
    }

    fn finish(
        self,
        name: String,
        data_type: DataType,
        date_kind: Option<DateKind>,
        hist: Option<hist::Kind>,
    ) -> Profiled {
        let histogram = hist.and_then(|k| self.histogram(k));
        let distinct = self.seen.len();
        let unique = self.seen.values().filter(|e| e.0 == 1).count();
        // the most frequent values, ties in the order they were first seen
        let mut best: BinaryHeap<Reverse<(usize, Reverse<usize>)>> = BinaryHeap::new();
        for &(count, first) in self.seen.values() {
            let e = (count, Reverse(first));
            if best.len() < PROFILE_VALUES {
                best.push(Reverse(e));
            } else if best.peek().is_some_and(|Reverse(low)| e > *low) {
                best.pop();
                best.push(Reverse(e));
            }
        }
        let wanted: HashSet<usize> = best.iter().map(|Reverse((_, Reverse(f)))| *f).collect();
        let mut values: Vec<(usize, usize, Value)> = self
            .seen
            .iter()
            .filter(|(_, (_, f))| wanted.contains(f))
            .map(|(k, (c, f))| (*c, *f, k.json()))
            .collect();
        values.sort_by_key(|x| (Reverse(x.0), x.1));
        // text, dates and true/false: the smallest and largest values, ordinal
        let numeric = matches!(data_type.as_tmsl(), Some("int64" | "double" | "decimal"));
        let (mut min, mut max) = (None::<Value>, None::<Value>);
        if !numeric {
            for k in self.seen.keys() {
                let v = k.json();
                if v.is_null() || v.as_str() == Some("") {
                    continue;
                }
                if min.as_ref().is_none_or(|m| order(&v, m).is_lt()) {
                    min = Some(v.clone());
                }
                if max.as_ref().is_none_or(|m| order(&v, m).is_gt()) {
                    max = Some(v);
                }
            }
        }
        Profiled {
            name,
            data_type,
            date_kind,
            count: self.count,
            errors: self.errors,
            empty: self.empty,
            empty_string: self.empty_string,
            distinct,
            unique,
            values: values.into_iter().map(|(c, _, v)| (v, c)).collect(),
            numbers: self.numbers,
            min,
            max,
            histogram,
        }
    }
}

/// A column's profile.
struct Profiled {
    name: String,
    data_type: DataType,
    /// The M type the load kept for the column (`date`, `datetime`, `duration`…).
    date_kind: Option<DateKind>,
    count: usize,
    errors: usize,
    empty: usize,
    empty_string: usize,
    distinct: usize,
    unique: usize,
    /// (value, count), most frequent first, at most [`PROFILE_VALUES`].
    values: Vec<(Value, usize)>,
    numbers: Numbers,
    /// The smallest and largest values of a column that is not numeric.
    min: Option<Value>,
    max: Option<Value>,
    /// The histogram by value range of the column profiled in full (G122).
    histogram: Option<Value>,
}

fn share(n: usize, of: usize) -> f64 {
    if of == 0 {
        0.0
    } else {
        // a share to the tenth of a percent, as the editor shows it
        ((n as f64 / of as f64) * 1000.0).round() / 1000.0
    }
}

impl Profiled {
    fn valid(&self) -> usize {
        self.count.saturating_sub(self.errors).saturating_sub(self.empty)
    }

    fn type_name(&self) -> &'static str {
        self.data_type.as_tmsl().unwrap_or("unknown")
    }

    fn values_json(&self, n: usize) -> Value {
        json!(
            self.values
                .iter()
                .take(n)
                .map(|(v, k)| json!({"value": v, "count": k}))
                .collect::<Vec<_>>()
        )
    }

    fn summary(&self) -> Value {
        let mut v = json!({
            "name": self.name,
            "data_type": self.type_name(),
            "count": self.count,
            "valid": self.valid(),
            "errors": self.errors,
            "empty": self.empty,
            "valid_share": share(self.valid(), self.count),
            "error_share": share(self.errors, self.count),
            "empty_share": share(self.empty, self.count),
            "distinct": self.distinct,
            "unique": self.unique,
            "distribution": self.values_json(DISTRIBUTION),
        });
        if let Some(k) = self.date_kind {
            v["date_kind"] = json!(k.name());
        }
        v
    }

    /// The column profile: statistics and value distribution.
    fn profile(&self) -> Value {
        let mut stats = json!({
            "count": self.count,
            "errors": self.errors,
            "empty": self.empty,
            "distinct": self.distinct,
            "unique": self.unique,
        });
        let numeric = matches!(self.data_type.as_tmsl(), Some("int64" | "double" | "decimal"));
        if numeric {
            let nb = &self.numbers;
            let n = nb.n;
            let mean = if n == 0 { 0.0 } else { nb.sum / n as f64 };
            // the sample standard deviation
            let sd = if n < 2 {
                0.0
            } else {
                (nb.m2.max(0.0) / (n - 1) as f64).sqrt()
            };
            stats["min"] = if n == 0 { Value::Null } else { num(nb.min) };
            stats["max"] = if n == 0 { Value::Null } else { num(nb.max) };
            stats["average"] = if n == 0 { Value::Null } else { num(mean) };
            stats["standard_deviation"] = if n == 0 { Value::Null } else { num(sd) };
            stats["zero"] = json!(nb.zero);
            stats["even"] = json!(nb.even);
            stats["odd"] = json!(nb.odd);
        } else {
            stats["min"] = self.min.clone().unwrap_or(Value::Null);
            stats["max"] = self.max.clone().unwrap_or(Value::Null);
            if self.data_type.as_tmsl() == Some("string") {
                stats["empty_string"] = json!(self.empty_string);
            }
        }
        let mut v = json!({
            "name": self.name,
            "data_type": self.type_name(),
            "statistics": stats,
            "values": self.values_json(PROFILE_VALUES),
            "values_listed": self.values.len().min(PROFILE_VALUES),
            "histogram": self.histogram.clone().unwrap_or(Value::Null),
        });
        if let Some(k) = self.date_kind {
            v["date_kind"] = json!(k.name());
        }
        v
    }
}

fn num(x: f64) -> Value {
    serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number)
}

/// Ordinal order of two profiled values of one column (text by code point, as M's `<`).
fn order(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (a, b) {
        (Value::String(x), Value::String(y)) => x.cmp(y),
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        (Value::Number(x), Value::Number(y)) => x
            .as_f64()
            .partial_cmp(&y.as_f64())
            .unwrap_or(std::cmp::Ordering::Equal),
        _ => a.to_string().cmp(&b.to_string()),
    }
}
