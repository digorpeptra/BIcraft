//! Sparklines and visual-scoped data formats in a table's or matrix's evaluated data
//! (docs/formats/sparklines.md).
//!
//! - A sparkline field (`SparklineData`) is left out of the visual's evaluation ([`split`]);
//!   [`apply`] then evaluates, as one flat table, the visual's grouping columns, the sparkline's
//!   X axis and its measure under the same filters, and gives each row of the visual its points:
//!   the measure per X value of that row's group, in X order (an X column with a model sort-by
//!   column, such as a month name, in the order of that column). Past 53 X values in the whole
//!   visual, 53 are kept, evenly spaced and the same in every row ([`sampled`], as Desktop
//!   2.160.1233.0 keeps them). The column is inserted where the projection stands, with the
//!   sparkline's look (`objects.sparklines`); its cells are `{"sparkline": [[x, y], …]}`. The
//!   total row gets the points without grouping, and a matrix's subtotals the points per member
//!   of the levels they total over, as Desktop 2.159.1231.0 draws them.
//! - A projection's `format` (Format pane › General › Data format) replaces its data column's
//!   `format_string` ([`apply_formats`]).

use bicraft_model::NameCase;
use std::cmp::Ordering;
use std::collections::HashMap;

use bicraft_locale::collation::TextOrder;
use bicraft_report::query::{self, Sparkline, sparkline};
use bicraft_report::{FieldBinding, FieldRef, Visual};
use serde_json::{Map, Value, json};

use super::matrix;

/// One sparkline of a visual.
#[derive(Debug, Clone)]
pub(super) struct Spark {
    /// Its position among the visual's fields.
    at: usize,
    spark: Sparkline,
    /// Its data column's name.
    name: String,
    role: String,
    /// Its look (`crate::sparklines::style_of`).
    style: Map<String, Value>,
}

/// A visual with sparklines, split for evaluation.
#[derive(Debug, Clone)]
pub(super) struct Split {
    /// The visual without its sparklines.
    pub(super) base: Visual,
    sparks: Vec<Spark>,
}

/// The split of `v`, `None` when it has no sparkline.
pub(super) fn split(v: &Visual) -> Option<Split> {
    if !v.fields.iter().any(|b| sparkline(&b.field).is_some()) {
        return None;
    }
    let q = query::effective(v);
    let mut full = v.clone();
    if let Some(q) = &q {
        full.visual_extra.insert("query".into(), q.clone());
    }
    let keep: Vec<bool> = v.fields.iter().map(|b| sparkline(&b.field).is_none()).collect();
    let base = matrix::with_fields(&full, &keep);
    let sparks = v
        .fields
        .iter()
        .enumerate()
        .filter_map(|(at, b)| {
            let spark = sparkline(&b.field)?;
            let query_ref = q.clone().and_then(|mut q| {
                query::projection_mut(&mut q, at)?
                    .get("queryRef")?
                    .as_str()
                    .map(str::to_string)
            });
            let style = query_ref
                .as_deref()
                .map(|r| crate::sparklines::style_of(v, r))
                .unwrap_or_default();
            Some(Spark {
                at,
                name: b
                    .display_name
                    .clone()
                    .unwrap_or_else(|| query::default_native_name(&b.field)),
                role: b.role.clone(),
                spark,
                style,
            })
        })
        .collect();
    Some(Split { base, sparks })
}

/// The name of the first sparkline a calculation group applies to as a whole: its
/// `ApplyCalculationGroupTo` is not `Point` (unset counts as whole, as in Desktop 2.160.1233.0).
pub(super) fn whole_sparkline(sp: &Split) -> Option<&str> {
    sp.sparks
        .iter()
        .find(|s| {
            !s.spark
                .apply_calc_group_to
                .as_deref()
                .is_some_and(|a| a.eq_ignore_ascii_case("Point"))
        })
        .map(|s| s.name.as_str())
}

/// Whether a binding groups the visual's rows (a column or a hierarchy level).
fn grouping(b: &FieldBinding) -> bool {
    match &b.field {
        FieldRef::Column { .. } => true,
        FieldRef::Other { raw } => query::hierarchy_level(raw).is_some(),
        _ => false,
    }
}

/// The positions of `base`'s grouping fields.
fn grouping_fields(base: &Visual) -> Vec<usize> {
    base.fields
        .iter()
        .enumerate()
        .filter(|(_, b)| grouping(b))
        .map(|(i, _)| i)
        .collect()
}

/// Where the cells of a [`series_visual`] row are: the group cells first, then the X cells;
/// `keys`, the cell each X sorts by (its own, or its model sort-by column's); `y`, the measure.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Layout {
    n_groups: usize,
    n_x: usize,
    keys: Vec<usize>,
    y: usize,
}

/// The flat table that holds the points of `spark` for every group of the fields of `base` at
/// `groups` (those grouping fields, the X axis, the sort-by columns `sort_by` gives the X
/// columns that have one, the measure; no group: the total), and where its cells are.
pub(super) fn series_visual(
    base: &Visual,
    spark: &Sparkline,
    groups: &[usize],
    sort_by: &dyn Fn(&FieldRef) -> Option<FieldRef>,
) -> (Visual, Layout) {
    let mut sv = base.clone();
    sv.visual_type = Some("tableEx".into());
    sv.visual_extra.shift_remove("query");
    sv.visual_extra.shift_remove("objects");
    let bind = |field: FieldRef| FieldBinding {
        role: "Values".into(),
        field,
        display_name: None,
        show_as: None,
    };
    let mut fields: Vec<FieldBinding> = groups
        .iter()
        .filter_map(|i| base.fields.get(*i))
        .map(|b| bind(b.field.clone()))
        .collect();
    let n_groups = fields.len();
    for g in &spark.groupings {
        if !fields.iter().any(|b| &b.field == g) {
            fields.push(bind(g.clone()));
        }
    }
    let n_x = fields.len().saturating_sub(n_groups);
    // an X column with a model sort-by column (a month name by its number) sorts by it, as
    // the visual's own axes do; a sort-by column already in the table is not added twice
    let mut keys = Vec::with_capacity(n_x);
    for at in n_groups..n_groups.saturating_add(n_x) {
        let by = fields.get(at).and_then(|b| sort_by(&b.field));
        let key = match by {
            Some(by) => match fields.iter().position(|b| b.field == by) {
                Some(i) => i,
                None => {
                    fields.push(bind(by));
                    fields.len().saturating_sub(1)
                }
            },
            None => at,
        };
        keys.push(key);
    }
    let y = fields.len();
    fields.push(bind(spark.measure.clone()));
    sv.fields = fields;
    (
        sv,
        Layout {
            n_groups,
            n_x,
            keys,
            y,
        },
    )
}

/// Most points read for the sparklines of a visual: those of 1,000 rows by day over a quarter, or by month over eight
/// years.
const MAX_POINTS: usize = 100_000;

#[cfg(test)]
thread_local! {
    /// Tests: fewer points read.
    pub(super) static FEWER: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// [`MAX_POINTS`], fewer in some tests.
pub(super) fn most_points() -> usize {
    #[cfg(test)]
    if let Some(n) = FEWER.with(std::cell::Cell::get) {
        return n;
    }
    MAX_POINTS
}

/// The cell of a sparkline whose points were not all read (`crates/render/src/tables.rs` and the page say so there).
fn not_read() -> Value {
    json!({"missing": true})
}

/// Why a sparkline along one of the visual's own rows has no point.
const ONE_POINT: &str = "the X axis is one of the visual's own rows: each row would have one point";

/// The points of a sparkline.
#[derive(Debug)]
pub(super) struct Points {
    /// Those of each group, by [`key_of`] its cells.
    of: HashMap<String, Vec<Value>>,
    /// Whether some were left out, by the points a sparkline draws or for want of rows.
    cut: bool,
    /// How many were read, when there are more that were not.
    short: Option<usize>,
}

/// Why sparklines of these points are not those of all the data; `None` when they are, or when none is
/// asked of them ([`ONE_POINT`]).
fn lacks(points: &Result<Points, String>) -> Option<String> {
    match points {
        Ok(p) => p
            .short
            .map(|n| format!("only the first {n} points of the whole visual are read")),
        Err(why) => (why != ONE_POINT).then(|| why.clone()),
    }
}

/// The points of `spark` per group of the fields of `base` at `groups` (keyed by [`key_of`]
/// their cells), and whether some were cut; `Err` when the X axis is one of those fields (each
/// group would have one point) or the values could not be evaluated.
fn points_for(
    base: &Visual,
    spark: &Sparkline,
    groups: &[usize],
    eval: &mut dyn FnMut(&Visual) -> Value,
    sort_by: &dyn Fn(&FieldRef) -> Option<FieldRef>,
    lang: TextOrder,
) -> Result<Points, String> {
    let n_x = spark
        .groupings
        .iter()
        .filter(|g| {
            !groups
                .iter()
                .any(|i| base.fields.get(*i).is_some_and(|b| &b.field == *g))
        })
        .count();
    if n_x == 0 {
        return Err(ONE_POINT.into());
    }
    let (sv, layout) = series_visual(base, spark, groups, sort_by);
    points_by_group(&eval(&sv), &layout, lang)
}

/// The sparkline cell of `row` (its group's cells at `groups`), from `points`.
fn cell_of(row: &[Value], groups: &[usize], points: &Result<Points, String>) -> Value {
    let points = match points {
        Ok(p) => p,
        Err(why) if why == ONE_POINT => return Value::Null,
        Err(_) => return not_read(),
    };
    let key = key_of(groups.iter().map(|i| row.get(*i).unwrap_or(&Value::Null)));
    match points.of.get(&key) {
        Some(p) => json!({"sparkline": p}),
        None if points.short.is_some() => not_read(),
        None => Value::Null,
    }
}

/// The model sort-by column of column `f` (`sortByColumn`), if it has one other than itself.
pub(super) fn sort_by_column(model: &bicraft_model::SemanticModel, f: &FieldRef) -> Option<FieldRef> {
    let FieldRef::Column { table, column } = f else {
        return None;
    };
    let t = model
        .tables
        .iter()
        .find(|t| t.name == *table)
        .or_else(|| model.tables.iter().find(|t| t.name.same_name(table)))?;
    let by = t
        .columns
        .iter()
        .find(|c| c.name.same_name(column))?
        .sort_by_column
        .clone()
        .filter(|b| !b.eq_ignore_ascii_case(column))?;
    Some(FieldRef::Column {
        table: t.name.clone(),
        column: by,
    })
}

/// The name of an X axis field: a column's own name, else the field's default name.
fn axis_name(f: &FieldRef) -> String {
    match f {
        FieldRef::Column { column, .. } => column.clone(),
        other => query::default_native_name(other),
    }
}

/// A key for a row's group (its grouping cells).
fn key_of<'a>(cells: impl Iterator<Item = &'a Value>) -> String {
    Value::Array(cells.cloned().collect()).to_string()
}

/// Order of X values: numbers by value, text (ISO dates sort as dates) as text (in the order of
/// the model's language), blanks first.
fn cmp_x(lang: TextOrder, a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Null, Value::Null) => Ordering::Equal,
        (Value::Null, _) => Ordering::Less,
        (_, Value::Null) => Ordering::Greater,
        (Value::Number(x), Value::Number(y)) => x
            .as_f64()
            .unwrap_or(0.0)
            .partial_cmp(&y.as_f64().unwrap_or(0.0))
            .unwrap_or(Ordering::Equal),
        (Value::Number(_), _) => Ordering::Less,
        (_, Value::Number(_)) => Ordering::Greater,
        (Value::String(x), Value::String(y)) => lang.compare(x, y),
        _ => a.to_string().cmp(&b.to_string()),
    }
}

/// The points of each group of the flat table `d` (its cells where `layout` says), keyed by
/// [`key_of`] the group cells, in the order of their X's sort keys; `Err` when it could not be
/// evaluated.
fn points_by_group(d: &Value, layout: &Layout, lang: TextOrder) -> Result<Points, String> {
    let Layout { n_groups, n_x, .. } = *layout;
    if d.get("status").and_then(Value::as_str) != Some("ok") {
        let why = d
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("the sparkline's values could not be evaluated");
        return Err(why.to_string());
    }
    let mut series: HashMap<String, Vec<(Vec<Value>, Value, Value)>> = HashMap::new();
    let mut read = 0usize;
    // the groups begun, in the order of the rows, and whether one is begun again
    let (mut last, mut apart): (Option<String>, bool) = (None, false);
    for row in d
        .get("rows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_array)
    {
        read = read.saturating_add(1);
        let key = key_of(row.iter().take(n_groups));
        let x: Vec<Value> = row.iter().skip(n_groups).take(n_x).cloned().collect();
        let x = if x.len() == 1 {
            x.into_iter().next().unwrap_or(Value::Null)
        } else {
            Value::Array(x)
        };
        let y = row.get(layout.y).cloned().unwrap_or(Value::Null);
        let sort: Vec<Value> = layout
            .keys
            .iter()
            .map(|k| row.get(*k).cloned().unwrap_or(Value::Null))
            .collect();
        if last.as_ref() != Some(&key) {
            apart |= series.contains_key(&key);
            last = Some(key.clone());
        }
        series.entry(key).or_default().push((sort, x, y));
    }
    let short = (d.get("truncated") == Some(&Value::Bool(true))).then_some(read);
    // a line of some of its points is another line: the last group read may have more of them
    if short.is_some() {
        match last.filter(|_| !apart) {
            Some(last) => drop(series.remove(&last)),
            None => series.clear(),
        }
    }
    let mut cut = short.is_some();
    let order = |a: &Vec<Value>, b: &Vec<Value>| {
        a.iter()
            .zip(b)
            .map(|(p, q)| cmp_x(lang, p, q))
            .find(|o| o.is_ne())
            .unwrap_or(Ordering::Equal)
    };
    // the X values of every group, in order; past 52 points, the ones Desktop keeps
    let mut all: Vec<&Vec<Value>> = series.values().flatten().map(|p| &p.0).collect();
    all.sort_by(|a, b| order(a, b));
    all.dedup_by(|a, b| order(a, b).is_eq());
    let kept: Option<std::collections::HashSet<String>> = sampled(all.len()).map(|ix| {
        cut = true;
        ix.into_iter()
            .filter_map(|i| all.get(i))
            .map(|k| key_of(k.iter()))
            .collect()
    });
    let out = series
        .into_iter()
        .map(|(k, mut pts)| {
            pts.sort_by(|a, b| order(&a.0, &b.0));
            if let Some(kept) = &kept {
                pts.retain(|p| kept.contains(&key_of(p.0.iter())));
            }
            let pts = pts.into_iter().map(|(_, x, y)| json!([x, y])).collect();
            (k, pts)
        })
        .collect();
    Ok(Points { of: out, cut, short })
}

/// Which of `n` X values (in order) a sparkline keeps: `None` (all of them) up to 53; past that,
/// 53 spread evenly, the k-th of 0 to 52 being the value at round(k × (n − 1) / 52), the first
/// and the last included. Power BI Desktop 2.160.1233.0 drew exactly these of 60 and of 100 days
/// (docs/formats/sparklines.md "Seen in Desktop", 2026-12-13); Microsoft Learn's "up to 52
/// points" counts the 52 steps between them.
fn sampled(n: usize) -> Option<Vec<usize>> {
    let steps = usize::try_from(query::SPARKLINE_POINTS).unwrap_or(52).max(1);
    if n <= steps.saturating_add(1) {
        return None;
    }
    let last = n - 1;
    Some(
        (0..=steps)
            .filter_map(|k| {
                // round half up of k × last / steps, in integers
                let twice = k.checked_mul(last)?.checked_mul(2)?.checked_add(steps)?;
                Some(twice / steps.checked_mul(2)?)
            })
            .collect(),
    )
}

/// Inserts the sparklines' columns into the base visual's data `d`. `eval` evaluates a flat
/// table visual (the same filters as the visual); `sort_by` gives a column's model sort-by
/// column, if it has one; `lang` orders the X axis's texts.
pub(super) fn apply(
    sp: &Split,
    d: &mut Value,
    eval: &mut dyn FnMut(&Visual) -> Value,
    sort_by: &dyn Fn(&FieldRef) -> Option<FieldRef>,
    lang: TextOrder,
) {
    let Some(o) = d.as_object_mut() else { return };
    if o.get("status").and_then(Value::as_str) != Some("ok") {
        return;
    }
    let mut order: Vec<&Spark> = sp.sparks.iter().collect();
    order.sort_by_key(|s| s.at);
    let mut info: Vec<Value> = Vec::new();
    let groups = grouping_fields(&sp.base);
    // a matrix's row and column hierarchies, as its subtotal levels count them
    let is_group: Vec<bool> = sp.base.fields.iter().map(grouping).collect();
    let row_fields = matrix::group_fields(&sp.base, &is_group, "Rows");
    let col_fields = matrix::group_fields(&sp.base, &is_group, "Columns");
    for s in order {
        let result = points_for(&sp.base, &s.spark, &groups, eval, sort_by, lang);
        let at = s.at;
        let mut cut = result.as_ref().is_ok_and(|p| p.cut);
        // the points that are not there, for want of rows or because they could not be evaluated
        let mut lack = lacks(&result);
        if let Some(rows) = o.get_mut("rows").and_then(Value::as_array_mut) {
            for r in rows {
                let Some(r) = r.as_array_mut() else { continue };
                let cell = cell_of(r, &groups, &result);
                let pos = at.min(r.len());
                r.insert(pos, cell);
            }
        }
        // the total row: the points in the total's filter context (Desktop 2.159.1231.0 draws
        // a sparkline there), a blank when they cannot be evaluated
        if let Some(t) = o.get_mut("totals").and_then(Value::as_array_mut) {
            let total = points_for(&sp.base, &s.spark, &[], eval, sort_by, lang);
            lack = lack.or(lacks(&total));
            cut |= total.as_ref().is_ok_and(|p| p.cut);
            let cell = cell_of(&[], &[], &total);
            let pos = at.min(t.len());
            t.insert(pos, cell);
        }
        // a matrix's subtotals: per member of the levels each one totals over
        if let Some(levels) = o.get_mut("subtotals").and_then(Value::as_array_mut) {
            for l in levels {
                let depth = |k: &str| {
                    l.get(k)
                        .and_then(Value::as_u64)
                        .and_then(|n| usize::try_from(n).ok())
                        .unwrap_or(0)
                };
                let kept: Vec<usize> = row_fields
                    .iter()
                    .take(depth("rows"))
                    .chain(col_fields.iter().take(depth("columns")))
                    .copied()
                    .collect();
                let level = points_for(&sp.base, &s.spark, &kept, eval, sort_by, lang);
                lack = lack.or(lacks(&level));
                cut |= level.as_ref().is_ok_and(|p| p.cut);
                for row in l
                    .get_mut("data")
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_array_mut)
                {
                    let cell = cell_of(row, &kept, &level);
                    let pos = at.min(row.len());
                    row.insert(pos, cell);
                }
            }
        }
        if let Some(hl) = o.get_mut("highlights").and_then(Value::as_array_mut) {
            for row in hl.iter_mut().filter_map(Value::as_array_mut) {
                let pos = at.min(row.len());
                row.insert(pos, Value::Null);
            }
        }
        for key in ["anomalies", "forecast"] {
            if let Some(e) = o.get_mut(key)
                && let Some(c) = e.get("column").and_then(Value::as_u64)
                && usize::try_from(c).is_ok_and(|c| c >= at)
            {
                e["column"] = json!(c.saturating_add(1));
            }
        }
        for key in ["cell_styles", "error_bars", super::analytics::LINES] {
            let field = if key == "cell_styles" { "c" } else { "column" };
            for e in o.get_mut(key).and_then(Value::as_array_mut).into_iter().flatten() {
                if let Some(c) = e.get(field).and_then(Value::as_u64)
                    && usize::try_from(c).is_ok_and(|c| c >= at)
                {
                    e[field] = json!(c.saturating_add(1));
                }
            }
        }
        if let Some(cols) = o.get_mut("columns").and_then(Value::as_array_mut) {
            let mut col = Map::new();
            col.insert("name".into(), json!(s.name));
            col.insert("role".into(), json!(s.role));
            col.insert("kind".into(), json!("sparkline"));
            col.insert("data_type".into(), json!("sparkline"));
            col.insert("sparkline".into(), Value::Object(s.style.clone()));
            // the names a point's tooltip shows beside its X and its value
            let x_name: Vec<String> = s.spark.groupings.iter().map(axis_name).collect();
            col.insert("x_name".into(), json!(x_name.join(", ")));
            col.insert(
                "y_name".into(),
                json!(query::default_native_name(&s.spark.measure)),
            );
            if let Err(r) = &result {
                col.insert("reason".into(), json!(r));
            }
            let pos = at.min(cols.len());
            cols.insert(pos, Value::Object(col));
        }
        if let Some(why) = lack {
            super::said::put(o, super::said::Lacks::Sparklines, &why);
        }
        let mut entry = json!({"name": s.name, "truncated": cut});
        if let Err(r) = &result {
            entry["reason"] = json!(r);
        }
        info.push(entry);
    }
    if !info.is_empty() {
        o.insert("sparklines".into(), Value::Array(info));
    }
}

/// Sets each data column's `format_string` to its projection's visual-scoped `format` (the
/// columns of `d` line up with `v`'s fields).
pub(super) fn apply_formats(v: &Visual, d: &mut Value) {
    let q = query::effective(v);
    let formats = query::projection_formats(q.as_ref());
    if formats.len() != v.fields.len() || formats.iter().all(Option::is_none) {
        return;
    }
    if d.get("status").and_then(Value::as_str) != Some("ok") {
        return;
    }
    let Some(cols) = d.get_mut("columns").and_then(Value::as_array_mut) else {
        return;
    };
    if cols.len() != formats.len() {
        return;
    }
    for (col, f) in cols.iter_mut().zip(&formats) {
        if let (Some(c), Some(f)) = (col.as_object_mut(), f) {
            c.insert("format_string".into(), json!(f));
            c.insert("visual_format".into(), json!(true));
        }
    }
}

#[cfg(test)]
#[path = "preview_sparklines_tests.rs"]
mod tests;
